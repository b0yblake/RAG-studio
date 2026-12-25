#Requires -Version 7.2
<#
.SYNOPSIS
L05 end-to-end check: devices paired with the real rag-bridge.exe read one
project each over lab HTTPS, with their own DPAPI-protected credential.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-device.ps1 -Profile lab

Runs the real rag-hub.exe (lan profile, loopback only, lab CA made in a
temporary folder, nothing installed in a certificate store, firewall not
touched) and the real rag-bridge.exe with throw-away bridge folders
(RAG_BRIDGE_HOME), trusting only the lab CA (--ca-file) and connecting the
lab name to 127.0.0.1 (--resolve):

- two people (B reads P1, C reads P2) and editor A (P1): four devices, two
  projects. Each pairing code goes to the bridge on stdin; the person sees
  the device name and confirms; no code in any command line or output;
- each credential is a DPAPI blob of this Windows account that opens only
  with its binding id; no token in clear in any bridge file;
- B reads status, search and the chunk of P1; C reads only P2; B's device
  cannot switch to P2;
- A publishes through the Web session, but A's device credential is refused
  on drafts, publish, withdraw, administration and source links;
- B's next read is the new revision; after a Hub restart every device reads
  again; a renewal rotates the stored credential;
- revoking B's first device stops it (exit 4) and nothing else;
- logs and database files hold no password, session, CSRF token, pairing
  code or device token; logs hold no document text.

This is a loopback lab check on one machine. It is not a two-machine run and
not a run with a real AI client (L06).

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L05-smoke/<run>/result.json (filtered paths).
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
    [Console]::Error.WriteLine("smoke-device: $Message")
    exit 2
}

if (-not $IsWindows) { Exit-Usage 'this smoke needs Windows (DPAPI)' }
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L05-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null
Add-Type -AssemblyName System.Security.Cryptography.ProtectedData

