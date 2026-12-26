#Requires -Version 7.2
<#
.SYNOPSIS
L12 end-to-end check: rules with an owner and dates, history, an earlier text
brought back, and a bug that becomes an approved note, through the real Web
UI, REST and a real MCP connection at once.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-knowledge.ps1 -Profile lab

Runs the real rag-hub.exe (lan profile, loopback only, lab CA made in a
temporary folder, nothing installed in a certificate store, firewall not
touched), two headless Edge instances with throw-away profiles (A an editor,
Q the project admin), and the real rag-mcp.exe over stdio with a device of
reader B. E, another editor, works through REST. The Hub runs on its own
clock: a rule takes effect some seconds after it was approved.

- A starts a rule from a template; publishing waits for an approved profile;
  a code already in use is refused until A names the document it replaces;
- Q sees the proposal, approves it and shares the document; A publishes; the
  AI keeps reading 24 giờ until the date and reads 48 giờ from then on,
  without any publication; an open page says so by itself;
- A and E propose at the same time: the second is told, nothing is lost; Q
  rejects with a reason;
- the history says who turned 24 into 48; A brings 24 back as a draft, then
  as revision 3; E, who had left the project meanwhile, stays out;
- a bug note is written, checked against the rule, approved, published and
  found by a new MCP session with the revision the page shows; before that
  no AI finds the draft;
- Q withdraws the rule: neither 48 nor the replaced 24 is served on REST or
  MCP, and an opened passage does not open again; A loses the project;
- no chat, nothing kept in the browser; the question of the AI is in no
  database file and no log.

One machine, lab data. Not a run of Claude Code or ChatGPT, not a two-machine
run (docs/uat/knowledge.md).

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L12-smoke/<run>/result.json (filtered paths).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('lab')][string]$Profile,
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')
. (Join-Path $PSScriptRoot 'lib/WebRender.ps1')
. (Join-Path $PSScriptRoot 'lib/LabHub.ps1')

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("smoke-knowledge: $Message")
    exit 2
}

if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L12-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$HostName = 'rag.lab.test'
$OldPath = 'business/luu-24.md'
$NewPath = 'business/luu-48.md'
$PlainPath = 'api/het-gio.md'
$BugPath = 'bug/tra-24-gio.md'
function Get-Kept([int]$Hours) { "# Lưu kết quả`n`n## Thời hạn`nRETX11: giữ kết quả của cùng khóa trong $Hours giờ.`n" }
function Get-Timeout([int]$Hours) { "# Hết giờ`n`n## Quy định`nTMOX22: đóng phiên sau $Hours giờ.`n" }
$BugText = "# Lỗi: AI trả 24 giờ`n`n## Kết luận đúng`nBUGX33: thời hạn lưu là 48 giờ.`n"
$Question = 'ZQXJ7719'
# How far after the proposal the new rule takes effect: longer than the
# steps that must happen before it.
$LeadSeconds = 24
$MaxDelayMs = 5000
$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'knowledge smoke phrase no 01'
    admin1   = 'knowledge smoke phrase no 02'
    editora  = 'knowledge smoke phrase no 03'
    editore  = 'knowledge smoke phrase no 04'
    readerb  = 'knowledge smoke phrase no 05'
}
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }
$Measures = [ordered]@{}

$Checks = [System.Collections.Generic.List[object]]::new()
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    $mark = if ($Ok) { 'PASS' } else { 'FAIL' }
    Write-Host ("  {0,-4} {1}{2}" -f $mark, $Name, $(if ($Detail) { " — $Detail" } else { '' }))
}

# A property that may be absent (Set-StrictMode refuses a missing one).
function Get-Field($Object, [string]$Name) {
    if ($null -eq $Object) { return $null }
    $property = $Object.PSObject.Properties[$Name]
    if ($property) { $property.Value } else { $null }
}

