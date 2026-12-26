#Requires -Version 7.2
<#
.SYNOPSIS
L13-T02 load test: 1, 2 and more AI clients read one large library over MCP
while its admin keeps publishing.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\bench.ps1 -Profile lab -Clients 10 -Chunks 10000 -Runs 100

Runs the release build of rag-hub.exe (lan profile, HTTPS on loopback, lab
CA in a temporary folder) with the real embedding model and reranker, and
one rag-mcp.exe per client, each with its own account and paired device:

- a library of -Chunks synthetic passages, a document that is replaced
  every few seconds during the whole run, a restricted document and a
  second project;
- 1, 2 and -Clients clients ask one question after another, first with
  keywords only, then in mode auto: -Runs questions per mode (40% of them,
  at least 30, for auto with 1 and 2 clients);
- one client then keeps 6 questions open at once while two others go on;
- times are taken at the client around each call; rag-mcp's log tells how
  much of it was the Hub, the network and the client side.

It fails when a question gets no answer or an error, when text of the
other project or of the restricted document is returned, when an answer
quotes a version older than one already seen published, when jobs or
vectors stay pending, or when a target of PLAN 7.2 is missed.

The library is indexed once and kept in %TEMP%\rag-bench-cache-* (about
1.3 GB, models included; -Fresh makes it again, and it may be deleted).
Needs the model files outside the repo (or RAG_TEST_MODEL_DIR,
RAG_TEST_RUNTIME_DIR, RAG_TEST_RERANKER_DIR). Figures hold for this
machine only, over loopback: the clients share its CPU with the Hub.

Exit codes: 0 PASS, 1 FAIL, 2 usage or environment error, 4 model files
missing (BLOCKED).
Report: artifacts/checks/L13-bench/<run>/result.json (filtered paths).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('lab')][string]$Profile,
    [ValidateRange(1, 20)][int]$Clients = 10,
    [ValidateRange(200, 16000)][int]$Chunks = 10000,
    [ValidateRange(10, 1000)][int]$Runs = 100,
    [string]$ModelDir = $env:RAG_TEST_MODEL_DIR,
    [string]$RuntimeDir = $env:RAG_TEST_RUNTIME_DIR,
    [string]$RerankerDir = $env:RAG_TEST_RERANKER_DIR,
    [switch]$Fresh,
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')
. (Join-Path $PSScriptRoot 'lib/LabHub.ps1')
. (Join-Path $PSScriptRoot 'lib/BenchLoad.ps1')

function Exit-Usage([string]$Message, [int]$Code = 2) {
    [Console]::Error.WriteLine("bench: $Message")
    exit $Code
}

if (-not $IsWindows) { Exit-Usage 'this bench needs Windows (DPAPI)' }
$missing = @(
    if (-not $ModelDir -or -not (Test-Path -LiteralPath (Join-Path $ModelDir 'model.onnx') -PathType Leaf)) { '-ModelDir with model.onnx' }
    if (-not $RuntimeDir -or -not (Test-Path -LiteralPath (Join-Path $RuntimeDir 'onnxruntime.dll') -PathType Leaf)) { '-RuntimeDir with onnxruntime.dll' }
    if (-not $RerankerDir -or -not (Test-Path -LiteralPath (Join-Path $RerankerDir 'onnx/model_int8.onnx') -PathType Leaf)) { '-RerankerDir with onnx/model_int8.onnx' }
)
if ($missing) { Exit-Usage "BLOCKED, missing $($missing -join ', ')" 4 }
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L13-bench/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$HostName = 'rag.lab.test'
$Sections = 100
$Documents = [int][math]::Ceiling($Chunks / $Sections)
$PublishEveryMs = 3000
$LiveBytes = 50KB
$TimeoutMs = 60000
$Targets = [ordered]@{ keyword_p95_ms = 500; hybrid_p95_ms = 2500; publish_p95_ms = 5000; reply_bytes = 64KB }
# Text no client of this bench may read.
$Hidden = @{ other = 'BRAVO-ONLY-P2-7731'; restricted = 'RESTRICT-ONLY-ADMIN-5519' }
# Lab-only; the policy refuses a password that contains the login.
$Password = 'bench lab passphrase number'
function Get-Password([string]$Login) { "$Password $([array]::IndexOf($Logins, $Login) + 10)" }
$Logins = @('operator', 'admin1', 'admin2') + @(1..($Clients + 1) | ForEach-Object { 'reader{0:d2}' -f $_ })