$HostName = 'rag.lab.test'
$Text24 = "# Đối soát`n`n## Nội bộ`nALPHA731 được xử lý sau 24 giờ.`n"
$Text48 = $Text24.Replace('24 giờ', '48 giờ')
$TextP2 = "# Đối soát`n`n## Liên ngân hàng`nBRAVO942 được xử lý sau 10 phút.`n"
$DpapiHeader = [byte[]](0x01, 0x00, 0x00, 0x00, 0xd0, 0x8c, 0x9d, 0xdf, 0x01, 0x15, 0xd1, 0x11, 0x8c, 0x7a, 0x00, 0xc0, 0x4f, 0xc2, 0x97, 0xeb)
$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'device smoke passphrase no 01'
    admin1   = 'device smoke passphrase no 02'
    admin2   = 'device smoke passphrase no 03'
    editora  = 'device smoke passphrase no 04'
    readerb  = 'device smoke passphrase no 05'
    readerc  = 'device smoke passphrase no 06'
}
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }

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
    & cargo build -p rag-hub -p rag-bridge --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage "cargo build failed (see $(Join-Path $RunDir 'build.log'))" }
}
finally { Pop-Location }
$Exe = Join-Path $metadata.target_directory 'debug/rag-hub.exe'
$BridgeExe = Join-Path $metadata.target_directory 'debug/rag-bridge.exe'
foreach ($binary in $Exe, $BridgeExe) {
    if (-not (Test-Path -LiteralPath $binary)) { Exit-Usage "$([System.IO.Path]::GetFileName($binary)) not found after build" }
}

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-device-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$hub = $null
$logs = [System.Collections.Generic.List[string]]::new()
$bridgeOutput = [System.Collections.Generic.List[string]]::new()
$Homes = [ordered]@{}
try {
    Write-Host "smoke-device -Profile $Profile · run $RunId"
    $ca = New-LabCa 'RAG Studio device smoke CA'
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
        '--tls-cert', $files['server.pem'], '--tls-key', $files['server.key'], '--tls-ca', $files['ca.pem'], '--data-root', $DataRoot)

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

    # ---------------------------------------------------------- REST setup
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
    function Device([string]$Token, [string]$Method, [string]$Path, [string]$Body = $null) {
        # A device request: no cookie, no Origin, the credential only in the header.
        Send $Method $Path $Body @{ Authorization = "Bearer $Token" }
    }
    function Wait-Job($Session, [string]$Project, [string]$JobId) {
        $deadline = (Get-Date).AddSeconds(20)
        do {
            $job = ((As $Session 'GET' "/api/v1/projects/$Project/jobs/$JobId").Body | ConvertFrom-Json).job
            if ($job.state -notin 'queued', 'indexing', 'validating') { return $job }
            Start-Sleep -Milliseconds 50
        } while ((Get-Date) -lt $deadline)
        throw "job $JobId still pending"
    }
    function Publish-Rest($Session, [string]$Project, [string]$DocId, [string]$DraftId) {
        $meta = As $Session 'GET' "/api/v1/projects/$Project/documents/$DocId"
        $base = ($meta.Body | ConvertFrom-Json).document.head
        $baseId = if ($base) { $base.revision_id } else { $null }
        $body = @{ draft_id = $DraftId; base_revision_id = $baseId } | ConvertTo-Json -Compress
        $key = 'smoke-device-' + [guid]::NewGuid().ToString('N')
        $reply = As $Session 'POST' "/api/v1/projects/$Project/documents/$DocId/publish" $body @{ 'If-Match' = $meta.Headers['ETag']; 'Idempotency-Key' = $key }
        if ($reply.Status -ne 202) { throw "publish refused: $($reply.Status)" }
        Wait-Job $Session $Project ($reply.Body | ConvertFrom-Json).job.id
    }
    function New-Published($Session, [string]$Project, [string]$Path, [string]$Text) {
        $reply = As $Session 'POST' "/api/v1/projects/$Project/documents" (@{ path = $Path; content = $Text } | ConvertTo-Json -Compress)
        if ($reply.Status -ne 201) { throw "create document: $($reply.Status)" }
        $created = $reply.Body | ConvertFrom-Json
        $job = Publish-Rest $Session $Project $created.document.id $created.draft.id
        [pscustomobject]@{ Id = $created.document.id; Job = $job }
    }

    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'admin2', 'editora', 'readerb', 'readerc') {
        $r = As $op 'POST' '/api/v1/users' (@{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $ids[$login] = ($r.Body | ConvertFrom-Json).user.id }
    }
    $P = @{}
    foreach ($pair in @(@('P1', 'admin1'), @('P2', 'admin2'))) {
        $r = As $op 'POST' '/api/v1/projects' (@{ name = "Device smoke $($pair[0])"; admin_user_id = $ids[$pair[1]] } | ConvertTo-Json -Compress)
        $P[$pair[0]] = if ($r.Status -eq 201) { ($r.Body | ConvertFrom-Json).project.id } else { throw "project: $($r.Status)" }
    }
    $admin1 = Sign-In 'admin1'
    $admin2 = Sign-In 'admin2'
    $added = 0
    foreach ($member in @(@($admin1, 'P1', 'editora', 'editor'), @($admin1, 'P1', 'readerb', 'reader'), @($admin2, 'P2', 'readerc', 'reader'))) {
        $r = As $member[0] 'POST' "/api/v1/projects/$($P[$member[1]])/members" (@{ login = $member[2]; role = $member[3] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $added++ }
    }
    $doc1 = New-Published $admin1 $P.P1 'nghiep-vu/doi-soat.md' $Text24
    $doc2 = New-Published $admin2 $P.P2 'nghiep-vu/doi-soat.md' $TextP2
    Add-Check 'setup through REST: P1 (admin1, editor A, reader B) and P2 (admin2, reader C), one published document each' ($ids.Count -eq 5 -and $added -eq 3 -and $doc1.Job.state -eq 'published' -and $doc2.Job.state -eq 'published') "accounts $($ids.Count), members $added"
    $a = Sign-In 'editora'
    $b = Sign-In 'readerb'
    $c = Sign-In 'readerc'

    # ------------------------------------------------------------ bridge
    function Start-Bridge([string]$BridgeHome, [string[]]$Arguments) {
        $info = [System.Diagnostics.ProcessStartInfo]::new($BridgeExe)
        foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
        $info.UseShellExecute = $false
        $info.RedirectStandardInput = $true
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        # The bridge speaks UTF-8 whatever the code page of this console.
        $info.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.Environment['RAG_BRIDGE_HOME'] = $BridgeHome
        foreach ($key in @($info.Environment.Keys | Where-Object { $_ -like 'RAG_BRIDGE_TEST_*' })) { $null = $info.Environment.Remove($key) }
        $process = [System.Diagnostics.Process]::Start($info)
        [pscustomobject]@{ Process = $process; Out = $process.StandardOutput.ReadToEndAsync(); Err = $process.StandardError.ReadToEndAsync() }
    }
    function Wait-Bridge($Started, [int]$TimeoutSec = 60) {
        if (-not $Started.Process.WaitForExit($TimeoutSec * 1000)) { $Started.Process.Kill(); throw 'rag-bridge did not exit' }
        $Started.Process.WaitForExit()
        $result = [pscustomobject]@{ Code = $Started.Process.ExitCode; Out = $Started.Out.Result; Err = $Started.Err.Result }
        $bridgeOutput.Add($result.Out); $bridgeOutput.Add($result.Err)
        $result
    }
    function Bridge([string]$Name, [string[]]$Arguments, [string]$StdIn = '') {
        $started = Start-Bridge $Homes[$Name] $Arguments
        if ($StdIn) { $started.Process.StandardInput.Write($StdIn) }
        $started.Process.StandardInput.Close()
        Wait-Bridge $started
    }
    function Read-Stored([string]$Name, [string]$BindingId, [string]$Entropy = $BindingId) {
        $blob = [System.IO.File]::ReadAllBytes((Join-Path $Homes[$Name] "secrets/$BindingId.dpapi"))
        $plain = [System.Security.Cryptography.ProtectedData]::Unprotect($blob, [System.Text.Encoding]::UTF8.GetBytes($Entropy), 'CurrentUser')
        try { $opened = [System.Text.Encoding]::UTF8.GetString($plain) | ConvertFrom-Json }
        finally { [Array]::Clear($plain, 0, $plain.Length) }
        $Secrets.Add($opened.access_token); $Secrets.Add($opened.refresh_token)
        [pscustomobject]@{ Blob = $blob; Access = $opened.access_token; Refresh = $opened.refresh_token }
    }

    $Devices = [ordered]@{}
    function Pair([string]$Name, $Session, [string]$Project, [string]$Label) {
        $Homes[$Name] = Join-Path $WorkDir "bridge-$Name"
        $issued = As $Session 'POST' '/api/v1/pairings' (@{ project_id = $Project; channel = 'internal'; device_label = $Label } | ConvertTo-Json -Compress)
        if ($issued.Status -ne 201) { throw "issue pairing for ${Name}: $($issued.Status)" }
        $pairing = ($issued.Body | ConvertFrom-Json).pairing
        $Secrets.Add($pairing.code); $Secrets.Add($pairing.code.Replace('-', ''))
        $deviceName = "$Label-PC"
        $started = Start-Bridge $Homes[$Name] @('pair', '--hub', $Origin, '--project', $Project, '--device-name', $deviceName, '--ca-file', $files['ca.pem'], '--resolve', '127.0.0.1')
        $commandLine = [string](Get-CimInstance Win32_Process -Filter "ProcessId=$($started.Process.Id)").CommandLine
        $started.Process.StandardInput.WriteLine($pairing.code)
        $started.Process.StandardInput.Close()
        $claimed = $null
        $deadline = (Get-Date).AddSeconds(20)
        do {
            Start-Sleep -Milliseconds 100
            $shown = (As $Session 'GET' "/api/v1/pairings/$($pairing.id)").Body | ConvertFrom-Json
            if ($shown.pairing.state -eq 'claimed') { $claimed = $shown.pairing }
        } while (-not $claimed -and -not $started.Process.HasExited -and (Get-Date) -lt $deadline)
        if (-not $claimed) { $done = Wait-Bridge $started 5; throw "$Name never claimed (exit $($done.Code))" }
        $confirmed = As $Session 'POST' "/api/v1/pairings/$($pairing.id)/confirm" (@{ project_id = $Project } | ConvertTo-Json -Compress)
        $done = Wait-Bridge $started 30
        $reply = if ($done.Code -eq 0) { $done.Out | ConvertFrom-Json } else { $null }
        $device = [pscustomobject]@{
            Name = $Name; Project = $Project; Code = $pairing.code; CommandLine = $commandLine; Exit = $done.Code; Out = $done.Out; Err = $done.Err
            ShownName = $claimed.device_name; ShownPeer = $claimed.claim_peer; Confirmed = $confirmed.Status; Reply = $reply
            Binding = if ($reply) { $reply.binding_id } else { '' }
        }
        $Devices[$Name] = $device
        $device
    }

    $null = Pair 'A' $a $P.P1 'LaptopA'
    $null = Pair 'B1' $b $P.P1 'LaptopB'
    $null = Pair 'B2' $b $P.P1 'DesktopB'
    $null = Pair 'C' $c $P.P2 'LaptopC'
    $paired = @($Devices.Values | Where-Object { $_.Exit -eq 0 -and $_.Confirmed -eq 201 -and $_.ShownName -eq "$($_.Reply.device_label)-PC" -and $_.Reply.project_id -eq $_.Project -and $_.Reply.channel -eq 'internal' -and $_.Reply.status -eq 'paired' })
    Add-Check 'four devices of three people on two projects paired through rag-bridge pair (code on stdin); each person saw the device name and confirmed' ($paired.Count -eq 4) "paired $($paired.Count)/4; shown peer $($Devices.B1.ShownPeer)"
    $exposed = @($Devices.Values | Where-Object { $_.CommandLine.Contains($_.Code) -or $_.CommandLine.Contains($_.Code.Replace('-', '')) -or $_.Out.Contains($_.Code) -or $_.Err.Contains($_.Code) -or $_.Out.Contains('rgd_') -or $_.Err.Contains('rgd_') })
    $sawCommandLines = @($Devices.Values | Where-Object { $_.CommandLine -match 'rag-bridge' -and $_.CommandLine -match ' pair ' }).Count
    Add-Check 'no pairing code in any rag-bridge command line (read from the live process), stdout or stderr; no token printed' ($exposed.Count -eq 0 -and $sawCommandLines -eq 4) "command lines read $sawCommandLines/4, exposed $($exposed.Count)"

    # ------------------------------------------------------- stored credential
    $Stored = @{}
    $sealedOk = 0
    foreach ($device in $Devices.Values) {
        # PowerShell names ignore case: keep this apart from $Stored.
        $sealed = $null
        try { $sealed = Read-Stored $device.Name $device.Binding } catch { continue }
        $Stored[$device.Name] = $sealed
        $header = ($sealed.Blob.Length -gt 20) -and ([System.Linq.Enumerable]::SequenceEqual([byte[]]$sealed.Blob[0..19], $DpapiHeader))
        $other = $Devices.Values | Where-Object { $_.Name -ne $device.Name } | Select-Object -First 1
        $wrongEntropy = $false
        try { $null = Read-Stored $device.Name $device.Binding $other.Binding } catch { $wrongEntropy = $true }
        if ($header -and $wrongEntropy -and $sealed.Access -match '^rgd_a_[0-9a-f]{64}$' -and $sealed.Refresh -match '^rgd_r_[0-9a-f]{64}$') { $sealedOk++ }
    }
    $clear = @(foreach ($name in $Homes.Keys) {
            Get-ChildItem -LiteralPath $Homes[$name] -Recurse -File | Where-Object {
                $text = [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1)
                $text.Contains('rgd_') -or $text.Contains('access_token')
            }
        })
    Add-Check 'each credential is a DPAPI blob of this Windows account that opens only with its binding id; no token in clear in any bridge file' ($sealedOk -eq 4 -and $clear.Count -eq 0) "sealed $sealedOk/4, files in clear $($clear.Count)"

    # --------------------------------------------------------------- reads
    $statusB = Bridge 'B1' @('status')
    $foundB = Bridge 'B1' @('search', '--k', '3') 'ALPHA731'
    $hitsB = if ($foundB.Code -eq 0) { @(($foundB.Out | ConvertFrom-Json).hits) } else { @() }
    $chunkB = if ($hitsB.Count -ge 1) { Bridge 'B1' @('chunk', '--snapshot', ($foundB.Out | ConvertFrom-Json).snapshot, '--chunk', $hitsB[0].chunk_id) } else { $null }
    $okB = $statusB.Code -eq 0 -and ($statusB.Out | ConvertFrom-Json).project_id -eq $P.P1 -and $hitsB.Count -ge 1 -and $chunkB -and $chunkB.Code -eq 0 -and ($chunkB.Out | ConvertFrom-Json).text.Contains('24 giờ')
    Add-Check 'B reads status, search and the chunk of P1 through the bridge (HTTPS, lab CA from --ca-file)' $okB "status $($statusB.Code), hits $($hitsB.Count)"
    $ownC = Bridge 'C' @('search', '--query', 'BRAVO942')
    $crossC = Bridge 'C' @('search', '--query', 'ALPHA731')
    $okC = $ownC.Code -eq 0 -and @(($ownC.Out | ConvertFrom-Json).hits).Count -ge 1 -and $crossC.Code -eq 0 -and @(($crossC.Out | ConvertFrom-Json).hits).Count -eq 0 -and -not $crossC.Out.Contains('24 giờ')
    Add-Check "C reads P2 only: P1's text never reaches C's device" $okC
    $switch = Bridge 'B1' @('status', '--project', $P.P2)
    $raw = Device $Stored.B1.Access 'POST' "/api/v1/projects/$($P.P2)/search" (@{ query = 'BRAVO942' } | ConvertTo-Json -Compress)
    Add-Check "B's device cannot switch to P2: no binding on the device (exit 4), and the Hub answers its token with 404" ($switch.Code -eq 4 -and $raw.Status -eq 404 -and -not $raw.Body.Contains('BRAVO942')) "bridge exit $($switch.Code), hub $($raw.Status)"

    # ------------------------------------- editor A: Web yes, device no
    $draftA = As $a 'POST' "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)/drafts" (@{ content = $Text48 } | ConvertTo-Json -Compress)
    $jobA = if ($draftA.Status -eq 201) { Publish-Rest $a $P.P1 $doc1.Id ($draftA.Body | ConvertFrom-Json).draft.id } else { $null }
    $source = if ($hitsB.Count -ge 1) { ([uri]$hitsB[0].source_url).PathAndQuery } else { "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)" }
    $attempts = @(
        @('POST', "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)/drafts", (@{ content = 'x' } | ConvertTo-Json -Compress)),
        @('POST', "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)/publish", '{}'),
        @('POST', "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)/withdraw", '{}'),
        @('POST', "/api/v1/projects/$($P.P1)/documents", (@{ path = 'x.md'; content = 'x' } | ConvertTo-Json -Compress)),
        @('GET', "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)", $null),
        @('GET', $source, $null),
        @('GET', '/api/v1/projects', $null),
        @('POST', "/api/v1/projects/$($P.P1)/members", (@{ login = 'readerc'; role = 'editor' } | ConvertTo-Json -Compress)),
        @('PUT', "/api/v1/projects/$($P.P1)/channels", (@{ channels = @('claude_cloud') } | ConvertTo-Json -Compress)),
        @('GET', '/api/v1/bindings', $null)
    )
    $refused = 0
    foreach ($attempt in $attempts) {
        $reply = Device $Stored.A.Access $attempt[0] $attempt[1] $attempt[2]
        if ($reply.Status -eq 401 -and ($reply.Body | ConvertFrom-Json).error.code -eq 'session_required') { $refused++ }
    }
    Add-Check "A publishes 48 giờ through the Web session, but A's device credential is refused on drafts, publish, withdraw, documents, source link, projects, members, channels and bindings" ($jobA -and $jobA.state -eq 'published' -and $refused -eq $attempts.Count) "job $($jobA.state), refused $refused/$($attempts.Count)"
    $both = Send 'GET' "/api/v1/projects/$($P.P1)/status" $null @{ Authorization = "Bearer $($Stored.A.Access)"; Cookie = "__Host-rag_session=$($a.Token)" }
    Add-Check 'a device credential and a session cookie together are refused (400 ambiguous_credentials)' ($both.Status -eq 400 -and ($both.Body | ConvertFrom-Json).error.code -eq 'ambiguous_credentials') "status $($both.Status)"
    $newB = Bridge 'B1' @('search', '--query', 'ALPHA731')
    Add-Check "B's next read through the bridge is the new revision (48 giờ only)" ($newB.Code -eq 0 -and $newB.Out.Contains('48 giờ') -and -not $newB.Out.Contains('24 giờ'))

    # ------------------------------------------------- restart and renewal
    Stop-LabHub $hub
    $hub = Start-Hub 'second'
    $after = @(foreach ($name in $Devices.Keys) { (Bridge $name @('status')).Code })
    Add-Check 'after a Hub restart every device reads again with its stored credential' (@($after | Where-Object { $_ -ne 0 }).Count -eq 0) "exit codes $($after -join ',')"
    $renew = Bridge 'B2' @('renew')
    $renewed = Read-Stored 'B2' $Devices.B2.Binding
    $afterRenew = Bridge 'B2' @('status')
    Add-Check 'renew rotates the stored credential (new access and refresh token) and the device keeps reading' ($renew.Code -eq 0 -and $renewed.Access -ne $Stored.B2.Access -and $renewed.Refresh -ne $Stored.B2.Refresh -and $afterRenew.Code -eq 0) "renew $($renew.Code), status $($afterRenew.Code)"

    # -------------------------------------------------------------- revoke
    $b = Sign-In 'readerb'
    $revoked = As $b 'POST' "/api/v1/bindings/$($Devices.B1.Binding)/revoke"
    $stopped = Bridge 'B1' @('status')
    $others = @(foreach ($name in 'B2', 'C', 'A') { (Bridge $name @('status')).Code })
    $listed = ((As $b 'GET' '/api/v1/bindings').Body | ConvertFrom-Json).bindings
    $statusOf = @{}; foreach ($row in @($listed)) { $statusOf[$row.id] = $row.status }
    Add-Check "revoking B's first device stops it (exit 4, credential_revoked); B's second device, C and A keep reading" ($revoked.Status -lt 300 -and $stopped.Code -eq 4 -and $stopped.Err.Contains('credential_revoked') -and @($others | Where-Object { $_ -ne 0 }).Count -eq 0 -and $statusOf[$Devices.B1.Binding] -eq 'revoked' -and $statusOf[$Devices.B2.Binding] -eq 'active') "revoke $($revoked.Status), B1 exit $($stopped.Code), others $($others -join ',')"
    $forgot = Bridge 'B1' @('forget', '--binding', $Devices.B1.Binding)
    $left = Test-Path -LiteralPath (Join-Path $Homes.B1 "secrets/$($Devices.B1.Binding).dpapi")
    Add-Check 'forget removes the revoked binding and its sealed credential from the device' ($forgot.Code -eq 0 -and -not $left)
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot)
}
finally {
    Stop-LabHub $hub
}

