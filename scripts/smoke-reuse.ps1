#Requires -Version 7.2
<#
.SYNOPSIS
L08 end-to-end check: the index made once is reused by every new session,
AI clients get short sources, and the index page shows the Hub's own figures.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-reuse.ps1 -Profile lab -Sessions 2 -Queries 20

Runs the real rag-hub.exe (lan profile, loopback only, lab CA made in a
temporary folder, nothing installed in a certificate store, firewall not
touched) with the real embedding model, the real rag-bridge.exe and
rag-mcp.exe on channel internal, and two headless Edge instances:

- the library: 100 separate chunks in one document, three readme.md in
  different folders, a rule whose exception is outside the excerpt, a
  restricted document, and a second project;
- -Queries questions spread over -Sessions new rag-mcp processes, with the
  Hub restarted and a sync of the unchanged library in between: no index
  run, no document vector, one query vector per question;
- the index page of a project admin and of a reader show the figures the API
  gives each of them; a double click syncs once; the reader has no button
  and the Hub refuses the reader's own request;
- a draft changes nothing; once published, a new session finds 48 giờ only;
- one changed chunk of 100 makes one vector and reuses 99;
- one question whose condition is outside the excerpt needs one search and
  one opened chunk, within the 12 KiB target of K06;
- B's device is revoked: the open session is refused, used ids included,
  and no vector is made;
- Hub and rag-mcp hold no connection beyond loopback; exactly three tools,
  no /ask or /chat.

Needs the embedding model outside the repo (RAG_TEST_MODEL_DIR,
RAG_TEST_RUNTIME_DIR). Nothing is downloaded or sent anywhere.

This is a loopback lab check on one machine with a test client. It is not a
run of Claude Code, not the two-machine UAT (docs/uat/lan-mvp.md), and the
network is not cut: the part of LAN07 with a cut WAN is done by a person.

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error · 4 BLOCKED
(model files missing).
Report: artifacts/checks/L08-smoke/<run>/result.json (filtered paths).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('lab')][string]$Profile,
    [ValidateRange(2, 5)][int]$Sessions = 2,
    [ValidateRange(4, 60)][int]$Queries = 20,
    [string]$ModelDir = $env:RAG_TEST_MODEL_DIR,
    [string]$RuntimeDir = $env:RAG_TEST_RUNTIME_DIR,
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')
. (Join-Path $PSScriptRoot 'lib/WebRender.ps1')
. (Join-Path $PSScriptRoot 'lib/LabHub.ps1')

function Exit-Usage([string]$Message, [int]$Code = 2) {
    [Console]::Error.WriteLine("smoke-reuse: $Message")
    exit $Code
}

if (-not $IsWindows) { Exit-Usage 'this smoke needs Windows (DPAPI)' }
if ($Queries -lt $Sessions) { Exit-Usage '-Queries must be at least -Sessions' }
$missing = @(
    if (-not $ModelDir -or -not (Test-Path -LiteralPath (Join-Path $ModelDir 'model.onnx') -PathType Leaf)) { '-ModelDir with model.onnx' }
    if (-not $RuntimeDir -or -not (Test-Path -LiteralPath (Join-Path $RuntimeDir 'onnxruntime.dll') -PathType Leaf)) { '-RuntimeDir with onnxruntime.dll' }
)
if ($missing) { Exit-Usage "BLOCKED, missing $($missing -join ', ')" 4 }
if (-not (Find-EdgeBrowser)) { Exit-Usage 'Microsoft Edge is needed for this smoke' }
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L08-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

# ---------------------------------------------------------------- library
$HostName = 'rag.lab.test'
$ToolTarget = 12 * 1024
function Get-Handbook([int]$Changed = 0) {
    $text = [System.Text.StringBuilder]::new("# Sổ tay vận hành`n")
    foreach ($n in 1..100) {
        $days = if ($n -eq $Changed) { 999 } else { $n + 10 }
        $null = $text.Append(("`n## Quy định {0:000}`nPhòng ban số {0:000} lưu hồ sơ loại QD-{0:000} trong {1} ngày.`n" -f $n, $days))
    }
    $text.ToString()
}
$Text24 = "# Đối soát`n`n## Nội bộ`nALPHA731 được xử lý sau 24 giờ.`n"
$Warranty = "# Bảo hành`n`n## Sửa máy`nSửa máy miễn phí trong 12 tháng.`n" +
    ("Nhân viên ghi nhận yêu cầu, kiểm tra chứng từ và báo lại cho khách trong ngày làm việc.`n" * 8) +
    "Ngoại lệ: pin chỉ được sửa trong 6 tháng.`n"
$Restricted = "# Lương`n`n## Hạn mức`nRESTRICT880 chỉ dành cho quản trị, hạn 5 ngày.`n"

$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'reuse smoke passphrase no 01'
    admin1   = 'reuse smoke passphrase no 02'
    readerb  = 'reuse smoke passphrase no 03'
}
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }
$Figures = [ordered]@{ sessions = $Sessions; queries = $Queries }