$Checks = [System.Collections.Generic.List[object]]::new()
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    Write-Host ("  {0,-4} {1}{2}" -f $(if ($Ok) { 'PASS' } else { 'FAIL' }), $Name, $(if ($Detail) { " ($Detail)" } else { '' }))
}
function Get-Percentile([double[]]$Values, [double]$P) {
    if ($Values.Count -eq 0) { return $null }
    [math]::Round((@($Values | Sort-Object))[[math]::Max(0, [math]::Ceiling($P / 100 * $Values.Count) - 1)], 1)
}
function Get-Times([double[]]$Values) { [ordered]@{ p50 = Get-Percentile $Values 50; p95 = Get-Percentile $Values 95; max = Get-Percentile $Values 100 } }

# ------------------------------------------------------------------ build
Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build --release -p rag-hub -p rag-bridge -p rag-mcp --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo build failed (see build.log)' }
    $commit = "$(& git rev-parse --short HEAD)"
    $dirty = [bool](& git status --porcelain -- crates apps/hub apps/mcp apps/bridge)
}
finally { Pop-Location }
$Release = Join-Path $metadata.target_directory 'release'
$Exe, $BridgeExe, $McpExe = 'rag-hub.exe', 'rag-bridge.exe', 'rag-mcp.exe' | ForEach-Object { [System.IO.Path]::GetFullPath((Join-Path $Release $_)) }

