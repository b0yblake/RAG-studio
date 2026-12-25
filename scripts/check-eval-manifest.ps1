<#
.SYNOPSIS
  Read-only structural check of an evaluation manifest (K01) such as docs/quality/seed-manifest.json.

.DESCRIPTION
  Verifies that every case carries the K01 fields (request, store, principal, channel, as_of,
  expected status, evidence groups, forbidden sources, stop rule, budget, answer rules), that the
  seed quotas hold (4 multi-source, 2 near-duplicate codes, 2 Vietnamese with/without diacritics,
  2 no-evidence, 1 cross-file supersede, 1 wrong channel), and that every label is satisfiable by
  its own gold source: required literals occur in the labelled line, codes match on a boundary,
  accepted sources are published, effective at as_of, not superseded and allowed on the channel,
  and forbidden leak strings really occur in the forbidden source.
  Prints the SHA-256 of the manifest bytes so a run can record the frozen test-set hash.

  A manifest with "shared_store": true is the project's own 60-case set (eval-spec section 8):
  every case runs over all sources, quotas are 9 cases per group (code, paraphrase, vi_en,
  multi_condition, no_evidence) for the dev split, families must not reuse the 12 seed cases'
  families, and the summary table is docs/quality/dev-cases.md.

  It does not run retrieval and does not grade results; the grader is built in L03.
  Exit code: 0 = consistent, 1 = at least one problem, 2 = file missing or not valid JSON.
  ASCII-only so that Windows PowerShell 5.1 and PowerShell 7 parse it identically.

.EXAMPLE
  powershell.exe -NoProfile -File .\scripts\check-eval-manifest.ps1
  pwsh.exe -NoProfile -File .\scripts\check-eval-manifest.ps1 -Manifest .\docs\quality\seed-manifest.json
#>
[CmdletBinding()]
param(
    [string]$Manifest = '',
    [string]$Spec = ''
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
if (-not $Manifest) { $Manifest = Join-Path $root 'docs\quality\seed-manifest.json' }
$seedPath = Join-Path $root 'docs\quality\seed-manifest.json'

$script:problems = New-Object System.Collections.Generic.List[string]
$script:checks = 0
function Assert([bool]$ok, [string]$label) {
    $script:checks++
    if (-not $ok) { $script:problems.Add($label); Write-Output "FAIL  $label" }
}
function Get-Prop($obj, [string]$name, $default = $null) {
    if ($null -eq $obj) { return $default }
    $p = $obj.PSObject.Properties[$name]
    if ($null -eq $p) { return $default }
    return $p.Value
}
function To-Utc($value) {
    if ($null -eq $value) { return $null }
    if ($value -is [datetime]) {
        if ($value.Kind -eq [System.DateTimeKind]::Local) { return $value.ToUniversalTime() }
        return [datetime]::SpecifyKind($value, [System.DateTimeKind]::Utc)
    }
    $styles = [System.Globalization.DateTimeStyles]::AdjustToUniversal -bor [System.Globalization.DateTimeStyles]::AssumeUniversal
    return [datetime]::Parse([string]$value, [System.Globalization.CultureInfo]::InvariantCulture, $styles)
}
function Test-Code([string]$text, [string]$code) {
    return [regex]::IsMatch($text, '(?<![0-9A-Za-z])' + [regex]::Escape($code) + '(?![0-9A-Za-z])')
}
function Get-SourceLines($src) {
    # Canonical fixture layout: line 1 "# title", line 2 empty, line 3 content.
    return @(('# ' + $src.title), '', $src.line3)
}

if (-not (Test-Path -LiteralPath $Manifest -PathType Leaf)) { Write-Output "MISSING $Manifest"; exit 2 }
$bytes = [System.IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Manifest).Path)
$sha = (New-Object System.Security.Cryptography.SHA256Managed).ComputeHash($bytes)
$shaHex = -join ($sha | ForEach-Object { $_.ToString('x2') })
try {
    $m = [System.Text.Encoding]::UTF8.GetString($bytes) | ConvertFrom-Json
} catch {
    Write-Output "INVALID JSON: $($_.Exception.Message)"
    exit 2
}

