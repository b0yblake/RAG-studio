#Requires -Version 7.2
<#
.SYNOPSIS
L03 end-to-end check: from an empty data root to a versioned, searchable
knowledge store through the real Hub binary and REST, without any model.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-revisions.ps1

Runs the real rag-hub.exe (debug build, dev profile, loopback only, port
chosen by the OS and read from the "listening" line) on a temporary data
root that starts empty:

- creates the first operator from the console (password on stdin), then
  accounts, two projects that are both called "Payments" and their members
  over REST;
- the editor saves business/payment.md (CRLF, line 4 = the rule) in both
  projects; drafts stay unseen until a publish job turns them into a
  snapshot; a retry with the same Idempotency-Key replays the same job;
- the reader reads status, searches, opens the chunk of that snapshot and
  the exact bytes of the cited revision; nothing of P2, of a restricted
  document or of an outsider's view leaks;
- a saved v2 stays unseen; its publish gives a new snapshot, the old chunk
  answers stale_snapshot and the old revision is closed to readers;
- a stale If-Match is refused with the current ETag;
- the Hub is killed and restarted: the same answer comes back; then a Hub
  armed with the debug fail point during_activation dies mid-publish
  (exit 86); after a restart the store holds either the old or the new
  snapshot, never a mix, and the same Idempotency-Key replays the job to
  exactly one new head;
- withdrawal stops the next read of search, chunk and source;
- the Hub listens on one loopback port; logs and database files hold no
  password, session or CSRF token, retry key or query; logs hold no
  document text either.

Nothing is installed, no firewall rule or certificate store is touched, no
model is downloaded or loaded.

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L03-smoke/<run>/result.json (filtered paths).
#>
[CmdletBinding()]
param(
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("smoke-revisions: $Message")
    exit 2
}

if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L03-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator  = 'revision smoke passphrase 01'
    admina    = 'revision smoke passphrase 02'
    admin2    = 'revision smoke passphrase 03'
    editora   = 'revision smoke passphrase 04'
    readerb   = 'revision smoke passphrase 05'
    outsiderc = 'revision smoke passphrase 06'
}
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }

# Fixture texts (synthetic). Line 4 carries the rule in every version.
$Path = 'business/payment.md'
$V1 = "# Thanh toán`r`n`r`n## Đối soát nội bộ`r`nALPHA731: hoàn tiền trong 24 giờ.`r`n"
$V2 = "# Thanh toán`r`n`r`n## Đối soát nội bộ`r`nALPHA731: hoàn tiền trong 48 giờ.`r`n"
$V3 = "# Thanh toán`r`n`r`n## Đối soát nội bộ`r`nALPHA731: hoàn tiền trong 72 giờ.`r`n"
$P2Text = "# Thanh toán`r`n`r`n## Đối soát nội bộ`r`nBRAVO942: đối soát trong 10 phút.`r`n"
$SecretText = "# Kế hoạch`r`n`r`n## Nhóm đặc biệt`r`nCHARLIE356 chỉ quản trị viên được xem.`r`n"
# Searched for, never stored: must appear in no log and no database file.
$QueryOnly = 'QUEBEC8813'
$MadeUpChunk = 'c0000000000000000000000000000000'
$MadeUpProject = '00000000-0000-4000-8000-000000000000'

$Checks = [System.Collections.Generic.List[object]]::new()
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    $mark = if ($Ok) { 'PASS' } else { 'FAIL' }
    Write-Host ("  {0,-4} {1}{2}" -f $mark, $Name, $(if ($Detail -and -not $Ok) { " — $Detail" } else { '' }))
}

# ------------------------------------------------------------------ build
Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build -p rag-hub --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage "cargo build failed (see $(Join-Path $RunDir 'build.log'))" }
}
finally { Pop-Location }
# The debug build: the fail point used below exists only there.
$Exe = Join-Path $metadata.target_directory 'debug/rag-hub.exe'
if (-not (Test-Path -LiteralPath $Exe)) { Exit-Usage 'rag-hub.exe not found after build' }

# ------------------------------------------------------- loopback client
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Net.Http;
using System.Text;

public sealed class RevReply {
    public int Status;
    public string Body = "";
    public byte[] Bytes = new byte[0];
    public List<string> SetCookies = new List<string>();
    public Dictionary<string, string> Headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
    public string Error = "";
}

