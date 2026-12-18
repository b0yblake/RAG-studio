<#
.SYNOPSIS
  Read-only consistency check between PLAN.md, CS329Z-PHASES.md and docs/implementation/STATUS.md.

.DESCRIPTION
  Verifies, without writing anything:
    - 61 main task IDs (L00-L16) and 10 extension task IDs (E01-E04) exist once in PLAN.md
      and exactly once as a row in STATUS.md, with a valid status word;
    - the PLAN line reference in each STATUS task / gate row starts at the matching heading;
    - 17 main + 4 extension gate rows, 14 LAN rows (LAN01-LAN14) and 8 K rows (K01-K08);
    - at most one task is DOING, and the "Task dang lam" summary row names it;
    - every "Doc CS329Z" offset/limit in STATUS.md points at exactly the "### <ID> ." section.

  Exit code: 0 = consistent, 1 = at least one mismatch, 2 = a required file is missing.
  ASCII-only on purpose so that Windows PowerShell 5.1 and PowerShell 7 parse it the same way.

.EXAMPLE
  powershell.exe -NoProfile -File .\scripts\check-ledger.ps1
  pwsh.exe -NoProfile -File .\scripts\check-ledger.ps1
#>
[CmdletBinding()]
param(
    [string]$Root = ''
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
# $PSScriptRoot is not reliable inside param() defaults on Windows PowerShell 5.1.
if (-not $Root) { $Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path) }

$dot = [string][char]0x00B7   # middle dot used in "### L00 . Title" headings
$script:checks = 0
$script:failures = New-Object System.Collections.Generic.List[string]

function Read-Utf8Lines([string]$relative) {
    $path = Join-Path $Root $relative
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        Write-Output "MISSING $relative"
        exit 2
    }
    return ,([System.IO.File]::ReadAllLines($path, [System.Text.Encoding]::UTF8))
}

function Test-Condition([bool]$ok, [string]$label) {
    $script:checks++
    if ($ok) { Write-Output "OK    $label" }
    else { Write-Output "FAIL  $label"; $script:failures.Add($label) }
}

function Split-Row([string]$line) {
    # Split a markdown table row on unescaped pipes, drop the empty outer cells, trim.
    $cells = [regex]::Split($line, '(?<!\\)\|')
    $inner = @()
    for ($i = 1; $i -lt $cells.Count - 1; $i++) { $inner += $cells[$i].Trim() }
    return ,$inner
}

function Get-LineRef([string]$cell) {
    # "Title . 338-342" (en dash or hyphen) -> 338
    $m = [regex]::Match($cell, ('(\d+)\s*[' + [char]0x2013 + '\-]\s*(\d+)\s*$'))
    if ($m.Success) { return [int]$m.Groups[1].Value }
    return $null
}

$plan   = Read-Utf8Lines 'PLAN.md'
$guide  = Read-Utf8Lines 'CS329Z-PHASES.md'
$ledger = Read-Utf8Lines 'docs\implementation\STATUS.md'

# ---------- PLAN.md ----------
$planTasks = [ordered]@{}; $planPhases = [ordered]@{}; $planK = [ordered]@{}; $planLan = [ordered]@{}
for ($i = 0; $i -lt $plan.Count; $i++) {
    $l = $plan[$i]; $n = $i + 1
    if ($l -match ('^#### ((?:L|E)\d{2}-T\d{2}) ' + $dot)) { $planTasks[$Matches[1]] = $n }
    elseif ($l -match ('^### ((?:L|E)\d{2}) ' + $dot)) { $planPhases[$Matches[1]] = $n }
    elseif ($l -match ('^### (K\d{2}) ' + $dot)) { $planK[$Matches[1]] = $n }
    elseif ($l -match '^\| (LAN\d{2}) \|') { $planLan[$Matches[1]] = $n }
}
$planMain = @($planTasks.Keys | Where-Object { $_ -like 'L*' })
$planExt  = @($planTasks.Keys | Where-Object { $_ -like 'E*' })
Test-Condition ($planMain.Count -eq 61) "PLAN.md main task headings = $($planMain.Count) (expect 61)"
Test-Condition ($planExt.Count -eq 10)  "PLAN.md extension task headings = $($planExt.Count) (expect 10)"
Test-Condition ($planPhases.Count -eq 21) "PLAN.md phase headings = $($planPhases.Count) (expect 21)"
Test-Condition ($planK.Count -eq 8)     "PLAN.md K headings = $($planK.Count) (expect 8)"
Test-Condition ($planLan.Count -eq 14)  "PLAN.md LAN rows = $($planLan.Count) (expect 14)"