$Checks = [System.Collections.Generic.List[object]]::new()
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    Write-Host ("  {0,-4} {1}{2}" -f $(if ($Ok) { 'PASS' } else { 'FAIL' }), $Name, $(if ($Detail) { " — $Detail" } else { '' }))
}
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
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo build failed (see build.log)' }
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

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-reuse-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$BridgeHome = Join-Path $WorkDir 'bridge'
$Repo = Join-Path $WorkDir 'repo'
New-Item -ItemType Directory -Path $Repo | Out-Null
$hub = $null
$edgeAdmin = $null
$edgeReader = $null
$children = [System.Collections.Generic.List[object]]::new()
$processOutput = [System.Collections.Generic.List[string]]::new()
$logs = [System.Collections.Generic.List[string]]::new()
$result = 'FAIL'
try {
    Write-Host "smoke-reuse -Profile $Profile -Sessions $Sessions -Queries $Queries · run $RunId"
    $ca = New-LabCa 'RAG Studio reuse smoke CA'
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
    $Docs = Join-Path $RepoRoot 'docs/models'
    $imported = Invoke-LabHubCommand -Exe $Exe -TimeoutSec 120 -Arguments @('model', 'import', '--data-root', $DataRoot, '--model-dir', $ModelDir, '--runtime-dir', $RuntimeDir,
        '--manifest', (Join-Path $Docs 'multilingual-e5-small.model.json'), '--runtime-manifest', (Join-Path $Docs 'onnxruntime-1.31.0-win-x64.runtime.json'), '--apply')
    if ($imported.Code -ne 0 -or "$($imported.Out)" -notmatch 'publish with `rag-hub model publish (\w+)`') { throw "model import exit $($imported.Code)" }
    $published = Invoke-LabHubCommand -Exe $Exe -TimeoutSec 120 -Arguments @('model', 'publish', '--data-root', $DataRoot, $Matches[1])
    if ($published.Code -ne 0) { throw "model publish exit $($published.Code)" }

    $client = [LabHttp]::Create($ca.RawData, $Port)
    function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}) {
        $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
        foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
        [LabHttp]::Send($client, $Method, "$Origin$Path", $(if ($Body) { $Body } else { [NullString]::Value }), $dict)
    }
    $hubRuns = 0
    function Start-Hub {
        $script:hubRuns++
        $out = Join-Path $WorkDir "hub-$hubRuns.stdout.log"
        $err = Join-Path $WorkDir "hub-$hubRuns.stderr.log"
        $logs.Add($out); $logs.Add($err)
        $process = Start-LabHub -Exe $Exe -Arguments $HubArgs -StdoutLog $out -StderrLog $err
        $deadline = (Get-Date).AddSeconds(30)
        do {
            Start-Sleep -Milliseconds 100
            $ready = Send 'GET' '/readyz'
        } while ($ready.Status -ne 200 -and -not $process.HasExited -and (Get-Date) -lt $deadline)
        if ($ready.Status -ne 200) { throw "Hub (run $hubRuns) did not become ready: status $($ready.Status)" }
        return $process
    }
    $hub = Start-Hub

    # ---------------------------------------------------------- REST setup
    function As($Session, [string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Extra = @{}) {
        $headers = @{ Cookie = "__Host-rag_session=$($Session.Token)" } + $Extra
        if ($Method -ne 'GET') { $headers.Origin = $Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
        Send $Method $Path $Body $headers
    }
    function Read-Ok($Reply, [int]$Expected, [string]$What) {
        if ($Reply.Status -ne $Expected) { throw "$What answered $($Reply.Status), expected $Expected" }
        if ($Reply.Body) { $Reply.Body | ConvertFrom-Json -Depth 30 }
    }
    function Sign-In([string]$Login) {
        $reply = Send 'POST' '/api/v1/auth/login' (@{ login = $Login; password = $Passwords[$Login] } | ConvertTo-Json -Compress) @{ Origin = $Origin }
        $json = Read-Ok $reply 200 "sign-in of $Login"
        $cookie = $reply.SetCookies | Where-Object { $_ -like '__Host-rag_session=*' } | Select-Object -First 1
        $token = ($cookie -split ';')[0].Substring('__Host-rag_session='.Length)
        $Secrets.Add($token); $Secrets.Add([string]$json.csrf_token)
        [pscustomobject]@{ Token = $token; Csrf = [string]$json.csrf_token }
    }
    function Get-Models { Read-Ok (As $op 'GET' '/api/v1/admin/models') 200 'model list' }
    # Until the model is loaded, every job is done and every chunk has its vector.
    function Wait-Settled {
        $deadline = (Get-Date).AddSeconds(60)
        do {
            $models = Get-Models
            $index = (Read-Ok (As $admin 'GET' "/api/v1/projects/$P1/index-runs") 200 'index runs').index
            if ($models.loaded.state -eq 'failed') { throw "model failed to load: $($models.loaded.error_code)" }
            if ($models.loaded.state -eq 'ready' -and $models.embedding.pending -eq 0 -and $index.jobs_pending -eq 0 -and $index.vectors_pending -eq 0) { return }
            Start-Sleep -Milliseconds 100
        } while ((Get-Date) -lt $deadline)
        throw 'the index did not settle within 60 s'
    }
    function Get-Overview { Read-Ok (As $admin 'GET' "/api/v1/projects/$P1/index-runs") 200 'index runs' }
    function Get-Reads($Overview, [string]$Tool) {
        $row = $Overview.usage.tools | Where-Object { $_.channel -eq 'internal' -and $_.tool -eq $Tool } | Select-Object -First 1
        if ($row) { $row } else { [pscustomobject]@{ calls = 0; errors = 0; response_bytes = 0; query_embeddings = 0 } }
    }
    # A draft of $Text on the document; published unless -DraftOnly.
    function Publish-Text([string]$DocId, [string]$DraftId) {
        $meta = As $admin 'GET' "/api/v1/projects/$P1/documents/$DocId"
        $head = ($meta.Body | ConvertFrom-Json).document.head
        $body = @{ draft_id = $DraftId; base_revision_id = $(if ($head) { $head.revision_id } else { $null }) } | ConvertTo-Json -Compress
        $key = 'smoke-reuse-' + [guid]::NewGuid().ToString('N')
        $reply = As $admin 'POST' "/api/v1/projects/$P1/documents/$DocId/publish" $body @{ 'If-Match' = $meta.Headers['ETag']; 'Idempotency-Key' = $key }
        [string](Read-Ok $reply 202 'publish').job.id
    }
    function New-Draft([string]$DocId, [string]$Text) {
        [string](Read-Ok (As $admin 'POST' "/api/v1/projects/$P1/documents/$DocId/drafts" (@{ content = $Text } | ConvertTo-Json -Compress)) 201 'new draft').draft.id
    }
    function New-Published([string]$Path, [string]$Text, [bool]$Limited = $false) {
        $made = Read-Ok (As $admin 'POST' "/api/v1/projects/$P1/documents" (@{ path = $Path; content = $Text; restricted = $Limited } | ConvertTo-Json -Compress)) 201 'new document'
        [pscustomobject]@{ Id = [string]$made.document.id; Job = (Publish-Text $made.document.id $made.draft.id) }
    }

    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'readerb') {
        $ids[$login] = [string](Read-Ok (As $op 'POST' '/api/v1/users' (@{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress)) 201 'new user').user.id
    }
    $P1 = [string](Read-Ok (As $op 'POST' '/api/v1/projects' (@{ name = 'Reuse P1'; admin_user_id = $ids.admin1 } | ConvertTo-Json -Compress)) 201 'new project').project.id
    $null = Read-Ok (As $op 'POST' '/api/v1/projects' (@{ name = 'Reuse P2'; admin_user_id = $ids.admin1 } | ConvertTo-Json -Compress)) 201 'new project'
    $admin = Sign-In 'admin1'
    $null = Read-Ok (As $admin 'POST' "/api/v1/projects/$P1/members" '{"login":"readerb","role":"reader"}') 201 'new member'
    $b = Sign-In 'readerb'
    $handbook = New-Published 'guide/handbook.md' (Get-Handbook)
    foreach ($folder in @(@('billing', 3), @('shipping', 5), @('support', 7))) {
        $null = New-Published "$($folder[0])/readme.md" "# Đọc trước`n`nBộ phận $($folder[0]) phản hồi trong $($folder[1]) ngày.`n"
    }
    $doc = New-Published 'nghiep-vu/doi-soat.md' $Text24
    $null = New-Published 'nghiep-vu/bao-hanh.md' $Warranty
    $null = New-Published 'quan-tri/luong.md' $Restricted $true
    Wait-Settled
    $start = Get-Overview
    $first = $start.runs | Where-Object { $_.id -eq $handbook.Job }
    $made = (Get-Models).embedding.document_embeddings
    Add-Check 'the library is indexed once with the real model: 100 new chunks and 100 vectors for the 100-chunk document' ($first.chunks.total -eq 100 -and $first.chunks.new -eq 100 -and $first.vectors.created -eq 100 -and $first.vectors.failures -eq 0 -and $start.runs.Count -eq 7 -and $made -eq $start.index.chunks) "$($start.index.documents) documents, $($start.index.chunks) chunks, $made vectors"
    $Figures.chunks = $start.index.chunks

    # ------------------------------------------------- B's device and sessions
    function Start-Child([string]$Program, [string[]]$Arguments) {
        $info = [System.Diagnostics.ProcessStartInfo]::new($Program)
        foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
        $info.UseShellExecute = $false
        $info.RedirectStandardInput = $true; $info.RedirectStandardOutput = $true; $info.RedirectStandardError = $true
        $info.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.WorkingDirectory = $Repo
        foreach ($key in @($info.Environment.Keys | Where-Object { $_ -like 'RAG_BRIDGE_TEST_*' -or $_ -like 'RAG_MCP_TEST_*' })) { $null = $info.Environment.Remove($key) }
        $info.Environment['RAG_BRIDGE_HOME'] = $BridgeHome
        $info.Environment['CLAUDE_PROJECT_DIR'] = $Repo
        $process = [System.Diagnostics.Process]::Start($info)
        $children.Add($process)
        $process
    }
    $pairing = (Read-Ok (As $b 'POST' '/api/v1/pairings' (@{ project_id = $P1; channel = 'internal'; device_label = 'LaptopB' } | ConvertTo-Json -Compress)) 201 'new pairing').pairing
    $Secrets.Add($pairing.code); $Secrets.Add($pairing.code.Replace('-', ''))
    $process = Start-Child $BridgeExe @('pair', '--hub', $Origin, '--project', $P1, '--device-name', 'LaptopB', '--ca-file', $files['ca.pem'], '--resolve', '127.0.0.1')
    $out = $process.StandardOutput.ReadToEndAsync(); $err = $process.StandardError.ReadToEndAsync()
    $process.StandardInput.WriteLine($pairing.code); $process.StandardInput.Close()
    $deadline = (Get-Date).AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 100
        $claimed = (Read-Ok (As $b 'GET' "/api/v1/pairings/$($pairing.id)") 200 'pairing').pairing.state -eq 'claimed'
    } while (-not $claimed -and -not $process.HasExited -and (Get-Date) -lt $deadline)
    if (-not $claimed) { throw 'the device never claimed its code' }
    $null = Read-Ok (As $b 'POST' "/api/v1/pairings/$($pairing.id)/confirm" (@{ project_id = $P1 } | ConvertTo-Json -Compress)) 201 'confirm'
    if (-not $process.WaitForExit(30000)) { throw 'rag-bridge pair did not exit' }
    $process.WaitForExit()
    $processOutput.Add($out.Result); $processOutput.Add($err.Result)
    if ($process.ExitCode -ne 0) { throw "rag-bridge pair exit $($process.ExitCode)" }
    $Binding = [string]($out.Result | ConvertFrom-Json).binding_id
    # `rag-bridge connect` approves folders for cloud hosts only; a test
    # client on channel internal gets its folder approved here (LAN07).
    $bindingsFile = Join-Path $BridgeHome 'bindings.json'
    $stored = Get-Content -LiteralPath $bindingsFile -Raw | ConvertFrom-Json -Depth 20
    foreach ($row in $stored.bindings) { $row | Add-Member -NotePropertyName roots -NotePropertyValue @([System.IO.Path]::GetFullPath($Repo)) -Force }
    [System.IO.File]::WriteAllText($bindingsFile, ($stored | ConvertTo-Json -Depth 20))

    function Send-Line($Session, $Message) {
        $Session.Process.StandardInput.WriteLine(($Message | ConvertTo-Json -Depth 20 -Compress))
        $Session.Process.StandardInput.Flush()
    }
    function Invoke-Rpc($Session, [string]$Method, $Params) {
        $id = $Session.NextId; $Session.NextId++
        Send-Line $Session ([ordered]@{ jsonrpc = '2.0'; id = $id; method = $Method; params = $Params })
        while ($true) {
            $read = $Session.Process.StandardOutput.ReadLineAsync()
            if (-not $read.Wait(30000)) { throw "no reply to $Method" }
            if ($null -eq $read.Result) { throw "rag-mcp closed stdout during $Method" }
            $reply = $read.Result | ConvertFrom-Json -Depth 64
            if ((Get-Field $reply 'id') -eq $id) { return $reply }
        }
    }
    # A new rag-mcp process, as an AI host starts one for a new chat.
    function Open-Session {
        $process = Start-Child $McpExe @('--binding', $Binding)
        $session = [pscustomobject]@{ Process = $process; Err = $process.StandardError.ReadToEndAsync(); NextId = 1; Bytes = 0 }
        $null = Invoke-Rpc $session 'initialize' ([ordered]@{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'smoke-reuse'; version = '0' } })
        Send-Line $session ([ordered]@{ jsonrpc = '2.0'; method = 'notifications/initialized' })
        $session
    }
    # Every byte of a tool result counts (K06): text and any other field.
    function Invoke-Tool($Session, [string]$Tool, [hashtable]$Arguments = @{}) {
        $reply = Invoke-Rpc $Session 'tools/call' ([ordered]@{ name = $Tool; arguments = $Arguments })
        $body = @($reply.result.content)[0].text | ConvertFrom-Json -Depth 64
        $bytes = [System.Text.Encoding]::UTF8.GetByteCount(($reply.result | ConvertTo-Json -Depth 64 -Compress))
        $Session.Bytes += $bytes
        $failed = [bool](Get-Field $reply.result 'isError')
        [pscustomobject]@{ IsError = $failed; Body = $body; Text = @($reply.result.content)[0].text; Code = $(if ($failed) { [string]$body.error.code } else { '' }); Bytes = $bytes }
    }
    function Close-Session($Session) {
        $Session.Process.StandardInput.Close()
        if (-not $Session.Process.WaitForExit(8000)) { throw 'rag-mcp did not exit after its input closed' }
        $processOutput.Add($Session.Err.Result)
    }
    $asked = 0
    $sizes = [System.Collections.Generic.List[int]]::new()
    # The next $Count questions, each answered by its own chunk of the handbook.
    function Invoke-Questions($Session, [int]$Count) {
        $right = 0
        foreach ($unused in 1..$Count) {
            $n = 1 + ($script:asked * 37) % 100
            $script:asked++
            $found = Invoke-Tool $Session 'search_knowledge' @{ query = ('hồ sơ QD-{0:000} lưu trong bao lâu' -f $n) }
            $sizes.Add($found.Bytes)
            if (-not $found.IsError -and $found.Body.mode_used -eq 'hybrid' -and @($found.Body.hits)[0].excerpt.Contains(('QD-{0:000} trong {1} ngày' -f $n, ($n + 10)))) { $right++ }
        }
        $right
    }

    $share = [int][math]::Floor($Queries / $Sessions)
    $session = Open-Session
    $tools = @((Invoke-Rpc $session 'tools/list' @{}).result.tools | ForEach-Object { $_.name } | Sort-Object)
    Add-Check 'a new session offers exactly three tools' (($tools -join ',') -eq 'get_chunk,index_status,search_knowledge') ($tools -join ', ')
    $right = Invoke-Questions $session $share
    Close-Session $session
    $afterFirst = Get-Overview
    Add-Check "session 1, $share questions: every answer found, no index run, no document vector, one query vector each" ($right -eq $share -and $afterFirst.runs.Count -eq $start.runs.Count -and (Get-Models).embedding.document_embeddings -eq $made -and (Get-Reads $afterFirst 'search').calls -eq $share -and (Get-Reads $afterFirst 'search').query_embeddings -eq $share) "right $right/$share, runs $($afterFirst.runs.Count), query vectors $((Get-Reads $afterFirst 'search').query_embeddings)"

    # ------------------------------------------------ restart, page, sync
    Stop-LabHub $hub
    $hub = Start-Hub
    Wait-Settled
    $edgeArgs = @("--host-resolver-rules=`"MAP $HostName 127.0.0.1,MAP * ~NOTFOUND`"", "--ignore-certificate-errors-spki-list=$($leaf.Spki)")
    function Enter-UiText($Session, [string]$Selector, [string]$Text) {
        if ((Invoke-EdgeEval $Session "(() => { const el = document.querySelector('$Selector'); if (!el) return false; el.focus(); el.select(); return document.activeElement === el; })()") -ne $true) { throw "field not found: $Selector" }
        $null = Invoke-EdgeCdp $Session 'Input.insertText' @{ text = $Text }
    }
    function Open-IndexPage([string]$Login) {
        $edge = Start-EdgeSession -ExtraArgs $edgeArgs
        try {
            $null = Invoke-EdgeCdp $edge 'Network.enable'
            $null = Invoke-EdgeCdp $edge 'Page.navigate' @{ url = "$Origin/" }
            if (-not (Wait-EdgeCondition $edge "document.querySelector('[data-testid=login-form]')")) { throw "no sign-in form for $Login" }
            Enter-UiText $edge '[data-testid=login-form] input[name=login]' $Login
            Enter-UiText $edge '[data-testid=login-form] input[name=password]' $Passwords[$Login]
            $null = Invoke-EdgeEval $edge "document.querySelector('[data-testid=login-form] button[type=submit]').click()"
            if (-not (Wait-EdgeCondition $edge "[...document.querySelectorAll('[role=tab]')].some(t => t.textContent === 'Chỉ mục')")) { throw "$Login has no index tab" }
            foreach ($cookie in @((Invoke-EdgeCdp $edge 'Network.getCookies' @{ urls = @("$Origin/") }).result.cookies)) { if ($cookie.value) { $Secrets.Add([string]$cookie.value) } }
            $null = Invoke-EdgeEval $edge "[...document.querySelectorAll('[role=tab]')].find(t => t.textContent === 'Chỉ mục').click()"
            if (-not (Wait-EdgeCondition $edge "document.querySelector('[data-testid=index-status] [data-testid=status-chunks]')")) { throw "the index page of $Login stayed empty" }
            $edge
        }
        catch { Stop-EdgeSession $edge; throw }
    }
    # The page's own figures; thousands separators removed.
    $ReadPage = @'
(() => {
  const text = (id) => document.querySelector(`[data-testid=${id}]`)?.textContent ?? null;
  const num = (value) => value === null || value === undefined || !/^[\d.]+$/.test(value.trim()) ? null : Number(value.replaceAll('.', ''));
  const cell = (row, name) => row.querySelector(`[data-cell=${name}]`)?.textContent.trim() ?? null;
  return JSON.stringify({
    documents: num(text('status-documents')), chunks: num(text('status-chunks')), snapshot: text('status-snapshot'), mode: text('status-mode'),
    degraded: text('index-degraded'), stale: text('index-stale'),
    total_documents: num(text('total-documents')), total_chunks: num(text('total-chunks')), vectors_pending: num(text('total-vectors-pending')),
    runs: [...document.querySelectorAll('[data-testid=run]')].map((row) => [row.dataset.run, cell(row, 'scope'), ...['chunks-new', 'chunks-reused', 'chunks-removed', 'vectors-created', 'vectors-reused'].map((name) => num(cell(row, name)))].join('|')),
    reads: [...document.querySelectorAll('[data-testid=usage-row]')].filter((row) => row.dataset.reads.startsWith('internal:')).map((row) => [row.dataset.reads, ...['calls', 'errors', 'bytes', 'queries'].map((name) => num(cell(row, name)))].join('|')),
    sync: document.querySelector('[data-testid=index-sync]')?.disabled ?? null, note: text('sync-note'),
    inputs: document.querySelectorAll('section[aria-labelledby=index-heading] :is(input, textarea, [contenteditable])').length,
    words: ['chat', 'hỏi', 'câu trả lời', 'trợ lý'].filter((word) => document.querySelector('section[aria-labelledby=index-heading]').innerText.toLowerCase().replaceAll('chatgpt', '').includes(word)).join(','),
  });
})()
'@
    function Read-Page($Edge) { Invoke-EdgeEval $Edge $ReadPage | ConvertFrom-Json -Depth 10 }
    function Format-Runs($Overview) {
        @($Overview.runs | ForEach-Object { (@($_.id, $(if ($_.path) { $_.path } else { 'Cả project' }), $_.chunks.new, $_.chunks.reused, $_.chunks.removed, $_.vectors.created, $_.vectors.reused) -join '|') })
    }
    function Format-Reads($Overview) {
        @($Overview.usage.tools | Where-Object { $_.channel -eq 'internal' } | ForEach-Object { (@("$($_.channel):$($_.tool)", $_.calls, $_.errors, $_.response_bytes, $_.query_embeddings) -join '|') })
    }
    # What differs between the admin's page and the API, once the page has
    # caught up (it reads again within 15 s when nothing is in progress).
    function Compare-AdminPage {
        $deadline = (Get-Date).AddSeconds(20)
        do {
            $page = Read-Page $edgeAdmin
            $api = Get-Overview
            $status = Read-Ok (As $admin 'GET' "/api/v1/projects/$P1/status") 200 'status'
            $differences = @(
                if ($page.documents -ne $status.documents -or $page.chunks -ne $status.chunks) { 'scope' }
                if ($page.snapshot -ne "$($status.snapshot)".Substring(0, 8)) { 'snapshot' }
                if ($page.total_documents -ne $api.index.documents -or $page.total_chunks -ne $api.index.chunks -or $page.vectors_pending -ne $api.index.vectors_pending) { 'totals' }
                if ((@($page.runs) -join "`n") -cne ((Format-Runs $api) -join "`n")) { 'runs' }
                if ((@($page.reads) -join "`n") -cne ((Format-Reads $api) -join "`n")) { 'reads' }
            )
            if (-not $differences) { break }
            Start-Sleep -Milliseconds 300
        } while ((Get-Date) -lt $deadline)
        [pscustomobject]@{ Page = $page; Api = $api; Differences = $differences }
    }
    $edgeAdmin = Open-IndexPage 'admin1'
    $edgeReader = Open-IndexPage 'readerb'
    $seen = Compare-AdminPage
    Add-Check 'the index page of the project admin shows the figures of the API: scope, whole project, every run' (-not $seen.Differences -and $seen.Page.total_chunks -eq $start.index.chunks -and @($seen.Page.runs).Count -eq 7 -and $seen.Page.mode -eq 'Từ khóa và vector' -and $null -eq $seen.Page.degraded -and $null -eq $seen.Page.stale) "chunks $($seen.Page.total_chunks), runs $(@($seen.Page.runs).Count), differs: [$($seen.Differences -join ',')]"

    $reader = Read-Page $edgeReader
    $readerApi = Read-Ok (As $b 'GET' "/api/v1/projects/$P1/status") 200 'status'
    $null = Invoke-EdgeEval $edgeReader "(() => { window.__sync = null; const csrf = (document.cookie.match(/__Host-rag_csrf=([0-9a-f]{64})/) || [])[1] || ''; const path = '/api/v1/projects/$P1/index-runs'; Promise.all([fetch(path, { method: 'POST', headers: { 'X-CSRF-Token': csrf, 'Idempotency-Key': 'reader-' + crypto.randomUUID() } }), fetch(path)]).then(rs => { window.__sync = rs.map(r => r.status).join(','); }); return true; })()"
    $null = Wait-EdgeCondition $edgeReader 'window.__sync !== null' -TimeoutSec 10
    $refused = [string](Invoke-EdgeEval $edgeReader 'window.__sync')
    Add-Check 'the reader sees the own scope only (without the restricted document), no totals, no runs and no button; the Hub refuses the sync and the list (403)' ($reader.documents -eq $readerApi.documents -and $reader.chunks -eq $readerApi.chunks -and $reader.documents -eq ($seen.Page.total_documents - 1) -and $null -eq $reader.total_chunks -and @($reader.runs | Where-Object { $_ }).Count -eq 0 -and $null -eq $reader.sync -and $refused -eq '403,403') "reader $($reader.documents) documents / $($reader.chunks) chunks, project $($seen.Page.total_documents) / $($seen.Page.total_chunks), statuses $refused"

    $null = Invoke-EdgeEval $edgeAdmin "(() => { window.__posts = 0; const orig = window.fetch; window.fetch = (input, init) => { if (String(input).endsWith('/index-runs') && init && init.method === 'POST') window.__posts++; return orig(input, init); }; const button = document.querySelector('[data-testid=index-sync]'); button.click(); button.click(); return true; })()"
    $synced = Wait-EdgeCondition $edgeAdmin "document.querySelector('[data-testid=sync-note]')?.textContent.startsWith('Đồng bộ xong')" -TimeoutSec 30
    Wait-Settled
    $seen = Compare-AdminPage
    $sync = $seen.Api.runs[0]
    $posts = Invoke-EdgeEval $edgeAdmin 'window.__posts'
    Add-Check 'a double click on Đồng bộ ngay makes one sync: 0 new chunks, every chunk reused, 0 document vectors since the restart' ($synced -and $posts -eq 1 -and $sync.kind -eq 'sync' -and $sync.state -eq 'published' -and $sync.chunks.new -eq 0 -and $sync.chunks.reused -eq $start.index.chunks -and $sync.vectors.created -eq 0 -and $seen.Api.runs.Count -eq 8 -and (Get-Models).embedding.document_embeddings -eq 0 -and -not $seen.Differences) "requests $posts, new $($sync.chunks.new), reused $($sync.chunks.reused), vectors $($sync.vectors.created), note '$($seen.Page.note)'"
    Add-Check 'the index page has no text field and no chat wording' ($seen.Page.inputs -eq 0 -and $seen.Page.words -eq '' -and $reader.inputs -eq 0 -and $reader.words -eq '') "inputs $($seen.Page.inputs), words '$($seen.Page.words)'"

    # ------------------------------------------------------ further sessions
    $before = Get-Overview
    $right = 0
    $left = $Queries - $share
    foreach ($number in 2..$Sessions) {
        $count = if ($number -eq $Sessions) { $left } else { $share }
        $left -= $count
        $session = Open-Session
        $right += Invoke-Questions $session $count
        if ($number -lt $Sessions) { Close-Session $session }
    }
    $after = Get-Overview
    $search = Get-Reads $after 'search'
    $rest = $Queries - $share
    $Figures.tool_bytes_mean = [math]::Round(($sizes | Measure-Object -Average).Average)
    $Figures.tool_bytes_max = ($sizes | Measure-Object -Maximum).Maximum
    $Figures.hub_bytes_mean = [math]::Round($search.response_bytes / [math]::Max(1, $search.calls))
    Add-Check "after the restart, $($Sessions - 1) new session(s), $rest questions: every answer found, no index run, 0 document vectors, one query vector each" ($right -eq $rest -and $asked -eq $Queries -and $after.runs.Count -eq $before.runs.Count -and (Get-Models).embedding.document_embeddings -eq 0 -and $search.calls -eq $rest -and $search.query_embeddings -eq $rest) "right $right/$rest, query vectors $($search.query_embeddings), tool result $($Figures.tool_bytes_mean) bytes on average, $($Figures.tool_bytes_max) at most"
    # The test client of docs/uat/lan-mvp.md, as a person runs it on machine B.
    $env:RAG_BRIDGE_HOME = $BridgeHome
    try { $printed = @(& powershell.exe -NoProfile -File (Join-Path $PSScriptRoot 'mcp-probe.ps1') -Binding $Binding -Dir $Repo -Query 'ALPHA731' -Expect '24 giờ' -McpExe $McpExe -AlsoWatch $hub.Id) }
    finally { $env:RAG_BRIDGE_HOME = $null }
    $probeExit = $LASTEXITCODE
    $probe = ($printed -join "`n") | ConvertFrom-Json -Depth 20
    Add-Check 'mcp-probe.ps1 (Windows PowerShell) calls the three tools; rag-mcp and the Hub connect to loopback only (LAN07 with a test client; the network is not cut)' ($probeExit -eq 0 -and $probe.expected_found -eq $true -and $probe.get_chunk.path -eq 'nghiep-vu/doi-soat.md' -and (@($probe.connected_to) -join ',') -eq '127.0.0.1' -and @($probe.also_connected_to | Where-Object { $_ -ne '127.0.0.1' }).Count -eq 0 -and @($probe.also_connected_to).Count -eq 1 -and $probe.failed_looks -eq 0) "exit $probeExit, rag-mcp to [$(@($probe.connected_to) -join ',')], Hub to [$(@($probe.also_connected_to) -join ',')], $($probe.looks) looks"

    $same = Invoke-Tool $session 'search_knowledge' @{ query = 'bộ phận shipping phản hồi trong mấy ngày' }
    Add-Check 'three files named readme.md: the answer cites the right folder' (@($same.Body.hits)[0].path -eq 'shipping/readme.md' -and @($same.Body.hits)[0].excerpt.Contains('5 ngày')) "$(@($same.Body.hits)[0].path)"
    $rule = Invoke-Tool $session 'search_knowledge' @{ query = 'sửa máy miễn phí mấy tháng' }
    $part = @($rule.Body.hits)[0]
    $whole = Invoke-Tool $session 'get_chunk' @{ chunk_id = $part.chunk_id; snapshot = $rule.Body.snapshot }
    $Figures.exception_bytes = $rule.Bytes + $whole.Bytes
    Add-Check 'a condition outside the excerpt: the hit says it is partial, one search and one opened chunk give rule and exception within 12 KiB' ((Get-Field $part 'partial') -eq $true -and $part.excerpt.Contains('12 tháng') -and -not $rule.Text.Contains('6 tháng') -and $whole.Text.Contains('6 tháng') -and $Figures.exception_bytes -le $ToolTarget) "$($Figures.exception_bytes) bytes"

    # ------------------------------------------------------------- v1 to v2
    $v1 = Invoke-Tool $session 'search_knowledge' @{ query = 'ALPHA731' }
    $draft = New-Draft $doc.Id ($Text24.Replace('24 giờ', '48 giờ'))
    $drafted = Invoke-Tool $session 'search_knowledge' @{ query = 'ALPHA731' }
    Add-Check 'v2 saved as a draft: the AI still reads v1 (24 giờ) of the same snapshot' ($v1.Text.Contains('24 giờ') -and $drafted.Text.Contains('24 giờ') -and -not $drafted.Text.Contains('48 giờ') -and $drafted.Body.snapshot -eq $v1.Body.snapshot)
    $null = Publish-Text $doc.Id $draft
    $edited = New-Draft $handbook.Id (Get-Handbook 42)
    $changeJob = Publish-Text $handbook.Id $edited
    Wait-Settled
    $old = Invoke-Tool $session 'get_chunk' @{ chunk_id = @($v1.Body.hits)[0].chunk_id; snapshot = $v1.Body.snapshot }
    $new = Open-Session
    $v2 = Invoke-Tool $new 'search_knowledge' @{ query = 'ALPHA731' }
    $cited = @($v2.Body.hits | Where-Object { $_.path -eq 'nghiep-vu/doi-soat.md' })
    Add-Check 'v2 published: a new session finds 48 giờ of the new revision only; the old snapshot is stale' ($v2.Text.Contains('48 giờ') -and -not $v2.Text.Contains('24 giờ') -and $cited.Count -eq 1 -and $cited[0].revision -ne @($v1.Body.hits)[0].revision -and $old.Code -eq 'stale_snapshot') "old snapshot $($old.Code)"
    $seen = Compare-AdminPage
    $change = $seen.Api.runs | Where-Object { $_.id -eq $changeJob }
    Add-Check 'one changed chunk of 100: 1 new, 99 reused, 1 vector made, 99 reused; the open page follows' ($change.chunks.total -eq 100 -and $change.chunks.new -eq 1 -and $change.chunks.reused -eq 99 -and $change.vectors.created -eq 1 -and $change.vectors.reused -eq 99 -and -not $seen.Differences) "new $($change.chunks.new), reused $($change.chunks.reused), vectors $($change.vectors.created); page differs: [$($seen.Differences -join ',')]"

    # -------------------------------------------------------------- revoke
    $vectors = (Get-Models).embedding.document_embeddings
    $runsBefore = (Get-Overview).runs.Count
    $used = @($v2.Body.hits)[0].chunk_id
    $readable = Invoke-Tool $new 'get_chunk' @{ chunk_id = $used; snapshot = $v2.Body.snapshot }
    $null = Read-Ok (As $b 'POST' "/api/v1/bindings/$Binding/revoke") 200 'revoke'
    $gone = @((Invoke-Tool $new 'get_chunk' @{ chunk_id = $used; snapshot = $v2.Body.snapshot }), (Invoke-Tool $new 'search_knowledge' @{ query = 'ALPHA731' }), (Invoke-Tool $session 'index_status'))
    Add-Check "B's device revoked: the next call of every open session is refused, an id used before included; no text, no vector, no index run" (-not $readable.IsError -and @($gone | Where-Object { -not $_.IsError -or $_.Text.Contains('48 giờ') }).Count -eq 0 -and (Get-Models).embedding.document_embeddings -eq $vectors -and (Get-Overview).runs.Count -eq $runsBefore) "codes $(@($gone | ForEach-Object { $_.Code }) -join ', ')"
    Close-Session $session
    Close-Session $new

    $routes = foreach ($path in '/ask', '/chat', '/api/v1/ask', '/api/v1/chat', "/api/v1/projects/$P1/ask", "/api/v1/projects/$P1/chat") {
        (As $admin 'GET' $path).Status
        (As $admin 'POST' $path '{}').Status
    }
    Add-Check 'no /ask and no /chat route for a signed-in project admin' (@($routes | Where-Object { $_ -ne 404 }).Count -eq 0) "statuses $(($routes | Select-Object -Unique) -join ',')"
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -RepoRoot $RepoRoot)
}
finally {
    Stop-EdgeSession $edgeAdmin
    Stop-EdgeSession $edgeReader
    foreach ($child in $children) { if (-not $child.HasExited) { $child.Kill() } }
    Stop-LabHub $hub
}

