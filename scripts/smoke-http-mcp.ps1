#Requires -Version 7.2
<#
.SYNOPSIS
L09 end-to-end check: MCP over HTTPS with OAuth against the real rag-hub.exe,
next to the bridge over stdio, on one machine.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-http-mcp.ps1 -Profile lab

Runs the real rag-hub.exe (lan profile, loopback only, lab CA made in a
temporary folder, nothing installed in a certificate store, firewall not
touched) with --oauth-issuer, --oauth-ca and --oauth-client, and:

- a maintained OpenID provider as the identity provider (the npm library
  oidc-provider in scripts/lab-mcp, HTTPS on loopback, everything in memory);
- one test client per person built on the official MCP client SDK for
  TypeScript, which is not the library the Hub uses. It discovers the
  provider from the Hub's challenge and signs in with PKCE on the
  provider's own pages;
- the same client over stdio on the real rag-mcp.exe, paired with
  rag-bridge.exe.

Checked: exactly the same three tools on both transports; the same excerpt,
revision and chunk; v1, a draft nobody sees, v2 in the same connection; two
people and two projects kept apart; a document kept internal_only; a token
for another project; revoking, renewing and signing out; the provider going
away; and that no token, password or document text reaches logs or database.

-Profile lab is the only profile. ChatGPT, a tunnel, the organisation's own
identity provider and a second machine are NOT part of this check: see
docs/uat/chatgpt.md. Passing here does not say that ChatGPT works.

Needs the packages of scripts/lab-mcp (npm ci --ignore-scripts runs when
they are missing; that is the only network use).

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L09-smoke/<run>/result.json (filtered paths).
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
. (Join-Path $PSScriptRoot 'lib/LabHub.ps1')

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("smoke-http-mcp: $Message")
    exit 2
}

if (-not $IsWindows) { Exit-Usage 'this smoke needs Windows (DPAPI)' }
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L09-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null
Add-Type -AssemblyName System.Security.Cryptography.ProtectedData