Assert ((Get-Prop $m 'schema') -eq 'rag-studio/eval-manifest@1') 'schema is rag-studio/eval-manifest@1'
$defaults = Get-Prop $m 'defaults'
Assert ($null -ne $defaults) 'defaults present'
$sources = Get-Prop $m 'sources'
$srcNames = @()
if ($sources) { $srcNames = @($sources.PSObject.Properties | ForEach-Object { $_.Name }) }
$cases = @(Get-Prop $m 'cases' @())
$shared = ((Get-Prop $m 'shared_store' $false) -eq $true)
if (-not $Spec) {
    if ($shared) { $Spec = Join-Path $root 'docs\quality\dev-cases.md' } else { $Spec = Join-Path $root 'docs\quality\eval-spec.md' }
}

$channels = @('internal', 'claude_cloud', 'chatgpt')
$statuses = @('ok', 'no_match', 'conflict', 'insufficient_evidence')

# ---- sources
foreach ($name in $srcNames) {
    $s = $sources.$name
    foreach ($f in @('path', 'title', 'line3', 'revision', 'state', 'effective_from', 'allowed_channels')) {
        Assert ($null -ne (Get-Prop $s $f)) "source $name has $f"
    }
    Assert ((Get-Prop $s 'path' '') -match '^[A-Za-z0-9_./-]+$') "source $name path is neutral ASCII"
    $titleAndPath = ((Get-Prop $s 'path' '') + ' ' + (Get-Prop $s 'title' ''))
    foreach ($ch in @(Get-Prop $s 'allowed_channels' @())) { Assert ($channels -contains $ch) "source $name channel '$ch' known" }
    foreach ($rel in @(Get-Prop $s 'relations' @())) {
        Assert ($srcNames -contains $rel.target) "source $name relation target $($rel.target) exists"
        Assert ($rel.approved -eq $true) "source $name relation to $($rel.target) approved"
        Assert (@('requires', 'supersedes') -contains $rel.type) "source $name relation type '$($rel.type)' known"
    }
}

function Test-Eligible([string]$name, [string[]]$store, [datetime]$asOf, [string]$channel) {
    $s = $sources.$name
    if ($s.state -ne 'published') { return 'not published' }
    $from = To-Utc $s.effective_from
    $to = To-Utc (Get-Prop $s 'effective_to')
    if ($asOf -lt $from) { return 'not yet effective' }
    if ($null -ne $to -and $asOf -ge $to) { return 'expired' }
    foreach ($other in $store) {
        if ($other -eq $name) { continue }
        $o = $sources.$other
        foreach ($rel in @(Get-Prop $o 'relations' @())) {
            if ($rel.type -eq 'supersedes' -and $rel.target -eq $name -and $o.state -eq 'published' -and $asOf -ge (To-Utc $o.effective_from)) {
                return "superseded by $other"
            }
        }
    }
    if (@($s.allowed_channels) -notcontains $channel) { return "not allowed on $channel" }
    return ''
}

# ---- cases
$ids = @($cases | ForEach-Object { $_.id })
Assert (@($ids | Sort-Object -Unique).Count -eq $ids.Count) 'case ids unique'
if ($shared) {
    $split = [string](Get-Prop $m 'split' '')
    Assert ($split -eq 'dev') "shared store manifest is the dev split (found '$split'); the holdout stays outside the repository"
    Assert ($cases.Count -eq 45) "45 dev cases (found $($cases.Count))"
    $quota = @{ code = 9; paraphrase = 9; vi_en = 9; multi_condition = 9; no_evidence = 9 }
} else {
    Assert ($cases.Count -eq 12) "12 cases (found $($cases.Count))"
    $expectIds = @(1..12 | ForEach-Object { 'R{0:D2}' -f $_ })
    Assert ((@(Compare-Object $expectIds $ids)).Count -eq 0) 'case ids are R01..R12'
    $quota = @{ multi_source = 4; code_near_duplicate = 2; vi_diacritics = 1; vi_no_diacritics = 1; no_evidence = 2; cross_file_supersede = 1; wrong_channel = 1 }
}
foreach ($cat in $quota.Keys) {
    $n = @($cases | Where-Object { $_.category -eq $cat }).Count
    Assert ($n -eq $quota[$cat]) "category $cat = $n (expect $($quota[$cat]))"
}

