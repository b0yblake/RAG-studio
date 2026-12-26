#Requires -Version 7.2
<#
.SYNOPSIS
L07 evaluation run: one retrieval mode over a frozen evaluation manifest,
graded by the K01 grader and summed up as the K05 figures.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\eval.ps1 -Mode keyword -Split dev
pwsh.exe -NoProfile -File .\scripts\eval.ps1 -Mode hybrid -Split dev -ModelDir <dir> -RuntimeDir <dir> -RerankerDir <dir>

Runs the ignored test apps/hub/tests/eval_run.rs (cargo test --locked):
it loads every source of the manifest into a temporary store through the
same publish path as the Hub, embeds every chunk with the real model for
vector and hybrid, and for each probe searches at k = 3 (the default, the
excerpts an AI really receives) and at k = 5 (explicit, for Hit@5 and
MRR@5). The mode is always asked explicitly, so a run never falls back to
keywords silently: an unavailable branch is an error, and every reply
records the mode it really ran.

Before the run:
- check-eval-manifest.ps1 must pass on the manifest;
- -Split dev needs docs/quality/dev-manifest.sha256 to name the SHA-256 of
  the manifest bytes: the user approves the 45 dev cases and then the hash
  is locked (D19). Without that lock the dev set is not measured (exit 3);
- vector and hybrid need the real model files outside the repo (-ModelDir,
  -RuntimeDir or RAG_TEST_MODEL_DIR, RAG_TEST_RUNTIME_DIR); without them the
  run is BLOCKED (exit 4). No mock stands in for the model;
- hybrid also needs the reranker (-RerankerDir or RAG_TEST_RERANKER_DIR), as
  a Hub that has one published (ADR 0010). -NoReranker measures the RRF order
  alone; result.json always says which of the two ran.

-Compare (hybrid with the reranker, L13-T03) asks every probe twice on the
same snapshot with the same query vector, in RRF order and reranked, and says
whether the reranker is worth keeping: MRR@5 at least 0.02 higher, no fewer
Hit@5, Complete@3 and refusals, no more wrong acceptances, no larger replies
than K06 allows, and its p95 within its time budget. A condition missed is
exit 1, and so is a decision other than the one locked in
tests/eval/retrieval-config.json. The p95 under load is measured by bench.ps1.

-Without relations|headings leaves one thing out of the temporary store, to
see what it brings (K05). Such a run cannot meet -RequireK05.

Output (never committed, under artifacts/): report.json (the runner's
report: manifest hash, mode, k, branch size, RRF constant, similarity
floor, chunker, model, store, embedding count and time, query and search
p50/p95, reply bytes, per-group summary and every probe), run.log and
result.json (this script's verdict). No machine path is written into
report.json or result.json.

K05 (dev only, PLAN 7.1): Hit@5 >= 33/36, MRR@5 >= 0.75, Complete@3 of the
multi_condition group >= 8/9, no_evidence refused 9/9. -RequireK05 turns a
miss into exit 1; without it the figures are only reported.

Exit code: 0 = run done (and K05 met when -RequireK05), 1 = run failed, a
reply ran in another mode, or K05 missed with -RequireK05, 2 = manifest
missing or invalid, 3 = dev set not locked, 4 = model files missing.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('keyword', 'vector', 'hybrid')][string]$Mode,
    [ValidateSet('dev', 'seed')][string]$Split = 'dev',
    [string]$Manifest = '',
    [string]$ModelDir = $env:RAG_TEST_MODEL_DIR,
    [string]$RuntimeDir = $env:RAG_TEST_RUNTIME_DIR,
    [string]$RerankerDir = $env:RAG_TEST_RERANKER_DIR,
    [switch]$NoReranker,
    [ValidateSet('', 'relations', 'headings')][string]$Without = '',
    [double]$MinSimilarity = [double]::NaN,
    [double]$MinCoverage = [double]::NaN,
    [double]$MinBest = [double]::NaN,
    [double]$MinEach = [double]::NaN,
    [string]$OutDir = '',
    [switch]$Compare,
    [switch]$RequireK05
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)

function Write-Verdict([string]$Status, [int]$Code, [hashtable]$Extra) {
    $result = [ordered]@{
        status = $Status
        exit = $Code
        mode = $Mode
        split = $Split
        finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    }
    foreach ($key in $Extra.Keys) { $result[$key] = $Extra[$key] }
    if ($script:out) {
        $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $script:out 'result.json') -Encoding utf8NoBOM
    }
    Write-Host "eval: $Status (exit $Code)"
    exit $Code
}