$HostName = '127.0.0.1'
$Redirect = 'https://client.lab.test/callback'
$ChatGpt = 'lab-chatgpt'
$Claude = 'lab-claude'
$Text24 = "# Đối soát`n`n## Nội bộ`nALPHA731 được xử lý sau 24 giờ.`n"
$Text48 = $Text24.Replace('24 giờ', '48 giờ')
$Text72 = $Text24.Replace('24 giờ', '72 giờ')
$TextInternal = "# Nội bộ`n`n## Hạn mức`nINTERNAL725 chỉ dùng nội bộ, hạn 5 ngày.`n"
$TextP2 = "# Đối soát`n`n## Liên ngân hàng`nBRAVO942 được xử lý sau 10 phút.`n"
$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'http smoke passphrase no 01'
    admin1   = 'http smoke passphrase no 02'
    admin2   = 'http smoke passphrase no 03'
    readerb  = 'http smoke passphrase no 04'
    readerc  = 'http smoke passphrase no 05'
}
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }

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
$node = Get-Command node -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $node) { Exit-Usage 'node not found' }
$LabDir = Join-Path $PSScriptRoot 'lab-mcp'
if (-not (Test-Path -LiteralPath (Join-Path $LabDir 'node_modules/oidc-provider/package.json'))) {
    & npm.cmd --prefix $LabDir ci --ignore-scripts --no-fund --no-audit 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'npm.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'the lab packages could not be installed (npm ci in scripts/lab-mcp)' }
}
Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build -p rag-hub -p rag-bridge -p rag-mcp --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage "cargo build failed (see $(Join-Path $RunDir 'build.log'))" }
}
finally { Pop-Location }
$Exe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-hub.exe'))
$BridgeExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-bridge.exe'))
$McpExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-mcp.exe'))
foreach ($binary in $Exe, $BridgeExe, $McpExe) {
    if (-not (Test-Path -LiteralPath $binary)) { Exit-Usage "$([System.IO.Path]::GetFileName($binary)) not found after build" }
}

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-http-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$WorkDir = (Get-Item -LiteralPath $WorkDir).FullName
$hub = $null
$idp = $null
$Sessions = [System.Collections.Generic.List[object]]::new()
$logs = [System.Collections.Generic.List[string]]::new()
$bridgeOutput = [System.Collections.Generic.List[string]]::new()
$versions = [ordered]@{}
try {
    Write-Host "smoke-http-mcp -Profile $Profile · run $RunId"
    $ca = New-LabCa 'RAG Studio HTTP MCP smoke CA'
    $leaf = New-LabLeaf $ca $HostName
    $idpLeaf = New-LabLeaf $ca $HostName
    $files = @{}
    foreach ($item in @(@('ca.pem', $ca.ExportCertificatePem()), @('server.pem', $leaf.CertPem), @('server.key', $leaf.KeyPem), @('idp.pem', $idpLeaf.CertPem), @('idp.key', $idpLeaf.KeyPem))) {
        $path = Join-Path $WorkDir $item[0]
        Set-Content -LiteralPath $path -Value $item[1] -Encoding ascii -NoNewline
        $files[$item[0]] = $path
    }

    function Start-Child([string]$Program, [string[]]$Arguments, [hashtable]$Environment = @{}, [string]$Directory = $WorkDir) {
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
        foreach ($key in $Environment.Keys) { $info.Environment[$key] = [string]$Environment[$key] }
        [System.Diagnostics.Process]::Start($info)
    }

    # ------------------------------------------------------------- provider
    $IdpPort = Get-FreeLoopbackPort
    $Issuer = "https://${HostName}:$IdpPort"
    function Start-Idp {
        $process = Start-Child $node.Source @((Join-Path $LabDir 'idp.mjs'), "$IdpPort", $files['idp.pem'], $files['idp.key'], $Redirect, $ChatGpt, $Claude)
        $null = $process.StandardError.ReadToEndAsync()
        $line = $process.StandardOutput.ReadLineAsync()
        if (-not $line.Wait(30000) -or $line.Result -ne "ready $Issuer") { throw 'the identity provider did not start' }
        return $process
    }
    $idp = Start-Idp
    $versions['oidc-provider'] = (Get-Content -LiteralPath (Join-Path $LabDir 'node_modules/oidc-provider/package.json') -Raw | ConvertFrom-Json).version
    $versions['@modelcontextprotocol/sdk'] = (Get-Content -LiteralPath (Join-Path $LabDir 'node_modules/@modelcontextprotocol/sdk/package.json') -Raw | ConvertFrom-Json).version

    # ------------------------------------------------------------------ Hub
    $Port = Get-FreeLoopbackPort
    $Origin = "https://${HostName}:$Port"
    $DataRoot = Join-Path $WorkDir 'hub'
    $HubArgs = @('run', '--profile', 'lan', '--bind', "127.0.0.1:$Port", '--public-origin', $Origin, '--allow-subnet', '127.0.0.0/8',
        '--tls-cert', $files['server.pem'], '--tls-key', $files['server.key'], '--tls-ca', $files['ca.pem'], '--data-root', $DataRoot,
        '--oauth-issuer', $Issuer, '--oauth-ca', $files['ca.pem'], '--oauth-client', "chatgpt=$ChatGpt", '--oauth-client', "claude_cloud=$Claude")
    $run = Invoke-LabHubCommand -Exe $Exe -Arguments @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) -StdIn $Passwords.operator
    if ($run.Code -ne 0) { throw "create-operator exit $($run.Code)" }

    $client = [LabHttp]::Create($ca.RawData, $Port)
    function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}) {
        $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
        foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
        [LabHttp]::Send($client, $Method, "$Origin$Path", $Body, $dict)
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
            Start-Sleep -Milliseconds 200
            $ready = Send 'GET' '/readyz'
        } while ($ready.Status -ne 200 -and -not $process.HasExited -and (Get-Date) -lt $deadline)
        if ($ready.Status -ne 200) { throw "Hub (run $hubRuns) did not become ready: status $($ready.Status)" }
        return $process
    }
    $hub = Start-Hub

    # ---------------------------------------------------------- REST setup
    function Sign-In([string]$Login) {
        $body = @{ login = $Login; password = $Passwords[$Login] } | ConvertTo-Json -Compress
        $reply = Send 'POST' '/api/v1/auth/login' $body @{ Origin = $Origin }
        $cookie = $reply.SetCookies | Where-Object { $_ -like '__Host-rag_session=*' } | Select-Object -First 1
        if (-not $cookie) { throw "REST sign-in failed for $Login (status $($reply.Status))" }
        $token = ($cookie -split ';')[0].Substring('__Host-rag_session='.Length)
        $csrf = ($reply.Body | ConvertFrom-Json).csrf_token
        $Secrets.Add($token); $Secrets.Add($csrf)
        [pscustomobject]@{ Token = $token; Csrf = $csrf }
    }
    function As($Session, [string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Extra = @{}) {
        $headers = @{ Cookie = "__Host-rag_session=$($Session.Token)" }
        if ($Method -ne 'GET') { $headers.Origin = $Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
        foreach ($key in $Extra.Keys) { $headers[$key] = $Extra[$key] }
        Send $Method $Path $Body $headers
    }
    function Expect([int]$Status, $Reply, [string]$What) {
        if ($Reply.Status -ne $Status) { throw "${What}: HTTP $($Reply.Status), expected $Status" }
        if ($Reply.Body) { $Reply.Body | ConvertFrom-Json -Depth 20 }
    }
    function To-Json($Value) { $Value | ConvertTo-Json -Compress -Depth 10 }
    function Publish-Rest($Session, [string]$Project, [string]$DocId, [string]$DraftId) {
        $meta = As $Session 'GET' "/api/v1/projects/$Project/documents/$DocId"
        $base = ($meta.Body | ConvertFrom-Json).document.head
        $body = To-Json @{ draft_id = $DraftId; base_revision_id = $(if ($base) { $base.revision_id } else { $null }) }
        $key = 'smoke-http-' + [guid]::NewGuid().ToString('N')
        $sent = Expect 202 (As $Session 'POST' "/api/v1/projects/$Project/documents/$DocId/publish" $body @{ 'If-Match' = $meta.Headers['ETag']; 'Idempotency-Key' = $key }) 'publish'
        $deadline = (Get-Date).AddSeconds(20)
        do {
            $job = ((As $Session 'GET' "/api/v1/projects/$Project/jobs/$($sent.job.id)").Body | ConvertFrom-Json).job
            if ($job.state -eq 'published') { return }
            if ($job.state -notin 'queued', 'indexing', 'validating') { throw "job ended as $($job.state)" }
            Start-Sleep -Milliseconds 50
        } while ((Get-Date) -lt $deadline)
        throw 'job still pending'
    }
    function New-Published($Session, [string]$Project, [string]$Path, [string]$Text) {
        $made = Expect 201 (As $Session 'POST' "/api/v1/projects/$Project/documents" (To-Json @{ path = $Path; content = $Text })) 'create document'
        Publish-Rest $Session $Project $made.document.id $made.draft.id
        $made.document.id
    }
    function New-Draft($Session, [string]$Project, [string]$DocId, [string]$Text) {
        (Expect 201 (As $Session 'POST' "/api/v1/projects/$Project/documents/$DocId/drafts" (To-Json @{ content = $Text })) 'draft').draft.id
    }

    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'admin2', 'readerb', 'readerc') {
        $ids[$login] = (Expect 201 (As $op 'POST' '/api/v1/users' (To-Json @{ login = $login; display_name = $login; password = $Passwords[$login] })) "account $login").user.id
    }
    $P = @{}
    foreach ($pair in @(@('P1', 'admin1'), @('P2', 'admin2'))) {
        $P[$pair[0]] = (Expect 201 (As $op 'POST' '/api/v1/projects' (To-Json @{ name = "HTTP smoke $($pair[0])"; admin_user_id = $ids[$pair[1]] })) 'project').project.id
    }
    $admin1 = Sign-In 'admin1'
    $admin2 = Sign-In 'admin2'
    foreach ($member in @(@($admin1, 'P1', 'readerb'), @($admin2, 'P2', 'readerc'))) {
        $null = Expect 201 (As $member[0] 'POST' "/api/v1/projects/$($P[$member[1]])/members" (To-Json @{ login = $member[2]; role = 'reader' })) 'member'
    }
    $doc1 = New-Published $admin1 $P.P1 'nghiep-vu/doi-soat.md' $Text24
    $null = New-Published $admin1 $P.P1 'nghiep-vu/noi-bo.md' $TextInternal
    $doc2 = New-Published $admin2 $P.P2 'nghiep-vu/doi-soat.md' $TextP2
    $open = To-Json @{ channels = @('chatgpt', 'claude_cloud') }
    foreach ($step in @(@($admin1, "/api/v1/projects/$($P.P1)/channels"), @($admin2, "/api/v1/projects/$($P.P2)/channels"),
            @($admin1, "/api/v1/projects/$($P.P1)/documents/$doc1/channels"), @($admin2, "/api/v1/projects/$($P.P2)/documents/$doc2/channels"))) {
        $null = Expect 200 (As $step[0] 'PUT' $step[1] $open) 'channels'
    }
    foreach ($link in @(@('readerb', 'idp-b'), @('readerc', 'idp-c'))) {
        $null = Expect 200 (As $op 'PUT' "/api/v1/users/$($ids[$link[0]])/identity" (To-Json @{ subject = $link[1] })) 'identity'
    }
    $b = Sign-In 'readerb'
    $c = Sign-In 'readerc'
    function Allow($Session, [string]$Project, [string]$ClientId) {
        (Expect 201 (As $Session 'POST' "/api/v1/projects/$Project/mcp-clients" (To-Json @{ client = $ClientId })) 'allow client').binding.id
    }
    Add-Check 'setup through REST: P1 (reader B) and P2 (reader C), cloud channels opened and shared per document, noi-bo.md kept internal_only, both readers linked to a person at the provider' $true

    # ------------------------------------------------------------- sessions
    function New-Session([string]$Name) {
        $process = Start-Child $node.Source @((Join-Path $LabDir 'session.mjs')) @{ NODE_EXTRA_CA_CERTS = $files['ca.pem'] }
        $null = $process.StandardError.ReadToEndAsync()
        $session = [pscustomobject]@{ Name = $Name; Process = $process }
        $Sessions.Add($session)
        $session
    }
    function Ask($Session, [hashtable]$Command, [int]$TimeoutSec = 60) {
        $Session.Process.StandardInput.WriteLine((To-Json $Command))
        $Session.Process.StandardInput.Flush()
        $line = $Session.Process.StandardOutput.ReadLineAsync()
        if (-not $line.Wait($TimeoutSec * 1000) -or $null -eq $line.Result) { throw "session $($Session.Name) did not answer $($Command.op)" }
        $line.Result | ConvertFrom-Json -Depth 30
    }
    function Connect($Session, [string]$Project, [string]$ClientId, [string]$Login) {
        $reply = Ask $Session @{ op = 'connect'; url = "$Origin/mcp/projects/$Project"; client_id = $ClientId; redirect = $Redirect; login = $Login }
        if ($reply.ok) { $null = Save-Tokens $Session }
        $reply
    }
    function Save-Tokens($Session) {
        $tokens = Ask $Session @{ op = 'token' }
        $Secrets.Add($tokens.access); $Secrets.Add($tokens.refresh)
        $tokens
    }
    # A tool call: the tool's own JSON, or $null when the call itself failed.
    function Call($Session, [string]$Tool, [hashtable]$Arguments = @{}) {
        $reply = Ask $Session @{ op = 'call'; tool = $Tool; args = $Arguments }
        [pscustomobject]@{
            Ok      = $reply.ok -and -not $reply.error
            Failure = if ($reply.ok) { $null } else { $reply.failure }
            Text    = if ($reply.ok) { $reply.text } else { '' }
            Json    = if ($reply.ok) { $reply.text | ConvertFrom-Json -Depth 30 } else { $null }
        }
    }
    function Get-Excerpt($Found) { if ($Found.Ok -and @($Found.Json.hits).Count) { $Found.Json.hits[0].excerpt } else { '' } }

    # Before anyone allowed anything: signed in at the provider is not enough.
    $sessionB = New-Session 'B-http'
    $early = Connect $sessionB $P.P1 $ChatGpt 'idp-b'
    Add-Check 'B signs in at the provider but has not allowed the client in RAG Studio: refused' (-not $early.ok -and $early.failure -match 'client_not_allowed') "$([regex]::Match("$(Get-Field $early 'failure')", '"code":"(\w+)"').Groups[1].Value)"

    $bindingB = Allow $b $P.P1 $ChatGpt
    $null = Allow $c $P.P2 $ChatGpt
    $connected = Connect $sessionB $P.P1 $ChatGpt 'idp-b'
    if (-not $connected.ok) { throw "B could not connect: $($connected.failure)" }
    $versions['protocol (HTTPS)'] = $connected.protocol
    Add-Check 'an independent MCP client finds the provider from the 401 challenge, signs B in with PKCE and connects' ($connected.server.name -eq 'rag-studio') "protocol $($connected.protocol)"

    # --------------------------------------------------------------- bridge
    $BridgeHome = Join-Path $WorkDir 'bridge-B'
    $Repo = Join-Path $WorkDir 'repo-b'
    New-Item -ItemType Directory -Path $Repo | Out-Null
    $pairing = (Expect 201 (As $b 'POST' '/api/v1/pairings' (To-Json @{ project_id = $P.P1; channel = 'claude_cloud'; device_label = 'LaptopB' })) 'pairing').pairing
    $Secrets.Add($pairing.code); $Secrets.Add($pairing.code.Replace('-', ''))
    $process = Start-Child $BridgeExe @('pair', '--hub', $Origin, '--project', $P.P1, '--device-name', 'LaptopB-PC', '--ca-file', $files['ca.pem']) @{ RAG_BRIDGE_HOME = $BridgeHome }
    $out = $process.StandardOutput.ReadToEndAsync()
    $err = $process.StandardError.ReadToEndAsync()
    $process.StandardInput.WriteLine($pairing.code)
    $process.StandardInput.Close()
    $deadline = (Get-Date).AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 100
        $state = ((As $b 'GET' "/api/v1/pairings/$($pairing.id)").Body | ConvertFrom-Json).pairing.state
    } while ($state -ne 'claimed' -and -not $process.HasExited -and (Get-Date) -lt $deadline)
    $null = Expect 201 (As $b 'POST' "/api/v1/pairings/$($pairing.id)/confirm" (To-Json @{ project_id = $P.P1 })) 'confirm pairing'
    if (-not $process.WaitForExit(30000)) { $process.Kill(); throw 'rag-bridge pair did not exit' }
    $process.WaitForExit()
    $bridgeOutput.Add($out.Result); $bridgeOutput.Add($err.Result)
    if ($process.ExitCode -ne 0) { throw "rag-bridge pair exit $($process.ExitCode)" }
    $device = ($out.Result | ConvertFrom-Json).binding_id
    $blob = [System.IO.File]::ReadAllBytes((Join-Path $BridgeHome "secrets/$device.dpapi"))
    $plain = [System.Security.Cryptography.ProtectedData]::Unprotect($blob, [System.Text.Encoding]::UTF8.GetBytes($device), 'CurrentUser')
    $stored = [System.Text.Encoding]::UTF8.GetString($plain) | ConvertFrom-Json
    $Secrets.Add($stored.access_token); $Secrets.Add($stored.refresh_token)
    # The folder is approved with an empty PATH, so no Claude Code CLI runs.
    $Empty = Join-Path $WorkDir 'empty'
    New-Item -ItemType Directory -Path $Empty | Out-Null
    $process = Start-Child $BridgeExe @('connect', '--binding', $device, '--dir', $Repo, '--apply') @{ RAG_BRIDGE_HOME = $BridgeHome; PATH = $Empty; USERPROFILE = $Empty }
    $out = $process.StandardOutput.ReadToEndAsync(); $err = $process.StandardError.ReadToEndAsync()
    $process.StandardInput.Close()
    if (-not $process.WaitForExit(30000)) { $process.Kill(); throw 'rag-bridge connect did not exit' }
    $process.WaitForExit()
    $bridgeOutput.Add($out.Result); $bridgeOutput.Add($err.Result)
    if ($process.ExitCode -ne 0) { throw "rag-bridge connect exit $($process.ExitCode)" }

    $sessionStdio = New-Session 'B-stdio'
    $local = Ask $sessionStdio @{ op = 'stdio'; command = $McpExe; args = @('--binding', $device); env = @{ RAG_BRIDGE_HOME = $BridgeHome; CLAUDE_PROJECT_DIR = $Repo } }
    Add-Check 'the same client connects to rag-mcp.exe over stdio, paired as another device of B' ([bool]$local.ok) "$(Get-Field $local 'failure')"

    # ------------------------------------------------------------ same tools
    $toolsHttp = Ask $sessionB @{ op = 'tools' }
    $toolsStdio = Ask $sessionStdio @{ op = 'tools' }
    $names = @($toolsHttp.tools | ForEach-Object { $_.name } | Sort-Object) -join ','
    $sameTools = (To-Json $toolsHttp.tools) -ceq (To-Json $toolsStdio.tools)
    $readOnly = @($toolsHttp.tools | Where-Object { $_.annotations.readOnlyHint -ne $true -or $_.annotations.destructiveHint -ne $false }).Count -eq 0
    Add-Check 'exactly get_chunk, index_status and search_knowledge, read-only, with the same descriptions and schemas on both transports' ($names -eq 'get_chunk,index_status,search_knowledge' -and $sameTools -and $readOnly) $names

    # --------------------------------------------------- v1, draft, v2 (LAN04-06)
    $question = @{ query = 'ALPHA731 xử lý sau bao lâu' }
    $v1 = Call $sessionB 'search_knowledge' $question
    $v1Stdio = Call $sessionStdio 'search_knowledge' $question
    Add-Check 'v1 over HTTPS and over stdio: byte for byte the same reply (project, snapshot, revision, lines, excerpt, source)' ((Get-Excerpt $v1).Contains('24 giờ') -and $v1.Text -ceq $v1Stdio.Text) "$([System.Text.Encoding]::UTF8.GetByteCount($v1.Text)) bytes"
    $hit = $v1.Json.hits[0]
    $chunkArgs = @{ chunk_id = $hit.chunk_id; snapshot = $v1.Json.snapshot }
    $chunk = Call $sessionB 'get_chunk' $chunkArgs
    $chunkStdio = Call $sessionStdio 'get_chunk' $chunkArgs
    Add-Check 'get_chunk gives the same chunk on both' ($chunk.Ok -and $chunk.Text -ceq $chunkStdio.Text -and $chunk.Json.text.Contains('24 giờ'))

    $draft = New-Draft $admin1 $P.P1 $doc1 $Text48
    $during = Call $sessionB 'search_knowledge' $question
    Add-Check 'a draft of v2 changes nothing for B (LAN04)' ($during.Text -ceq $v1.Text)
    Publish-Rest $admin1 $P.P1 $doc1 $draft
    $v2 = Call $sessionB 'search_knowledge' $question
    $v2Stdio = Call $sessionStdio 'search_knowledge' $question
    $fresh = (Get-Excerpt $v2).Contains('48 giờ') -and -not $v2.Text.Contains('24 giờ') -and $v2.Json.hits[0].revision -ne $hit.revision -and $v2.Json.snapshot -ne $v1.Json.snapshot
    Add-Check 'after A publishes v2 the open connection reads 48 giờ with a new revision, on both transports (LAN05, LAN06)' ($fresh -and $v2.Text -ceq $v2Stdio.Text)
    $stale = Call $sessionB 'get_chunk' $chunkArgs
    Add-Check 'the chunk of v1 is refused as stale_snapshot, not served from before' (-not $stale.Ok -and $stale.Json.error.code -eq 'stale_snapshot')

    # ------------------------------------------------- apart: people, projects
    $kept = Call $sessionB 'search_knowledge' @{ query = 'INTERNAL725' }
    Add-Check 'the document kept internal_only is not found by the AI client' ($kept.Ok -and @($kept.Json.hits).Count -eq 0 -and -not $kept.Text.Contains('noi-bo.md'))
    $sessionC = New-Session 'C-http'
    $connectedC = Connect $sessionC $P.P2 $ChatGpt 'idp-c'
    $readC = Call $sessionC 'search_knowledge' @{ query = 'BRAVO942' }
    $crossC = Call $sessionC 'search_knowledge' $question
    Add-Check 'C, another person at the provider, reads P2 and nothing of P1 (LAN10)' ($connectedC.ok -and (Get-Excerpt $readC).Contains('10 phút') -and -not $crossC.Text.Contains('ALPHA731 được'))
    $intruder = New-Session 'C-at-P1'
    $refusedC = Connect $intruder $P.P1 $ChatGpt 'idp-c'
    Add-Check 'C signs in for P1 with a token made for P1: refused by the Hub, whatever the provider granted' (-not $refusedC.ok -and $refusedC.failure -match 'client_not_allowed')

    $mcpHeaders = @{ Accept = 'application/json, text/event-stream' }
    $listBody = To-Json @{ jsonrpc = '2.0'; id = 1; method = 'tools/list' }
    function Post-Mcp([string]$Project, [string]$Token, [hashtable]$Extra = @{}) {
        $headers = $mcpHeaders.Clone()
        if ($Token) { $headers.Authorization = "Bearer $Token" }
        foreach ($key in $Extra.Keys) { $headers[$key] = $Extra[$key] }
        Send 'POST' "/mcp/projects/$Project" $listBody $headers
    }
    function Get-Code($Reply) { if ($Reply.Status -ge 400 -and $Reply.Body) { "$($Reply.Status) $(($Reply.Body | ConvertFrom-Json).error.code)" } else { "$($Reply.Status)" } }
    $tokenB = (Save-Tokens $sessionB).access
    $matrix = [ordered]@{
        'token of B at P1'                = @((Get-Code (Post-Mcp $P.P1 $tokenB)), '200')
        'token of B for P1 at P2'         = @((Get-Code (Post-Mcp $P.P2 $tokenB)), '401 wrong_audience')
        'no token'                        = @((Get-Code (Post-Mcp $P.P1 '')), '401 access_token_required')
        'Web session of B'                = @((Get-Code (Post-Mcp $P.P1 '' @{ Cookie = "__Host-rag_session=$($b.Token)"; Origin = $Origin; 'X-CSRF-Token' = $b.Csrf })), '401 access_token_required')
        'device credential of the bridge' = @((Get-Code (Post-Mcp $P.P1 $stored.access_token)), '401 invalid_token')
        'token and Web session'           = @((Get-Code (Post-Mcp $P.P1 $tokenB @{ Cookie = "__Host-rag_session=$($b.Token)" })), '400 ambiguous_credentials')
        'page of another origin'          = @((Get-Code (Post-Mcp $P.P1 $tokenB @{ Origin = 'https://evil.test' })), '403 origin_rejected')
        'token of B at the REST API'      = @("$((Send 'GET' "/api/v1/projects/$($P.P1)/status" $null @{ Authorization = "Bearer $tokenB" }).Status)", '401')
    }
    $wrong = @($matrix.GetEnumerator() | Where-Object { $_.Value[0] -ne $_.Value[1] } | ForEach-Object { "$($_.Key): $($_.Value[0])" })
    Add-Check "credentials: $($matrix.Count) combinations answered as expected" ($wrong.Count -eq 0) ($wrong -join '; ')

    # ------------------------------------------- revoke, renew, sign out (LAN09)
    $null = Expect 200 (As $b 'POST' "/api/v1/bindings/$bindingB/revoke" '{}') 'revoke'
    $after = Call $sessionB 'search_knowledge' $question
    $renewed = Ask $sessionB @{ op = 'refresh' }
    $tokenB = (Save-Tokens $sessionB).access
    $again = Get-Code (Post-Mcp $P.P1 $tokenB)
    $bridgeStill = Call $sessionStdio 'search_knowledge' $question
    Add-Check 'B revokes ChatGPT in RAG Studio: the next call and a renewed token are refused; the bridge of B keeps reading' ($null -eq $after.Json -and $renewed.ok -and $renewed.renewed -and $again -eq '403 client_not_allowed' -and $bridgeStill.Text -ceq $v2Stdio.Text) "renewed token: $again"
    $null = Allow $b $P.P1 $ChatGpt
    $back = Call $sessionB 'search_knowledge' $question
    $signout = Ask $sessionB @{ op = 'signout' }
    $noRenewal = Ask $sessionB @{ op = 'refresh' }
    Add-Check 'allowed again, B reads again; signed out at the provider, the client cannot renew its token' ($back.Text -ceq $v2.Text -and $signout.status -eq 200 -and -not $noRenewal.ok)

    # ---------------------------------------------------- provider goes away
    $idp.Kill(); $idp.WaitForExit()
    $draft = New-Draft $admin1 $P.P1 $doc1 $Text72
    Publish-Rest $admin1 $P.P1 $doc1 $draft
    $v3 = Call $sessionStdio 'search_knowledge' $question
    $during = Call $sessionC 'search_knowledge' @{ query = 'BRAVO942' }
    Add-Check 'provider gone: the bridge does not need it and reads v3 at once; C goes on with keys the Hub has just read' ((Get-Excerpt $v3).Contains('72 giờ') -and $during.Text -ceq $readC.Text)
    Stop-LabHub $hub
    $hub = Start-Hub
    $tokenC = (Ask $sessionC @{ op = 'token' }).access
    $down = Get-Code (Post-Mcp $P.P2 $tokenC)
    $anonymous = Get-Code (Post-Mcp $P.P2 '')
    $bridgeAfter = Call $sessionStdio 'search_knowledge' $question
    Add-Check 'Hub restarted without the provider: a good token gets 503, no token 401, nothing anonymous; the bridge reads' ($down -eq '503 identity_provider_unavailable' -and $anonymous -eq '401 access_token_required' -and $bridgeAfter.Text -ceq $v3.Text) "$down, $anonymous"

    foreach ($session in $Sessions) { $null = Ask $session @{ op = 'close' } }
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -RepoRoot $RepoRoot)
}
finally {
    foreach ($session in $Sessions) { if (-not $session.Process.HasExited) { $session.Process.Kill() } }
    if ($hub) { Stop-LabHub $hub }
    if ($idp -and -not $idp.HasExited) { $idp.Kill(); $idp.WaitForExit() }
}

