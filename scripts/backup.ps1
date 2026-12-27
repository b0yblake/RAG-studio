#Requires -Version 7.2
<#
.SYNOPSIS
Backs up the Hub's library while it works, encrypted, and copies the result
to a second place (L14-T01, docs/operations/recovery.md).

.DESCRIPTION
Once, to make the keys. Move the restore key away from this machine at once:

    pwsh.exe -NoProfile -File .\scripts\backup.ps1 -NewKeys -Key <backup key> -RestoreKey <file on a removable drive>

Every day: the whole library and the current rights.

    pwsh.exe -NoProfile -File .\scripts\backup.ps1 -Key <backup key> -To <folder> -CopyTo <folder on another machine>

Every few minutes: only the current rights and withdrawals, a few kilobytes.
A restore compares with the newest one, so that a right taken away after the
last backup does not come back:

    pwsh.exe -NoProfile -File .\scripts\backup.ps1 -Key <backup key> -To <folder> -CopyTo <folder on another machine> -AccessOnly

The work is done by rag-hub.exe: SQLite's online backup at one moment, every
page and every stored text checked, sealed with a key that cannot open it
again. This script finds the program, checks the hash of what was written and
makes the second copy, which is read back and compared too. It deletes
nothing: old backups are removed by whoever runs the Hub.

Whoever runs it needs to read the data root (an administrator, or the account
of the service).

Exit codes: 0 done · 1 the backup or its second copy failed · 2 usage.
#>
[CmdletBinding(DefaultParameterSetName = 'Backup')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Keys')][switch]$NewKeys,
    [Parameter(Mandatory, ParameterSetName = 'Keys')][string]$RestoreKey,

    [Parameter(Mandatory)][string]$Key,

    [Parameter(Mandatory, ParameterSetName = 'Backup')][string]$To,
    [Parameter(ParameterSetName = 'Backup')][string]$CopyTo,
    [Parameter(ParameterSetName = 'Backup')][switch]$AccessOnly,
    # Default: the one of the Hub, %ProgramData%\RAGStudio\Hub.
    [Parameter(ParameterSetName = 'Backup')][string]$DataRoot,

    # Default: the installed Hub, else the one built in this folder.
    [string]$HubExe
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Exit-With([int]$Code, [string]$Message) {
    [Console]::Error.WriteLine("backup: $Message")
    exit $Code
}

if (-not $HubExe) {
    $candidates = @(
        (Join-Path $env:ProgramFiles 'RAGStudio\Hub\rag-hub.exe'),
        (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\release\rag-hub.exe')
    )
    $HubExe = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if (-not $HubExe) { Exit-With 2 'rag-hub.exe not found; name it with -HubExe' }
}
elseif (-not (Test-Path -LiteralPath $HubExe -PathType Leaf)) { Exit-With 2 "not found: $HubExe" }

function Invoke-Hub([string[]]$Arguments) {
    $said = & $HubExe @Arguments 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $said | ForEach-Object { Write-Host $_ }
    if ($code -ne 0) { Exit-With $(if ($code -in 2, 4) { 2 } else { 1 }) "rag-hub $($Arguments[0]) $($Arguments[1]) ended with code $code" }
}

if ($NewKeys) {
    Invoke-Hub @('backup', 'keygen', '--backup-key', $Key, '--restore-key', $RestoreKey)
    $drives = @($Key, $RestoreKey | ForEach-Object { [System.IO.Path]::GetPathRoot([System.IO.Path]::GetFullPath($_)) })
    if ($drives[0] -eq $drives[1]) {
        Write-Warning 'both keys lie on one drive. A backup is only as safe as the place of the restore key: move it now.'
    }
    exit 0
}

foreach ($folder in @($To, $CopyTo) | Where-Object { $_ }) {
    if (-not (Test-Path -LiteralPath $folder -PathType Container)) { Exit-With 2 "not a folder: $folder" }
}
if ($CopyTo -and (Convert-Path -LiteralPath $To).TrimEnd('\') -eq (Convert-Path -LiteralPath $CopyTo).TrimEnd('\')) {
    Exit-With 2 '-CopyTo is the same folder as -To'
}
$common = @('--key', $Key, '--to', $To)
if ($DataRoot) { $common += @('--data-root', $DataRoot) }

$written = [System.Collections.Generic.List[string]]::new()
if (-not $AccessOnly) {
    $before = @(Get-ChildItem -LiteralPath $To -Filter 'rag-backup-*.ragb.json' -File | ForEach-Object Name)
    Invoke-Hub (@('backup', 'create') + $common)
    $new = @(Get-ChildItem -LiteralPath $To -Filter 'rag-backup-*.ragb.json' -File | Where-Object { $_.Name -notin $before })
    if ($new.Count -ne 1) { Exit-With 1 "expected one new backup in $To, found $($new.Count)" }
    $report = Get-Content -LiteralPath $new[0].FullName -Raw | ConvertFrom-Json
    $hash = (Get-FileHash -LiteralPath (Join-Path $To $report.file) -Algorithm SHA256).Hash
    if ($hash -ne $report.sha256) { Exit-With 1 "$($report.file) does not match its report" }
    $written.Add($report.file)
    $written.Add($new[0].Name)
}
# The rights last: a state older than the backup says nothing about what was
# taken away after it, and a restore refuses it.
Invoke-Hub (@('backup', 'access') + $common)
$written.Add('rag-access.ragb')

if ($CopyTo) {
    foreach ($name in $written) {
        $source = Join-Path $To $name
        $target = Join-Path $CopyTo $name
        $partial = "$target.partial"
        try {
            Copy-Item -LiteralPath $source -Destination $partial -Force
            if ((Get-FileHash -LiteralPath $partial -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash) {
                throw 'the copy differs'
            }
            [System.IO.File]::Move($partial, $target, $true)
        }
        catch {
            Remove-Item -LiteralPath $partial -Force -ErrorAction SilentlyContinue
            Exit-With 1 "$name is safe in $To, but NOT copied to ${CopyTo}: $($_.Exception.Message)"
        }
    }
    Write-Host "copied to ${CopyTo}: $($written -join ', ')"
}
exit 0