// Plain HTTP to the loopback Hub: no cookie jar, no redirects, no proxy.
public static class RevHttp {
    public static HttpClient Create() {
        var handler = new SocketsHttpHandler { UseCookies = false, AllowAutoRedirect = false, UseProxy = false };
        return new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(30) };
    }

    public static RevReply Send(HttpClient client, string method, string url, string body, Dictionary<string, string> headers) {
        var reply = new RevReply();
        try {
            var request = new HttpRequestMessage(new HttpMethod(method), url);
            foreach (var pair in headers) request.Headers.TryAddWithoutValidation(pair.Key, pair.Value);
            if (body != null) request.Content = new StringContent(body, Encoding.UTF8, "application/json");
            using (var response = client.Send(request)) {
                reply.Status = (int)response.StatusCode;
                foreach (var header in response.Headers) {
                    if (header.Key.Equals("Set-Cookie", StringComparison.OrdinalIgnoreCase)) reply.SetCookies.AddRange(header.Value);
                    else reply.Headers[header.Key] = string.Join(",", header.Value);
                }
                foreach (var header in response.Content.Headers) reply.Headers[header.Key] = string.Join(",", header.Value);
                reply.Bytes = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                reply.Body = Encoding.UTF8.GetString(reply.Bytes);
            }
        } catch (Exception error) {
            reply.Status = 0;
            reply.Error = error.GetType().Name;
        }
        return reply;
    }
}
'@

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ("rag-rev-" + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$DataRoot = Join-Path $WorkDir 'hub'
$client = [RevHttp]::Create()
$Origin = $null
$hub = $null
$HubLogs = [System.Collections.Generic.List[string]]::new()
$result = 'FAIL'

function Get-Sha256Hex([byte[]]$Bytes) {
    [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
}

function Invoke-Hub([string[]]$Arguments, [string]$StdIn = $null, [int]$TimeoutSec = 60) {
    $info = [System.Diagnostics.ProcessStartInfo]::new($Exe)
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.UseShellExecute = $false
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.Environment.Remove('RAG_HUB_DATA_ROOT') | Out-Null
    $process = [System.Diagnostics.Process]::Start($info)
    if ($null -ne $StdIn) { $process.StandardInput.WriteLine($StdIn) }
    $process.StandardInput.Close()
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit($TimeoutSec * 1000)) { $process.Kill(); throw "rag-hub $($Arguments[0]) did not exit" }
    [pscustomobject]@{ Code = $process.ExitCode; Out = $stdout.Result; Err = $stderr.Result }
}

function Send([string]$Method, [string]$Target, [string]$Body = $null, [hashtable]$Headers = @{}) {
    $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
    foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
    $url = if ($Target -match '^https?://') { $Target } else { "$Origin$Target" }
    [RevHttp]::Send($client, $Method, $url, $Body, $dict)
}

# Starts the Hub on 127.0.0.1:0 and reads the port from its first stdout
# line. Sets $Origin. The fail point applies to this process only.
function Start-Hub([string]$FailPoint = $null) {
    $n = $HubLogs.Count / 2 + 1
    $out = Join-Path $WorkDir "hub$n.stdout.log"
    $err = Join-Path $WorkDir "hub$n.stderr.log"
    $HubLogs.Add($out); $HubLogs.Add($err)
    $saved = @($env:RAG_HUB_LOG, $env:RAG_HUB_DATA_ROOT, $env:RAG_HUB_FAILPOINT)
    $env:RAG_HUB_LOG = 'debug'; $env:RAG_HUB_DATA_ROOT = $null; $env:RAG_HUB_FAILPOINT = $FailPoint
    try {
        $process = Start-Process -FilePath $Exe -ArgumentList @('run', '--bind', '127.0.0.1:0', '--data-root', "`"$DataRoot`"") `
            -RedirectStandardOutput $out -RedirectStandardError $err -PassThru -WindowStyle Hidden
        # Holding the handle keeps ExitCode readable after the process ends.
        $null = $process.Handle
    }
    finally { $env:RAG_HUB_LOG = $saved[0]; $env:RAG_HUB_DATA_ROOT = $saved[1]; $env:RAG_HUB_FAILPOINT = $saved[2] }
    $deadline = (Get-Date).AddSeconds(30)
    $line = $null
    do {
        Start-Sleep -Milliseconds 100
        $text = Get-Content -LiteralPath $out -Raw -ErrorAction SilentlyContinue
        if ($text -and $text -match '(?m)^listening (http://127\.0\.0\.1:\d+)\r?$') { $line = $Matches[1] }
    } while (-not $line -and -not $process.HasExited -and (Get-Date) -lt $deadline)
    if (-not $line) { throw "Hub $n printed no listening line (exited: $($process.HasExited))" }
    $script:Origin = $line
    do {
        $ready = Send 'GET' '/readyz'
        if ($ready.Status -ne 200) { Start-Sleep -Milliseconds 100 }
    } while ($ready.Status -ne 200 -and -not $process.HasExited -and (Get-Date) -lt $deadline)
    if ($ready.Status -ne 200) { throw "Hub $n did not become ready" }
    $process
}

function Stop-Hub($Process) {
    # A hard kill (TerminateProcess), as a crash or power loss would.
    if ($Process -and -not $Process.HasExited) { $Process.Kill(); $Process.WaitForExit() }
}

function Read-Json($Reply) {
    if ($Reply.Body) { try { return $Reply.Body | ConvertFrom-Json -Depth 30 } catch { return $null } }
    $null
}

function Get-ErrorCode($Reply) {
    $json = Read-Json $Reply
    if ($json -and $json.PSObject.Properties['error'] -and $json.error.PSObject.Properties['code']) { [string]$json.error.code } else { '' }
}

function Sign-In([string]$Login) {
    $body = @{ login = $Login; password = $Passwords[$Login] } | ConvertTo-Json -Compress
    $reply = Send 'POST' '/api/v1/auth/login' $body @{ Origin = $Origin }
    $cookie = $reply.SetCookies | Where-Object { $_ -like 'rag_session=*' } | Select-Object -First 1
    $token = if ($cookie) { ($cookie -split ';')[0].Substring('rag_session='.Length) } else { $null }
    $csrf = if ($reply.Status -eq 200) { [string](Read-Json $reply).csrf_token } else { $null }
    if ($token) { $Secrets.Add($token) }
    if ($csrf) { $Secrets.Add($csrf) }
    if (-not $token -or -not $csrf) { throw "sign-in of $Login failed (status $($reply.Status))" }
    [pscustomobject]@{ Login = $Login; Token = $token; Csrf = $csrf }
}

function As($Session, [string]$Method, [string]$Target, [string]$Body = $null, [hashtable]$Extra = @{}) {
    $headers = @{ Cookie = "rag_session=$($Session.Token)" }
    if ($Method -ne 'GET') { $headers.Origin = $Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
    foreach ($key in $Extra.Keys) { $headers[$key] = $Extra[$key] }
    Send $Method $Target $Body $headers
}

function Find($Session, [string]$Project, [string]$Query, [hashtable]$More = @{}) {
    $request = @{ query = $Query; k = 3 }
    foreach ($key in $More.Keys) { $request[$key] = $More[$key] }
    As $Session 'POST' "/api/v1/projects/$Project/search" ($request | ConvertTo-Json -Compress)
}

function Get-Status($Session, [string]$Project) { As $Session 'GET' "/api/v1/projects/$Project/status" }

function Get-Chunk($Session, [string]$Project, [string]$Snapshot, [string]$Chunk, [string]$Query = '') {
    As $Session 'GET' "/api/v1/projects/$Project/snapshots/$Snapshot/chunks/$Chunk$Query"
}

function New-Document($Session, [string]$Project, [string]$DocPath, [string]$Content, [bool]$Restricted = $false) {
    $body = @{ path = $DocPath; content = $Content; restricted = $Restricted } | ConvertTo-Json -Compress
    $reply = As $Session 'POST' "/api/v1/projects/$Project/documents" $body
    $json = Read-Json $reply
    if ($reply.Status -ne 201) { throw "create $DocPath failed (status $($reply.Status) $(Get-ErrorCode $reply))" }
    [pscustomobject]@{ Doc = [string]$json.document.id; Draft = [string]$json.draft.id }
}

function New-Draft($Session, [string]$Project, [string]$Doc, [string]$Content) {
    $reply = As $Session 'POST' "/api/v1/projects/$Project/documents/$Doc/drafts" (@{ content = $Content } | ConvertTo-Json -Compress)
    if ($reply.Status -ne 201) { throw "new draft failed (status $($reply.Status) $(Get-ErrorCode $reply))" }
    [string](Read-Json $reply).draft.id
}

function Get-DocumentMeta($Session, [string]$Project, [string]$Doc) {
    $reply = As $Session 'GET' "/api/v1/projects/$Project/documents/$Doc"
    $json = Read-Json $reply
    $document = if ($reply.Status -eq 200 -and $json -and $json.PSObject.Properties['document']) { $json.document } else { $null }
    $head = if ($document -and $document.head) { [string]$document.head.revision_id } else { $null }
    $etag = if ($reply.Headers.ContainsKey('ETag')) { $reply.Headers['ETag'] } else { $null }
    [pscustomobject]@{ Status = $reply.Status; ETag = $etag; Head = $head; State = if ($document) { [string]$document.state } else { '' } }
}

# POST .../publish with If-Match and Idempotency-Key. Returns the reply and
# what was sent, so the very same request can be sent again.
function Send-Publish($Session, [string]$Project, [string]$Doc, [string]$Draft, [string]$IfMatch, [string]$Base, [string]$Key) {
    $body = @{ draft_id = $Draft; base_revision_id = if ($Base) { $Base } else { $null } } | ConvertTo-Json -Compress
    $reply = As $Session 'POST' "/api/v1/projects/$Project/documents/$Doc/publish" $body @{ 'If-Match' = $IfMatch; 'Idempotency-Key' = $Key }
    [pscustomobject]@{ Reply = $reply; Body = $body; Key = $Key; IfMatch = $IfMatch }
}

function New-RetryKey {
    $key = 'smoke-' + [guid]::NewGuid().ToString('N')
    $Secrets.Add($key)
    $key
}

function Wait-HubJob($Session, [string]$Location, [int]$TimeoutSec = 30) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ($true) {
        $reply = As $Session 'GET' $Location
        if ($reply.Status -ne 200) { throw "job read failed (status $($reply.Status))" }
        $job = (Read-Json $reply).job
        if ($job.state -notin 'queued', 'indexing', 'validating') { return $job }
        if ((Get-Date) -gt $deadline) { throw "job stuck in $($job.state)" }
        Start-Sleep -Milliseconds 100
    }
}

# Publishes a draft and waits for its job; returns the job.
function Publish-Draft($Session, [string]$Project, [string]$Doc, [string]$Draft) {
    $meta = Get-DocumentMeta $Session $Project $Doc
    $sent = Send-Publish $Session $Project $Doc $Draft $meta.ETag $meta.Head (New-RetryKey)
    if ($sent.Reply.Status -ne 202) { throw "publish failed (status $($sent.Reply.Status) $(Get-ErrorCode $sent.Reply))" }
    $job = Wait-HubJob $Session $sent.Reply.Headers['Location']
    [pscustomobject]@{ Job = $job; Sent = $sent }
}

function Get-Hits($Reply) {
    $json = Read-Json $Reply
    if ($json -and $json.PSObject.Properties['hits']) { @($json.hits) } else { @() }
}

try {
    Write-Host "smoke-revisions · run $RunId"

    # ----------------------------------------------- empty data root, operator
    $run = Invoke-Hub @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) $Passwords.operator
    Add-Check 'first operator created from the console on an empty data root (exit 0)' ($run.Code -eq 0) "exit $($run.Code): $(($run.Err -split "`n")[0])"

    $hub = Start-Hub
    Add-Check 'Hub prints its loopback address and is ready (dev profile, port chosen by the OS)' ($Origin -match '^http://127\.0\.0\.1:\d+$') $Origin
    $listening = @(Get-NetTCPConnection -State Listen -OwningProcess $hub.Id -ErrorAction SilentlyContinue | Select-Object -Property LocalAddress, LocalPort -Unique)
    $port = [int]($Origin -replace '^.*:', '')
    Add-Check 'Hub listens on exactly one loopback port (no DB, model or worker port)' ($listening.Count -eq 1 -and $listening[0].LocalPort -eq $port -and $listening[0].LocalAddress -eq '127.0.0.1') "listeners: $(@($listening | ForEach-Object { "$($_.LocalAddress):$($_.LocalPort)" }) -join ',')"

    # ------------------------------------------------ accounts and projects
    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admina', 'admin2', 'editora', 'readerb', 'outsiderc') {
        $r = As $op 'POST' '/api/v1/users' (@{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $ids[$login] = [string](Read-Json $r).user.id }
    }
    Add-Check 'operator creates five lab accounts' ($ids.Count -eq 5) "created $($ids.Count)"
    $projects = foreach ($admin in 'admina', 'admin2') {
        $r = As $op 'POST' '/api/v1/projects' (@{ name = 'Payments'; admin_user_id = $ids[$admin] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { [string](Read-Json $r).project.id }
    }
    $P1, $P2 = @($projects)
    Add-Check 'two projects are both called "Payments" and have different IDs' ($P1 -and $P2 -and $P1 -ne $P2)
    $admin = Sign-In 'admina'; $admin2 = Sign-In 'admin2'
    $added = @(
        (As $admin 'POST' "/api/v1/projects/$P1/members" '{"login":"editora","role":"editor"}').Status,
        (As $admin 'POST' "/api/v1/projects/$P1/members" '{"login":"readerb","role":"reader"}').Status,
        (As $admin2 'POST' "/api/v1/projects/$P2/members" '{"login":"editora","role":"editor"}').Status
    )
    Add-Check 'members: A editor in P1 and P2, B reader in P1 only' (@($added | Where-Object { $_ -ne 201 }).Count -eq 0) "status $($added -join '/')"
    $a = Sign-In 'editora'; $b = Sign-In 'readerb'; $c = Sign-In 'outsiderc'

    $st = Read-Json (Get-Status $b $P1)
    Add-Check 'empty store: status has no snapshot, 0 documents, keyword only, no embedding model' ($st -and $null -eq $st.snapshot -and $st.documents -eq 0 -and $st.chunks -eq 0 -and (@($st.modes) -join ',') -eq 'keyword' -and $null -eq $st.embedding -and $st.contract -eq 'rag-studio/retrieval@1' -and @($st.warnings) -contains 'no_snapshot') ($st | ConvertTo-Json -Compress -Depth 4)

    # --------------------------------------------- drafts stay unseen
    $d1 = New-Document $a $P1 $Path $V1
    $d2 = New-Document $a $P2 $Path $P2Text
    Add-Check 'A saves the same path in both projects; each project keeps its own document' ($d1.Doc -ne $d2.Doc)
    $hiddenB = Find $b $P1 'ALPHA731'
    $hiddenA = Find $a $P1 'ALPHA731'
    $metaB = Get-DocumentMeta $b $P1 $d1.Doc
    Add-Check 'an unpublished draft is not searchable (author and reader) and the reader cannot open it' ($hiddenB.Status -eq 200 -and (Read-Json $hiddenB).status -eq 'no_match' -and @(Get-Hits $hiddenB).Count -eq 0 -and $hiddenA.Status -eq 200 -and (Read-Json $hiddenA).status -eq 'no_match' -and $metaB.Status -eq 404) "reader $($hiddenB.Status), author $($hiddenA.Status), open $($metaB.Status)"

    # --------------------------------------------- publish v1, replay
    $meta = Get-DocumentMeta $a $P1 $d1.Doc
    $first = Send-Publish $a $P1 $d1.Doc $d1.Draft $meta.ETag $null (New-RetryKey)
    $job1 = if ($first.Reply.Status -eq 202) { Wait-HubJob $a $first.Reply.Headers['Location'] } else { $null }
    Add-Check 'publish v1 is accepted (202 + Location) and its job publishes a revision and a snapshot' ($job1 -and $job1.state -eq 'published' -and $job1.revision_id -and $job1.snapshot_id) "status $($first.Reply.Status) $(Get-ErrorCode $first.Reply)"
    $r1 = [string]$job1.revision_id; $v1Etag = $meta.ETag
    $again = Send-Publish $a $P1 $d1.Doc $d1.Draft $first.IfMatch $null $first.Key
    $againJson = Read-Json $again.Reply
    Add-Check 'the same request with the same Idempotency-Key replays the same job' ($again.Reply.Status -eq 202 -and $againJson.PSObject.Properties['replayed'] -and $againJson.replayed -eq $true -and $againJson.job.id -eq $job1.id -and $againJson.job.revision_id -eq $r1) "status $($again.Reply.Status)"
    $null = Publish-Draft $a $P2 $d2.Doc $d2.Draft
    $secret = New-Document $admin $P1 'secret/plan.md' $SecretText $true
    $secretJob = Publish-Draft $admin $P1 $secret.Doc $secret.Draft
    Add-Check 'P2 document and a restricted P1 document published' ($secretJob.Job.state -eq 'published')

    # --------------------------------------------- B reads v1
    $st = Read-Json (Get-Status $b $P1)
    $stAdmin = Read-Json (Get-Status $admin $P1)
    Add-Check 'status counts only what the caller may read (reader 1 document, admin 2), fresh, keyword only' ($st.snapshot -and $st.fresh -eq $true -and $st.documents -eq 1 -and $stAdmin.documents -eq 2 -and (@($st.modes) -join ',') -eq 'keyword' -and $null -eq $st.embedding -and @($st.warnings).Count -eq 0) "reader $($st.documents), admin $($stAdmin.documents)"
    $snap1 = [string]$st.snapshot

    $found = Find $b $P1 'ALPHA731'
    $fj = Read-Json $found
    $hits = @(Get-Hits $found)
    $hit = if ($hits.Count -ge 1) { $hits[0] } else { $null }
    Add-Check 'B finds v1 with no model: keyword mode, right path, revision and line 4 (CRLF)' ($found.Status -eq 200 -and $fj.status -eq 'ok' -and $fj.mode_used -eq 'keyword' -and $fj.snapshot -eq $snap1 -and $hit -and $hit.path -eq $Path -and $hit.doc_id -eq $d1.Doc -and $hit.revision -eq $r1 -and $hit.locator.line_start -eq 4 -and $hit.locator.line_end -eq 4) "status $($found.Status), hits $($hits.Count)"
    Add-Check 'the excerpt is the source text (24 giờ) under its heading' ($hit -and $hit.excerpt -match 'ALPHA731' -and $hit.excerpt.Contains('24 giờ') -and $hit.heading -eq 'Đối soát nội bộ')
    Add-Check 'the citation is a Hub URL and a logical path, never a local file path' ($hit -and $hit.source_url.StartsWith("$Origin/api/v1/projects/$P1/documents/$($d1.Doc)/revisions/$r1/") -and $hit.source_url -notmatch '\\|file:|[A-Za-z]:/(?!/)' -and -not $hit.source_url.Contains($WorkDir.Replace('\', '/'))) $hit.source_url
    $plain = @(Get-Hits (Find $b $P1 'hoan tien doi soat noi bo'))
    Add-Check 'a query without Vietnamese diacritics finds the same chunk' ($plain.Count -ge 1 -and $plain[0].chunk_id -eq $hit.chunk_id)
    $hybrid = Find $b $P1 'ALPHA731' @{ mode = 'hybrid' }
    $hj = Read-Json $hybrid
    Add-Check 'asking for hybrid without a model answers in keyword mode with a warning' ($hybrid.Status -eq 200 -and $hj.mode_used -eq 'keyword' -and @($hj.warnings) -contains 'hybrid_unavailable' -and @(Get-Hits $hybrid).Count -ge 1)

    $chunk = Get-Chunk $b $P1 $snap1 $hit.chunk_id
    $cj = Read-Json $chunk
    Add-Check 'get_chunk opens the cited chunk of that snapshot' ($chunk.Status -eq 200 -and $cj.revision -eq $r1 -and $cj.text.Contains('ALPHA731: hoàn tiền trong 24 giờ.') -and $cj.locator.line_start -eq 4 -and $null -eq $cj.next_cursor -and $cj.source_url -eq $hit.source_url) "status $($chunk.Status)"
    $badCursor = Get-Chunk $b $P1 $snap1 $hit.chunk_id '?cursor=1.1.00'
    Add-Check 'a forged cursor is refused (400 invalid_cursor)' ($badCursor.Status -eq 400 -and (Get-ErrorCode $badCursor) -eq 'invalid_cursor') "status $($badCursor.Status)"
    $src = As $b 'GET' $hit.source_url
    $v1Sha = Get-Sha256Hex ([System.Text.Encoding]::UTF8.GetBytes($V1))
    $lines = $src.Body -split "`r`n"
    Add-Check 'the source link returns the exact published bytes (SHA-256, CRLF, line 4)' ($src.Status -eq 200 -and (Get-Sha256Hex $src.Bytes) -eq $v1Sha -and $src.Headers['x-rag-sha256'] -eq $v1Sha -and $src.Headers['x-rag-revision'] -eq $r1 -and $lines.Count -ge 4 -and $lines[3] -eq 'ALPHA731: hoàn tiền trong 24 giờ.') "status $($src.Status)"

    # --------------------------------------------- scope: P2, restricted, outsider
    $cross = Find $b $P1 'BRAVO942'
    $otherProject = Find $b $P2 'BRAVO942'
    $aP2 = @(Get-Hits (Find $a $P2 'BRAVO942'))
    Add-Check 'P2 content never answers in P1; B is not a member of P2 (404); A finds it in P2 only' ((Read-Json $cross).status -eq 'no_match' -and $otherProject.Status -eq 404 -and $aP2.Count -ge 1 -and $aP2[0].doc_id -eq $d2.Doc) "P1 $((Read-Json $cross).status), P2 $($otherProject.Status)"
    $secretAdmin = @(Get-Hits (Find $admin $P1 'CHARLIE356'))
    $secretB = Find $b $P1 'CHARLIE356'
    $secretA = Find $a $P1 'CHARLIE356'
    Add-Check 'a restricted document answers its admin only; reader and editor without a grant get no_match, no warning' ($secretAdmin.Count -ge 1 -and (Read-Json $secretB).status -eq 'no_match' -and @((Read-Json $secretB).warnings).Count -eq 0 -and (Read-Json $secretA).status -eq 'no_match')
    $snapNow = [string](Read-Json (Get-Status $b $P1)).snapshot
    $secretChunk = Get-Chunk $b $P1 $snapNow $secretAdmin[0].chunk_id
    $madeUp = Get-Chunk $b $P1 $snapNow $MadeUpChunk
    # Bodies differ only by request_id; the error itself must be identical.
    $secretError = if ($secretChunk.Status -eq 404) { (Read-Json $secretChunk).error | ConvertTo-Json -Compress } else { 'x' }
    $madeUpError = if ($madeUp.Status -eq 404) { (Read-Json $madeUp).error | ConvertTo-Json -Compress } else { 'y' }
    Add-Check 'the restricted chunk id answers the reader exactly like a made-up id (same 404 error)' ($secretChunk.Status -eq 404 -and $madeUp.Status -eq 404 -and $secretError -eq $madeUpError -and $secretError -match 'not_found') "status $($secretChunk.Status)/$($madeUp.Status)"
    $list = Read-Json (As $c 'GET' '/api/v1/projects')
    $outsider = @(
        (Get-Status $c $P1).Status, (Find $c $P1 'ALPHA731').Status, (Get-Chunk $c $P1 $snapNow $hit.chunk_id).Status,
        (As $c 'GET' $hit.source_url).Status, (As $c 'GET' "/api/v1/projects/$P1/documents/$($d1.Doc)").Status
    )
    $random = @((Get-Status $c $MadeUpProject).Status, (Find $c $MadeUpProject 'ALPHA731').Status)
    Add-Check 'outsider: no project listed; status, search, chunk, source and document of P1 are 404 like a random project' (@($list.projects).Count -eq 0 -and @($outsider + $random | Where-Object { $_ -ne 404 }).Count -eq 0) "P1 $($outsider -join '/'), random $($random -join '/')"
    $noHit = Find $b $P1 $QueryOnly
    Add-Check 'a term in no document gives no_match' ((Read-Json $noHit).status -eq 'no_match')

    # --------------------------------------------- v2: saved, then published
    $draft2 = New-Draft $a $P1 $d1.Doc $V2
    $still = @(Get-Hits (Find $b $P1 'ALPHA731'))
    $st = Read-Json (Get-Status $b $P1)
    Add-Check 'a saved v2 (48 giờ) stays unseen: B still gets v1, snapshot unchanged' ($still.Count -ge 1 -and $still[0].revision -eq $r1 -and -not (@($still | Where-Object { $_.excerpt.Contains('48 giờ') }).Count) -and $st.snapshot -eq $snapNow)
    $pub2 = Publish-Draft $a $P1 $d1.Doc $draft2
    $r2 = [string]$pub2.Job.revision_id
    $after = Find $b $P1 'ALPHA731'
    $aj = Read-Json $after
    $hit2 = @(Get-Hits $after)[0]
    Add-Check 'after the job, B gets v2 (48 giờ) from a new snapshot, same path, line 4' ($pub2.Job.state -eq 'published' -and $aj.snapshot -ne $snapNow -and $hit2.revision -eq $r2 -and $hit2.doc_id -eq $d1.Doc -and $hit2.excerpt.Contains('48 giờ') -and $hit2.locator.line_start -eq 4) "job $($pub2.Job.state)"
    $snap2 = [string]$aj.snapshot
    $stale = Get-Chunk $b $P1 $snap1 $hit.chunk_id
    Add-Check 'the old snapshot answers stale_snapshot (409): search again' ($stale.Status -eq 409 -and (Get-ErrorCode $stale) -eq 'stale_snapshot') "status $($stale.Status) $(Get-ErrorCode $stale)"
    $oldB = As $b 'GET' $hit.source_url
    $oldA = As $a 'GET' $hit.source_url
    Add-Check 'the superseded revision is closed to the reader (409) and kept for the editor (same bytes)' ($oldB.Status -eq 409 -and (Get-ErrorCode $oldB) -eq 'revision_superseded' -and $oldA.Status -eq 200 -and (Get-Sha256Hex $oldA.Bytes) -eq $v1Sha) "reader $($oldB.Status), editor $($oldA.Status)"

    # --------------------------------------------- stale If-Match
    $draft3 = New-Draft $a $P1 $d1.Doc $V3
    $staleTry = Send-Publish $a $P1 $d1.Doc $draft3 $v1Etag $r1 (New-RetryKey)
    $current = Get-DocumentMeta $a $P1 $d1.Doc
    Add-Check 'publishing with a stale If-Match is refused (412) and names the current ETag' ($staleTry.Reply.Status -eq 412 -and $staleTry.Reply.Headers['ETag'] -and $staleTry.Reply.Headers['ETag'] -eq $current.ETag -and $current.ETag -ne $v1Etag -and $current.Head -eq $r2) "status $($staleTry.Reply.Status)"

    # --------------------------------------------- kill, restart: same answer
    Stop-Hub $hub
    $hub = Start-Hub 'during_activation'
    $op = $null; $admin = Sign-In 'admina'; $a = Sign-In 'editora'; $b = Sign-In 'readerb'
    $back = Find $b $P1 'ALPHA731'
    $bj = Read-Json $back
    $hitBack = @(Get-Hits $back)[0]
    $chunkBack = Get-Chunk $b $P1 $snap2 $hitBack.chunk_id
    Add-Check 'after a hard kill and restart: same snapshot, revision, chunk and excerpt; chunk opens' ($bj.snapshot -eq $snap2 -and $hitBack.revision -eq $r2 -and $hitBack.chunk_id -eq $hit2.chunk_id -and $hitBack.excerpt -eq $hit2.excerpt -and $chunkBack.Status -eq 200) "snapshot same: $($bj.snapshot -eq $snap2)"

    # --------------------------------------------- crash during activation
    $current = Get-DocumentMeta $a $P1 $d1.Doc
    $crash = Send-Publish $a $P1 $d1.Doc $draft3 $current.ETag $r2 (New-RetryKey)
    $exited = $hub.WaitForExit(30000)
    Add-Check 'a Hub armed with the debug fail point dies during activation (exit 86) after accepting v3 (202)' ($crash.Reply.Status -eq 202 -and $exited -and $hub.ExitCode -eq 86) "status $($crash.Reply.Status), exited $exited, code $(if ($exited) { $hub.ExitCode })"
    $crashJob = (Read-Json $crash.Reply).job.id

    $hub = Start-Hub
    $admin = Sign-In 'admina'; $a = Sign-In 'editora'; $b = Sign-In 'readerb'
    $mid = Find $b $P1 'ALPHA731'
    $mj = Read-Json $mid
    $midHits = @(Get-Hits $mid)
    $midStatus = Read-Json (Get-Status $b $P1)
    $whole = ($mj.snapshot -eq $snap2 -and $midHits.Count -eq 1 -and $midHits[0].revision -eq $r2) -or
             ($mj.snapshot -ne $snap2 -and $midHits.Count -eq 1 -and $midHits[0].revision -ne $r2 -and $midHits[0].excerpt.Contains('72 giờ'))
    Add-Check 'after the crash the store serves the old or the new snapshot whole, never a mix' ($whole -and $midStatus.snapshot -eq $mj.snapshot -and $midStatus.documents -eq 1) "snapshot old: $($mj.snapshot -eq $snap2), hits $($midHits.Count)"
    $resend = As $a 'POST' "/api/v1/projects/$P1/documents/$($d1.Doc)/publish" $crash.Body @{ 'If-Match' = $crash.IfMatch; 'Idempotency-Key' = $crash.Key }
    $rj = Read-Json $resend
    $job3 = if ($resend.Status -eq 202) { Wait-HubJob $a $resend.Headers['Location'] } else { $null }
    $head = Get-DocumentMeta $a $P1 $d1.Doc
    Add-Check 'the same Idempotency-Key replays the interrupted job; it ends with exactly that revision as head' ($resend.Status -eq 202 -and $rj.PSObject.Properties['replayed'] -and $rj.replayed -eq $true -and $rj.job.id -eq $crashJob -and $job3.state -eq 'published' -and $head.Head -eq $job3.revision_id -and $job3.revision_id -ne $r2) "status $($resend.Status), job $($job3.state)"
    $r3 = [string]$job3.revision_id
    $now3 = Find $b $P1 'ALPHA731'
    $hit3 = @(Get-Hits $now3)[0]
    $r2Editor = As $a 'GET' "$Origin/api/v1/projects/$P1/documents/$($d1.Doc)/revisions/$r2/source"
    Add-Check 'B now gets v3 (72 giờ); v2 stays in the history for the editor' ($hit3.revision -eq $r3 -and $hit3.excerpt.Contains('72 giờ') -and $r2Editor.Status -eq 200 -and $r2Editor.Body -eq $V2)

    # --------------------------------------------- withdraw
    $snap3 = [string](Read-Json $now3).snapshot
    $meta = Get-DocumentMeta $admin $P1 $d1.Doc
    $w = As $admin 'POST' "/api/v1/projects/$P1/documents/$($d1.Doc)/withdraw" '{"reason":"smoke: withdrawn on purpose"}' @{ 'If-Match' = $meta.ETag }
    $wj = Read-Json $w
    Add-Check 'project admin withdraws the document (If-Match, reason)' ($w.Status -eq 200 -and $wj.document.state -eq 'withdrawn') "status $($w.Status) $(Get-ErrorCode $w)"
    $gone = Find $b $P1 'ALPHA731'
    $goneChunk = Get-Chunk $b $P1 $snap3 $hit3.chunk_id
    $goneSource = As $b 'GET' $hit3.source_url
    $goneDoc = As $b 'GET' "/api/v1/projects/$P1/documents/$($d1.Doc)"
    $goneAdmin = Find $admin $P1 'ALPHA731'
    Add-Check 'the next read after withdrawal: search no_match, chunk, source and document 404 (reader and admin)' ((Read-Json $gone).status -eq 'no_match' -and $goneChunk.Status -eq 404 -and $goneSource.Status -eq 404 -and $goneDoc.Status -eq 404 -and (Read-Json $goneAdmin).status -eq 'no_match') "chunk $($goneChunk.Status), source $($goneSource.Status), doc $($goneDoc.Status)"
    if ($wj -and $wj.PSObject.Properties['job'] -and $wj.job) { $null = Wait-HubJob $admin "/api/v1/projects/$P1/jobs/$($wj.job.id)" }
    $st = Read-Json (Get-Status $b $P1)
    $revive = As $a 'POST' "/api/v1/projects/$P1/documents/$($d1.Doc)/drafts" (@{ content = $V1 } | ConvertTo-Json -Compress)
    Add-Check 'after the cleanup job: reader status counts 0 documents; a withdrawn document takes no new draft' ($st.documents -eq 0 -and $st.fresh -eq $true -and $revive.Status -ge 400 -and $revive.Status -lt 500) "documents $($st.documents), new draft $($revive.Status)"

    # --------------------------------------------- stop, then scan
    Stop-Hub $hub
    $logText = ($HubLogs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -Encoding utf8 -ErrorAction SilentlyContinue }) -join "`n"
    Add-Check 'Hub logs captured for the three runs' (([regex]::Matches($logText, 'hub listening')).Count -ge 3)
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $dbFiles = @(Get-ChildItem -LiteralPath (Join-Path $DataRoot 'db') -File)
    $dbText = ($dbFiles | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1) }) -join "`n"
    Add-Check 'database files read after stop' ($dbFiles.Count -ge 1 -and $dbText.Length -gt 0) "files $($dbFiles.Count)"
    $leaks = [System.Collections.Generic.List[string]]::new()
    foreach ($secret in ($Secrets | Select-Object -Unique)) {
        if ($logText.Contains($secret)) { $leaks.Add('log') }
        if ($dbText.Contains($secret)) { $leaks.Add('database') }
    }
    if ($dbText.Contains($QueryOnly)) { $leaks.Add('database: query') }
    Add-Check 'no password, session or CSRF token, Idempotency-Key or query in logs or database files' ($leaks.Count -eq 0) "found in: $(($leaks | Select-Object -Unique) -join ', ')"
    $words = @('ALPHA731', 'BRAVO942', 'CHARLIE356', $QueryOnly, 'hoan tien', 'hoàn tiền', 'Đối soát', 'smoke: withdrawn')
    $inLog = @($words | Where-Object { $logText.Contains($_) })
    Add-Check 'logs hold no query, document text or withdrawal reason' ($inLog.Count -eq 0) "found: $($inLog.Count) marker(s)"

    $result = if (@($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot)
    $result = 'FAIL'
}
finally {
    Stop-Hub $hub
    $client.Dispose()
    Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue
}

$report = [ordered]@{
    check    = 'smoke-revisions'
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'loopback only, dev profile, empty temporary data root, synthetic documents, no model, no certificate store, no firewall change; debug build for the fail point'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-revisions {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
