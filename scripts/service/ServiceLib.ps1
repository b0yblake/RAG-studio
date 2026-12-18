# Helpers shared by install-hub-service.ps1, uninstall-hub-service.ps1 and
# check-hub-service.ps1. Dot-source only.

Set-StrictMode -Version Latest

$Script:SidSystem = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
$Script:SidAdministrators = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
$Script:SidUsers = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')
$Script:SidEveryone = [Security.Principal.SecurityIdentifier]::new('S-1-1-0')
$Script:SidAuthenticatedUsers = [Security.Principal.SecurityIdentifier]::new('S-1-5-11')

# The Hub refuses a non-loopback bind until the LAN profile (L02); refuse it
# here too so an install never looks like it opened the Hub to the network.
function Assert-LoopbackBind {
    param([Parameter(Mandatory)] [string] $Bind)
    $endpoint = $null
    if (-not [Net.IPEndPoint]::TryParse($Bind, [ref] $endpoint)) {
        throw "bind '$Bind' is not an address:port."
    }
    if (-not [Net.IPAddress]::IsLoopback($endpoint.Address)) {
        throw "bind '$Bind' is not loopback; the LAN profile comes with L02."
    }
    if ($endpoint.Port -lt 1) {
        throw 'bind needs a fixed port for a service.'
    }
    return $endpoint
}

# Absolute path on a local fixed drive, not a drive root or a shared system
# folder, not under OneDrive. Returns the normalised path.
function Resolve-ServicePath {
    param(
        [Parameter(Mandatory)] [string] $Path,
        [Parameter(Mandatory)] [string] $Role
    )
    if (-not [IO.Path]::IsPathFullyQualified($Path)) {
        throw "$Role must be an absolute path."
    }
    if ($Path.StartsWith('\\')) {
        throw "$Role must not be a network or device path."
    }
    if (($Path -split '[\\/]') -contains '..') {
        throw "$Role must not contain '..'."
    }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    $root = [IO.Path]::GetPathRoot($full)
    if ($full.Length -le $root.TrimEnd('\').Length) {
        throw "$Role must not be a drive root."
    }
    $drive = [IO.DriveInfo]::new($root)
    if ($drive.DriveType -ne [IO.DriveType]::Fixed) {
        throw "$Role must be on a local fixed drive (found $($drive.DriveType))."
    }
    $reserved = @(
        $env:SystemRoot, $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData,
        (Join-Path $env:SystemDrive 'Users'), $env:USERPROFILE
    ) | Where-Object { $_ } | ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\') }
    if ($reserved -contains $full) {
        throw "$Role must be a dedicated folder, not $full."
    }
    foreach ($synced in @($env:OneDrive, $env:OneDriveCommercial, $env:OneDriveConsumer)) {
        if ($synced -and (Test-PathUnder -Path $full -Parent ([IO.Path]::GetFullPath($synced)))) {
            throw "$Role must not be inside a OneDrive folder."
        }
    }
    return $full
}

function Test-PathUnder {
    param([string] $Path, [string] $Parent)
    $p = $Path.TrimEnd('\') + '\'
    $q = $Parent.TrimEnd('\') + '\'
    return $p.StartsWith($q, [StringComparison]::OrdinalIgnoreCase)
}

function Assert-NoOverlap {
    param([string] $First, [string] $Second)
    if ((Test-PathUnder -Path $First -Parent $Second) -or (Test-PathUnder -Path $Second -Parent $First)) {
        throw 'install directory and data root must not contain each other.'
    }
}

function Invoke-Sc {
    param([Parameter(Mandatory)] [string[]] $Arguments)
    $output = & sc.exe @Arguments 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "sc.exe $($Arguments[0]) failed with $LASTEXITCODE`: $(($output | Out-String).Trim())"
    }
    return ($output | Out-String)
}

function Get-ServiceSid {
    param([Parameter(Mandatory)] [string] $ServiceName)
    return [Security.Principal.NTAccount]::new('NT SERVICE', $ServiceName).Translate(
        [Security.Principal.SecurityIdentifier])
}

# Replaces the DACL with the given rules only (no inheritance from the parent).
function Set-ProtectedAcl {
    param(
        [Parameter(Mandatory)] [string] $Path,
        [Parameter(Mandatory)] [hashtable[]] $Rules
    )
    $acl = Get-Acl -LiteralPath $Path
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($existing in @($acl.GetAccessRules($true, $false, [Security.Principal.SecurityIdentifier]))) {
        $null = $acl.RemoveAccessRuleSpecific($existing)
    }
    $inherit = [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit'
    foreach ($rule in $Rules) {
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
                $rule.Sid,
                [Security.AccessControl.FileSystemRights]$rule.Rights,
                $inherit,
                [Security.AccessControl.PropagationFlags]::None,
                [Security.AccessControl.AccessControlType]::Allow))
    }
    Set-Acl -LiteralPath $Path -AclObject $acl
}

function Get-AclSummary {
    param([Parameter(Mandatory)] [string] $Path)
    $acl = Get-Acl -LiteralPath $Path
    $rules = foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        [pscustomobject]@{
            Sid       = $rule.IdentityReference.Value
            Rights    = $rule.FileSystemRights
            Type      = "$($rule.AccessControlType)"
            Inherited = $rule.IsInherited
        }
    }
    return [pscustomobject]@{
        Protected = $acl.AreAccessRulesProtected
        Rules     = @($rules)
    }
}