try {
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    Add-Check 'Hub logs captured for both runs' ($logText -match 'hub listening')
    $dbDir = Join-Path $WorkDir 'hub/db'
    $dbFiles = @(if (Test-Path -LiteralPath $dbDir) { Get-ChildItem -LiteralPath $dbDir -File })
    $dbText = ($dbFiles | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1) }) -join "`n"
    $outText = $bridgeOutput -join "`n"
    $leaks = [System.Collections.Generic.List[string]]::new()
    foreach ($secret in ($Secrets | Where-Object { $_ } | Select-Object -Unique)) {
        if ($logText.Contains($secret)) { $leaks.Add('log') }
        if ($dbText.Contains($secret)) { $leaks.Add('database') }
        if ($secret.StartsWith('rgd_') -and $outText.Contains($secret)) { $leaks.Add('bridge output') }
    }
    $deviceTokens = @($Secrets | Where-Object { $_ -like 'rgd_*' } | Select-Object -Unique).Count
    Add-Check 'no password, session or CSRF token, pairing code or device token in Hub logs or database files; no device token in bridge output' ($dbFiles.Count -ge 1 -and $deviceTokens -ge 10 -and $leaks.Count -eq 0) "device tokens checked $deviceTokens, found in: $(($leaks | Select-Object -Unique) -join ', ')"
    Add-Check 'no document text in Hub logs' (-not $logText.Contains('ALPHA731') -and -not $logText.Contains('BRAVO942'))
}
catch { Add-Check 'log and database scan completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
finally { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }

$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check    = 'smoke-device'
    profile  = $Profile
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'loopback lab on one machine (not a two-machine run, no real AI client): lan Hub with a lab CA in a temporary folder, no certificate store, no firewall change; the real rag-bridge.exe with throw-away bridge folders, the lab CA from --ca-file and the lab name resolved to 127.0.0.1; DPAPI of the current Windows account'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-device {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