function Get-RepoRelative([string]$Path) {
    # Outside the repo only the file name is kept: no machine path in a result.
    $relative = [System.IO.Path]::GetRelativePath($root, $Path)
    if ($relative.StartsWith('..') -or [System.IO.Path]::IsPathRooted($relative)) { return (Split-Path -Leaf $Path) }
    $relative.Replace('\', '/')
}

$script:out = ''
if (-not $Manifest) {
    $Manifest = Join-Path $root ($Split -eq 'dev' ? 'docs\quality\dev-manifest.json' : 'docs\quality\seed-manifest.json')
}
if (-not (Test-Path -LiteralPath $Manifest -PathType Leaf)) {
    Write-Host "eval: manifest not found: $Manifest"
    exit 2
}
$Manifest = (Resolve-Path -LiteralPath $Manifest).Path
$sha = (Get-FileHash -LiteralPath $Manifest -Algorithm SHA256).Hash.ToLowerInvariant()
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
if (-not $OutDir) {
    $OutDir = Join-Path $root "artifacts\checks\eval\$stamp-$Split-$Mode"
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$script:out = (Resolve-Path -LiteralPath $OutDir).Path
$rerank = $Mode -eq 'hybrid' -and -not $NoReranker
if ($Compare -and (-not $rerank -or $Without)) {
    Write-Host 'eval: -Compare needs -Mode hybrid with the reranker, and nothing left out'
    exit 2
}
$base = @{ manifest = (Get-RepoRelative $Manifest); manifest_sha256 = $sha; reranker = $rerank; without = $Without }
function Format-Number([double]$Value) {
    [double]::IsNaN($Value) ? '' : $Value.ToString([System.Globalization.CultureInfo]::InvariantCulture)
}

# 1. The manifest is consistent.
$check = Join-Path $root 'scripts\check-eval-manifest.ps1'
& pwsh.exe -NoProfile -File $check -Manifest $Manifest *> (Join-Path $script:out 'manifest-check.log')
if ($LASTEXITCODE -ne 0) {
    Write-Verdict 'MANIFEST_INVALID' 2 ($base + @{ detail = "check-eval-manifest exit $LASTEXITCODE (manifest-check.log)" })
}

# 2. The dev set is measured only once the user approved it and its hash is locked (D19).
if ($Split -eq 'dev') {
    $lockFile = Join-Path $root 'docs\quality\dev-manifest.sha256'
    if (-not (Test-Path -LiteralPath $lockFile -PathType Leaf)) {
        Write-Verdict 'NOT_LOCKED' 3 ($base + @{ detail = 'docs/quality/dev-manifest.sha256 missing: the dev set is not approved and locked yet (D19)' })
    }
    $locked = ((Get-Content -LiteralPath $lockFile -TotalCount 1) -split '\s+')[0].ToLowerInvariant()
    if ($locked -ne $sha) {
        Write-Verdict 'NOT_LOCKED' 3 ($base + @{ detail = "manifest SHA-256 $sha differs from the locked $locked" })
    }
}

# 3. Vector and hybrid need the real model; nothing stands in for it.
if ($Mode -ne 'keyword') {
    $missing = @()
    if (-not $ModelDir -or -not (Test-Path -LiteralPath (Join-Path $ModelDir 'model.onnx') -PathType Leaf)) { $missing += 'model (-ModelDir with model.onnx)' }
    if (-not $RuntimeDir -or -not (Test-Path -LiteralPath (Join-Path $RuntimeDir 'onnxruntime.dll') -PathType Leaf)) { $missing += 'runtime (-RuntimeDir with onnxruntime.dll)' }
    if ($rerank -and (-not $RerankerDir -or -not (Test-Path -LiteralPath (Join-Path $RerankerDir 'onnx\model_int8.onnx') -PathType Leaf))) { $missing += 'reranker (-RerankerDir with onnx/model_int8.onnx, or -NoReranker)' }
    if ($missing) {
        Write-Verdict 'BLOCKED' 4 ($base + @{ detail = 'missing ' + ($missing -join ', ') })
    }
}

# 4. The run.
$report = Join-Path $script:out 'report.json'
$log = Join-Path $script:out 'run.log'
$saved = @{}
$vars = @{
    RAG_EVAL_MANIFEST = $Manifest
    RAG_EVAL_MODE = $Mode
    RAG_EVAL_OUT = $report
    RAG_EVAL_MIN_SIMILARITY = (Format-Number $MinSimilarity)
    RAG_EVAL_MIN_COVERAGE = (Format-Number $MinCoverage)
    RAG_EVAL_MIN_BEST = (Format-Number $MinBest)
    RAG_EVAL_MIN_EACH = (Format-Number $MinEach)
    RAG_EVAL_TRACE = ''
    RAG_EVAL_COMPARE = ($Compare ? '1' : '')
    RAG_EVAL_WITHOUT = $Without
    RAG_TEST_MODEL_DIR = ($Mode -eq 'keyword' ? '' : $ModelDir)
    RAG_TEST_RUNTIME_DIR = ($Mode -eq 'keyword' ? '' : $RuntimeDir)
    RAG_TEST_RERANKER_DIR = ($rerank ? $RerankerDir : '')
}
foreach ($name in $vars.Keys) {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name)
    [Environment]::SetEnvironmentVariable($name, $vars[$name])
}
$started = Get-Date
try {
    $ErrorActionPreference = 'Continue'
    & cargo test --locked -p rag-hub --test eval_run -- --ignored --nocapture --exact evaluation_run 2>&1 |
        ForEach-Object { "$_" } | Set-Content -LiteralPath $log -Encoding utf8NoBOM
    $cargoExit = $LASTEXITCODE
} finally {
    $ErrorActionPreference = 'Stop'
    foreach ($name in $saved.Keys) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
}
$seconds = [math]::Round(((Get-Date) - $started).TotalSeconds, 1)
if ($cargoExit -ne 0 -or -not (Test-Path -LiteralPath $report -PathType Leaf)) {
    Get-Content -LiteralPath $log -Tail 30 | Write-Host
    Write-Verdict 'RUN_FAILED' 1 ($base + @{ detail = "cargo test exit $cargoExit (run.log)"; seconds = $seconds })
}

# 5. What ran, per group.
$data = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json -AsHashtable
if ($data.manifest_sha256 -ne $sha) {
    Write-Verdict 'RUN_FAILED' 1 ($base + @{ detail = 'the report names another manifest' })
}
function Format-Frac($f) { "$($f.num)/$($f.den)" }
Write-Host ''
Write-Host ("{0,-20} {1,7} {2,7} {3,7} {4,7} {5,6} {6,8} {7,5} {8,6} {9,7}  modes" -f 'group', 'Hit@3', 'Grp@3', 'Cmp@3', 'Hit@5', 'MRR@5', 'refused', 'wrong', 'errors', 'pass')
foreach ($name in $data.summary.Keys) {
    $s = $data.summary[$name]
    $modes = ($s.modes.Keys | ForEach-Object { "$_=$($s.modes[$_])" }) -join ' '
    Write-Host ("{0,-20} {1,7} {2,7} {3,7} {4,7} {5,6:N3} {6,8} {7,5} {8,6} {9,7}  {10}" -f $name, (Format-Frac $s.hit_at3), (Format-Frac $s.groups_at3), (Format-Frac $s.complete_at3), (Format-Frac $s.hit_at5), $s.mrr_at5, (Format-Frac $s.refused), $s.accepted_wrongly, $s.errors, (Format-Frac $s.passed), $modes)
}
$q = $data.queries
Write-Host ("query embeddings {0} (p50 {1:N1} ms, p95 {2:N1} ms) | search p50 {3:N1} ms, p95 {4:N1} ms | reply k=3 mean {5:N0} B, max {6:N0} B | document embeddings {7}" -f $q.query_embeddings, $q.query_ms_p50, $q.query_ms_p95, $q.search_ms_p50, $q.search_ms_p95, $q.reply_bytes_k3_mean, $q.reply_bytes_k3_max, $data.embedding.document_embeddings)
$r = $data.reranker
if ($r) {
    Write-Host ("reranker {0} | best >= {1}, each >= {2} | {3} questions, p50 {4:N0} ms, p95 {5:N0} ms, max {6:N0} ms, over the {7:N0} ms budget: {8}" -f $r.name, $r.min_best, $r.min_each, $r.questions_scored, $r.ms_p50, $r.ms_p95, $r.ms_max, $r.budget_ms, $r.over_budget)
} elseif ($Mode -eq 'hybrid') {
    Write-Host 'reranker: none (RRF order)'
}

$all = $data.summary['all']
$problems = @()
if ($RequireK05 -and $Without) { $problems += "-Without $Without does not measure the Hub as it is" }
if ($rerank -ne [bool]$r) { $problems += 'the report does not match the reranker asked for' }
$otherModes = @($all.modes.Keys | Where-Object { $_ -ne $Mode })
if ($otherModes) { $problems += "replies ran in another mode: $($otherModes -join ', ')" }
if ($all.errors -gt 0) { $problems += "$($all.errors) probe(s) got an error instead of a reply" }

# 6. K05 on the dev set (PLAN 7.1).
$k05 = $null
if ($Split -eq 'dev') {
    $get = { param($group) if ($data.summary.ContainsKey($group)) { $data.summary[$group] } else { $null } }
    $multi = & $get 'multi_condition'
    $none = & $get 'no_evidence'
    $checks = [ordered]@{
        hit_at5 = @{ value = (Format-Frac $all.hit_at5); pass = ($all.hit_at5.den -eq 36 -and $all.hit_at5.num -ge 33) }
        mrr_at5 = @{ value = [math]::Round($all.mrr_at5, 3); pass = ($all.mrr_at5 -ge 0.75) }
        complete_at3_multi = @{ value = ($multi ? (Format-Frac $multi.complete_at3) : 'absent'); pass = ($null -ne $multi -and $multi.complete_at3.den -eq 9 -and $multi.complete_at3.num -ge 8) }
        no_evidence_refused = @{ value = ($none ? (Format-Frac $none.refused) : 'absent'); pass = ($null -ne $none -and $none.refused.den -eq 9 -and $none.refused.num -eq 9) }
    }
    $met = -not ($checks.Values | Where-Object { -not $_.pass })
    $k05 = @{ met = $met; checks = $checks }
    Write-Host ''
    foreach ($name in $checks.Keys) {
        Write-Host ("K05 {0,-20} {1,-8} {2}" -f $name, $checks[$name].value, ($checks[$name].pass ? 'PASS' : 'FAIL'))
    }
    if ($RequireK05 -and -not $met) { $problems += 'K05 not met on the dev set' }
} else {
    Write-Host 'K05: not judged on the seed split (dev only)'
}

# 7. Whether the reranker is worth keeping (PLAN L13-T03).
$decision = $null
if ($Compare) {
    $c = $data.compared
    $conditions = @($c.conditions | ForEach-Object { [ordered]@{ name = $_.name; rrf = [math]::Round($_.rrf, 3); reranked = [math]::Round($_.reranked, 3); met = $_.met } })
    $conditions += [ordered]@{ name = 'reply_bytes_max'; rrf = $c.rrf_reply_bytes_k3_max; reranked = $q.reply_bytes_k3_max; met = ($q.reply_bytes_k3_max -le 12KB) }
    $conditions += [ordered]@{ name = 'rerank_p95_ms'; rrf = 0; reranked = [math]::Round($r.ms_p95); met = ($r.ms_p95 -le $r.budget_ms) }
    $keep = -not ($conditions | Where-Object { -not $_.met })
    $decision = [ordered]@{ keep = $keep; conditions = $conditions; probes_changed = $c.changed.Count }
    Write-Host ''
    foreach ($one in $conditions) { Write-Host ("L13-T03 {0,-17} RRF {1,8}  reranked {2,8}  {3}" -f $one.name, $one.rrf, $one.reranked, ($one.met ? 'PASS' : 'FAIL')) }
    Write-Host ("decision on this set: {0}" -f ($keep ? 'keep the reranker' : 'RRF order'))
    if (-not $keep) { $problems += 'the reranker does not meet every condition of L13-T03' }
    $locked = (Get-Content -LiteralPath (Join-Path $root 'tests/eval/retrieval-config.json') -Raw | ConvertFrom-Json).reranker.enabled
    if ($locked -ne $keep) { $problems += "tests/eval/retrieval-config.json has reranker.enabled $locked" }
}

$extra = $base + @{
    seconds = $seconds
    report = (Get-RepoRelative $report)
    passed = (Format-Frac $all.passed)
    modes = $all.modes
    k05 = $k05
    rerank_decision = $decision
    problems = $problems
}
if ($problems) {
    $problems | ForEach-Object { Write-Host "problem: $_" }
    Write-Verdict 'FAIL' 1 $extra
}
Write-Verdict 'DONE' 0 $extra