$probeIds = New-Object System.Collections.Generic.List[string]
$probeCount = 0
foreach ($c in $cases) {
    $cid = $c.id
    Assert ([string](Get-Prop $c 'request' '') -ne '') "$cid request"
    $famPattern = '^FAM-[A-Z]+$'
    if ($shared) { $famPattern = '^FAM-[A-Z]+(-[A-Z]+)*$' }
    Assert ([string](Get-Prop $c 'family' '') -match $famPattern) "$cid family"
    $store = @(Get-Prop $c 'store' @())
    if ($shared) {
        Assert ($store.Count -eq 0) "$cid has no own store in a shared store manifest"
        $store = $srcNames
    }
    Assert ($store.Count -gt 0) "$cid store not empty"
    foreach ($s in $store) { Assert ($srcNames -contains $s) "$cid store source $s defined" }
    Assert (@(Get-Prop $c 'answer_rules' @()).Count -gt 0) "$cid answer_rules"
    $probes = @(Get-Prop $c 'probes' @())
    Assert ($probes.Count -gt 0) "$cid has probes"
    foreach ($p in $probes) {
        $probeCount++
        $probeId = [string](Get-Prop $p 'probe' '')
        Assert ($probeId -ne '' -and -not $probeIds.Contains($probeId)) "$cid probe id '$probeId' unique"
        $probeIds.Add($probeId)
        $channel = [string](Get-Prop $p 'channel' $defaults.channel)
        $principal = [string](Get-Prop $p 'principal' $defaults.principal)
        $asOf = To-Utc (Get-Prop $p 'as_of' $defaults.as_of)
        $status = [string](Get-Prop $p 'expect_status' '')
        $budget = [string](Get-Prop $p 'budget' '')
        Assert ($channels -contains $channel) "$probeId channel '$channel'"
        Assert ($principal -ne '') "$probeId principal"
        Assert ($statuses -contains $status) "$probeId expect_status '$status'"
        Assert (@('single', 'multi') -contains $budget) "$probeId budget '$budget'"
        Assert ([string](Get-Prop $p 'stop' '') -ne '') "$probeId stop rule"
        $groups = @(Get-Prop $p 'groups' @())
        $rank = Get-Prop $p 'rank'
        $forbidden = @(Get-Prop $p 'forbidden' @() | ForEach-Object { $_.src })
        if ($c.category -eq 'multi_condition') {
            Assert ($groups.Count -ge 2 -and $groups.Count -le 3 -and $budget -eq 'multi') "$probeId multi-condition has 2-3 groups (fits k=3) and multi budget"
            $gsrc = @($groups | ForEach-Object { @(Get-Prop $_ 'accept' @()) | ForEach-Object { $_.src } } | Sort-Object -Unique)
            Assert ($gsrc.Count -eq $groups.Count) "$probeId each group has its own source (no two groups in one excerpt)"
        } elseif ($c.category -eq 'multi_source') {
            Assert ($groups.Count -ge 2 -and $budget -eq 'multi') "$probeId multi-source has >=2 groups and multi budget"
            if ($groups.Count -ge 2 -and @(Get-Prop $groups[0] 'accept' @()).Count -gt 0 -and @(Get-Prop $groups[1] 'accept' @()).Count -gt 0) {
                $a = $groups[0].accept[0].src; $b = $groups[1].accept[0].src
                $req = @()
                if ($srcNames -contains $a) { $req = @(Get-Prop $sources.$a 'relations' @() | Where-Object { $_.type -eq 'requires' -and $_.target -eq $b }) }
                Assert ($req.Count -eq 1) "$probeId rule $a has approved requires -> exception $b"
            }
        } else {
            Assert ($budget -eq 'single') "$probeId single budget"
        }
        if ($status -eq 'ok') {
            Assert ($groups.Count -ge 1) "$probeId ok probe has evidence groups"
        } else {
            Assert ($groups.Count -eq 0) "$probeId $status probe has no evidence groups"
            Assert ((Get-Prop $rank 'max_hits' -1) -eq 0) "$probeId $status probe requires max_hits 0"
        }
        $accepted = @()
        foreach ($g in $groups) {
            $gl = "$probeId/$($g.id)"
            Assert ([string](Get-Prop $g 'fact' '') -ne '') "$gl fact"
            $acc = @(Get-Prop $g 'accept' @())
            Assert ($acc.Count -ge 1) "$gl accept not empty"
            $lits = @(Get-Prop $g 'must_contain' @()); $codes = @(Get-Prop $g 'must_contain_code' @())
            Assert (($lits.Count + $codes.Count) -ge 1) "$gl has at least one required literal or code"
            foreach ($a in $acc) {
                $accepted += $a.src
                Assert ($store -contains $a.src) "$gl accept $($a.src) in store"
                if ($srcNames -notcontains $a.src) { continue }
                $src = $sources.($a.src)
                Assert ($a.rev -eq $src.revision) "$gl accept $($a.src) revision $($a.rev)"
                $lines = Get-SourceLines $src
                $l0 = [int]$a.lines[0]; $l1 = [int]$a.lines[1]
                Assert ($l0 -ge 1 -and $l1 -ge $l0 -and $l1 -le $lines.Count) "$gl accept $($a.src) lines $l0-$l1 inside file"
                $text = (($lines[($l0 - 1)..($l1 - 1)]) -join "`n").Normalize([System.Text.NormalizationForm]::FormC)
                foreach ($lit in $lits) { Assert ($text.Contains(([string]$lit).Normalize([System.Text.NormalizationForm]::FormC))) "$gl literal '$lit' occurs in $($a.src) L$l0-L$l1" }
                foreach ($code in $codes) { Assert (Test-Code $text $code) "$gl code '$code' occurs with boundary in $($a.src) L$l0-L$l1" }
                $why = Test-Eligible $a.src $store $asOf $channel
                Assert ($why -eq '') "$gl accept $($a.src) eligible at $($asOf.ToString('s'))Z on $channel $(if ($why) { '(' + $why + ')' })"
            }
        }
        foreach ($f in $forbidden) {
            Assert ($store -contains $f) "$probeId forbidden $f in store"
            Assert ($accepted -notcontains $f) "$probeId forbidden $f not also accepted"
        }
        if ($status -eq 'ok' -and $c.category -eq 'cross_file_supersede') {
            foreach ($f in $forbidden) {
                Assert ((Test-Eligible $f $store $asOf $channel) -ne '') "$probeId forbidden $f is ineligible at as_of"
            }
        }
        foreach ($str in @(Get-Prop $p 'forbid_strings' @())) {
            $hay = @($forbidden | ForEach-Object { $s = $sources.$_; $s.path + "`n" + $s.title + "`n" + $s.line3 }) -join "`n"
            Assert ($hay.Contains([string]$str)) "$probeId leak string '$str' occurs in a forbidden source"
        }
        if ($c.category -eq 'wrong_channel' -and $status -eq 'no_match') {
            foreach ($f in $forbidden) { Assert (@($sources.$f.allowed_channels) -notcontains $channel) "$probeId $f not allowed on $channel" }
        }
        $top1 = Get-Prop $rank 'top1'
        if ($top1) { Assert ($groups.Count -ge 1 -and @(@(Get-Prop $groups[0] 'accept' @()) | ForEach-Object { $_.src }) -contains $top1) "$probeId top1 $top1 is in G1" }
        $title = Get-Prop $rank 'title_exact'
        if ($title) { Assert ($top1 -and ($srcNames -contains $top1) -and $sources.$top1.title -ceq $title) "$probeId title_exact matches $top1 title" }
    }
}