# ---------- STATUS.md ----------
$taskRows = @{}; $gateRows = @{}; $kRows = @{}; $lanRows = @{}; $reads = [ordered]@{}
$dupes = New-Object System.Collections.Generic.List[string]
$currentPhase = $null
$doingSummary = $null
$doingLabel = 'Task ' + [char]0x0111 + 'ang l' + [char]0x00E0 + 'm'   # "Task dang lam" with Vietnamese letters

for ($i = 0; $i -lt $ledger.Count; $i++) {
    $l = $ledger[$i]
    if ($l -match ('^### ((?:L|E)\d{2}) ' + $dot)) { $currentPhase = $Matches[1]; continue }
    if ($l.StartsWith('> **') -and $l -match 'offset=(\d+)`?, `?limit=(\d+)') {
        if ($currentPhase) { $reads[$currentPhase] = @([int]$Matches[1], [int]$Matches[2]) }
        continue
    }
    if (-not $l.StartsWith('| ')) { continue }
    $cells = Split-Row $l
    if ($cells.Count -lt 2) { continue }
    $id = $cells[0]
    if ($id -eq $doingLabel) { $doingSummary = $cells[1]; continue }
    $target = $null
    if ($id -match '^(?:L|E)\d{2}-T\d{2}$') { $target = $taskRows }
    elseif ($id -match '^(?:L|E)\d{2}$') { $target = $gateRows }
    elseif ($id -match '^K\d{2}$') { $target = $kRows }
    elseif ($id -match '^LAN\d{2}$') { $target = $lanRows }
    if ($null -eq $target) { continue }
    if ($target.ContainsKey($id)) { $dupes.Add($id) } else { $target[$id] = $cells }
}

Test-Condition ($dupes.Count -eq 0) ("STATUS.md has one row per ID" + $(if ($dupes.Count) { ': duplicates ' + ($dupes -join ', ') } else { '' }))

# Tasks
$taskWords = @('TODO', 'DOING', 'DONE', 'BLOCKED', 'DEFERRED')
$missing = @($planTasks.Keys | Where-Object { -not $taskRows.ContainsKey($_) })
$extra   = @($taskRows.Keys | Where-Object { -not $planTasks.Contains($_) })
Test-Condition ($missing.Count -eq 0 -and $extra.Count -eq 0) "STATUS.md task rows = $($taskRows.Count), missing [$($missing -join ', ')], extra [$($extra -join ', ')]"
$badWord = @($taskRows.Keys | Where-Object { $taskWords -notcontains $taskRows[$_][1] })
Test-Condition ($badWord.Count -eq 0) "Task status words valid ($($taskWords -join '/')) $(if ($badWord.Count) { 'bad: ' + ($badWord -join ', ') })"
$badRef = @($taskRows.Keys | Where-Object { $planTasks.Contains($_) -and (Get-LineRef $taskRows[$_][2]) -ne $planTasks[$_] })
Test-Condition ($badRef.Count -eq 0) "Task PLAN line refs start at their headings $(if ($badRef.Count) { 'drift: ' + (($badRef | ForEach-Object { '{0} ledger={1} plan={2}' -f $_, (Get-LineRef $taskRows[$_][2]), $planTasks[$_] }) -join '; ') })"
$doing = @($taskRows.Keys | Where-Object { $taskRows[$_][1] -eq 'DOING' } | Sort-Object)
Test-Condition ($doing.Count -le 1) "At most one DOING task (found: $($doing -join ', '))"
if ($doing.Count -eq 1) {
    Test-Condition ($null -ne $doingSummary -and $doingSummary.Contains($doing[0])) "Summary row 'Task dang lam' names $($doing[0])"
}

