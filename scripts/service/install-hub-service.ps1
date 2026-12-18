#Requires -Version 7.2
#Requires -RunAsAdministrator
<#
.SYNOPSIS
Installs rag-hub.exe as a Windows Service that runs under its own virtual
account (NT SERVICE\<name>), loopback only.

.DESCRIPTION
Installing needs an administrator; running does not. The script:
  1. checks the inputs (service name, loopback bind, local fixed drives,
     no overlap between the install directory and the data root);
  2. copies rag-hub.exe and the built Web app into the install directory;
  3. creates the service (delayed automatic start) and switches it to the
     virtual account NT SERVICE\<name> with only SeChangeNotifyPrivilege;
  4. sets restart-on-failure recovery (also on a non-zero exit code);
  5. sets the ACLs: the service account may read and run the install
     directory but not change it, and may modify only the data root; the
     data root is closed to other local users;
  6. starts the service and waits for /readyz, unless -NoStart.

On any failure before the service is started, everything this run created is
removed again. Opening the firewall and the LAN profile are not part of this
script (L02). See docs/runbooks/hub-service.md.

Exit codes: 0 installed (and ready unless -NoStart), 1 failed, 2 invalid
input or environment.

.EXAMPLE
pwsh.exe -NoProfile -File .\scripts\service\install-hub-service.ps1 `
  -SourceExe .\target\release\rag-hub.exe -WebDist .\apps\web\dist
#>
[CmdletBinding()]
param(
    [ValidatePattern('^[A-Za-z][A-Za-z0-9]{2,63}$')]
    [string] $ServiceName = 'RAGStudioHub',

    [Parameter(Mandatory)]
    [string] $SourceExe,

    [Parameter(Mandatory)]
    [string] $WebDist,

    [string] $InstallDir = (Join-Path $env:ProgramFiles 'RAGStudio\Hub'),

    [string] $DataRoot = (Join-Path $env:ProgramData 'RAGStudio\Hub'),

    [string] $Bind = '127.0.0.1:8640',

    [switch] $NoStart,

    [ValidateRange(5, 300)]
    [int] $ReadyTimeoutSeconds = 60
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'ServiceLib.ps1')

function Exit-Usage([string] $Message) {
    Write-Error -Message "install-hub-service: $Message" -ErrorAction Continue
    exit 2
}

# ---- 1. Inputs -------------------------------------------------------------
try {
    $endpoint = Assert-LoopbackBind -Bind $Bind
    $InstallDir = Resolve-ServicePath -Path $InstallDir -Role 'install directory'
    $DataRoot = Resolve-ServicePath -Path $DataRoot -Role 'data root'
    Assert-NoOverlap -First $InstallDir -Second $DataRoot
}
catch {
    Exit-Usage $_.Exception.Message
}

$SourceExe = [IO.Path]::GetFullPath($SourceExe)
$WebDist = [IO.Path]::GetFullPath($WebDist)
if ((Split-Path -Leaf $SourceExe) -ne 'rag-hub.exe' -or -not (Test-Path -LiteralPath $SourceExe -PathType Leaf)) {
    Exit-Usage 'SourceExe must be an existing rag-hub.exe (build it with: cargo build --release --locked -p rag-hub).'
}
if (-not (Test-Path -LiteralPath (Join-Path $WebDist 'index.html') -PathType Leaf)) {
    Exit-Usage 'WebDist must contain index.html (build it with: npm.cmd --prefix apps/web run build).'
}
# Read the whole output first: cutting the pipeline short (Select-Object
# -First) leaves $LASTEXITCODE unset.
$versionOutput = @(& $SourceExe --version 2>$null)
$versionCode = $LASTEXITCODE
$versionLine = if ($versionOutput.Count -gt 0) { "$($versionOutput[0])" } else { '' }
if ($versionCode -ne 0 -or $versionLine -notmatch '^rag-hub \d+\.\d+\.\d+') {
    Exit-Usage 'SourceExe does not report a rag-hub version.'
}
if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
    Exit-Usage "service '$ServiceName' already exists; run uninstall-hub-service.ps1 first."
}
if ((Test-Path -LiteralPath $InstallDir) -and (Get-ChildItem -LiteralPath $InstallDir -Force | Select-Object -First 1)) {
    Exit-Usage 'install directory exists and is not empty; choose another one or remove it.'
}
if ((Test-Path -LiteralPath $DataRoot) -and -not (Test-HubDataRoot -Path $DataRoot)) {
    # The ACL below would lock other users out of a folder that is not ours.
    Exit-Usage 'data root exists and holds files the Hub did not write; choose an empty or Hub-only folder.'
}
if (Get-NetTCPConnection -LocalPort $endpoint.Port -State Listen -ErrorAction SilentlyContinue) {
    Exit-Usage "port $($endpoint.Port) is already in use."
}

$created = [ordered]@{ InstallDir = $false; DataRoot = $false; Service = $false }
$account = "NT SERVICE\$ServiceName"
$exePath = Join-Path $InstallDir 'rag-hub.exe'

try {
    # ---- 2. Files ----------------------------------------------------------
    if (-not (Test-Path -LiteralPath $InstallDir)) {
        $null = New-Item -ItemType Directory -Path $InstallDir
        $created.InstallDir = $true
    }
    Copy-Item -LiteralPath $SourceExe -Destination $exePath
    $null = New-Item -ItemType Directory -Path (Join-Path $InstallDir 'web')
    Copy-Item -Path (Join-Path $WebDist '*') -Destination (Join-Path $InstallDir 'web') -Recurse

    if (-not (Test-Path -LiteralPath $DataRoot)) {
        $null = New-Item -ItemType Directory -Path $DataRoot
        $created.DataRoot = $true
    }

    # ---- 3. Service --------------------------------------------------------
    $binaryPath = ('"{0}" service --service-name {1} --data-root "{2}" --bind {3}' -f
        $exePath, $ServiceName, $DataRoot, $endpoint.ToString())
    $null = New-Service -Name $ServiceName -BinaryPathName $binaryPath `
        -DisplayName "RAG Studio Hub ($ServiceName)" `
        -Description 'RAG Studio Hub: shared knowledge store, permissions and search for the LAN.' `
        -StartupType AutomaticDelayedStart
    $created.Service = $true

    Invoke-Sc -Arguments @('sidtype', $ServiceName, 'unrestricted')
    Invoke-Sc -Arguments @('config', $ServiceName, 'obj=', $account)
    Invoke-Sc -Arguments @('privs', $ServiceName, 'SeChangeNotifyPrivilege')

    # ---- 4. Recovery -------------------------------------------------------
    Invoke-Sc -Arguments @('failure', $ServiceName, 'reset=', '86400',
        'actions=', 'restart/5000/restart/30000/restart/60000')
    Invoke-Sc -Arguments @('failureflag', $ServiceName, '1')

    # ---- 5. ACLs -----------------------------------------------------------
    $serviceSid = Get-ServiceSid -ServiceName $ServiceName
    Set-ProtectedAcl -Path $InstallDir -Rules @(
        @{ Sid = $Script:SidSystem; Rights = 'FullControl' }
        @{ Sid = $Script:SidAdministrators; Rights = 'FullControl' }
        @{ Sid = $Script:SidUsers; Rights = 'ReadAndExecute' }
        @{ Sid = $serviceSid; Rights = 'ReadAndExecute' }
    )
    Set-ProtectedAcl -Path $DataRoot -Rules @(
        @{ Sid = $Script:SidSystem; Rights = 'FullControl' }
        @{ Sid = $Script:SidAdministrators; Rights = 'FullControl' }
        @{ Sid = $serviceSid; Rights = 'Modify' }
    )
}
catch {
    $reason = $_.Exception.Message
    Write-Warning "install failed, rolling back: $reason"
    if ($created.Service) {
        & sc.exe delete $ServiceName | Out-Null
    }
    if ($created.InstallDir) {
        Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($created.DataRoot) {
        Remove-Item -LiteralPath $DataRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
    exit 1
}

# ---- 6. Start ---------------------------------------------------------------
$summary = [ordered]@{
    service      = $ServiceName
    account      = $account
    start        = 'AutomaticDelayedStart'
    install_dir  = $InstallDir
    data_root    = $DataRoot
    bind         = $endpoint.ToString()
    version      = "$versionLine"
    started      = $false
    ready        = $false
}
if (-not $NoStart) {
    try {
        Start-Service -Name $ServiceName
        $summary.started = $true
        $summary.ready = Wait-HubReady -BaseUrl "http://$($endpoint.ToString())" -TimeoutSeconds $ReadyTimeoutSeconds
    }
    catch {
        Write-Warning "service installed but did not start: $($_.Exception.Message)"
    }
}
[pscustomobject] $summary | Format-List | Out-String | Write-Host
if (-not $NoStart -and -not $summary.ready) {
    Write-Warning "service is installed but not ready; check $(Join-Path $DataRoot 'logs') and the System event log."
    exit 1
}
exit 0
