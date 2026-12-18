#Requires -Version 7.2
#Requires -RunAsAdministrator
<#
.SYNOPSIS
Stops and removes a Hub service installed by install-hub-service.ps1.

.DESCRIPTION
Reads the install directory and data root from the service's own command
line, stops the service (the Hub finishes the write in progress), deletes the
service and removes the install directory. The data root is KEPT unless
-RemoveData is given, and even then it is removed only when it holds nothing
but what the Hub writes (hub.lock, db, logs).

Exit codes: 0 removed, 1 failed, 2 nothing to remove or unsafe to remove.

.EXAMPLE
pwsh.exe -NoProfile -File .\scripts\service\uninstall-hub-service.ps1 -ServiceName RAGStudioHub
#>
[CmdletBinding()]
param(
    [ValidatePattern('^[A-Za-z][A-Za-z0-9]{2,63}$')]
    [string] $ServiceName = 'RAGStudioHub',

    [switch] $RemoveData,

    [ValidateRange(10, 600)]
    [int] $StopTimeoutSeconds = 60
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'ServiceLib.ps1')

$layout = Get-HubServiceLayout -ServiceName $ServiceName
if (-not $layout) {
    Write-Error -Message "uninstall-hub-service: service '$ServiceName' does not exist." -ErrorAction Continue
    exit 2
}
if (-not $layout.Exe -or (Split-Path -Leaf $layout.Exe) -ne 'rag-hub.exe' -or
    $layout.Service.PathName -notmatch "\bservice --service-name $ServiceName\b") {
    Write-Error -Message "uninstall-hub-service: '$ServiceName' is not a RAG Studio Hub service; nothing removed." -ErrorAction Continue
    exit 2
}

$result = [ordered]@{
    service            = $ServiceName
    stopped            = $false
    deleted            = $false
    install_dir_removed = $false
    data_root_removed  = $false
    data_root_kept     = $layout.DataRoot
}

try {
    # Stop: the Hub reports StopPending, finishes the write in progress and
    # releases the data root before reporting Stopped.
    $service = Get-Service -Name $ServiceName
    if ($service.Status -ne 'Stopped') {
        $null = $service.Stop()
        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds($StopTimeoutSeconds))
    }
    $result.stopped = $true

    Invoke-Sc -Arguments @('delete', $ServiceName) | Out-Null
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while ((Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 250
    }
    if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
        throw 'service is marked for deletion but still present (close services.msc or other handles).'
    }
    $result.deleted = $true

    if (Test-HubInstallDir -Path $layout.InstallDir) {
        Remove-Item -LiteralPath $layout.InstallDir -Recurse -Force
        $result.install_dir_removed = $true
    }
    else {
        Write-Warning 'install directory holds files the installer did not put there; left in place.'
    }

    if ($RemoveData -and $layout.DataRoot) {
        if (Test-HubDataRoot -Path $layout.DataRoot) {
            Remove-Item -LiteralPath $layout.DataRoot -Recurse -Force
            $result.data_root_removed = $true
            $result.data_root_kept = $null
        }
        else {
            Write-Warning 'data root holds files the Hub did not write; left in place.'
        }
    }

    # Remove the RAGStudio parent folders when the last Hub is gone.
    foreach ($parent in @(
            (Split-Path -Parent $layout.InstallDir),
            $(if ($result.data_root_removed) { Split-Path -Parent $layout.DataRoot })
        ) | Where-Object { $_ -and (Split-Path -Leaf $_) -eq 'RAGStudio' }) {
        if ((Test-Path -LiteralPath $parent) -and -not (Get-ChildItem -LiteralPath $parent -Force | Select-Object -First 1)) {
            Remove-Item -LiteralPath $parent -Force
        }
    }
}
catch {
    Write-Warning "uninstall incomplete: $($_.Exception.Message)"
    [pscustomobject] $result | Format-List | Out-String | Write-Host
    exit 1
}

[pscustomobject] $result | Format-List | Out-String | Write-Host
exit 0