# Gates
$gateWords = @('TODO', 'DOING', 'PASS', 'FAIL', 'BLOCKED', 'DEFERRED')
$missing = @($planPhases.Keys | Where-Object { -not $gateRows.ContainsKey($_) })
$extra   = @($gateRows.Keys | Where-Object { -not $planPhases.Contains($_) })
Test-Condition ($missing.Count -eq 0 -and $extra.Count -eq 0) "STATUS.md gate rows = $($gateRows.Count), missing [$($missing -join ', ')], extra [$($extra -join ', ')]"
$badWord = @($gateRows.Keys | Where-Object { $gateWords -notcontains $gateRows[$_][1] })
Test-Condition ($badWord.Count -eq 0) "Gate status words valid $(if ($badWord.Count) { 'bad: ' + ($badWord -join ', ') })"
$badRef = @($gateRows.Keys | Where-Object { $planPhases.Contains($_) -and (Get-LineRef $gateRows[$_][2]) -ne $planPhases[$_] })
Test-Condition ($badRef.Count -eq 0) "Gate PLAN line refs start at phase headings $(if ($badRef.Count) { 'drift: ' + ($badRef -join ', ') })"

# K and LAN
$resultWords = @('NOT_RUN', 'PASS', 'FAIL', 'BLOCKED', 'N/A')
$missing = @($planK.Keys | Where-Object { -not $kRows.ContainsKey($_) })
Test-Condition ($kRows.Count -eq 8 -and $missing.Count -eq 0) "STATUS.md K rows = $($kRows.Count) (expect 8), missing [$($missing -join ', ')]"
$badWord = @($kRows.Keys | Where-Object { $resultWords -notcontains $kRows[$_][3] })
Test-Condition ($badWord.Count -eq 0) "K result words valid $(if ($badWord.Count) { 'bad: ' + ($badWord -join ', ') })"
$missing = @($planLan.Keys | Where-Object { -not $lanRows.ContainsKey($_) })
Test-Condition ($lanRows.Count -eq 14 -and $missing.Count -eq 0) "STATUS.md LAN rows = $($lanRows.Count) (expect 14), missing [$($missing -join ', ')]"
$badWord = @($lanRows.Keys | Where-Object { $resultWords -notcontains $lanRows[$_][2] })
Test-Condition ($badWord.Count -eq 0) "LAN result words valid $(if ($badWord.Count) { 'bad: ' + ($badWord -join ', ') })"

# CS329Z read positions
$missing = @($planPhases.Keys | Where-Object { -not $reads.Contains($_) })
Test-Condition ($missing.Count -eq 0) "Every phase has a CS329Z read position, missing [$($missing -join ', ')]"
foreach ($phase in $reads.Keys) {
    $offset = $reads[$phase][0]; $limit = $reads[$phase][1]
    $okStart = ($offset -ge 1 -and $offset -le $guide.Count -and $guide[$offset - 1].StartsWith("### $phase $dot"))
    $end = $offset
    if ($okStart) {
        # Section ends before the next level 1-3 heading or anchor; trailing blank lines excluded.
        $j = $offset
        while ($j -lt $guide.Count -and $guide[$j] -notmatch '^#{1,3} ' -and $guide[$j] -notmatch '^<a id=') { $j++ }
        $end = $j
        while ($end -gt $offset -and $guide[$end - 1].Trim() -eq '') { $end-- }
    }
    $actual = $end - $offset + 1
    Test-Condition ($okStart -and $actual -eq $limit) "CS329Z $phase offset=$offset limit=$limit (heading match=$okStart, section lines=$actual)"
}

Write-Output ''
if ($script:failures.Count -eq 0) {
    Write-Output "RESULT PASS checks=$($script:checks) failures=0"
    exit 0
}
Write-Output "RESULT FAIL checks=$($script:checks) failures=$($script:failures.Count)"
exit 1
