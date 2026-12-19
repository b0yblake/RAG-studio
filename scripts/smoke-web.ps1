#Requires -Version 7.2
<#
.SYNOPSIS
L04 end-to-end check: two people read and edit the library through the real
Web UI over lab HTTPS, and an open tab follows a publication.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-web.ps1 -Profile lab

Runs the real rag-hub.exe (lan profile, loopback only, lab CA made in a
temporary folder, nothing installed in a certificate store, firewall not
touched) and two headless Edge instances with throw-away profiles that trust
only the lab server key and resolve only the lab name:

- A (editor) and B (reader) sign in through the Web UI and see the library
  with revision, author and state; B sees no write action and the Hub
  refuses B's write through the API too;
- A saves a draft: B's open tab keeps the published 24 giờ (a draft is not a
  publication); A publishes with a double click: one request, one job;
- B's open tab shows 48 giờ without a reload: the delay from the job's
  commit (Hub clock) to B's page (same machine clock) must be <= 5 s;
- A and E (E through REST) edit the same head: E publishes first, A gets a
  conflict, compares, starts a new draft on the newest head and publishes;
  nothing is lost and B follows again;
- the Hub stops: B hides library data; the Hub starts again on the same data
  root: B takes everything again from the Hub;
- A loses the project and B signs out: their pages drop what they showed;
- no browser storage, no service worker, no Cache Storage, no chat wording;
- logs and database files hold no password, session or CSRF token, and logs
  hold no document text.

This is a loopback lab check of the Web behaviour. It is not the two-machine
UAT of L04-T04 (docs/uat/lan-web.md), which needs a Hub and a second machine.

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L04-smoke/<run>/result.json (filtered paths).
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
    [Console]::Error.WriteLine("smoke-web: $Message")
    exit 2
}

if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L04-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$HostName = 'rag.lab.test'
$DocPath = 'nghiep-vu/doi-soat.md'
$Marker = 'ALPHA731'
$Text24 = "# Đối soát`n`n## Nội bộ`n$Marker được xử lý sau 24 giờ.`n"
$MaxDelayMs = 5000
$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'web smoke passphrase number 01'
    admin1   = 'web smoke passphrase number 02'
    editora  = 'web smoke passphrase number 03'
    editore  = 'web smoke passphrase number 04'
    readerb  = 'web smoke passphrase number 05'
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