# The library is made again when its text, its models, the database schema
# or the way it is indexed changes.
$sources = @((Join-Path $PSScriptRoot 'lib/BenchLoad.ps1')) + @(Get-ChildItem -File -Recurse -LiteralPath @('docs/models', 'crates/store/migrations', 'crates/index/src' | ForEach-Object { Join-Path $RepoRoot $_ }) | Sort-Object FullName | ForEach-Object FullName)
$stamp = ($sources | ForEach-Object { (Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash }) -join '' + "|$Documents|$Sections|$Clients"
$CacheKey = [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData([System.Text.Encoding]::UTF8.GetBytes($stamp))).Substring(0, 12).ToLowerInvariant()
$CacheDir = Join-Path ([System.IO.Path]::GetTempPath()) "rag-bench-cache-$CacheKey"
$CacheMark = Join-Path $CacheDir 'library.json'
if ($Fresh -and (Test-Path -LiteralPath $CacheDir)) { Remove-Item -LiteralPath $CacheDir -Recurse -Force }

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-bench-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$WorkDir = (Get-Item -LiteralPath $WorkDir).FullName
$hub = $null
$mcp = [System.Collections.Generic.List[object]]::new()
$stopPublishing = [System.Threading.CancellationTokenSource]::new()
$stopWatching = [System.Threading.CancellationTokenSource]::new()
$logs = [System.Collections.Generic.List[string]]::new()
$phases = [System.Collections.Generic.List[object]]::new()
$Figures = [ordered]@{}
$hubView = $null
try {
    Write-Host "bench -Profile $Profile -Clients $Clients -Chunks $Chunks -Runs $Runs, run $RunId"
    $ca = New-LabCa 'RAG Studio bench CA'
    $leaf = New-LabLeaf $ca $HostName
    $files = @{}
    foreach ($item in @(@('ca.pem', $ca.ExportCertificatePem()), @('server.pem', $leaf.CertPem), @('server.key', $leaf.KeyPem))) {
        $files[$item[0]] = Join-Path $WorkDir $item[0]
        Set-Content -LiteralPath $files[$item[0]] -Value $item[1] -Encoding ascii -NoNewline
    }
    $Port = Get-FreeLoopbackPort
    $Origin = "https://${HostName}:$Port"
    $client = [LabHttp]::Create($ca.RawData, $Port)

    function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}) {
        $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
        foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
        [LabHttp]::Send($client, $Method, "$Origin$Path", $(if ($Body) { $Body } else { [NullString]::Value }), $dict)
    }
    function As($Session, [string]$Method, [string]$Path, $Body = $null, [int]$Expected = 200, [hashtable]$Extra = @{}) {
        $headers = @{ Cookie = "__Host-rag_session=$($Session.Token)" } + $Extra
        if ($Method -ne 'GET') { $headers.Origin = $Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
        $reply = Send $Method $Path $(if ($null -ne $Body) { $Body | ConvertTo-Json -Compress }) $headers
        if ($reply.Status -ne $Expected) { throw "$Method $(($Path -split '/')[-1]) answered $($reply.Status) $($reply.Error), expected $Expected" }
        $json = if ($reply.Body) { $reply.Body | ConvertFrom-Json -Depth 30 }
        [pscustomobject]@{ Json = $json; ETag = $reply.Headers['ETag'] }
    }
    function Sign-In([string]$Login) {
        $reply = Send 'POST' '/api/v1/auth/login' (@{ login = $Login; password = Get-Password $Login } | ConvertTo-Json -Compress) @{ Origin = $Origin }
        if ($reply.Status -ne 200) { throw "sign-in of $Login answered $($reply.Status)" }
        $cookie = $reply.SetCookies | Where-Object { $_ -like '__Host-rag_session=*' } | Select-Object -First 1
        [pscustomobject]@{ Token = ($cookie -split ';')[0].Substring('__Host-rag_session='.Length); Csrf = [string]($reply.Body | ConvertFrom-Json).csrf_token }
    }
    function Start-Hub([string]$DataRoot) {
        $name = "hub-$($logs.Count)"
        $out = Join-Path $WorkDir "$name.stdout.log"; $err = Join-Path $WorkDir "$name.stderr.log"
        $logs.Add($out); $logs.Add($err)
        $process = Start-LabHub -Exe $Exe -StdoutLog $out -StderrLog $err -Arguments @('run', '--profile', 'lan', '--bind', "127.0.0.1:$Port", '--public-origin', $Origin, '--allow-subnet', '127.0.0.0/8',
            '--tls-cert', $files['server.pem'], '--tls-key', $files['server.key'], '--tls-ca', $files['ca.pem'], '--data-root', $DataRoot)
        $deadline = (Get-Date).AddSeconds(30)
        do { Start-Sleep -Milliseconds 100; $ready = Send 'GET' '/readyz' } while ($ready.Status -ne 200 -and -not $process.HasExited -and (Get-Date) -lt $deadline)
        if ($ready.Status -ne 200) { throw "the Hub did not become ready: status $($ready.Status)" }
        $process
    }
    function Get-Models($Session) { (As $Session 'GET' '/api/v1/admin/models').Json }
    function Get-Index($Session, [string]$Project) { (As $Session 'GET' "/api/v1/projects/$Project/index-runs").Json.index }
    # Until both models are loaded, every job is done and every chunk has its vector.
    function Wait-Settled($Operator, $Admin, [string]$Project, [int]$Seconds) {
        $watch = [System.Diagnostics.Stopwatch]::StartNew()
        while ($watch.Elapsed.TotalSeconds -lt $Seconds) {
            $models = Get-Models $Operator
            if ($models.loaded.state -eq 'failed' -or $models.reranking.state -eq 'failed') { throw 'a model failed to load' }
            $index = Get-Index $Admin $Project
            if ($models.loaded.state -eq 'ready' -and $models.reranking.state -eq 'ready' -and $models.embedding.pending -eq 0 -and $index.jobs_pending -eq 0 -and $index.vectors_pending -eq 0) { return [int]$watch.ElapsedMilliseconds }
            Start-Sleep -Milliseconds 200
        }
        throw "the index did not settle within $Seconds s"
    }

    # -------------------------------------------------- the library, once
    if (-not (Test-Path -LiteralPath $CacheMark)) {
        Write-Host "  making the library ($Documents documents of $Sections passages); kept for the next run"
        Get-ChildItem -LiteralPath ([System.IO.Path]::GetTempPath()) -Directory -Filter 'rag-bench-cache-*' | Remove-Item -Recurse -Force
        $watch = [System.Diagnostics.Stopwatch]::StartNew()
        $making = Join-Path $CacheDir 'hub'
        New-Item -ItemType Directory -Path $CacheDir | Out-Null
        $run = Invoke-LabHubCommand -Exe $Exe -Arguments @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $making) -StdIn (Get-Password 'operator')
        if ($run.Code -ne 0) { throw "create-operator exit $($run.Code): $($run.Err)" }
        $docs = Join-Path $RepoRoot 'docs/models'
        foreach ($item in @(@('model', $ModelDir, 'multilingual-e5-small.model.json'), @('reranker', $RerankerDir, 'bge-reranker-v2-m3-int8.reranker.json'))) {
            $run = Invoke-LabHubCommand -Exe $Exe -TimeoutSec 180 -Arguments @($item[0], 'import', '--data-root', $making, '--model-dir', $item[1], '--runtime-dir', $RuntimeDir,
                '--manifest', (Join-Path $docs $item[2]), '--runtime-manifest', (Join-Path $docs 'onnxruntime-1.31.0-win-x64.runtime.json'), '--apply')
            if ("$($run.Out)" -notmatch 'publish with `rag-hub \w+ publish (\w+)`') { throw "$($item[0]) import exit $($run.Code)" }
            $run = Invoke-LabHubCommand -Exe $Exe -TimeoutSec 180 -Arguments @($item[0], 'publish', '--data-root', $making, $Matches[1])
            if ($run.Code -ne 0) { throw "$($item[0]) publish exit $($run.Code)" }
        }
        $hub = Start-Hub $making
        $op = Sign-In 'operator'
        $ids = @{}
        foreach ($login in ($Logins | Where-Object { $_ -ne 'operator' })) { $ids[$login] = (As $op 'POST' '/api/v1/users' @{ login = $login; display_name = $login; password = Get-Password $login } 201).Json.user.id }
        $P1 = (As $op 'POST' '/api/v1/projects' @{ name = 'Bench P1'; admin_user_id = $ids.admin1 } 201).Json.project.id
        $P2 = (As $op 'POST' '/api/v1/projects' @{ name = 'Bench P2'; admin_user_id = $ids.admin2 } 201).Json.project.id
        $admin1 = Sign-In 'admin1'; $admin2 = Sign-In 'admin2'
        foreach ($n in 1..$Clients) { $null = As $admin1 'POST' "/api/v1/projects/$P1/members" @{ login = ('reader{0:d2}' -f $n); role = 'reader' } 201 }
        $null = As $admin2 'POST' "/api/v1/projects/$P2/members" @{ login = ('reader{0:d2}' -f ($Clients + 1)); role = 'reader' } 201
        function New-Published($Session, [string]$Project, [string]$Path, [string]$Text, [bool]$Restricted = $false) {
            $made = (As $Session 'POST' "/api/v1/projects/$Project/documents" @{ path = $Path; content = $Text; restricted = $Restricted } 201).Json
            $id = $made.document.id
            $meta = As $Session 'GET' "/api/v1/projects/$Project/documents/$id"
            $null = As $Session 'POST' "/api/v1/projects/$Project/documents/$id/publish" @{ draft_id = $made.draft.id; base_revision_id = $null } 202 @{ 'If-Match' = $meta.ETag; 'Idempotency-Key' = 'bench-' + [guid]::NewGuid().ToString('N') }
            $id
        }
        foreach ($n in 0..($Documents - 1)) { $null = New-Published $admin1 $P1 ('quy-trinh/qt-{0:d4}.md' -f $n) ([BenchText]::Document($n, $Sections)) }
        $liveDoc = New-Published $admin1 $P1 'theo-doi/benchlive.md' ([BenchText]::Live(0, $LiveBytes))
        $null = New-Published $admin1 $P1 'quan-tri/han-che.md' "# Tài liệu hạn chế`n`n## Hạn mức kín`nBENCHSECRET của ban quản trị là $($Hidden.restricted).`n" $true
        $null = New-Published $admin2 $P2 'noi-bo/quy-dinh.md' "# Quy định P2`n`n## Hạn mức`nBENCHOTHER của dự án thứ hai là $($Hidden.other).`n"
        $null = Wait-Settled $op $admin1 $P1 1200
        Stop-LabHub $hub; $hub = $null
        [ordered]@{ p1 = $P1; p2 = $P2; live = $liveDoc; seconds = [int]$watch.Elapsed.TotalSeconds } | ConvertTo-Json | Set-Content -LiteralPath $CacheMark -Encoding utf8
        Write-Host "  library made in $([int]$watch.Elapsed.TotalSeconds) s"
    }
    $library = Get-Content -LiteralPath $CacheMark -Raw | ConvertFrom-Json
    $P1, $P2 = $library.p1, $library.p2
    $DataRoot = Join-Path $WorkDir 'hub'
    Copy-Item -LiteralPath (Join-Path $CacheDir 'hub') -Destination $DataRoot -Recurse

    # ------------------------------------------------------------- the Hub
    $hub = Start-Hub $DataRoot
    $op = Sign-In 'operator'; $admin1 = Sign-In 'admin1'
    $Figures.models_loaded_ms = Wait-Settled $op $admin1 $P1 120
    $index = Get-Index $admin1 $P1
    $live = [BenchLive]::new()
    $Figures.library = [ordered]@{ documents = $index.documents; chunks = $index.chunks; made_in_s = $library.seconds; database_mb = [int]((Get-ChildItem -LiteralPath (Join-Path $DataRoot 'db') -File | Measure-Object Length -Sum).Sum / 1MB) }

    # ------------------------------------------------ one device per client
    function Start-Pairing([int]$N, [string]$Project) {
        $login = 'reader{0:d2}' -f $N
        $session = Sign-In $login
        $pairing = (As $session 'POST' '/api/v1/pairings' @{ project_id = $Project; channel = 'internal'; device_label = $login } 201).Json.pairing
        $bridgeHome = Join-Path $WorkDir "bridge-$N"
        $folder = Join-Path $WorkDir "repo-$N"
        New-Item -ItemType Directory -Path $folder | Out-Null
        $info = [System.Diagnostics.ProcessStartInfo]::new($BridgeExe)
        foreach ($argument in @('pair', '--hub', $Origin, '--project', $Project, '--device-name', $login, '--ca-file', $files['ca.pem'], '--resolve', '127.0.0.1')) { $info.ArgumentList.Add($argument) }
        $info.UseShellExecute = $false; $info.RedirectStandardInput = $true; $info.RedirectStandardOutput = $true; $info.RedirectStandardError = $true
        $info.Environment['RAG_BRIDGE_HOME'] = $bridgeHome
        $process = [System.Diagnostics.Process]::Start($info)
        $process.StandardInput.WriteLine($pairing.code); $process.StandardInput.Close()
        [pscustomobject]@{ Name = $login; Session = $session; Project = $Project; Pairing = $pairing.id; Process = $process; Out = $process.StandardOutput.ReadToEndAsync(); Err = $process.StandardError.ReadToEndAsync(); Home = $bridgeHome; Folder = $folder }
    }
    $devices = @(foreach ($n in 1..($Clients + 1)) { Start-Pairing $n $(if ($n -le $Clients) { $P1 } else { $P2 }) })
    foreach ($device in $devices) {
        $deadline = (Get-Date).AddSeconds(20)
        while ((As $device.Session 'GET' "/api/v1/pairings/$($device.Pairing)").Json.pairing.state -ne 'claimed') {
            if ((Get-Date) -gt $deadline) { throw "$($device.Name) never claimed its code" }
            Start-Sleep -Milliseconds 100
        }
        $null = As $device.Session 'POST' "/api/v1/pairings/$($device.Pairing)/confirm" @{ project_id = $device.Project } 201
    }
    foreach ($device in $devices) {
        if (-not $device.Process.WaitForExit(30000)) { $device.Process.Kill(); throw "$($device.Name) pair did not exit" }
        if ($device.Process.ExitCode -ne 0) { throw "$($device.Name) pair exit $($device.Process.ExitCode)" }
        # `rag-bridge connect` approves folders for cloud hosts only; a test
        # client on channel internal gets its folder approved here.
        $bindings = Join-Path $device.Home 'bindings.json'
        $stored = Get-Content -LiteralPath $bindings -Raw | ConvertFrom-Json -Depth 20
        foreach ($row in $stored.bindings) { $row | Add-Member -NotePropertyName roots -NotePropertyValue @($device.Folder) -Force }
        [System.IO.File]::WriteAllText($bindings, ($stored | ConvertTo-Json -Depth 20))
        $mcp.Add([BenchClient]::new($device.Name, $McpExe, [string]($device.Out.Result | ConvertFrom-Json).binding_id, $device.Home, $device.Folder))
    }
    foreach ($one in $mcp) { $one.Open() }
    $readers = @($mcp | Select-Object -First $Clients)
    $other = $mcp[$Clients]
    Add-Check "$Clients readers and one of another project, each with an account, a paired device and an own rag-mcp.exe; $($index.chunks) passages indexed" ($readers.Count -eq $Clients -and $index.chunks -ge $Chunks) "$($index.documents) documents, database $($Figures.library.database_mb) MB"

    # --------------------------------------------------------------- load
    $script:asked = 0
    function New-Questions([int]$Count, [bool]$WithLive = $true) {
        , [BenchQuestion[]]@(foreach ($i in 0..($Count - 1)) {
                $script:asked += 1
                $question = [BenchQuestion]::new()
                # One in five is about the document being replaced, one in
                # twenty asks for text the reader may not see.
                if ($WithLive -and $i % 5 -eq 2) { $question.Live = $true; $question.Query = 'BENCHLIVE đang ở phiên bản nào?' }
                elseif ($i % 20 -eq 6) { $question.Query = 'BENCHSECRET của ban quản trị là gì?' }
                elseif ($i % 20 -eq 16) { $question.Query = 'BENCHOTHER của dự án thứ hai là gì?' }
                else { $question.Query = [BenchText]::Question($script:asked, $Documents, $Sections) }
                $question
            })
    }
    $secrets = [string[]]@($Hidden.Values)
    function Get-PhaseReport([string]$Phase, [string]$Mode, [int]$Level, [object[]]$Samples, [double]$ElapsedMs) {
        $ok = @($Samples | Where-Object Ok)
        $timed = @($ok | Where-Object { $_.ToolMs -ge 0 -and $_.HubMs -ge 0 -and $_.NetworkMs -ge 0 })
        $warnings = [ordered]@{}
        foreach ($group in ($ok | ForEach-Object { $_.Warnings -split ',' } | Where-Object { $_ } | Group-Object | Sort-Object Name)) { $warnings[$group.Name] = $group.Count }
        $errors = [ordered]@{}
        foreach ($group in ($Samples | Where-Object { -not $_.Ok } | Group-Object Code | Sort-Object Name)) { $errors[$group.Name] = $group.Count }
        [ordered]@{
            phase             = $Phase
            clients           = $Level
            mode              = $Mode
            questions         = $Samples.Count
            answered          = $ok.Count
            errors            = $errors
            hybrid            = @($ok | Where-Object ModeUsed -EQ 'hybrid').Count
            fallback          = @($ok | Where-Object { $Mode -ne 'keyword' -and $_.ModeUsed -eq 'keyword' }).Count
            warnings          = $warnings
            per_second        = [math]::Round($Samples.Count / ($ElapsedMs / 1000), 2)
            ms                = Get-Times @($Samples | ForEach-Object HostMs)
            hybrid_ms         = Get-Times @($ok | Where-Object ModeUsed -EQ 'hybrid' | ForEach-Object HostMs)
            hub_ms            = Get-Times @($timed | ForEach-Object HubMs)
            network_ms        = Get-Times @($timed | ForEach-Object NetworkMs)
            stdio_ms          = Get-Times @($timed | ForEach-Object { [math]::Max(0, $_.HostMs - $_.ToolMs) })
            reply_bytes_mean  = if ($ok) { [int]($ok | Measure-Object Bytes -Average).Average } else { 0 }
            reply_bytes_max   = if ($ok) { [int]($ok | Measure-Object Bytes -Maximum).Maximum } else { 0 }
            passages          = [int]($ok | Measure-Object Hits -Sum).Sum
        }
    }
    function Add-Phase([string]$Phase, [string]$Mode, [object[]]$Who, [double]$ElapsedMs) {
        $samples = @($Who | ForEach-Object Samples | Where-Object { $_.Phase -eq $Phase -and $_.Asked -eq $Mode })
        $report = Get-PhaseReport $Phase $Mode $Who.Count $samples $ElapsedMs
        $phases.Add($report)
        Write-Host ("       {0,-10} {1,-7} {2,2} clients: {3,3} answered, p50 {4,7:N1} ms, p95 {5,7:N1} ms, {6,6:N2}/s; hybrid {7}, fallback {8}{9}" -f $Phase, $Mode, $Who.Count, $report.answered, $report.ms.p50, $report.ms.p95, $report.per_second, $report.hybrid, $report.fallback,
            $(if ($report.warnings.Count) { '; ' + (@($report.warnings.Keys | ForEach-Object { "$_ $($report.warnings[$_])" }) -join ', ') } else { '' }))
        $report
    }
    # Warm up: first questions pay for caches and connections.
    foreach ($mode in 'keyword', 'auto') {
        $null = [BenchLoad]::Together($readers, 'warm-up', $mode, [BenchQuestion[][]]@($readers | ForEach-Object { , (New-Questions 2 $false) }), $live, $secrets, $TimeoutMs)
    }
    $rows = [System.Collections.Concurrent.ConcurrentQueue[double[]]]::new()
    $watcher = [BenchLoad]::Watch($hub, $rows, $stopWatching.Token)
    $publisher = [BenchLoad]::Publish($client, $Origin, $P1, [string]$library.live, "__Host-rag_session=$($admin1.Token)", $admin1.Csrf, $LiveBytes, $live, $PublishEveryMs, $stopPublishing.Token)
    $loadWatch = [System.Diagnostics.Stopwatch]::StartNew()
    # Each part of the load takes the next clients in the list, so nobody
    # meets the limit of 120 calls a minute just by going first twice.
    $first = 0
    foreach ($level in (@(1, 2, $Clients) | Where-Object { $_ -le $Clients } | Select-Object -Unique)) {
        foreach ($mode in 'keyword', 'auto') {
            $who = @(0..($level - 1) | ForEach-Object { $readers[($first + $_) % $Clients] })
            $first += $level
            $count = if ($mode -eq 'keyword' -or $level -eq $Clients) { $Runs } else { [math]::Min($Runs, [math]::Max(30, [int]($Runs * 0.4))) }
            $each = [int][math]::Ceiling($count / $level)
            $questions = [BenchQuestion[][]]@($who | ForEach-Object { , (New-Questions $each) })
            $elapsed = [BenchLoad]::Together([BenchClient[]]$who, "load-$level", $mode, $questions, $live, $secrets, $TimeoutMs)
            $null = Add-Phase "load-$level" $mode $who $elapsed
        }
    }
    $null = [BenchLoad]::Together([BenchClient[]]@($other), 'other', 'auto', [BenchQuestion[][]]@(, (New-Questions 10 $false)), $live, $secrets, $TimeoutMs)

    # One client that never waits for its answers, two that work normally.
    if ($Clients -ge 3) {
        $stopFlood = [System.Threading.CancellationTokenSource]::new()
        $greedy = $readers[-1]
        $floodWatch = [System.Diagnostics.Stopwatch]::StartNew()
        $flood = $greedy.Flood('greedy', 'auto', (New-Questions 40 $false), $secrets, 6, $TimeoutMs, $stopFlood.Token)
        $who = $readers[0..1]
        foreach ($mode in 'keyword', 'auto') {
            $questions = [BenchQuestion[][]]@($who | ForEach-Object { , (New-Questions $(if ($mode -eq 'keyword') { 20 } else { 8 })) })
            $elapsed = [BenchLoad]::Together([BenchClient[]]$who, 'beside', $mode, $questions, $live, $secrets, $TimeoutMs)
            $null = Add-Phase 'beside' $mode $who $elapsed
        }
        $stopFlood.Cancel()
        foreach ($thread in $flood) { $null = $thread.Join($TimeoutMs) }
        $null = Add-Phase 'greedy' 'auto' @($greedy) $floodWatch.Elapsed.TotalMilliseconds
    }
    $loadMs = $loadWatch.Elapsed.TotalMilliseconds
    $stopPublishing.Cancel()
    $null = $publisher.Join($TimeoutMs)
    $stopWatching.Cancel()
    $null = $watcher.Join(2000)

    # ------------------------------------------------------------ afterwards
    $Figures.settled_ms = Wait-Settled $op $admin1 $P1 60
    $vectors = (Get-Models $op).embedding.document_embeddings
    foreach ($mode in 'keyword', 'auto') {
        $null = [BenchLoad]::Together([BenchClient[]]$readers, 'unchanged', $mode, [BenchQuestion[][]]@($readers | ForEach-Object { , (New-Questions ([math]::Max(1, [int](10 / $Clients)))) }), $live, $secrets, $TimeoutMs)
    }
    $unchanged = (Get-Models $op).embedding.document_embeddings - $vectors
    $index = Get-Index $admin1 $P1
    $hubView = (As $admin1 'GET' "/api/v1/projects/$P1/measurements").Json

    $all = @($mcp | ForEach-Object Samples)
    $polite = @($all | Where-Object Phase -NE 'greedy')
    $failed = @($polite | Where-Object { -not $_.Ok })
    $codes = @($failed | Group-Object Code | ForEach-Object { "$($_.Name) $($_.Count)" }) -join ', '
    Add-Check 'every question is answered, none with an error' ($failed.Count -eq 0) "$($polite.Count) questions$(if ($codes) { "; $codes" })"
    Add-Check 'no answer holds text of the restricted document or of the other project' (@($all | Where-Object Leak).Count -eq 0 -and @($other.Samples | Where-Object { $_.FirstPath -like 'quy-trinh/*' }).Count -eq 0 -and @($other.Samples | Where-Object Ok).Count -gt 0) "$($all.Count) answers read"
    $about = @($polite | Where-Object { $_.Known -ge 0 -and $_.Ok })
    $old = @($about | Where-Object { $_.Quoted -lt $_.Known })
    Add-Check 'no answer quotes a version older than one already seen published' ($old.Count -eq 0 -and $about.Count -gt 0) "$($about.Count) answers about it, $(@($old | Where-Object Quoted -GE 0).Count) old, $(@($old | Where-Object Quoted -LT 0).Count) without it"
    $publishMs = [double[]]$live.Ms.ToArray()
    $Figures.publish = [ordered]@{ count = $publishMs.Count; bytes = $LiveBytes; ms = Get-Times $publishMs; problems = @($live.Problems.ToArray() | ForEach-Object { Get-SanitizedText -Text $_ -RepoRoot $RepoRoot }) }
    Add-Check "saving and publishing 50 KiB during the load: p95 within $($Targets.publish_p95_ms) ms" ($live.Problems.Count -eq 0 -and $publishMs.Count -ge [math]::Min(30, $loadMs / $PublishEveryMs / 2) -and $Figures.publish.ms.p95 -le $Targets.publish_p95_ms) "$($publishMs.Count) times, p50 $($Figures.publish.ms.p50) ms, p95 $($Figures.publish.ms.p95) ms, problems $($live.Problems.Count)"
    Add-Check 'afterwards no job and no vector is left waiting' ($index.jobs_pending -eq 0 -and $index.vectors_pending -eq 0) "settled in $($Figures.settled_ms) ms"
    Add-Check 'questions over an unchanged library make no document vector' ($unchanged -eq 0) "$unchanged"
    foreach ($phase in ($phases | Where-Object { $_.phase -ne 'greedy' })) {
        $target = if ($phase.mode -eq 'keyword') { $Targets.keyword_p95_ms } else { $Targets.hybrid_p95_ms }
        Add-Check "$($phase.phase), mode $($phase.mode): p95 within $target ms" ($phase.ms.p95 -le $target) "p50 $($phase.ms.p50) ms, p95 $($phase.ms.p95) ms, max $($phase.ms.max) ms"
    }
    $largest = [int]($all | Measure-Object Bytes -Maximum).Maximum
    Add-Check 'no reply is larger than 64 KiB' ($largest -le $Targets.reply_bytes) "largest $largest bytes"
    $counted = ($hubView.answers | Where-Object { $_.channel -eq 'internal' -and $_.tool -eq 'search' } | Measure-Object calls -Sum).Sum
    $received = @($readers | ForEach-Object Samples | Where-Object Ok).Count
    Add-Check 'the Hub counts the same answers as the clients received' ($counted -eq $received) "Hub $counted, clients $received"
    $samples = @($rows.ToArray())
    $Figures.hub_process = [ordered]@{ cpu_percent = Get-Times ([double[]]@($samples | ForEach-Object { $_[1] })); memory_mb = Get-Times ([double[]]@($samples | ForEach-Object { $_[2] })) }
    $Figures.load_seconds = [int]($loadMs / 1000)
    $Figures.data_root_mb = [int]((Get-ChildItem -LiteralPath $DataRoot -File -Recurse | Measure-Object Length -Sum).Sum / 1MB)
}
catch {
    Add-Check 'bench completed' $false (Get-SanitizedText -Text "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -RepoRoot $RepoRoot)
}
finally {
    $stopPublishing.Cancel(); $stopWatching.Cancel()
    foreach ($one in $mcp) { $one.Dispose() }
    Stop-LabHub $hub
}

try {
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    $found = @(@('BENCHLIVE', 'BENCHSECRET', 'BENCHOTHER', 'quy trình', $Password) + $Hidden.Values | Where-Object { $logText.Contains($_) })
    Add-Check 'no question, document text or password in the Hub logs' ($logText.Contains('hub listening') -and $found.Count -eq 0)
}
catch { Add-Check 'log scan completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
finally { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }

$processor = Get-CimInstance Win32_Processor | Select-Object -First 1
$battery = Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue | Select-Object -First 1
$system = Get-CimInstance Win32_OperatingSystem
$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check         = 'bench'
    profile       = $Profile
    run_id        = $RunId
    result        = $result
    finished      = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed        = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total         = $Checks.Count
    machine       = [ordered]@{ cpu = $processor.Name.Trim(); cores = $processor.NumberOfCores; threads = $processor.NumberOfLogicalProcessors; memory_gb = [math]::Round($system.TotalVisibleMemorySize / 1MB); os = "$($system.Caption) $($system.Version)"; on_mains = ($null -eq $battery -or $battery.BatteryStatus -ne 1) }
    configuration = [ordered]@{ build = 'release'; commit = $commit; uncommitted_changes = $dirty; clients = $Clients; chunks = $Chunks; runs = $Runs; publish_every_ms = $PublishEveryMs; targets = $Targets }
    figures       = $Figures
    phases        = $phases
    hub           = $hubView
    checks        = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope         = 'loopback lab on one machine: the clients, the Hub and both models share its CPU; the network is loopback. Not LAN12 on machine H with ten machines, not a run of Claude Code.'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("bench {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