try {
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    $dbDir = Join-Path $WorkDir 'hub/db'
    $dbFiles = @(if (Test-Path -LiteralPath $dbDir) { Get-ChildItem -LiteralPath $dbDir -File })
    $dbText = ($dbFiles | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1) }) -join "`n"
    $leaks = [System.Collections.Generic.List[string]]::new()
    foreach ($secret in ($Secrets | Where-Object { $_ } | Select-Object -Unique)) {
        if ($logText.Contains($secret)) { $leaks.Add('log') }
        if ($dbText.Contains($secret)) { $leaks.Add('database') }
    }
    if (($processOutput -join "`n").Contains('rgd_')) { $leaks.Add('bridge or rag-mcp output') }
    Add-Check 'no password, session or CSRF token, or pairing code in Hub logs or database files; no device token in any output' (([regex]::Matches($logText, 'hub listening')).Count -ge 2 -and $dbFiles.Count -ge 1 -and $leaks.Count -eq 0) "found in: $(($leaks | Select-Object -Unique) -join ', ')"
    Add-Check 'no document or question text in Hub logs' (-not $logText.Contains('ALPHA731') -and -not $logText.Contains('QD-0') -and -not $logText.Contains('RESTRICT880'))
}
catch { Add-Check 'log and database scan completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
finally { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }

$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check    = 'smoke-reuse'
    profile  = $Profile
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    figures  = $Figures
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'loopback lab on one machine: lan Hub with a lab CA in a temporary folder, no certificate store, no firewall change; the real embedding model, rag-bridge.exe and rag-mcp.exe on channel internal with a test client; two headless Edge instances in throw-away profiles. Not a run of Claude Code, not the two-machine UAT (docs/uat/lan-mvp.md); the network is not cut.'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-reuse {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
