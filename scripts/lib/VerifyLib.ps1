# Parsers and evaluators shared by scripts/verify.ps1 and its self-test.
# Pure functions: no process is started here.

Set-StrictMode -Version Latest

function Read-CargoTestOutput {
    <#
    Parses `cargo test` text output. Returns per-test results keyed as
    "<target>::<test name>" and the summed `test result:` lines.
    #>
    param([AllowEmptyCollection()][string[]]$Lines = @())
    $target = '?'
    $results = [ordered]@{}
    $summary = [ordered]@{ suites = 0; passed = 0; failed = 0; ignored = 0; filtered_out = 0 }
    foreach ($line in $Lines) {
        if ($line -match '^\s*Running (?:unittests )?\S+ \((?<exe>[^)]+)\)') {
            $stem = [System.IO.Path]::GetFileNameWithoutExtension($Matches['exe'])
            $target = $stem -replace '-[0-9a-f]{8,}$', ''
            continue
        }
        if ($line -match '^\s*Doc-tests (?<name>\S+)') {
            $target = 'doc:' + $Matches['name']
            continue
        }
        if ($line -match '^test (?<name>.+?) \.\.\. (?<result>ok|FAILED|ignored)\b') {
            $results["$target::$($Matches['name'])"] = $Matches['result']
            continue
        }
        if ($line -match '^test result: \w+\. (?<p>\d+) passed; (?<f>\d+) failed; (?<i>\d+) ignored; \d+ measured; (?<x>\d+) filtered out') {
            $summary.suites++
            $summary.passed += [int]$Matches['p']
            $summary.failed += [int]$Matches['f']
            $summary.ignored += [int]$Matches['i']
            $summary.filtered_out += [int]$Matches['x']
        }
    }
    [pscustomobject]@{ Results = $results; Summary = $summary }
}

function Test-SuiteResult {
    <#
    Decides PASS/FAIL for one suite. Never PASS when: the process failed,
    any test failed, nothing passed (empty or filtered-to-zero suite), fewer
    tests than the manifest minimum, or a required test is missing, failed
    or ignored.
    #>
    param(
        [Parameter(Mandatory)][int]$ExitCode,
        [Parameter(Mandatory)][int]$Passed,
        [Parameter(Mandatory)][int]$Failed,
        [Parameter(Mandatory)][System.Collections.IDictionary]$Results,
        [Parameter(Mandatory)][int]$MinTests,
        [AllowEmptyCollection()][string[]]$Required = @(),
        [string]$OkValue = 'ok'
    )
    $problems = [System.Collections.Generic.List[string]]::new()
    if ($ExitCode -ne 0) { $problems.Add("process exit code $ExitCode") }
    if ($Failed -gt 0) { $problems.Add("$Failed test(s) failed") }
    if ($Passed -le 0) { $problems.Add('no test passed (empty or filtered-to-zero suite)') }
    elseif ($Passed -lt $MinTests) { $problems.Add("only $Passed test(s) passed, manifest requires at least $MinTests") }
    foreach ($name in $Required) {
        if (-not $Results.Contains($name)) { $problems.Add("required test missing: $name") }
        elseif ($Results[$name] -ne $OkValue) { $problems.Add("required test not passing ($($Results[$name])): $name") }
    }
    [pscustomobject]@{
        Status   = if ($problems.Count -eq 0) { 'PASS' } else { 'FAIL' }
        Problems = @($problems)
    }
}

function Read-VitestJson {
    # Reads the JSON reporter file of `vitest run`.
    param([Parameter(Mandatory)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        return [pscustomobject]@{ Found = $false; Passed = 0; Failed = 0; Total = 0; Results = [ordered]@{} }
    }
    $json = Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json -Depth 50
    $results = [ordered]@{}
    foreach ($file in @($json.testResults)) {
        foreach ($assertion in @($file.assertionResults)) {
            $results[$assertion.fullName] = $assertion.status
        }
    }
    [pscustomobject]@{
        Found   = $true
        Passed  = [int]$json.numPassedTests
        Failed  = [int]$json.numFailedTests
        Total   = [int]$json.numTotalTests
        Results = $results
    }
}

function Get-SanitizedText {
    # Removes machine-specific absolute paths from text kept in reports.
    param([AllowEmptyString()][string]$Text, [Parameter(Mandatory)][string]$RepoRoot)
    if ([string]::IsNullOrEmpty($Text)) { return $Text }
    $out = $Text.Replace($RepoRoot, '.')
    foreach ($pair in @(@($env:TEMP, '%TEMP%'), @($env:USERPROFILE, '%USERPROFILE%'), @($env:COMPUTERNAME, '%COMPUTERNAME%'), @($env:USERNAME, '%USERNAME%'))) {
        if ($pair[0]) { $out = $out.Replace($pair[0], $pair[1]) }
    }
    return $out
}