# ------------------------------------------------------------------ build
Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build -p rag-hub --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage "cargo build failed (see $(Join-Path $RunDir 'build.log'))" }
    if (-not (Test-Path -LiteralPath 'apps/web/node_modules')) {
        & npm.cmd --prefix apps/web ci 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8 -Append
        if ($LASTEXITCODE -ne 0) { Exit-Usage 'npm ci for apps/web failed (see build.log)' }
    }
    & npm.cmd --prefix apps/web run build 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8 -Append
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'web build failed (see build.log)' }
}
finally { Pop-Location }
$Exe = Join-Path $metadata.target_directory 'debug/rag-hub.exe'
if (-not (Test-Path -LiteralPath $Exe)) { Exit-Usage 'rag-hub.exe not found after build' }
$WebDir = Join-Path $RepoRoot 'apps/web/dist'
if (-not (Test-Path -LiteralPath (Join-Path $WebDir 'index.html'))) { Exit-Usage 'apps/web/dist/index.html not found after build' }
if (-not (Find-EdgeBrowser)) { Exit-Usage 'Microsoft Edge is needed for this smoke' }

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-web-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$hub = $null
$edgeA = $null
$edgeB = $null
$logs = [System.Collections.Generic.List[string]]::new()
$result = 'FAIL'
try {
    Write-Host "smoke-web -Profile $Profile · run $RunId"
    $ca = New-LabCa 'RAG Studio web smoke CA'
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
    Add-Check 'lan Hub ready over HTTPS on loopback with a lab CA in a temporary folder' $true
    $ports = @(Get-NetTCPConnection -State Listen -OwningProcess $hub.Id -ErrorAction SilentlyContinue | Select-Object -ExpandProperty LocalPort -Unique)
    Add-Check 'the Hub is the only thing B talks to: one HTTPS port, no DB, model or agent port' ($ports.Count -eq 1 -and $ports[0] -eq $Port) "ports: $($ports -join ',')"

    # --------------------------------------------------------- REST setup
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
        $key = 'smoke-web-' + [guid]::NewGuid().ToString('N')
        $reply = As $Session 'POST' "/api/v1/projects/$Project/documents/$DocId/publish" $body @{ 'If-Match' = $meta.Headers['ETag']; 'Idempotency-Key' = $key }
        if ($reply.Status -ne 202) { throw "publish refused: $($reply.Status)" }
        Wait-Job $Session ($reply.Body | ConvertFrom-Json).job.id
    }
    function Get-Doc($Session) {
        $reply = As $Session 'GET' "/api/v1/projects/$Project/documents/$DocId"
        $reply.Body | ConvertFrom-Json
    }

    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'editora', 'editore', 'readerb') {
        $r = As $op 'POST' '/api/v1/users' (@{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $ids[$login] = ($r.Body | ConvertFrom-Json).user.id }
    }
    $r = As $op 'POST' '/api/v1/projects' (@{ name = 'Web smoke'; admin_user_id = $ids.admin1 } | ConvertTo-Json -Compress)
    $Project = if ($r.Status -eq 201) { ($r.Body | ConvertFrom-Json).project.id } else { throw "project: $($r.Status)" }
    $admin = Sign-In 'admin1'
    $added = 0
    foreach ($member in @(@('editora', 'editor'), @('editore', 'editor'), @('readerb', 'reader'))) {
        $r = As $admin 'POST' "/api/v1/projects/$Project/members" (@{ login = $member[0]; role = $member[1] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $added++ }
    }
    $r = As $admin 'POST' "/api/v1/projects/$Project/documents" (@{ path = $DocPath; content = $Text24 } | ConvertTo-Json -Compress)
    $created = $r.Body | ConvertFrom-Json
    $DocId = $created.document.id
    $job1 = Publish-Rest $admin $DocId $created.draft.id
    $R1 = $job1.revision_id
    Add-Check 'setup through REST: four accounts, one project, editor A and E, reader B, 24 giờ published' ($ids.Count -eq 4 -and $added -eq 3 -and $job1.state -eq 'published') "accounts $($ids.Count), members $added, job $($job1.state)"
    $e = Sign-In 'editore'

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
    $RowSel = "[data-testid=document-row][data-path=`"$DocPath`"]"
    function Get-RowRevision($Session) { Get-Text $Session "$RowSel [data-testid=row-revision]" }
    function Set-EditorText($Session, [string]$Text) {
        if (-not (Wait-EdgeCondition $Session "document.querySelector('[data-testid=editor-text]') && !document.querySelector('[data-testid=editor-text]').readOnly")) { throw 'editor not ready' }
        Enter-UiText $Session '[data-testid=editor-text]' $Text
    }
    # Records, in the page, the first time (epoch ms) a text shows in the viewer.
    function Watch-Viewer($Session, [string]$Name, [string]$Needle) {
        $js = "(() => { window['$Name'] = null; const t = setInterval(() => { const v = document.querySelector('[data-testid=viewer]'); if (v && v.textContent.includes('$Needle')) { window['$Name'] = Date.now(); clearInterval(t); } }, 25); return true; })()"
        if ((Invoke-EdgeEval $Session $js) -ne $true) { throw "watch $Name failed" }
    }
    # The Hub writes UTC times ending in Z. ConvertFrom-Json may already have
    # turned them into DateTime: never go through a culture string (that
    # drops the zone and the milliseconds).
    function Get-EpochMs($Value) {
        if ($Value -is [DateTimeOffset]) { return $Value.ToUnixTimeMilliseconds() }
        if ($Value -is [DateTime]) {
            $utc = if ($Value.Kind -eq [DateTimeKind]::Local) { $Value.ToUniversalTime() } else { [DateTime]::SpecifyKind($Value, [DateTimeKind]::Utc) }
            return [DateTimeOffset]::new($utc).ToUnixTimeMilliseconds()
        }
        $styles = [System.Globalization.DateTimeStyles]::AssumeUniversal -bor [System.Globalization.DateTimeStyles]::AdjustToUniversal
        [DateTimeOffset]::Parse([string]$Value, [System.Globalization.CultureInfo]::InvariantCulture, $styles).ToUnixTimeMilliseconds()
    }

    $edgeA = Start-EdgeSession -ExtraArgs $edgeArgs
    $edgeB = Start-EdgeSession -ExtraArgs $edgeArgs
    foreach ($session in $edgeA, $edgeB) {
        $null = Invoke-EdgeCdp $session 'Network.enable'
        $null = Invoke-EdgeCdp $session 'Page.navigate' @{ url = "$Origin/" }
    }
    $inA = Invoke-UiSignIn $edgeA 'editora'
    $inB = Invoke-UiSignIn $edgeB 'readerb'
    Get-UiCookies $edgeA; Get-UiCookies $edgeB
    $tableA = Wait-EdgeCondition $edgeA "document.querySelector('$RowSel')"
    $tableB = Wait-EdgeCondition $edgeB "document.querySelector('$RowSel')"
    $short1 = $R1.Substring(0, 8)
    $rowB = Get-Text $edgeB $RowSel
    Add-Check 'A and B sign in through the Web UI over HTTPS and see the document, its revision and author' ($inA -and $inB -and $tableA -and $tableB -and (Get-RowRevision $edgeA) -eq $short1 -and (Get-RowRevision $edgeB) -eq $short1 -and $rowB -match 'admin1') "signed in A=$inA B=$inB"
    $actionsA = Invoke-EdgeEval $edgeA "Boolean(document.querySelector('$RowSel [data-testid=row-edit]')) && Boolean(document.querySelector('[data-testid=create-document]'))"
    $actionsB = Invoke-EdgeEval $edgeB "Boolean(document.querySelector('[data-testid=row-edit]')) || Boolean(document.querySelector('[data-testid=create-document]'))"
    Add-Check 'A (editor) sees Sửa and Tạo tài liệu; B (reader) sees neither' ($actionsA -eq $true -and $actionsB -eq $false) "A $actionsA, B $actionsB"

    # B tries to write through the API with B's own browser session.
    $probe = "(() => { window.__writes = null; const csrf = (document.cookie.match(/__Host-rag_csrf=([0-9a-f]{64})/) || [])[1] || ''; const h = { 'Content-Type': 'application/json', 'X-CSRF-Token': csrf }; Promise.all([fetch('/api/v1/projects/$Project/documents/$DocId/drafts', { method: 'POST', headers: h, body: '{}' }), fetch('/api/v1/projects/$Project/documents', { method: 'POST', headers: h, body: JSON.stringify({ path: 'b/write.md', content: 'x' }) })]).then(rs => { window.__writes = rs.map(r => r.status).join(','); }); return true; })()"
    $null = Invoke-EdgeEval $edgeB $probe
    $null = Wait-EdgeCondition $edgeB 'window.__writes !== null' -TimeoutSec 10
    $writes = [string](Invoke-EdgeEval $edgeB 'window.__writes')
    Add-Check "the Hub refuses B's draft and new document through the API (403)" ($writes -eq '403,403') "statuses $writes"

    Click $edgeB "$RowSel [data-testid=row-view]"
    $opened = Wait-EdgeCondition $edgeB "document.querySelector('[data-testid=viewer]')?.textContent.includes('24 giờ')"
    $null = Invoke-EdgeEval $edgeB "(() => { window.__noReload = 'kept'; return true; })()"
    $visibility = [string](Invoke-EdgeEval $edgeB 'document.visibilityState')
    Add-Check 'B opens the published document: 24 giờ' $opened "visibilityState $visibility"

    # ----------------------------------------- A saves a draft, then publishes
    Watch-Viewer $edgeB '__seen48' '48 giờ'
    Click $edgeA "$RowSel [data-testid=row-edit]"
    Set-EditorText $edgeA ($Text24.Replace('24 giờ', '48 giờ'))
    Click $edgeA '[data-testid=editor-save]'
    $saved = Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-state]')?.textContent.includes('Đã lưu nháp')"
    Start-Sleep -Milliseconds 4000
    $stillOld = (Invoke-EdgeEval $edgeB "window.__seen48 === null && document.querySelector('[data-testid=viewer]').textContent.includes('24 giờ')") -eq $true
    Add-Check "A saves a draft; B's open tab still shows 24 giờ after more than one poll" ($saved -and $stillOld -and (Get-RowRevision $edgeB) -eq $short1) "saved $saved"

    $hook = "(() => { window.__publish = { calls: 0, job: null }; const orig = window.fetch; window.fetch = (input, init) => { const p = orig(input, init); if (String(input).endsWith('/publish') && init && init.method === 'POST') { window.__publish.calls++; p.then(r => r.clone().json()).then(j => { window.__publish.job = j && j.job ? j.job.id : null; }).catch(() => {}); } return p; }; return true; })()"
    $null = Invoke-EdgeEval $edgeA $hook
    $null = Invoke-EdgeEval $edgeA "(() => { const b = document.querySelector('[data-testid=editor-publish]'); b.click(); b.click(); return true; })()"
    $published = Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-state]')?.textContent.includes('Đã công bố')" -TimeoutSec 30
    $calls = Invoke-EdgeEval $edgeA 'window.__publish.calls'
    $jobId = [string](Invoke-EdgeEval $edgeA 'window.__publish.job')
    Add-Check 'A publishes with a double click: one publish request, job published' ($published -and $calls -eq 1 -and $jobId) "requests $calls"

    $job2 = ((As $admin 'GET' "/api/v1/projects/$Project/jobs/$jobId").Body | ConvertFrom-Json).job
    $R2 = $job2.revision_id
    $seen = Wait-EdgeCondition $edgeB 'window.__seen48 !== null' -TimeoutSec 15
    $delay = if ($seen) { [int64](Invoke-EdgeEval $edgeB 'window.__seen48') - (Get-EpochMs $job2.updated_at) } else { -1 }
    $Measures['publish_to_b_ms'] = $delay
    $kept = [string](Invoke-EdgeEval $edgeB 'window.__noReload')
    Add-Check "B's open tab shows 48 giờ without a reload, <= 5 s after the job committed" ($seen -and $delay -ge 0 -and $delay -le $MaxDelayMs -and $kept -eq 'kept' -and (Get-RowRevision $edgeB) -eq $R2.Substring(0, 8)) "delay $delay ms (visibility $visibility)"

    # ---------------------------------------------- A and E edit the same head
    Click $edgeA '[data-testid=editor-close]'
    $null = Wait-EdgeCondition $edgeA "!document.querySelector('[data-testid=editor]') && document.querySelector('$RowSel [data-testid=row-edit]')"
    Click $edgeA "$RowSel [data-testid=row-edit]"
    $null = Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-text]')?.value.includes('48 giờ')"
    $Text72 = $Text24.Replace('24 giờ', '72 giờ')
    Set-EditorText $edgeA $Text72
    Click $edgeA '[data-testid=editor-save]'
    $savedA = Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-state]')?.textContent.includes('Đã lưu nháp')"

    $draftE = As $e 'POST' "/api/v1/projects/$Project/documents/$DocId/drafts" (@{ content = $Text24.Replace('24 giờ', '60 giờ') } | ConvertTo-Json -Compress)
    $jobE = Publish-Rest $e $DocId (($draftE.Body | ConvertFrom-Json).draft.id)
    Add-Check 'E publishes 60 giờ first through REST while A holds a saved draft of the same head' ($savedA -and $draftE.Status -eq 201 -and $jobE.state -eq 'published') "A saved $savedA, E job $($jobE.state)"

    Watch-Viewer $edgeB '__seen72' '72 giờ'
    Click $edgeA '[data-testid=editor-publish]'
    $conflict = Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=conflict]')" -TimeoutSec 20
    $diff = Get-Text $edgeA '[data-testid=conflict]'
    Add-Check 'A gets a conflict and compares the newest head (60 giờ) with the own text (72 giờ)' ($conflict -and $diff -match '60 giờ' -and $diff -match '72 giờ') "conflict $conflict"
    Click $edgeA '[data-testid=editor-rebase]'
    $rebased = Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-state]')?.textContent.includes('Đã tạo nháp mới')"
    Click $edgeA '[data-testid=editor-publish]'
    $published2 = Wait-EdgeCondition $edgeA "document.querySelector('[data-testid=editor-state]')?.textContent.includes('Đã công bố')" -TimeoutSec 30
    $final = Get-Doc $admin
    Add-Check "A starts a new draft on the newest head and publishes it; the Hub serves A's 72 giờ, nothing lost" ($rebased -and $published2 -and $final.content -eq $Text72 -and $final.document.head.revision_id -ne $jobE.revision_id) "rebased $rebased, published $published2"
    $seen72 = Wait-EdgeCondition $edgeB 'window.__seen72 !== null' -TimeoutSec 15
    $jobId3 = [string](Invoke-EdgeEval $edgeA 'window.__publish.job')
    $job3 = ((As $admin 'GET' "/api/v1/projects/$Project/jobs/$jobId3").Body | ConvertFrom-Json).job
    $delay72 = if ($seen72 -and $job3.state -eq 'published') { [int64](Invoke-EdgeEval $edgeB 'window.__seen72') - (Get-EpochMs $job3.updated_at) } else { -1 }
    $Measures['conflict_publish_to_b_ms'] = $delay72
    Add-Check "B's open tab follows again: 72 giờ <= 5 s after the commit" ($seen72 -and $delay72 -ge 0 -and $delay72 -le $MaxDelayMs) "delay $delay72 ms"
    $stillNoEdit = Invoke-EdgeEval $edgeB "Boolean(document.querySelector('[data-testid=row-edit]'))"
    Add-Check 'B still has no write action after the updates' ($stillNoEdit -eq $false)

    # --------------------------------------------------- browser storage
    foreach ($pair in @(@('A', $edgeA), @('B', $edgeB))) {
        $null = Invoke-EdgeEval $pair[1] "(() => { window.__store = null; Promise.all([navigator.serviceWorker.getRegistrations(), indexedDB.databases(), caches.keys()]).then(([sw, idb, c]) => { window.__store = [sw.length, idb.length, c.length, localStorage.length, sessionStorage.length].join(','); }); return true; })()"
        $null = Wait-EdgeCondition $pair[1] 'window.__store !== null' -TimeoutSec 10
        $store = [string](Invoke-EdgeEval $pair[1] 'window.__store')
        $words = [string](Invoke-EdgeEval $pair[1] "['chat', 'hỏi', 'câu trả lời', 'trợ lý'].filter(w => document.body.innerText.toLowerCase().includes(w)).join(',')")
        Add-Check "$($pair[0]): no service worker, IndexedDB, Cache Storage, localStorage or sessionStorage; no chat wording" ($store -eq '0,0,0,0,0' -and $words -eq '') "store $store, words '$words'"
    }

    # ----------------------------------------- the Hub stops, then comes back
    Stop-LabHub $hub
    $hidden = Wait-EdgeCondition $edgeB "document.querySelector('[data-testid=library-offline]') && !document.querySelector('[data-testid=document-table]') && !document.querySelector('[data-testid=viewer]')" -TimeoutSec 10
    Add-Check 'Hub stopped: B hides library data and says the Hub is unreachable' $hidden
    $hub = Start-Hub 'second'
    $back = Wait-EdgeCondition $edgeB "document.querySelector('$RowSel') && document.querySelector('[data-testid=viewer]')?.textContent.includes('72 giờ')" -TimeoutSec 15
    $revBack = Get-RowRevision $edgeB
    Add-Check 'Hub back on the same data root: B takes the library and the open document again (72 giờ, newest revision)' ($back -and $revBack -eq $final.document.head.revision_id.Substring(0, 8)) "revision $revBack"

    # ------------------------------------- losing the project, signing out
    $removed = As $admin 'DELETE' "/api/v1/projects/$Project/members/$($ids.editora)"
    $cleared = Wait-EdgeCondition $edgeA "!document.querySelector('[data-testid=document-table]') && !document.querySelector('[data-testid=editor]') && (document.querySelector('[data-testid=library-no-project]') || document.querySelector('[data-testid=library-gone]')) && !document.body.textContent.includes('$DocPath')" -TimeoutSec 10
    Add-Check "A removed from the project: A's page drops the library and the editor" ($removed.Status -eq 204 -and $cleared) "status $($removed.Status)"
    $null = Invoke-EdgeEval $edgeB "document.querySelector('section[aria-labelledby=session-heading] button[type=button]').click()"
    $out = Wait-EdgeCondition $edgeB "document.querySelector('[data-testid=login-form]') && !document.body.textContent.includes('$DocPath') && !document.body.textContent.includes('72 giờ')"
    Add-Check "B signs out: B's page shows the sign-in form and nothing of the library" $out
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot)
}
finally {
    Stop-EdgeSession $edgeA
    Stop-EdgeSession $edgeB
    Stop-LabHub $hub
}

try {
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    Add-Check 'Hub logs captured for both runs' ($logText -match 'hub listening')
    $dbDir = Join-Path $WorkDir 'hub/db'
    $dbFiles = @(if (Test-Path -LiteralPath $dbDir) { Get-ChildItem -LiteralPath $dbDir -File })
    $dbText = ($dbFiles | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1) }) -join "`n"
    $leaks = [System.Collections.Generic.List[string]]::new()
    foreach ($secret in ($Secrets | Select-Object -Unique)) {
        if ($logText.Contains($secret)) { $leaks.Add('log') }
        if ($dbText.Contains($secret)) { $leaks.Add('database') }
    }
    Add-Check 'no password, session token or CSRF token in logs or database files' ($dbFiles.Count -ge 1 -and $leaks.Count -eq 0) "found in: $(($leaks | Select-Object -Unique) -join ', ')"
    Add-Check 'no document text in Hub logs' (-not $logText.Contains($Marker))
}
catch { Add-Check 'log and database scan completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
finally { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }

$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check    = 'smoke-web'
    profile  = $Profile
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    measures = $Measures
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'loopback lab on one machine (not the two-machine UAT of L04-T04): lan Hub with a lab CA in a temporary folder, no certificate store, no firewall change; two headless Edge instances in throw-away profiles that trust only the lab server key and resolve only the lab name'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-web {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