# ------------------------------------------------------------------ build
Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build -p rag-hub -p rag-bridge -p rag-mcp --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage "cargo build failed (see $(Join-Path $RunDir 'build.log'))" }
    if (-not (Test-Path -LiteralPath 'apps/web/node_modules')) {
        & npm.cmd --prefix apps/web ci 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8 -Append
        if ($LASTEXITCODE -ne 0) { Exit-Usage 'npm ci for apps/web failed (see build.log)' }
    }
    & npm.cmd --prefix apps/web run build 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8 -Append
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'web build failed (see build.log)' }
}
finally { Pop-Location }
$Exe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-hub.exe'))
$BridgeExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-bridge.exe'))
$McpExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-mcp.exe'))
foreach ($binary in $Exe, $BridgeExe, $McpExe) {
    if (-not (Test-Path -LiteralPath $binary)) { Exit-Usage "$([System.IO.Path]::GetFileName($binary)) not found after build" }
}
$WebDir = Join-Path $RepoRoot 'apps/web/dist'
if (-not (Test-Path -LiteralPath (Join-Path $WebDir 'index.html'))) { Exit-Usage 'apps/web/dist/index.html not found after build' }
if (-not (Find-EdgeBrowser)) { Exit-Usage 'Microsoft Edge is needed for this smoke' }

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-know-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$hub = $null
$edgeA = $null
$edgeQ = $null
$Sessions = [System.Collections.Generic.List[object]]::new()
$processOutput = [System.Collections.Generic.List[string]]::new()
$logs = [System.Collections.Generic.List[string]]::new()
$result = 'FAIL'
try {
    Write-Host "smoke-knowledge -Profile $Profile · run $RunId"
    $ca = New-LabCa 'RAG Studio knowledge smoke CA'
    $leaf = New-LabLeaf $ca $HostName
    $files = @{}
    foreach ($item in @(@('ca.pem', $ca.ExportCertificatePem()), @('server.pem', $leaf.CertPem), @('server.key', $leaf.KeyPem))) {
        $path = Join-Path $WorkDir $item[0]
        Set-Content -LiteralPath $path -Value $item[1] -Encoding ascii -NoNewline
        $files[$item[0]] = $path
    }
    $Port = Get-FreeLoopbackPort
    $Origin = "https://${HostName}:$Port"
    $DataRoot = Join-Path $WorkDir 'hub'
    $HubArgs = @('run', '--profile', 'lan', '--bind', "127.0.0.1:$Port", '--public-origin', $Origin, '--allow-subnet', '127.0.0.0/8',
        '--tls-cert', $files['server.pem'], '--tls-key', $files['server.key'], '--tls-ca', $files['ca.pem'], '--data-root', $DataRoot, '--web-dir', $WebDir)

    $run = Invoke-LabHubCommand -Exe $Exe -Arguments @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) -StdIn $Passwords.operator
    if ($run.Code -ne 0) { throw "create-operator exit $($run.Code)" }

    $client = [LabHttp]::Create($ca.RawData, $Port)
    function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}) {
        $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
        foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
        [LabHttp]::Send($client, $Method, "$Origin$Path", $Body, $dict)
    }
    function Start-Hub([string]$Tag) {
        $out = Join-Path $WorkDir "hub-$Tag.stdout.log"
        $err = Join-Path $WorkDir "hub-$Tag.stderr.log"
        $logs.Add($out); $logs.Add($err)
        $process = Start-LabHub -Exe $Exe -Arguments $HubArgs -StdoutLog $out -StderrLog $err
        $deadline = (Get-Date).AddSeconds(30)
        do {
            Start-Sleep -Milliseconds 200
            $ready = Send 'GET' '/readyz'
        } while ($ready.Status -ne 200 -and -not $process.HasExited -and (Get-Date) -lt $deadline)
        if ($ready.Status -ne 200) { throw "Hub ($Tag) did not become ready: status $($ready.Status)" }
        return $process
    }
    $hub = Start-Hub 'first'

    # ------------------------------------------------------- people and REST
    function Sign-In([string]$Login) {
        $body = @{ login = $Login; password = $Passwords[$Login] } | ConvertTo-Json -Compress
        $reply = Send 'POST' '/api/v1/auth/login' $body @{ Origin = $Origin }
        $cookie = $reply.SetCookies | Where-Object { $_ -like '__Host-rag_session=*' } | Select-Object -First 1
        $token = if ($cookie) { ($cookie -split ';')[0].Substring('__Host-rag_session='.Length) } else { $null }
        $csrf = if ($reply.Status -eq 200) { ($reply.Body | ConvertFrom-Json).csrf_token } else { $null }
        if ($token) { $Secrets.Add($token) }
        if ($csrf) { $Secrets.Add($csrf) }
        if (-not $token) { throw "REST sign-in failed for $Login (status $($reply.Status))" }
        [pscustomobject]@{ Token = $token; Csrf = $csrf }
    }
    function As($Session, [string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Extra = @{}) {
        $headers = @{ Cookie = "__Host-rag_session=$($Session.Token)" }
        if ($Method -ne 'GET') { $headers.Origin = $Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
        foreach ($key in $Extra.Keys) { $headers[$key] = $Extra[$key] }
        Send $Method $Path $Body $headers
    }
    function Wait-Job($Session, [string]$JobId) {
        $deadline = (Get-Date).AddSeconds(20)
        do {
            $job = ((As $Session 'GET' "/api/v1/projects/$Project/jobs/$JobId").Body | ConvertFrom-Json).job
            if ($job.state -notin 'queued', 'indexing', 'validating') { return $job }
            Start-Sleep -Milliseconds 50
        } while ((Get-Date) -lt $deadline)
        throw "job $JobId still pending"
    }
    function Publish-Rest($Session, [string]$DocId, [string]$DraftId) {
        $meta = As $Session 'GET' "/api/v1/projects/$Project/documents/$DocId"
        $base = ($meta.Body | ConvertFrom-Json).document.head
        $baseId = if ($base) { $base.revision_id } else { $null }
        $body = @{ draft_id = $DraftId; base_revision_id = $baseId } | ConvertTo-Json -Compress
        $key = 'smoke-knowledge-' + [guid]::NewGuid().ToString('N')
        $reply = As $Session 'POST' "/api/v1/projects/$Project/documents/$DocId/publish" $body @{ 'If-Match' = $meta.Headers['ETag']; 'Idempotency-Key' = $key }
        if ($reply.Status -ne 202) { throw "publish refused: $($reply.Status)" }
        Wait-Job $Session ($reply.Body | ConvertFrom-Json).job.id
    }
    function Read-Ok($Reply, [int]$Status, [string]$What) {
        if ($Reply.Status -ne $Status) { throw "${What}: status $($Reply.Status) $($Reply.Body)" }
        $Reply.Body | ConvertFrom-Json -Depth 32
    }
    function To-Json($Value) { $Value | ConvertTo-Json -Compress -Depth 8 }
    function Get-Documents($Session) { @((Read-Ok (As $Session 'GET' "/api/v1/projects/$Project/documents") 200 'documents').documents) }
    function Get-Row($Session, [string]$Path) { Get-Documents $Session | Where-Object { $_.path -eq $Path } | Select-Object -First 1 }
    function New-Published($Session, [string]$Path, [string]$Text) {
        $made = Read-Ok (As $Session 'POST' "/api/v1/projects/$Project/documents" (To-Json @{ path = $Path; content = $Text })) 201 'new document'
        $job = Publish-Rest $Session $made.document.id $made.draft.id
        if ($job.state -ne 'published') { throw "publish $Path $($job.state)" }
        [pscustomobject]@{ Id = [string]$made.document.id; Revision = [string]$job.revision_id }
    }
    function Get-Profile($Session, [string]$DocId) { Read-Ok (As $Session 'GET' "/api/v1/projects/$Project/documents/$DocId/profile") 200 'profile' }
    function Send-Proposal($Session, [string]$DocId, $Body) {
        $etag = (Get-Profile $Session $DocId).etag
        As $Session 'PUT' "/api/v1/projects/$Project/documents/$DocId/profile" (To-Json $Body) @{ 'If-Match' = "`"$etag`"" }
    }

    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'editora', 'editore', 'readerb') {
        $ids[$login] = [string](Read-Ok (As $op 'POST' '/api/v1/users' (To-Json @{ login = $login; display_name = $login; password = $Passwords[$login] })) 201 'new user').user.id
    }
    $Project = [string](Read-Ok (As $op 'POST' '/api/v1/projects' (To-Json @{ name = 'Knowledge smoke'; admin_user_id = $ids.admin1 })) 201 'new project').project.id
    $q = Sign-In 'admin1'
    foreach ($member in @(@('editora', 'editor'), @('editore', 'editor'), @('readerb', 'reader'))) {
        $null = Read-Ok (As $q 'POST' "/api/v1/projects/$Project/members" (To-Json @{ login = $member[0]; role = $member[1] })) 201 'new member'
    }
    $a = Sign-In 'editora'
    $e = Sign-In 'editore'
    $b = Sign-In 'readerb'
    $Cloud = To-Json @{ channels = @('claude_cloud') }
    $null = Read-Ok (As $q 'PUT' "/api/v1/projects/$Project/channels" $Cloud) 200 'open the channel'

    $old = New-Published $a $OldPath (Get-Kept 24)
    $rule = @{ kind = 'business'; code = 'RET-1'; scope = 'toàn dự án'; source = 'Biên bản 11/2026'; effective_from = '2026-01-01T00:00:00Z' }
    $null = Read-Ok (Send-Proposal $a $old.Id $rule) 200 'propose 24'
    $etag = (Get-Profile $q $old.Id).etag
    $null = Read-Ok (As $q 'POST' "/api/v1/projects/$Project/documents/$($old.Id)/profile/decision" (To-Json @{ decision = 'approve' }) @{ 'If-Match' = "`"$etag`"" }) 200 'approve 24'
    $plain = New-Published $a $PlainPath (Get-Timeout 24)
    foreach ($id in $old.Id, $plain.Id) { $null = Read-Ok (As $q 'PUT' "/api/v1/projects/$Project/documents/$id/channels" $Cloud) 200 'share' }
    Add-Check 'setup through REST: Q (admin), A and E (editors), B (reader); 24 giờ published with an approved profile and shared with claude_cloud' $true

    # ------------------------------------------------------------ MCP of B
    $BridgeHome = Join-Path $WorkDir 'bridge-B'
    $Repo = Join-Path $WorkDir 'repo-b'
    $Empty = Join-Path $WorkDir 'empty'
    New-Item -ItemType Directory -Path $Repo, $Empty | Out-Null
    function Start-Child([string]$Program, [string[]]$Arguments, [string]$BridgeHome, [hashtable]$Environment = @{}, [string]$Directory = $WorkDir) {
        $info = [System.Diagnostics.ProcessStartInfo]::new($Program)
        foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
        $info.UseShellExecute = $false
        $info.RedirectStandardInput = $true
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        $info.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.WorkingDirectory = $Directory
        foreach ($key in @($info.Environment.Keys | Where-Object { $_ -like 'RAG_BRIDGE_TEST_*' -or $_ -like 'RAG_MCP_TEST_*' -or $_ -eq 'CLAUDE_PROJECT_DIR' })) { $null = $info.Environment.Remove($key) }
        $info.Environment['RAG_BRIDGE_HOME'] = $BridgeHome
        foreach ($key in $Environment.Keys) { $info.Environment[$key] = [string]$Environment[$key] }
        [System.Diagnostics.Process]::Start($info)
    }
    function Send-Line($Session, $Message) {
        $Session.Process.StandardInput.WriteLine(($Message | ConvertTo-Json -Depth 20 -Compress))
        $Session.Process.StandardInput.Flush()
    }
    function Invoke-Rpc($Session, [string]$Method, $Params, [int]$TimeoutMs = 60000) {
        $id = $Session.NextId
        $Session.NextId++
        $message = [ordered]@{ jsonrpc = '2.0'; id = $id; method = $Method }
        if ($null -ne $Params) { $message.params = $Params }
        Send-Line $Session $message
        $deadline = (Get-Date).AddMilliseconds($TimeoutMs)
        while ((Get-Date) -lt $deadline) {
            if (-not $Session.Pending) { $Session.Pending = $Session.Process.StandardOutput.ReadLineAsync() }
            $left = [int][Math]::Max(1, ($deadline - (Get-Date)).TotalMilliseconds)
            if (-not $Session.Pending.Wait($left)) { break }
            $line = $Session.Pending.Result
            $Session.Pending = $null
            if ($null -eq $line) { throw "rag-mcp closed stdout during $Method" }
            $Session.Lines.Add($line)
            $reply = $line | ConvertFrom-Json -Depth 64
            if ((Get-Field $reply 'id') -eq $id) { return $reply }
        }
        throw "no reply to $Method"
    }
    function Invoke-Tool($Session, [string]$Tool, [hashtable]$Arguments = @{}) {
        $reply = Invoke-Rpc $Session 'tools/call' ([ordered]@{ name = $Tool; arguments = $Arguments })
        $result = Get-Field $reply 'result'
        if (-not $result) { return [pscustomobject]@{ IsError = $true; Body = $null; Code = 'protocol_error'; Bytes = 0 } }
        $text = @($result.content)[0].text
        $body = $text | ConvertFrom-Json -Depth 64
        $code = if ((Get-Field $body 'status') -eq 'error') { $body.error.code } else { $null }
        [pscustomobject]@{ IsError = [bool](Get-Field $result 'isError'); Body = $body; Code = $code; Bytes = [System.Text.Encoding]::UTF8.GetByteCount($text) }
    }
    function Close-Mcp($Session, [int]$TimeoutMs = 8000) {
        $Session.Process.StandardInput.Close()
        $exited = $Session.Process.WaitForExit($TimeoutMs)
        if (-not $exited) { $Session.Process.Kill(); $Session.Process.WaitForExit() }
        if ($Session.Pending) {
            if ($Session.Pending.Wait(2000) -and $null -ne $Session.Pending.Result) { $Session.Lines.Add($Session.Pending.Result) }
            $Session.Pending = $null
        }
        foreach ($line in ($Session.Process.StandardOutput.ReadToEnd() -split "`n")) { if ($line.Trim()) { $Session.Lines.Add($line.TrimEnd("`r")) } }
        $Session.Stderr = $Session.Err.Result
        $processOutput.Add(($Session.Lines -join "`n")); $processOutput.Add($Session.Stderr)
        $exited
    }

    function Wait-Child($Process, [string]$What) {
        $out = $Process.StandardOutput.ReadToEndAsync(); $err = $Process.StandardError.ReadToEndAsync()
        $Process.StandardInput.Close()
        if (-not $Process.WaitForExit(30000)) { $Process.Kill(); throw "$What did not exit" }
        $Process.WaitForExit()
        $processOutput.Add($out.Result); $processOutput.Add($err.Result)
        if ($Process.ExitCode -ne 0) { throw "$What exit $($Process.ExitCode)" }
        $out.Result
    }
    $pairing = (Read-Ok (As $b 'POST' '/api/v1/pairings' (To-Json @{ project_id = $Project; channel = 'claude_cloud'; device_label = 'Laptop B' })) 201 'pairing').pairing
    $Secrets.Add($pairing.code); $Secrets.Add($pairing.code.Replace('-', ''))
    $child = Start-Child $BridgeExe @('pair', '--hub', $Origin, '--project', $Project, '--device-name', 'B-PC', '--ca-file', $files['ca.pem'], '--resolve', '127.0.0.1') $BridgeHome
    $child.StandardInput.WriteLine($pairing.code)
    $deadline = (Get-Date).AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 100
        $state = (Read-Ok (As $b 'GET' "/api/v1/pairings/$($pairing.id)") 200 'pairing state').pairing.state
    } while ($state -ne 'claimed' -and -not $child.HasExited -and (Get-Date) -lt $deadline)
    $null = Read-Ok (As $b 'POST' "/api/v1/pairings/$($pairing.id)/confirm" (To-Json @{ project_id = $Project })) 201 'confirm pairing'
    $Device = (Wait-Child $child 'rag-bridge pair' | ConvertFrom-Json).binding_id
    $blob = [System.IO.File]::ReadAllBytes((Join-Path $BridgeHome "secrets/$Device.dpapi"))
    $opened = [System.Text.Encoding]::UTF8.GetString([System.Security.Cryptography.ProtectedData]::Unprotect($blob, [System.Text.Encoding]::UTF8.GetBytes($Device), 'CurrentUser')) | ConvertFrom-Json
    $Secrets.Add($opened.access_token); $Secrets.Add($opened.refresh_token)
    # The folder is approved with an empty PATH, so no Claude Code CLI runs.
    $null = Wait-Child (Start-Child $BridgeExe @('connect', '--binding', $Device, '--dir', $Repo, '--apply') $BridgeHome @{ PATH = $Empty; USERPROFILE = $Empty }) 'rag-bridge connect'

    function Open-Mcp {
        $process = Start-Child $McpExe @('--binding', $Device) $BridgeHome @{ CLAUDE_PROJECT_DIR = $Repo } $Repo
        $session = [pscustomobject]@{ Process = $process; Err = $process.StandardError.ReadToEndAsync(); Lines = [System.Collections.Generic.List[string]]::new(); Pending = $null; NextId = 1; Stderr = '' }
        $Sessions.Add($session)
        $null = Invoke-Rpc $session 'initialize' ([ordered]@{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'smoke-knowledge'; version = '0' } })
        Send-Line $session ([ordered]@{ jsonrpc = '2.0'; method = 'notifications/initialized' })
        $session
    }
    # What B's AI is given for a word: documents, revisions and text.
    function Ask-Mcp($Session, [string]$Word) {
        $found = Invoke-Tool $Session 'search_knowledge' @{ query = "$Question $Word"; k = 3 }
        if ($found.IsError) { throw "search_knowledge: $($found.Code)" }
        $hits = @($found.Body.hits)
        [pscustomobject]@{ Docs = @($hits | ForEach-Object { $_.doc_id } | Select-Object -Unique); Hits = $hits; Snapshot = $found.Body.snapshot; Text = (@($hits | ForEach-Object { $_.excerpt }) -join "`n") }
    }
    function Ask-Rest($Session, [string]$Word) {
        $found = Read-Ok (As $Session 'POST' "/api/v1/projects/$Project/search" (To-Json @{ query = $Word; k = 5 })) 200 'search'
        [pscustomobject]@{ Docs = @($found.hits | ForEach-Object { $_.doc_id } | Select-Object -Unique); Text = (@($found.hits | ForEach-Object { $_.excerpt }) -join "`n"); Revisions = @($found.hits | ForEach-Object { $_.revision }) }
    }
    function Test-Only([string[]]$Docs, [string]$Id) { $Docs.Count -eq 1 -and $Docs[0] -eq $Id }
    $mcp = Open-Mcp
    $first = Ask-Mcp $mcp 'RETX11'
    Add-Check "B's AI (rag-mcp over stdio, a paired device) reads 24 giờ" ((Test-Only $first.Docs $old.Id) -and $first.Text.Contains('24 giờ'))

    # ------------------------------------------------- two Edge sessions
    $edgeArgs = @("--host-resolver-rules=`"MAP $HostName 127.0.0.1,MAP * ~NOTFOUND`"", "--ignore-certificate-errors-spki-list=$($leaf.Spki)")
    function Enter-UiText($Session, [string]$Selector, [string]$Text) {
        $focused = Invoke-EdgeEval $Session "(() => { const el = document.querySelector('$Selector'); if (!el) return false; el.focus(); el.select(); return document.activeElement === el; })()"
        if ($focused -ne $true) { throw "field not found: $Selector" }
        $null = Invoke-EdgeCdp $Session 'Input.insertText' @{ text = $Text }
    }
    function Invoke-UiSignIn($Session, [string]$Login) {
        if (-not (Wait-EdgeCondition $Session "document.querySelector('[data-testid=login-form]')")) { return $false }
        Enter-UiText $Session '[data-testid=login-form] input[name=login]' $Login
        Enter-UiText $Session '[data-testid=login-form] input[name=password]' $Passwords[$Login]
        $null = Invoke-EdgeEval $Session "document.querySelector('[data-testid=login-form] button[type=submit]').click()"
        Wait-EdgeCondition $Session "document.querySelector('[data-testid=session-user]')"
    }
    function Get-UiCookies($Session) {
        $reply = Invoke-EdgeCdp $Session 'Network.getCookies' @{ urls = @("$Origin/") }
        foreach ($cookie in @($reply.result.cookies)) { if ($cookie.value) { $Secrets.Add([string]$cookie.value) } }
    }
    function Click($Session, [string]$Selector) {
        $clicked = Invoke-EdgeEval $Session "(() => { const el = document.querySelector('$Selector'); if (!el || el.disabled) return false; el.click(); return true; })()"
        if ($clicked -ne $true) { throw "cannot click $Selector" }
    }
    function Get-Text($Session, [string]$Selector) {
        [string](Invoke-EdgeEval $Session "document.querySelector('$Selector')?.textContent ?? ''")
    }
    # Steps of a person on the page, by the words the person reads.
    $Helper = @'
(() => {
  const set = (el, value) => {
    const proto = el instanceof HTMLSelectElement ? HTMLSelectElement : el instanceof HTMLTextAreaElement ? HTMLTextAreaElement : HTMLInputElement;
    Object.getOwnPropertyDescriptor(proto.prototype, 'value').set.call(el, value);
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
    // A browser writes a time of whole minutes without its seconds.
    return el.value === value || (el.type === 'datetime-local' && Date.parse(el.value) === Date.parse(value));
  };
  const field = (root, words) => {
    for (const label of document.querySelectorAll(root + ' label')) if (label.textContent.trim().startsWith(words)) return label.querySelector('input, select, textarea');
    return null;
  };
  window.__ui = {
    fill: (root, words, value) => { const el = field(root, words); return el !== null && set(el, value); },
    choose: (root, label) => { const el = field(root, 'Loại'); const o = el && [...el.options].find((x) => x.textContent === label); return Boolean(o) && set(el, o.value); },
    type: (selector, value) => { const el = document.querySelector(selector); return el !== null && set(el, value); },
    press: (selector) => { const el = document.querySelector(selector); if (!el || el.disabled) return false; el.click(); return true; },
    add: (id, path) => { const box = document.querySelector('[data-testid=' + id + ']'); const el = box && box.querySelector('input[list]'); return Boolean(el) && set(el, path); },
    more: (id) => { const b = [...document.querySelectorAll('[data-testid=' + id + '] button')].pop(); if (!b || b.disabled) return false; b.click(); return true; },
    row: (path, part) => '[data-testid=document-row][data-path="' + path + '"] [data-testid=' + part + ']',
  };
  return true;
})()
'@
    function Ui($Session, [string]$Call, [string]$What) {
        # A step may need the page to catch up with the one before.
        $deadline = [DateTime]::UtcNow.AddSeconds(10)
        while ([DateTime]::UtcNow -lt $deadline) {
            if ((Invoke-EdgeEval $Session $Call) -eq $true) { return }
            Start-Sleep -Milliseconds 100
        }
        throw "the page did not take: $What"
    }
    function Js([string]$Text) { $Text | ConvertTo-Json -Compress }
    function Press($Session, [string]$Selector) { Ui $Session "__ui.press($(Js $Selector))" "press $Selector" }
    function Press-Row($Session, [string]$Path, [string]$Part) { Ui $Session "__ui.press(__ui.row($(Js $Path), $(Js $Part)))" "$Part of $Path" }
    function Press-Tab($Session, [string]$Tab) { Press $Session "[data-testid=tab-$Tab]" }
    function Fill($Session, [string]$Label, [string]$Value) { Ui $Session "__ui.fill('[data-testid=profile-form]', $(Js $Label), $(Js $Value))" "fill $Label" }
    function Pick($Session, [string]$Box, [string]$Path) {
        Ui $Session "__ui.add($(Js $Box), $(Js $Path))" "path in $Box"
        Ui $Session "__ui.more($(Js $Box))" "add to $Box"
        if (-not (Wait-EdgeCondition $Session "document.querySelector('[data-testid=$Box] .picked')?.textContent.includes($(Js $Path))" -TimeoutSec 5)) { throw "$Path was not taken in $Box" }
    }
    function Wait-Says($Session, [string]$Selector, [string]$Words, [int]$TimeoutSec = 20) {
        Wait-EdgeCondition $Session "document.querySelector($(Js $Selector))?.textContent.includes($(Js $Words))" -TimeoutSec $TimeoutSec
    }
    function Wait-Row($Session, [string]$Path, [string]$Words, [int]$TimeoutSec = 10) {
        Wait-EdgeCondition $Session "document.querySelector(__ui.row($(Js $Path), 'row-effect'))?.textContent.includes($(Js $Words))" -TimeoutSec $TimeoutSec
    }
    function Get-LocalValue([DateTime]$Utc) { $Utc.ToLocalTime().ToString('yyyy-MM-ddTHH:mm:ss') }
    # A new document from a template, saved as a draft.
    function New-FromTemplate($Session, [string]$Label, [string]$Path, [string]$Heading, [string]$Text) {
        Press $Session '[data-testid=create-document]'
        Ui $Session "__ui.choose('[data-testid=editor]', $(Js $Label))" "template $Label"
        $took = Wait-EdgeCondition $Session "document.querySelector('[data-testid=editor-text]')?.value.includes($(Js $Heading))" -TimeoutSec 5
        Ui $Session "__ui.fill('[data-testid=editor]', 'Đường dẫn', $(Js $Path))" 'path of the new document'
        Ui $Session "__ui.type('[data-testid=editor-text]', $(Js $Text))" 'text of the new document'
        Press $Session '[data-testid=editor-save]'
        $said = Wait-Says $Session '[data-testid=editor-state]' 'cần hồ sơ được duyệt'
        $took -and $said
    }

    $edgeA = Start-EdgeSession -ExtraArgs $edgeArgs
    $edgeQ = Start-EdgeSession -ExtraArgs $edgeArgs
    foreach ($session in $edgeA, $edgeQ) {
        $null = Invoke-EdgeCdp $session 'Network.enable'
        $null = Invoke-EdgeCdp $session 'Page.navigate' @{ url = "$Origin/" }
    }
    $in = (Invoke-UiSignIn $edgeA 'editora') -and (Invoke-UiSignIn $edgeQ 'admin1')
    Get-UiCookies $edgeA; Get-UiCookies $edgeQ
    foreach ($session in $edgeA, $edgeQ) { if ((Invoke-EdgeEval $session $Helper) -ne $true) { throw 'page helper' } }
    $both = (Wait-Row $edgeA $OldPath 'Còn hiệu lực') -and (Wait-Row $edgeQ $OldPath 'Còn hiệu lực')
    Add-Check 'A and Q sign in; the library says the 24 giờ rule is in effect' ($in -and $both)

    # ------------------------------------------------ a rule that takes over
    $templated = New-FromTemplate $edgeA 'Quy định nghiệp vụ' $NewPath '## Phạm vi áp dụng' (Get-Kept 48)
    Press $edgeA '[data-testid=editor-publish]'
    $refused = Wait-Says $edgeA '[data-testid=editor-state]' 'cần hồ sơ được duyệt trước khi công bố. Mở'
    $new = Get-Row $a $NewPath
    Add-Check 'A starts the 48 giờ rule from the template; publishing it is refused until its profile is approved' ($templated -and $refused -and $null -eq $new.head -and $new.kind -eq 'business')
    Press $edgeA '[data-testid=editor-close]'

    Press-Row $edgeA $NewPath 'row-profile'
    Press $edgeA '[data-testid=profile-edit]'
    $StartsAt = [DateTime]::UtcNow.AddSeconds($LeadSeconds)
    $StartsAt = [DateTime]::new($StartsAt.Year, $StartsAt.Month, $StartsAt.Day, $StartsAt.Hour, $StartsAt.Minute, $StartsAt.Second, [DateTimeKind]::Utc)
    Fill $edgeA 'Mã' 'RET-1'
    Fill $edgeA 'Phạm vi' 'toàn dự án'
    Fill $edgeA 'Nguồn' 'Biên bản 12/2026'
    Fill $edgeA 'Có hiệu lực từ' (Get-LocalValue $StartsAt)
    Fill $edgeA 'Hết hiệu lực' (Get-LocalValue $StartsAt.AddDays(-1))
    Press $edgeA '[data-testid=profile-submit]'
    $backwards = Wait-Says $edgeA '[data-testid=profile-error]' 'phải sau ngày bắt đầu'
    Fill $edgeA 'Hết hiệu lực' ''
    Press $edgeA '[data-testid=profile-submit]'
    $taken = Wait-Says $edgeA '[data-testid=profile-error]' 'cùng thời gian và phạm vi'
    Pick $edgeA 'pick-supersedes' $OldPath
    Press $edgeA '[data-testid=profile-submit]'
    $waiting = Wait-Says $edgeA '[data-testid=profile-proposed]' $OldPath
    $noDecision = Invoke-EdgeEval $edgeA "document.querySelector('[data-testid=profile-approve]') === null"
    Add-Check 'an end before the start and a code already in use are refused with their reason; naming the replaced document passes; A cannot approve it' ($backwards -and $taken -and $waiting -and $noDecision -eq $true) "range $backwards, code $taken, waiting $waiting"

    $pending = Wait-Row $edgeQ $NewPath 'Hồ sơ chờ duyệt'
    Press-Row $edgeQ $NewPath 'row-profile'
    $shown = Wait-Says $edgeQ '[data-testid=profile-proposed-facts]' $OldPath
    Press $edgeQ '[data-testid=profile-approve]'
    $approved = Wait-Says $edgeQ '[data-testid=profile-approved]' 'RET-1'
    $silent = -not (@(Get-Documents $b) | Where-Object { $_.path -eq $NewPath }) -and (Test-Only (Ask-Mcp $mcp 'RETX11').Docs $old.Id)
    Add-Check 'Q sees the proposal without reloading, with what it replaces, and approves it; B and the AI are told nothing of the draft' ($pending -and $shown -and $approved -and $silent)

    Press-Row $edgeA $NewPath 'row-edit'
    if (-not (Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-text]')?.value.includes('48 giờ')")) { throw 'the draft did not open' }
    Press $edgeA '[data-testid=editor-publish]'
    $out48 = Wait-Says $edgeA '[data-testid=editor-state]' 'Đã công bố'
    Press $edgeA '[data-testid=editor-close]'
    $new = Get-Row $a $NewPath
    # Q shares it on the page.
    if (-not (Wait-EdgeCondition $edgeQ "document.querySelector(__ui.row($(Js $NewPath), 'row-view'))")) { throw 'Q does not see the publication' }
    Press-Row $edgeQ $NewPath 'row-view'
    Press-Tab $edgeQ 'manage'
    Press $edgeQ '[data-testid=manage-channels] input'
    $sharedNew = Wait-EdgeCondition $edgeQ "document.querySelector('[data-testid=manage-channels] input')?.checked"
    $scheduled = Wait-Row $edgeA $NewPath 'Có hiệu lực từ'
    $early = Ask-Mcp $mcp 'RETX11'
    $before = [DateTime]::UtcNow -lt $StartsAt
    if (-not $before) { throw "the steps took longer than $LeadSeconds s; the check before the date is void" }
    Add-Check 'published and shared before its date: the page says from when, the AI and REST still give 24 giờ only' ($out48 -and $sharedNew -and $scheduled -and (Test-Only $early.Docs $old.Id) -and $early.Text.Contains('24 giờ') -and (Test-Only (Ask-Rest $b 'RETX11').Docs $old.Id))

    $snapshots = [int]@(Get-Documents $q).Count
    $revisionsBefore = @(Get-Documents $q | ForEach-Object { if ($_.head) { $_.head.revision_id } }) -join ','
    $left = ($StartsAt - [DateTime]::UtcNow).TotalMilliseconds
    if ($left -gt 0) { Start-Sleep -Milliseconds ([int]$left) }
    $now = $null
    $deadline = [DateTime]::UtcNow.AddSeconds(5)
    do { $now = Ask-Mcp $mcp 'RETX11' } while (-not (Test-Only $now.Docs $new.id) -and [DateTime]::UtcNow -lt $deadline)
    $Measures['date_to_ai_ms'] = [int]([DateTime]::UtcNow - $StartsAt).TotalMilliseconds
    $follows = Wait-Row $edgeA $OldPath 'Đã được thay'
    $Measures['date_to_open_page_ms'] = [int]([DateTime]::UtcNow - $StartsAt).TotalMilliseconds
    $revisionsAfter = @(Get-Documents $q | ForEach-Object { if ($_.head) { $_.head.revision_id } }) -join ','
    Add-Check 'at the date, without a publication: the AI and REST give 48 giờ only, and the open page of A says 24 giờ was replaced' ((Test-Only $now.Docs $new.id) -and $now.Text.Contains('48 giờ') -and -not $now.Text.Contains('24 giờ') -and (Test-Only (Ask-Rest $b 'RETX11').Docs $new.id) -and $follows -and $Measures['date_to_open_page_ms'] -le $MaxDelayMs -and $revisionsBefore -ceq $revisionsAfter -and $snapshots -gt 0) "AI after $($Measures['date_to_ai_ms']) ms, page after $($Measures['date_to_open_page_ms']) ms"
    Press-Row $edgeA $OldPath 'row-view'
    Press-Tab $edgeA 'profile'
    Add-Check 'A opens the old rule and sees which document replaced it and since when' ((Wait-Says $edgeA '[data-testid=profile-replaced-by]' $NewPath) -and (Wait-Says $edgeA '[data-testid=profile-replaced-by]' $StartsAt.ToString('yyyy-MM-dd HH:mm:ss')))

    # ------------------------------------------------ two people, one profile
    Press-Row $edgeA $NewPath 'row-view'
    Press-Tab $edgeA 'profile'
    Press $edgeA '[data-testid=profile-edit]'
    Fill $edgeA 'Nguồn' 'Biên bản 12/2026, phụ lục của A'
    $theirs = @{ kind = 'business'; code = 'RET-1'; scope = 'toàn dự án'; source = 'Đề xuất của E'; effective_from = $StartsAt.ToString('yyyy-MM-ddTHH:mm:ssZ'); effective_to = '2030-01-01T00:00:00Z'; supersedes = $old.Id }
    $sentE = Send-Proposal $e $new.id $theirs
    Press $edgeA '[data-testid=profile-submit]'
    $told = Wait-Says $edgeA '[data-testid=profile-error]' 'người khác đổi'
    $keptText = Invoke-EdgeEval $edgeA "[...document.querySelectorAll('[data-testid=profile-form] input')].some((el) => el.value.includes('phụ lục của A'))"
    $current = (Get-Profile $a $new.id).proposed.source
    Add-Check 'E proposes while A is filling the form: A is told, keeps the text, and the proposal of E stands' ($sentE.Status -eq 200 -and $told -and $keptText -eq $true -and $current -eq 'Đề xuất của E') "E $($sentE.Status)"
    Press-Tab $edgeQ 'profile'
    if (-not (Wait-Says $edgeQ '[data-testid=profile-proposed]' 'Đề xuất của E')) { throw 'Q does not see the proposal of E' }
    Ui $edgeQ "__ui.fill('[data-testid=profile-proposed]', 'Lý do', 'Chưa có biên bản')" 'reason'
    Press $edgeQ '[data-testid=profile-reject]'
    $reasoned = Wait-Says $edgeQ '[data-testid=profile-history]' 'Chưa có biên bản'
    Add-Check 'Q rejects it with a reason that stays in the history; the approved profile is unchanged' ($reasoned -and $null -eq (Get-Profile $q $new.id).approved.effective_to -and $null -eq (Get-Profile $q $new.id).proposed)

    # ------------------------------------------- history and an earlier text
    $made = Read-Ok (As $e 'POST' "/api/v1/projects/$Project/documents/$($plain.Id)/drafts" (To-Json @{ content = (Get-Timeout 48) })) 201 'draft of E'
    $second = Publish-Rest $e $plain.Id $made.draft.id
    $removed = As $q 'DELETE' "/api/v1/projects/$Project/members/$($ids.editore)"
    Press-Row $edgeA $PlainPath 'row-view'
    Press-Tab $edgeA 'history'
    $who = (Wait-Says $edgeA '[data-testid=history-row][data-number="2"]' 'editore') -and (Wait-Says $edgeA '[data-testid=history-row][data-number="1"]' 'editora')
    $what = (Wait-Says $edgeA '[data-testid=history-panel] .diff-del' '24 giờ') -and (Wait-Says $edgeA '[data-testid=history-panel] .diff-add' '48 giờ')
    Add-Check 'the history says that E turned the 24 giờ of A into 48 giờ, line by line, although E has left' ($second.state -eq 'published' -and $removed.Status -eq 204 -and $who -and $what)
    Press $edgeA '[data-testid=history-restore]'
    $compared = (Wait-Says $edgeA '[data-testid=editor-restored]' 'revision mới') -and (Wait-Says $edgeA '[data-testid=editor] .diff-add' '24 giờ')
    $notYet = (Ask-Mcp $mcp 'TMOX22').Text.Contains('48 giờ')
    Press $edgeA '[data-testid=editor-publish]'
    $third = Wait-Says $edgeA '[data-testid=editor-state]' 'Đã công bố'
    Press $edgeA '[data-testid=editor-close]'
    $history = Read-Ok (As $a 'GET' "/api/v1/projects/$Project/documents/$($plain.Id)/revisions") 200 'history'
    $newest = $history.revisions[0]
    $back = Ask-Mcp $mcp 'TMOX22'
    $restoredOk = $history.total -eq 3 -and $newest.number -eq 3 -and $newest.source -eq 'rollback' -and $newest.restored_from -eq $plain.Revision -and $newest.revision_id -notin $plain.Revision, $second.revision_id
    Add-Check 'A compares and publishes the earlier text: revision 3, not the old one again; the AI read 48 giờ until then and 24 giờ with revision 3 after' ($compared -and $notYet -and $third -and $restoredOk -and $back.Text.Contains('24 giờ') -and $back.Hits[0].revision -eq $newest.revision_id) "revisions $($history.total)"
    $outsider = @('profile', 'revisions' | ForEach-Object { (As $e 'GET' "/api/v1/projects/$Project/documents/$($plain.Id)/$_").Status }) -join ','
    $readerSees = (As $b 'GET' "/api/v1/projects/$Project/documents/$($plain.Id)/revisions").Status
    Add-Check 'the rights of today hold: E, a member when the first revision was made, gets 404; reader B gets 403 for the history' ($outsider -eq '404,404' -and $readerSees -eq 403) "E $outsider, B $readerSees"

    # ------------------------------------------------- a bug becomes a note
    $bugMade = New-FromTemplate $edgeA 'Lỗi' $BugPath '## Kết luận đúng' $BugText
    Press $edgeA '[data-testid=editor-close]'
    Press-Row $edgeA $BugPath 'row-profile'
    Press $edgeA '[data-testid=profile-edit]'
    Fill $edgeA 'Mã' 'BUG-33'
    Fill $edgeA 'Phạm vi' 'toàn dự án'
    Fill $edgeA 'Nguồn' 'Phiếu lỗi 33'
    Fill $edgeA 'Test liên quan' 'smoke-knowledge'
    Fill $edgeA 'Có hiệu lực từ' (Get-LocalValue ([DateTime]::UtcNow.AddMinutes(-1)))
    Press $edgeA '[data-testid=profile-submit]'
    $needsSource = Wait-Says $edgeA '[data-testid=profile-error]' 'nguồn đã đối chiếu'
    Pick $edgeA 'pick-checked' $NewPath
    Press $edgeA '[data-testid=profile-submit]'
    $bugWaits = Wait-Says $edgeA '[data-testid=profile-proposed]' $new.head.revision_id.Substring(0, 8)
    $unseen = (Ask-Mcp $mcp 'BUGX33').Text.Contains('BUGX33')
    Add-Check 'A writes the bug from its template; it must name a checked source, and the Hub notes the revision of it; no AI finds the draft' ($bugMade -and $needsSource -and $bugWaits -and -not $unseen)
    if (-not (Wait-Row $edgeQ $BugPath 'Hồ sơ chờ duyệt')) { throw 'Q does not see the bug' }
    Press-Row $edgeQ $BugPath 'row-profile'
    Press $edgeQ '[data-testid=profile-approve]'
    $bugApproved = Wait-Says $edgeQ '[data-testid=profile-approved]' 'BUG-33'
    Press-Row $edgeA $BugPath 'row-edit'
    if (-not (Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-text]')?.value.includes('BUGX33')")) { throw 'the bug draft did not open' }
    Press $edgeA '[data-testid=editor-publish]'
    $bugOut = Wait-Says $edgeA '[data-testid=editor-state]' 'Đã công bố'
    Press $edgeA '[data-testid=editor-close]'
    if (-not (Wait-EdgeCondition $edgeQ "document.querySelector(__ui.row($(Js $BugPath), 'row-view'))")) { throw 'Q does not see the note' }
    Press-Row $edgeQ $BugPath 'row-view'
    Press-Tab $edgeQ 'manage'
    Press $edgeQ '[data-testid=manage-channels] input'
    $null = Wait-EdgeCondition $edgeQ "document.querySelector('[data-testid=manage-channels] input')?.checked"
    Press-Row $edgeA $BugPath 'row-view'
    if (-not (Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=ai-check-revision]')")) { throw 'the published note did not open' }
    $revisionOnPage = Get-Text $edgeA '[data-testid=ai-check-revision]'
    $null = Close-Mcp $mcp
    $mcp = Open-Mcp
    $bug = Ask-Mcp $mcp 'BUGX33'
    $hit = $bug.Hits | Where-Object { $_.excerpt.Contains('BUGX33') } | Select-Object -First 1
    $ruleNow = Ask-Mcp $mcp 'RETX11'
    Add-Check 'approved by Q, published by A: a new MCP session finds the note with the very revision the page shows, and 48 giờ for the rule' ($bugApproved -and $bugOut -and $null -ne $hit -and $hit.revision -eq $revisionOnPage -and $ruleNow.Docs -contains $new.id -and $ruleNow.Docs -notcontains $old.Id) "revision on the page $($revisionOnPage.Length) characters"

    # ----------------------------------------------- withdrawn, and rights
    $passage = $ruleNow.Hits | Where-Object { $_.doc_id -eq $new.id } | Select-Object -First 1
    $opensNow = -not (Invoke-Tool $mcp 'get_chunk' @{ chunk_id = $passage.chunk_id; snapshot = $ruleNow.Snapshot }).IsError
    Press-Row $edgeQ $NewPath 'row-view'
    Press-Tab $edgeQ 'manage'
    $warned = Wait-Says $edgeQ '[data-testid=withdraw-old]' 'không tự có hiệu lực lại'
    Ui $edgeQ "__ui.fill('[data-testid=manage-withdraw]', 'Lý do', 'Biên bản bị hủy')" 'reason to withdraw'
    Press $edgeQ '[data-testid=withdraw]'
    Press $edgeQ '[data-testid=withdraw-confirm]'
    if (-not (Wait-EdgeCondition $edgeQ "document.querySelector('[data-testid=document-row][data-path=$(Js $NewPath)] [data-testid=row-status]')?.textContent.includes('Đã thu hồi')")) { throw 'the withdrawal did not show' }
    $again = Invoke-Tool $mcp 'get_chunk' @{ chunk_id = $passage.chunk_id; snapshot = $ruleNow.Snapshot }
    $afterMcp = Ask-Mcp $mcp 'RETX11'
    $afterRest = Ask-Rest $b 'RETX11'
    $noneLeft = $afterMcp.Docs -notcontains $new.id -and $afterMcp.Docs -notcontains $old.Id -and $afterRest.Docs -notcontains $new.id -and $afterRest.Docs -notcontains $old.Id
    Add-Check 'Q withdraws the rule after being warned: its passage does not open again, and neither 48 nor the replaced 24 giờ is served on MCP or REST' ($opensNow -and $warned -and $again.IsError -and $noneLeft) "get_chunk $($again.Code)"
    $gone = Wait-EdgeCondition $edgeA "!document.querySelector('[data-testid=document-row][data-path=$(Js $NewPath)]')" -TimeoutSec 10
    $withheld = Wait-Row $edgeA $OldPath 'Tạm ẩn'
    Add-Check 'the open page of A drops the withdrawn rule and says the old one is hidden from search' ($gone -and $withheld)

    foreach ($pair in @(@('A', $edgeA), @('Q', $edgeQ))) {
        $null = Invoke-EdgeEval $pair[1] "(() => { window.__store = null; Promise.all([navigator.serviceWorker.getRegistrations(), indexedDB.databases(), caches.keys()]).then(([sw, idb, c]) => { window.__store = [sw.length, idb.length, c.length, localStorage.length, sessionStorage.length].join(','); }); return true; })()"
        $null = Wait-EdgeCondition $pair[1] 'window.__store !== null' -TimeoutSec 10
        $store = [string](Invoke-EdgeEval $pair[1] 'window.__store')
        $words = [string](Invoke-EdgeEval $pair[1] "['chat', 'câu trả lời', 'trợ lý'].filter((w) => document.body.innerText.toLowerCase().includes(w)).join(',')")
        Add-Check "$($pair[0]): nothing kept in the browser, no chat wording" ($store -eq '0,0,0,0,0' -and $words -eq '') "store $store, words '$words'"
    }

    $lost = As $q 'DELETE' "/api/v1/projects/$Project/members/$($ids.editora)"
    $cleared = Wait-EdgeCondition $edgeA "!document.querySelector('[data-testid=document-table]') && !document.querySelector('[data-testid=document-panel]') && !document.body.textContent.includes($(Js $BugPath))" -TimeoutSec 10
    $closed = @('profile', 'revisions' | ForEach-Object { (As $a 'GET' "/api/v1/projects/$Project/documents/$($old.Id)/$_").Status }) -join ','
    Add-Check "A removed from the project: A's page drops the library and the open document, and the Hub answers 404" ($lost.Status -eq 204 -and $cleared -and $closed -eq '404,404') "statuses $closed"
    $null = Close-Mcp $mcp

    # What is in force is read from the store, not from what a Hub remembers.
    Stop-LabHub $hub
    $hub = Start-Hub 'second'
    $mcp = Open-Mcp
    $keptOut = @((Ask-Mcp $mcp 'RETX11').Docs) + @((Ask-Rest $b 'RETX11').Docs)
    $noteAgain = (Ask-Mcp $mcp 'BUGX33').Hits | Where-Object { $_.excerpt.Contains('BUGX33') } | Select-Object -First 1
    $restored = Ask-Mcp $mcp 'TMOX22'
    Add-Check 'after a restart of the Hub: the withdrawn rule and the one it replaced stay out on MCP and REST; the approved note and the restored text are found with the same revisions' ($keptOut -notcontains $new.id -and $keptOut -notcontains $old.Id -and $null -ne $noteAgain -and $noteAgain.revision -eq $revisionOnPage -and @($restored.Hits | Where-Object { $_.revision -eq $newest.revision_id -and $_.excerpt.Contains('24 giờ') }).Count -ge 1)
    $null = Close-Mcp $mcp
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot)
}
finally {
    Stop-EdgeSession $edgeA
    Stop-EdgeSession $edgeQ
    foreach ($session in $Sessions) { if (-not $session.Process.HasExited) { $session.Process.Kill() } }
    Stop-LabHub $hub
}

try {
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    Add-Check 'Hub logs captured' ($logText -match 'hub listening')
    $dbDir = Join-Path $WorkDir 'hub/db'
    $dbFiles = @(if (Test-Path -LiteralPath $dbDir) { Get-ChildItem -LiteralPath $dbDir -File })
    $dbText = ($dbFiles | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1) }) -join "`n"
    $leaks = [System.Collections.Generic.List[string]]::new()
    foreach ($secret in ($Secrets | Select-Object -Unique)) {
        if ($logText.Contains($secret)) { $leaks.Add('log') }
        if ($dbText.Contains($secret)) { $leaks.Add('database') }
    }
    Add-Check 'no password, session token or CSRF token in logs or database files' ($dbFiles.Count -ge 1 -and $leaks.Count -eq 0) "found in: $(($leaks | Select-Object -Unique) -join ', ')"
    Add-Check 'no document text in Hub logs' (-not ($logText.Contains('RETX11') -or $logText.Contains('BUGX33')))
    $outputText = $processOutput -join "`n"
    Add-Check 'what the AI asked is in no database file and no log of the Hub, and rag-mcp says no device token' ($dbText.Contains('RETX11') -and -not $dbText.Contains($Question) -and -not $logText.Contains($Question) -and -not $outputText.Contains('rgd_'))
}
catch { Add-Check 'log and database scan completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
finally { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }

$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check    = 'smoke-knowledge'
    profile  = $Profile
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    measures = $Measures
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'loopback lab on one machine: lan Hub with a lab CA in a temporary folder, no certificate store, no firewall change; two headless Edge instances in throw-away profiles; the real rag-bridge.exe and rag-mcp.exe with a throw-away folder; raw JSON-RPC. Not a run of Claude Code or ChatGPT, not a two-machine run (docs/uat/knowledge.md)'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-knowledge {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