# ---- families and spec cross-reference
$fams = @($cases | ForEach-Object { $_.family } | Sort-Object -Unique)
if ($shared) {
    if (Test-Path -LiteralPath $seedPath -PathType Leaf) {
        $seed = [System.IO.File]::ReadAllText($seedPath, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
        $seedFams = @($seed.cases | ForEach-Object { $_.family } | Sort-Object -Unique)
        foreach ($fam in $fams) { Assert ($seedFams -notcontains $fam) "family $fam is not a seed family" }
    } else {
        Assert $false "seed manifest present ($seedPath)"
    }
}
if (Test-Path -LiteralPath $Spec -PathType Leaf) {
    $specText = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $Spec).Path, [System.Text.Encoding]::UTF8)
    foreach ($id in $ids) { Assert ($specText -match ('\| ' + $id + ' \|')) "eval-spec.md has a table row for $id" }
    foreach ($fam in $fams) { Assert ($specText.Contains($fam)) "eval-spec.md names family $fam" }
} else {
    Assert $false "spec file present ($Spec)"
}

Write-Output ''
Write-Output ("cases={0} probes={1} sources={2} families={3}" -f $cases.Count, $probeCount, $srcNames.Count, ($fams -join ','))
Write-Output "sha256=$shaHex"
if ($script:problems.Count -eq 0) {
    Write-Output "RESULT PASS checks=$($script:checks) failures=0"
    exit 0
}
Write-Output "RESULT FAIL checks=$($script:checks) failures=$($script:problems.Count)"
exit 1