function Invoke-HubGet {
    param([Parameter(Mandatory)] [string] $Url, [string] $Method = 'GET')
    try {
        $response = Invoke-WebRequest -Uri $Url -Method $Method -NoProxy -SkipHttpErrorCheck `
            -TimeoutSec 5 -UseBasicParsing
        return [pscustomobject]@{
            Status  = [int]$response.StatusCode
            Body    = "$($response.Content)"
            Headers = $response.Headers
        }
    }
    catch {
        return [pscustomobject]@{ Status = 0; Body = $_.Exception.Message; Headers = @{} }
    }
}

function Wait-HubReady {
    param(
        [Parameter(Mandatory)] [string] $BaseUrl,
        [int] $TimeoutSeconds = 60
    )
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    do {
        if ((Invoke-HubGet -Url "$BaseUrl/readyz").Status -eq 200) {
            return $true
        }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    return $false
}

# A Hub data root holds only what the Hub writes there. Anything else means
# the folder is not (only) ours and must not be deleted by a script.
function Test-HubDataRoot {
    param([Parameter(Mandatory)] [string] $Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Container)) {
        return $false
    }
    $names = @(Get-ChildItem -LiteralPath $Path -Force | ForEach-Object Name)
    $known = @('hub.lock', 'db', 'logs')
    $unknown = @($names | Where-Object { $known -notcontains $_ })
    return ($unknown.Count -eq 0)
}

function Test-HubInstallDir {
    param([Parameter(Mandatory)] [string] $Path)
    if (-not (Test-Path -LiteralPath (Join-Path $Path 'rag-hub.exe') -PathType Leaf)) {
        return $false
    }
    $names = @(Get-ChildItem -LiteralPath $Path -Force | ForEach-Object Name)
    $unknown = @($names | Where-Object { @('rag-hub.exe', 'web') -notcontains $_ })
    return ($unknown.Count -eq 0)
}

# Parses the install directory and data root out of the service command line
# written by install-hub-service.ps1.
function Get-HubServiceLayout {
    param([Parameter(Mandatory)] [string] $ServiceName)
    $service = Get-CimInstance -ClassName Win32_Service -Filter "Name='$ServiceName'"
    if (-not $service) {
        return $null
    }
    $exe = $null
    $dataRoot = $null
    if ($service.PathName -match '^"(?<exe>[^"]+)"') {
        $exe = $Matches.exe
    }
    if ($service.PathName -match '--data-root "(?<root>[^"]+)"') {
        $dataRoot = $Matches.root
    }
    return [pscustomobject]@{
        Service    = $service
        Exe        = $exe
        InstallDir = if ($exe) { Split-Path -Parent $exe } else { $null }
        DataRoot   = $dataRoot
    }
}