try {
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    Add-Check 'Hub logs captured for both runs, each saying that MCP over HTTPS is on' (([regex]::Matches($logText, 'MCP over HTTPS is on')).Count -eq 2)
    $dbDir = Join-Path $WorkDir 'hub/db'
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $dbFiles = @(if (Test-Path -LiteralPath $dbDir) { Get-ChildItem -LiteralPath $dbDir -File })
    $dbText = ($dbFiles | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1) }) -join "`n"
    $outText = $bridgeOutput -join "`n"
    $leaks = [System.Collections.Generic.List[string]]::new()
    $searched = @($Secrets | Where-Object { $_ } | Select-Object -Unique)
    foreach ($secret in $searched) {
        if ($logText.Contains($secret)) { $leaks.Add('log') }
        if ($dbText.Contains($secret)) { $leaks.Add('database') }
        if ($secret.StartsWith('rgd_') -and $outText.Contains($secret)) { $leaks.Add('bridge output') }
    }
    Add-Check 'no access or refresh token of the provider, password, session, CSRF token, pairing code or device token in Hub logs or database files' ($dbFiles.Count -ge 1 -and $searched.Count -ge 20 -and $leaks.Count -eq 0) "$($searched.Count) values searched; found in: $(($leaks | Select-Object -Unique) -join ', ')"
    $texts = @('ALPHA731', 'BRAVO942', 'INTERNAL725', 'xử lý sau') | Where-Object { $logText.Contains($_) }
    Add-Check 'no document text and no query in Hub logs' (@($texts).Count -eq 0)
}
catch { Add-Check 'log and database scan completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
finally { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }

$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check    = 'smoke-http-mcp'
    profile  = $Profile
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    versions = $versions
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    hosts    = [ordered]@{ chatgpt = 'NOT_RUN'; claude_cloud = 'NOT_RUN'; claude_code = 'NOT_RUN (L06-T04)'; tunnel = 'NOT_RUN' }
    scope    = 'loopback lab on one machine: lan Hub and an identity provider built on the oidc-provider library, both with certificates of a lab CA in a temporary folder; no certificate store, no firewall change; a test client on the official TypeScript MCP SDK over HTTPS and over stdio with the real rag-mcp.exe. Not ChatGPT, not a tunnel, not the identity provider of an organisation, not a two-machine run.'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-http-mcp {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
Write-Host 'ChatGPT, the tunnel and a second machine are not part of this check (docs/uat/chatgpt.md).'
if ($result -ne 'PASS') { exit 1 }
exit 0
