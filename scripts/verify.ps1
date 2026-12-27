#Requires -Version 7.2
<#
.SYNOPSIS
RAG Studio release checks for one gate.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L01
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L02
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L03
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L04
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L05
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L06
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L07 (needs the real models, see scripts/eval.ps1)
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L08 (the same models, and Microsoft Edge)
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L09 (also `npm.cmd ci --ignore-scripts` in scripts/lab-mcp)
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L10 (also WebView2; opens the desktop app for about half a minute)
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L11 (also Git; opens the desktop app once more, for about a minute)
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L12
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L13 (also the load bench: on mains power, with nothing else running)
pwsh.exe -NoProfile -File .\scripts\verify.ps1 -Gate L14 (also a restore rehearsal and one minute of the soak; the two hours are a run of their own)

A gate also runs the required tests of every earlier implemented gate
(regression).

Exit codes: 0 PASS · 1 FAIL (a check failed) · 2 usage or environment error
(unknown gate, gate without checks, missing tool or manifest).

A gate never passes on an empty or filtered-to-zero suite, a missing
required test, or a native command whose exit code was not checked.
Report: artifacts/checks/<gate>/<run>/result.json (outside Git, filtered:
no user name, host name or absolute paths).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Gate,
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')
. (Join-Path $PSScriptRoot 'lib/WebRender.ps1')

$GatePattern = '^(L0[0-9]|L1[0-6]|E0[1-4])$'
# Gates whose suites exist. Extend phase by phase; never add a gate here
# before its checks are written.
$ImplementedGates = @('L01', 'L02', 'L03', 'L04', 'L05', 'L06', 'L07', 'L08', 'L09', 'L10', 'L11', 'L12', 'L13', 'L14')

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("verify: $Message")
    exit 2
}

if ($Gate -cnotmatch $GatePattern) { Exit-Usage "unknown gate '$Gate' (expected L00-L16 or E01-E04)" }
if ($Gate -eq 'L00') { Exit-Usage 'L00 is checked directly with the commands in PLAN.md (L00); verify.ps1 starts at L01' }
if ($ImplementedGates -notcontains $Gate) { Exit-Usage "gate $Gate has no checks yet; it cannot pass until its suite is added to verify.ps1" }

$ManifestPath = Join-Path $PSScriptRoot "verify/$Gate.manifest.json"
if (-not (Test-Path -LiteralPath $ManifestPath)) { Exit-Usage "manifest missing: scripts/verify/$Gate.manifest.json" }
try { $Manifest = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json -Depth 20 }
catch { Exit-Usage "manifest is not valid JSON: scripts/verify/$Gate.manifest.json" }
foreach ($key in 'gate', 'rust', 'web') {
    if (-not $Manifest.PSObject.Properties[$key]) { Exit-Usage "manifest has no '$key'" }
}
$HasRecovery = $ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L14')
$HasLoad = $ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L13')
$HasKnowledge = $ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L12')
$HasSync = $ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L11')
$HasDesktop = $ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L10')
if ($HasDesktop -and -not $Manifest.PSObject.Properties['desktop']) { Exit-Usage "manifest has no 'desktop'" }
if ($Manifest.gate -ne $Gate) { Exit-Usage "manifest is for gate $($Manifest.gate), not $Gate" }

# Earlier gates stay green: their required tests join this gate's list.
$RequiredRust = [System.Collections.Generic.List[string]]::new()
$RequiredWeb = [System.Collections.Generic.List[string]]::new()
$RequiredDesktop = [System.Collections.Generic.List[string]]::new()
foreach ($earlier in $ImplementedGates[0..([array]::IndexOf($ImplementedGates, $Gate))]) {
    $path = Join-Path $PSScriptRoot "verify/$earlier.manifest.json"
    if (-not (Test-Path -LiteralPath $path)) { Exit-Usage "manifest missing: scripts/verify/$earlier.manifest.json" }
    try { $m = Get-Content -LiteralPath $path -Raw -Encoding UTF8 | ConvertFrom-Json -Depth 20 }
    catch { Exit-Usage "manifest is not valid JSON: scripts/verify/$earlier.manifest.json" }
    foreach ($name in @($m.rust.required)) { if (-not $RequiredRust.Contains($name)) { $RequiredRust.Add($name) } }
    foreach ($name in @($m.web.required)) { if (-not $RequiredWeb.Contains($name)) { $RequiredWeb.Add($name) } }
    if ($m.PSObject.Properties['desktop']) { foreach ($name in @($m.desktop.required)) { if (-not $RequiredDesktop.Contains($name)) { $RequiredDesktop.Add($name) } } }
}

if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }

$RunDir = Join-Path $RepoRoot "artifacts/checks/$Gate/$RunId"
$LogDir = Join-Path $RunDir 'logs'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$StartedAt = Get-Date
$Steps = [System.Collections.Generic.List[object]]::new()
$Counts = [ordered]@{}

function Get-RelativePath([string]$Path) {
    return [System.IO.Path]::GetRelativePath($RepoRoot, $Path).Replace('\', '/')
}

function Invoke-Native {
    <# Runs a native command from the repo root, logs its output and returns
       the exit code read immediately after the process ends.

       -OneStream sends stderr into the same OS pipe as stdout (cmd.exe 2>&1)
       so lines keep the order in which they were written. Needed for
       `cargo test`: cargo names each test binary on stderr while the tests
       report on stdout; read as two pipes, a "Running" line can arrive
       before the previous binary's results and the results would be
       credited to the wrong target. Arguments must then be plain words. #>
    param(
        [Parameter(Mandatory)][string]$LogName,
        [Parameter(Mandatory)][string]$Command,
        [string[]]$Arguments = @(),
        [hashtable]$Environment = @{},
        [switch]$OneStream
    )
    if ($OneStream) {
        foreach ($word in @($Command) + $Arguments) {
            if ($word -notmatch '^[A-Za-z0-9._:=/-]+$') { throw "Invoke-Native -OneStream takes plain words only: '$word'" }
        }
    }
    $log = Join-Path $LogDir "$LogName.log"
    $saved = @{}
    foreach ($key in $Environment.Keys) {
        $saved[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $Environment[$key])
    }
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    Push-Location -LiteralPath $RepoRoot
    try {
        $global:LASTEXITCODE = -999
        $lines = if ($OneStream) {
            # PowerShell quotes the one argument; /s makes cmd drop those quotes.
            @(& cmd.exe /d /s /c (((@($Command) + $Arguments) -join ' ') + ' 2>&1') | ForEach-Object { "$_" })
        }
        else {
            @(& $Command @Arguments 2>&1 | ForEach-Object { "$_" })
        }
        $code = $global:LASTEXITCODE
    }
    finally {
        Pop-Location
        $ErrorActionPreference = $previousPreference
        foreach ($key in $saved.Keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key]) }
    }
    if ($null -eq $code -or $code -eq -999) { $code = -1 }
    Set-Content -LiteralPath $log -Value $lines -Encoding utf8
    return [pscustomobject]@{ ExitCode = [int]$code; Lines = $lines; Log = (Get-RelativePath $log) }
}

function Invoke-Step {
    param([Parameter(Mandatory)][string]$Name, [Parameter(Mandatory)][scriptblock]$Body)
    Write-Host ("[{0}] {1} ..." -f (Get-Date -Format 'HH:mm:ss'), $Name)
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        $outcome = & $Body
        if ($null -eq $outcome -or -not $outcome.PSObject.Properties['Status']) {
            $outcome = [pscustomobject]@{ Status = 'FAIL'; Detail = 'step returned no status' }
        }
    }
    catch {
        $outcome = [pscustomobject]@{ Status = 'FAIL'; Detail = "exception: $($_.Exception.Message)" }
    }
    $watch.Stop()
    $entry = [ordered]@{
        name        = $Name
        status      = $outcome.Status
        duration_ms = [int]$watch.Elapsed.TotalMilliseconds
    }
    foreach ($property in 'Command', 'ExitCode', 'Log', 'Counts', 'Detail', 'Checks') {
        if ($outcome.PSObject.Properties[$property] -and $null -ne $outcome.$property) {
            $value = $outcome.$property
            if ($value -is [string]) { $value = Get-SanitizedText -Text $value -RepoRoot $RepoRoot }
            elseif ($value -is [System.Array]) { $value = @($value | ForEach-Object { if ($_ -is [string]) { Get-SanitizedText -Text $_ -RepoRoot $RepoRoot } else { $_ } }) }
            $entry[$property.ToLowerInvariant() -replace 'exitcode', 'exit_code'] = $value
        }
    }
    $Steps.Add([pscustomobject]$entry)
    $color = if ($outcome.Status -eq 'PASS') { 'Green' } else { 'Red' }
    Write-Host ("    {0} ({1} ms)" -f $outcome.Status, $entry.duration_ms) -ForegroundColor $color
    if ($outcome.Status -ne 'PASS' -and $outcome.PSObject.Properties['Detail']) {
        foreach ($line in @($outcome.Detail)) { Write-Host "    - $line" -ForegroundColor Red }
    }
}

function Step-Native {
    # A step that passes only when the native command exits 0.
    param([string]$LogName, [string]$Command, [string[]]$Arguments, [hashtable]$Environment = @{})
    $run = Invoke-Native -LogName $LogName -Command $Command -Arguments $Arguments -Environment $Environment
    [pscustomobject]@{
        Status   = if ($run.ExitCode -eq 0) { 'PASS' } else { 'FAIL' }
        Command  = "$Command $($Arguments -join ' ')"
        ExitCode = $run.ExitCode
        Log      = $run.Log
        Detail   = if ($run.ExitCode -ne 0) { @($run.Lines | Select-Object -Last 15) } else { $null }
    }
}

function Write-Report([string]$Result, [int]$ExitCode) {
    $report = [ordered]@{
        schema      = 1
        gate        = $Gate
        run_id      = $RunId
        started_at  = $StartedAt.ToString('o')
        finished_at = (Get-Date).ToString('o')
        result      = $Result
        exit_code   = $ExitCode
        environment = $script:EnvironmentInfo
        counts      = $Counts
        steps       = @($Steps)
    }
    $path = Join-Path $RunDir 'result.json'
    $report | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $path -Encoding utf8
    return $path
}

# ---------------------------------------------------------------- preflight
$script:EnvironmentInfo = [ordered]@{ os = [System.Environment]::OSVersion.VersionString; pwsh = $PSVersionTable.PSVersion.ToString() }
$missing = @('cargo', 'rustc', 'node', 'npm.cmd') | Where-Object { -not (Get-Command $_ -ErrorAction SilentlyContinue) }
if ($missing) {
    $Steps.Add([pscustomobject]@{ name = 'preflight'; status = 'ERROR'; detail = "missing tools: $($missing -join ', ')" })
    $null = Write-Report -Result 'ERROR' -ExitCode 2
    Exit-Usage "missing tools: $($missing -join ', ')"
}
$toolchainFile = Join-Path $RepoRoot 'rust-toolchain.toml'
$pinned = if (Test-Path -LiteralPath $toolchainFile) { ([regex]::Match((Get-Content -LiteralPath $toolchainFile -Raw), 'channel\s*=\s*"([^"]+)"')).Groups[1].Value } else { '' }
Push-Location -LiteralPath $RepoRoot
try {
    $script:EnvironmentInfo.rustc = (& rustc --version)
    $script:EnvironmentInfo.node = (& node --version)
    $script:EnvironmentInfo.npm = (& npm.cmd --version)
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed (is Cargo.lock up to date?)' }
}
finally { Pop-Location }
$TargetDir = $metadata.target_directory
$WorkspaceVersion = ([regex]::Match((Get-Content -LiteralPath (Join-Path $RepoRoot 'Cargo.toml') -Raw), '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')).Groups[1].Value
$script:EnvironmentInfo.workspace_version = $WorkspaceVersion

Write-Host "verify $Gate · run $RunId"
Invoke-Step 'preflight' {
    $problems = @()
    if (-not $pinned) { $problems += 'rust-toolchain.toml has no channel' }
    elseif ($script:EnvironmentInfo.rustc -notmatch "^rustc $([regex]::Escape($pinned)) ") { $problems += "rustc is '$($script:EnvironmentInfo.rustc)', toolchain pins $pinned" }
    foreach ($file in 'Cargo.lock', 'apps/web/package-lock.json', 'rust-toolchain.toml') {
        if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $file))) { $problems += "missing $file" }
    }
    if (-not $WorkspaceVersion) { $problems += 'workspace version not found in Cargo.toml' }
    [pscustomobject]@{ Status = if ($problems) { 'FAIL' } else { 'PASS' }; Detail = $problems }
}

# --------------------------------------------------------------- Rust suite
Invoke-Step 'rust-fmt' { Step-Native 'rust-fmt' 'cargo' @('fmt', '--all', '--check') }
Invoke-Step 'rust-clippy' { Step-Native 'rust-clippy' 'cargo' @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings') }
Invoke-Step 'rust-build' { Step-Native 'rust-build' 'cargo' @('build', '--workspace', '--locked') }

$script:RustRun = $null
Invoke-Step 'rust-test' {
    $run = Invoke-Native -LogName 'rust-test' -Command 'cargo' -Arguments @('test', '--workspace', '--locked', '--no-fail-fast') -OneStream
    $parsed = Read-CargoTestOutput -Lines $run.Lines
    $script:RustRun = $parsed
    $verdict = Test-SuiteResult -ExitCode $run.ExitCode -Passed $parsed.Summary.passed -Failed $parsed.Summary.failed `
        -Results $parsed.Results -MinTests ([int]$Manifest.rust.min_tests) -Required @($RequiredRust)
    $Counts.rust_tests_passed = $parsed.Summary.passed
    $Counts.rust_tests_failed = $parsed.Summary.failed
    $Counts.rust_tests_ignored = $parsed.Summary.ignored
    [pscustomobject]@{
        Status = $verdict.Status; Command = 'cargo test --workspace --locked --no-fail-fast'; ExitCode = $run.ExitCode; Log = $run.Log
        Counts = $parsed.Summary; Detail = $verdict.Problems
    }
}

# ---------------------------------------------------------------- Web suite
$WebDir = Join-Path $RepoRoot 'apps/web'
Invoke-Step 'web-ci' { Step-Native 'web-ci' 'npm.cmd' @('--prefix', 'apps/web', 'ci') }
Invoke-Step 'web-typecheck' { Step-Native 'web-typecheck' 'npm.cmd' @('--prefix', 'apps/web', 'run', 'typecheck') }
Invoke-Step 'web-lint' { Step-Native 'web-lint' 'npm.cmd' @('--prefix', 'apps/web', 'run', 'lint') }

function Invoke-Vitest {
    param([string]$LogName, [string[]]$Extra = @(), [hashtable]$Environment = @{}, [string]$App = 'apps/web')
    $jsonPath = Join-Path $LogDir "$LogName.vitest.json"
    Remove-Item -LiteralPath $jsonPath -ErrorAction SilentlyContinue
    $arguments = @('--prefix', $App, 'run', 'test', '--', '--reporter=default', '--reporter=json', "--outputFile.json=$jsonPath") + $Extra
    $run = Invoke-Native -LogName $LogName -Command 'npm.cmd' -Arguments $arguments -Environment $Environment
    $parsed = Read-VitestJson -Path $jsonPath
    [pscustomobject]@{ Run = $run; Parsed = $parsed }
}

$script:WebRun = $null
Invoke-Step 'web-test' {
    $vitest = Invoke-Vitest -LogName 'web-test'
    $script:WebRun = $vitest.Parsed
    $verdict = Test-SuiteResult -ExitCode $vitest.Run.ExitCode -Passed $vitest.Parsed.Passed -Failed $vitest.Parsed.Failed `
        -Results $vitest.Parsed.Results -MinTests ([int]$Manifest.web.min_tests) -Required @($RequiredWeb) -OkValue 'passed'
    $problems = @($verdict.Problems)
    if (-not $vitest.Parsed.Found) { $problems += 'vitest JSON report not produced' }
    $Counts.web_tests_passed = $vitest.Parsed.Passed
    $Counts.web_tests_failed = $vitest.Parsed.Failed
    [pscustomobject]@{
        Status = if ($problems) { 'FAIL' } else { 'PASS' }; Command = 'npm run test (vitest run)'; ExitCode = $vitest.Run.ExitCode
        Log = $vitest.Run.Log; Counts = [ordered]@{ passed = $vitest.Parsed.Passed; failed = $vitest.Parsed.Failed; total = $vitest.Parsed.Total }; Detail = $problems
    }
}
Invoke-Step 'web-build' { Step-Native 'web-build' 'npm.cmd' @('--prefix', 'apps/web', 'run', 'build') }

# ------------------------------------------------------- desktop app (L10)
$DesktopDir = Join-Path $RepoRoot 'apps/desktop'
if ($HasDesktop) {
    Invoke-Step 'desktop-ci' { Step-Native 'desktop-ci' 'npm.cmd' @('--prefix', 'apps/desktop', 'ci', '--ignore-scripts') }
    Invoke-Step 'desktop-typecheck' { Step-Native 'desktop-typecheck' 'npm.cmd' @('--prefix', 'apps/desktop', 'run', 'typecheck') }
    Invoke-Step 'desktop-lint' { Step-Native 'desktop-lint' 'npm.cmd' @('--prefix', 'apps/desktop', 'run', 'lint') }
    Invoke-Step 'desktop-test' {
        $vitest = Invoke-Vitest -LogName 'desktop-test' -App 'apps/desktop'
        $verdict = Test-SuiteResult -ExitCode $vitest.Run.ExitCode -Passed $vitest.Parsed.Passed -Failed $vitest.Parsed.Failed `
            -Results $vitest.Parsed.Results -MinTests ([int]$Manifest.desktop.min_tests) -Required @($RequiredDesktop) -OkValue 'passed'
        $problems = @($verdict.Problems)
        if (-not $vitest.Parsed.Found) { $problems += 'vitest JSON report not produced' }
        $Counts.desktop_tests_passed = $vitest.Parsed.Passed
        $Counts.desktop_tests_failed = $vitest.Parsed.Failed
        [pscustomobject]@{
            Status = if ($problems) { 'FAIL' } else { 'PASS' }; Command = 'npm run test (vitest run)'; ExitCode = $vitest.Run.ExitCode
            Log = $vitest.Run.Log; Counts = [ordered]@{ passed = $vitest.Parsed.Passed; failed = $vitest.Parsed.Failed; total = $vitest.Parsed.Total }; Detail = $problems
        }
    }
    # The UI, then the programs with that UI built in.
    Invoke-Step 'desktop-build' { Step-Native 'desktop-build' 'npm.cmd' @('--prefix', 'apps/desktop', 'run', 'build') }
}

# ------------------------------------------------------- static contracts
Invoke-Step 'contract-static' {
    $checks = [System.Collections.Generic.List[string]]::new()
    $problems = [System.Collections.Generic.List[string]]::new()

    # Exact, locked dependency versions.
    $package = Get-Content -LiteralPath (Join-Path $WebDir 'package.json') -Raw | ConvertFrom-Json -AsHashtable
    foreach ($section in 'dependencies', 'devDependencies') {
        if ($package.ContainsKey($section)) {
            foreach ($dep in $package[$section].GetEnumerator()) {
                if ($dep.Value -notmatch '^\d+\.\d+\.\d+$') { $problems.Add("web dependency not pinned exactly: $($dep.Key)@$($dep.Value)") }
            }
        }
    }
    $checks.Add('web dependencies pinned exactly')

    # Only the Hub owns the database: no other crate links SQLite into what it
    # ships. Dev-dependencies are test harnesses that run a Hub in-process in
    # a temporary data root (L05 bridge, L06 rag-mcp seeding K03 relations);
    # rag-mcp's shipped graph is checked by its own test (cargo tree).
    $owners = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'apps'), (Join-Path $RepoRoot 'crates') -Recurse -Filter Cargo.toml |
            Where-Object { $_.FullName -notmatch '[\\/](node_modules|target)[\\/]' } |
            Where-Object {
                $section = ''
                $shipsStore = $false
                foreach ($line in Get-Content -LiteralPath $_.FullName) {
                    if ($line -match '^\s*\[(.+)\]\s*$') {
                        $section = $Matches[1]
                        if ($section -notmatch 'dev-dependencies' -and $section -match '(^|\.)dependencies\.(rusqlite|rag-store)$') { $shipsStore = $true; break }
                        continue
                    }
                    if ($section -match 'dev-dependencies') { continue }
                    if ($line -match '^\s*(rusqlite|rag-store)\s*=') { $shipsStore = $true; break }
                }
                $shipsStore
            } |
            ForEach-Object { Get-RelativePath $_.FullName })
    # rag-auth (L02), rag-documents, rag-index, rag-search (L03) and rag-models
    # (L07, the embedding model registry) work on the store's transactions
    # inside the Hub process, rag-backup (L14) in the commands of rag-hub.exe;
    # no other binary uses them. rag-eval grades JSON and has no database.
    $allowed = @('apps/hub/Cargo.toml', 'crates/auth/Cargo.toml', 'crates/store/Cargo.toml',
        'crates/documents/Cargo.toml', 'crates/index/Cargo.toml', 'crates/search/Cargo.toml',
        'crates/models/Cargo.toml', 'crates/backup/Cargo.toml')
    foreach ($owner in $owners) { if ($allowed -notcontains $owner) { $problems.Add("database dependency outside the Hub: $owner") } }
    $checks.Add('only rag-hub and the libraries it runs in-process (auth, documents, index, search, models, backup, store) link the database outside dev-dependencies')

    # The Web client keeps no local data and calls no chat/ask endpoint.
    $sources = Get-ChildItem -LiteralPath (Join-Path $WebDir 'src') -Recurse -File -Include *.ts, *.tsx
    foreach ($hit in ($sources | Select-String -CaseSensitive -Pattern '\b(localStorage|sessionStorage|indexedDB|openDatabase)\b')) {
        $problems.Add("browser storage in web source: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
    }
    foreach ($hit in ($sources | Select-String -Pattern '[''"`]/(api/v\d+/)?(ask|chat)\b')) {
        $problems.Add("chat/ask endpoint referenced: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
    }
    $checks.Add('web source has no browser storage and no chat/ask endpoint')

    # Built app exists and ships nothing named ask/chat.
    $dist = Join-Path $WebDir 'dist'
    if (-not (Test-Path -LiteralPath (Join-Path $dist 'index.html'))) { $problems.Add('apps/web/dist/index.html missing') }
    else {
        foreach ($item in Get-ChildItem -LiteralPath $dist -Recurse) {
            if ([System.IO.Path]::GetFileNameWithoutExtension($item.Name) -match '^(ask|chat)$') { $problems.Add("dist contains $($item.Name)") }
        }
        $index = Get-Content -LiteralPath (Join-Path $dist 'index.html') -Raw
        if ($index -match '@vite/client|/src/main') { $problems.Add('dist/index.html still references the Vite dev server') }
    }
    $checks.Add('dist is a production build without Vite dev scripts')

    # Service scripts cannot run here without admin: at least they must
    # parse, demand elevation, keep the Hub on loopback and leave the
    # firewall alone (L01-T03; the LAN profile is L02).
    $serviceDir = Join-Path $RepoRoot 'scripts/service'
    foreach ($name in 'ServiceLib.ps1', 'install-hub-service.ps1', 'uninstall-hub-service.ps1', 'check-hub-service.ps1') {
        $path = Join-Path $serviceDir $name
        if (-not (Test-Path -LiteralPath $path)) { $problems.Add("scripts/service/$name missing"); continue }
        $tokens = $null; $parseErrors = $null
        $ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$parseErrors)
        if ($parseErrors.Count) { $problems.Add("scripts/service/$name has $($parseErrors.Count) parse error(s), first at line $($parseErrors[0].Extent.StartLineNumber)") }
        if ($name -ne 'ServiceLib.ps1' -and -not ($ast.ScriptRequirements -and $ast.ScriptRequirements.IsElevationRequired)) {
            $problems.Add("scripts/service/$name does not require elevation")
        }
        $text = Get-Content -LiteralPath $path -Raw
        if ($text -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall') { $problems.Add("scripts/service/$name changes the firewall") }
    }
    $install = Join-Path $serviceDir 'install-hub-service.ps1'
    if ((Test-Path -LiteralPath $install) -and -not (Select-String -LiteralPath $install -Pattern 'Assert-LoopbackBind' -Quiet)) {
        $problems.Add('install-hub-service.ps1 does not enforce a loopback bind')
    }
    $checks.Add('service scripts parse, require elevation, stay on loopback, leave the firewall alone')

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L02')) {
        # L02: access decisions recorded, smoke script present, no CORS and
        # no TLS bypass anywhere in the Hub.
        if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot 'docs/adr/0002-access.md'))) { $problems.Add('docs/adr/0002-access.md missing') }
        $smoke = Join-Path $RepoRoot 'scripts/smoke-auth.ps1'
        if (-not (Test-Path -LiteralPath $smoke)) { $problems.Add('scripts/smoke-auth.ps1 missing') }
        else {
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/smoke-auth.ps1 has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $smoke -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b') {
                $problems.Add('smoke-auth.ps1 touches the firewall or a certificate store')
            }
        }
        $hubSources = Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'apps/hub/src'), (Join-Path $RepoRoot 'crates/auth/src') -Recurse -File -Filter *.rs
        foreach ($hit in ($hubSources | Select-String -Pattern '(?i)access-control-allow|CorsLayer|dangerous\(\)|NoCertificateVerification|danger_accept_invalid')) {
            $problems.Add("CORS or TLS bypass in Hub source: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $checks.Add('ADR 0002 and smoke-auth.ps1 present; no CORS header or TLS bypass in Hub source')
    }

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L03')) {
        # L03: decisions recorded, smoke script present and harmless, and the
        # retrieval path needs no model or outbound client.
        if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot 'docs/adr/0005-documents-and-search.md'))) { $problems.Add('docs/adr/0005-documents-and-search.md missing') }
        $smoke = Join-Path $RepoRoot 'scripts/smoke-revisions.ps1'
        if (-not (Test-Path -LiteralPath $smoke)) { $problems.Add('scripts/smoke-revisions.ps1 missing') }
        else {
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/smoke-revisions.ps1 has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $smoke -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create') {
                $problems.Add('smoke-revisions.ps1 touches the firewall, a certificate store or a service')
            }
        }
        foreach ($crate in 'documents', 'index', 'search', 'eval') {
            $manifest = Join-Path $RepoRoot "crates/$crate/Cargo.toml"
            if (-not (Test-Path -LiteralPath $manifest)) { $problems.Add("crates/$crate/Cargo.toml missing"); continue }
            foreach ($hit in (Select-String -LiteralPath $manifest -Pattern '^\s*(reqwest|ureq|hyper|isahc|curl|ort|candle-[a-z-]+|tch|llama[a-z0-9_-]*|fastembed|tokenizers|onnxruntime)\s*=')) {
                $problems.Add("model runtime or HTTP client in crates/$crate/Cargo.toml:$($hit.LineNumber)")
            }
        }
        $checks.Add('ADR 0005 and smoke-revisions.ps1 present; smoke leaves firewall, certificates and services alone; no model runtime or HTTP client in documents, index, search, eval')
    }

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L04')) {
        # L04: decisions and the two-machine UAT procedure recorded, the Web
        # smoke present and harmless, no offline cache in the Web client,
        # and the only text area is the document editor (ADR 0006 widens
        # ADR 0002 section 10; still no question or chat box).
        foreach ($doc in 'docs/adr/0006-web-library-and-sync.md', 'docs/uat/lan-web.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        foreach ($name in 'scripts/smoke-web.ps1', 'scripts/lib/LabHub.ps1') {
            $path = Join-Path $RepoRoot $name
            if (-not (Test-Path -LiteralPath $path)) { $problems.Add("$name missing"); continue }
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("$name has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $path -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|ignore-certificate-errors(?!-spki-list)') {
                $problems.Add("$name touches the firewall, a certificate store or a service, or turns certificate checks off")
            }
        }
        foreach ($hit in ($sources | Select-String -CaseSensitive -Pattern '\bserviceWorker\b|\bcaches\.|\bCacheStorage\b|navigator\.storage')) {
            $problems.Add("offline cache in web source: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $appSources = $sources | Where-Object { $_.Name -notmatch '\.test\.tsx?$' }
        foreach ($hit in ($appSources | Select-String -Pattern '<textarea\b|contentEditable|contenteditable')) {
            if ($hit.Line -match 'content[Ee]ditable' -or $hit.Path -notmatch '[\\/]Editor\.tsx$') {
                $problems.Add("text area outside the document editor: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
            }
        }
        if (Test-Path -LiteralPath $dist) {
            foreach ($item in Get-ChildItem -LiteralPath $dist -Recurse -File) {
                if ($item.Name -match '(?i)^(sw|service-?worker|workbox[^/]*)\.js$|\.webmanifest$') { $problems.Add("dist ships an offline worker or manifest: $($item.Name)") }
            }
        }
        $checks.Add('ADR 0006, UAT procedure, smoke-web.ps1 and LabHub.ps1 present and harmless; no service worker or Cache Storage; text areas only in the document editor')
    }

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L05')) {
        # L05: decisions and the read-only API recorded, the device smoke
        # present and harmless, and the bridge on machine B holds no
        # database, no Hub library, no model and no TLS bypass (PLAN 4.4).
        foreach ($doc in 'docs/adr/0007-device-pairing-and-ai-read.md', 'docs/api/read-only.md', 'docs/uat/lan-devices.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        $smoke = Join-Path $RepoRoot 'scripts/smoke-device.ps1'
        if (-not (Test-Path -LiteralPath $smoke)) { $problems.Add('scripts/smoke-device.ps1 missing') }
        else {
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/smoke-device.ps1 has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $smoke -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck') {
                $problems.Add('smoke-device.ps1 touches the firewall, a certificate store or a service, or turns certificate checks off')
            }
        }
        $bridgeManifest = Join-Path $RepoRoot 'apps/bridge/Cargo.toml'
        if (-not (Test-Path -LiteralPath $bridgeManifest)) { $problems.Add('apps/bridge/Cargo.toml missing') }
        else {
            # Only what ships in rag-bridge.exe counts; dev-dependencies run the
            # Hub in-process for the integration test.
            $section = ''
            $lineNumber = 0
            foreach ($line in Get-Content -LiteralPath $bridgeManifest) {
                $lineNumber++
                if ($line -match '^\s*\[(.+)\]\s*$') { $section = $Matches[1]; continue }
                if ($section -notmatch '(^|\.)(build-)?dependencies$' -or $section -match 'dev-dependencies') { continue }
                if ($line -match '^\s*(rusqlite|rag-store|rag-hub|rag-auth|rag-documents|rag-index|rag-search|reqwest|ureq|hyper|ort|candle-[a-z-]+|tch|llama[a-z0-9_-]*|fastembed|tokenizers|onnxruntime)\s*=') {
                    $problems.Add("rag-bridge ships $($Matches[1]) (apps/bridge/Cargo.toml:$lineNumber)")
                }
            }
        }
        $bridgeSources = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'apps/bridge/src') -Recurse -File -Filter *.rs -ErrorAction SilentlyContinue)
        if ($bridgeSources.Count -eq 0) { $problems.Add('apps/bridge/src has no Rust source') }
        foreach ($hit in ($bridgeSources | Select-String -Pattern '(?i)dangerous\(\)|NoCertificateVerification|danger_accept_invalid')) {
            $problems.Add("TLS bypass in bridge source: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $checks.Add('ADR 0007, read-only API, device UAT procedure and smoke-device.ps1 present and harmless; rag-bridge ships no database, Hub library, model runtime or TLS bypass')
    }

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L06')) {
        # L06: decisions and the user guide recorded; the MCP smoke present,
        # harmless and never running the real Claude Code CLI (D13); rag-mcp
        # and the tool crate ship no database, Hub library, model runtime or
        # TLS bypass (PLAN 4.4); Connect registers in local scope only.
        foreach ($doc in 'docs/adr/0008-claude-code-mcp-stdio.md', 'docs/user/claude.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        $smoke = Join-Path $RepoRoot 'scripts/smoke-mcp.ps1'
        if (-not (Test-Path -LiteralPath $smoke)) { $problems.Add('scripts/smoke-mcp.ps1 missing') }
        else {
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/smoke-mcp.ps1 has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $smoke -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck') {
                $problems.Add('smoke-mcp.ps1 touches the firewall, a certificate store or a service, or turns certificate checks off')
            }
            # Every bridge call that may run the CLI (connect --apply, disconnect)
            # names the fake claude.cmd or runs with an empty PATH and profile.
            $lineNumber = 0
            foreach ($line in Get-Content -LiteralPath $smoke) {
                $lineNumber++
                if ($line -notmatch "\bBridge\b.*'(connect|disconnect)'") { continue }
                if ($line -notmatch "'--apply'|'disconnect'") { continue }
                if ($line -notmatch "'--claude',\s*\`$FakeCmd" -and $line -notmatch 'PATH\s*=\s*\$Empty;\s*USERPROFILE\s*=\s*\$Empty') {
                    $problems.Add("smoke-mcp.ps1:$lineNumber may run a real Claude Code CLI (no fake claude.cmd, no empty PATH and profile)")
                }
            }
        }
        foreach ($crate in 'apps/mcp', 'crates/mcp-tools') {
            $manifest = Join-Path $RepoRoot "$crate/Cargo.toml"
            if (-not (Test-Path -LiteralPath $manifest)) { $problems.Add("$crate/Cargo.toml missing"); continue }
            $section = ''
            $lineNumber = 0
            foreach ($line in Get-Content -LiteralPath $manifest) {
                $lineNumber++
                if ($line -match '^\s*\[(.+)\]\s*$') { $section = $Matches[1]; continue }
                if ($section -notmatch '(^|\.)(build-)?dependencies$' -or $section -match 'dev-dependencies') { continue }
                if ($line -match '^\s*(rusqlite|rag-store|rag-hub|rag-auth|rag-documents|rag-index|rag-search|reqwest|ureq|hyper|ort|candle-[a-z-]+|tch|llama[a-z0-9_-]*|fastembed|tokenizers|onnxruntime)\s*=') {
                    $problems.Add("$crate ships $($Matches[1]) ($crate/Cargo.toml:$lineNumber)")
                }
            }
            $crateSources = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot "$crate/src") -Recurse -File -Filter *.rs -ErrorAction SilentlyContinue)
            if ($crateSources.Count -eq 0) { $problems.Add("$crate/src has no Rust source") }
            foreach ($hit in ($crateSources | Select-String -Pattern '(?i)dangerous\(\)|NoCertificateVerification|danger_accept_invalid')) {
                $problems.Add("TLS bypass in $crate source: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
            }
        }
        $connect = Join-Path $RepoRoot 'apps/bridge/src/connect.rs'
        if (-not (Test-Path -LiteralPath $connect)) { $problems.Add('apps/bridge/src/connect.rs missing') }
        else {
            # Code only (comments may explain why project scope is refused).
            $code = (Get-Content -LiteralPath $connect | Where-Object { $_ -notmatch '^\s*//' }) -join "`n"
            if ($code -notmatch '"--scope",\s*"local"') { $problems.Add('connect.rs never registers in local scope') }
            if ($code -match '"--scope",\s*"(?!local")' -or $code -match '--scope\s+(project|user)\b' -or $code -match '"-s",\s*"(project|user)"') {
                $problems.Add('connect.rs registers a scope other than local')
            }
        }
        $checks.Add('ADR 0008, Claude Code user guide and smoke-mcp.ps1 present and harmless (fake claude.cmd or empty PATH for every CLI run); rag-mcp and mcp-tools ship no database, Hub library, model runtime or TLS bypass; Connect uses local scope only')
    }

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L07')) {
        # L07: decisions recorded; the dev set is the approved, locked one;
        # the model crate cannot download anything; no model or runtime file
        # is in the repo; the model smoke is present and harmless.
        foreach ($doc in 'docs/adr/0009-embedding-models.md', 'docs/adr/0010-reranker.md', 'docs/quality/reports/l07-t04-k05.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        $devSet = Join-Path $RepoRoot 'docs/quality/dev-manifest.json'
        $devLock = Join-Path $RepoRoot 'docs/quality/dev-manifest.sha256'
        if (-not (Test-Path -LiteralPath $devSet) -or -not (Test-Path -LiteralPath $devLock)) { $problems.Add('the dev set or its lock is missing') }
        elseif (((Get-Content -LiteralPath $devLock -TotalCount 1) -split '\s+')[0] -ne (Get-FileHash -LiteralPath $devSet -Algorithm SHA256).Hash) {
            $problems.Add('docs/quality/dev-manifest.json is not the approved, locked dev set (D19, D20)')
        }
        $models = Join-Path $RepoRoot 'crates/models/Cargo.toml'
        foreach ($hit in (Select-String -LiteralPath $models -Pattern '"(hf-hub[a-z-]*|ort-download-binaries[a-z-]*|download-binaries)"|^\s*(hf-hub|reqwest|ureq|hyper)\s*=')) {
            $problems.Add("a way to download in crates/models/Cargo.toml:$($hit.LineNumber)")
        }
        $binaries = @(& git -C $RepoRoot ls-files --cached --others --exclude-standard -- '*.onnx' '*.onnx_data' '*.dll' '*.safetensors')
        if ($LASTEXITCODE -ne 0) { $problems.Add("git ls-files exited $LASTEXITCODE") }
        foreach ($file in $binaries) { $problems.Add("model or runtime file in the repo: $file") }
        $smoke = Join-Path $RepoRoot 'scripts/smoke-models.ps1'
        if (-not (Test-Path -LiteralPath $smoke)) { $problems.Add('scripts/smoke-models.ps1 missing') }
        else {
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/smoke-models.ps1 has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $smoke -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck|Invoke-WebRequest|Start-BitsTransfer') {
                $problems.Add('smoke-models.ps1 touches the firewall, a certificate store or a service, or downloads')
            }
        }
        $checks.Add('ADR 0009, ADR 0010, K05 report and smoke-models.ps1 present and harmless; the dev set is the locked one; rag-models has no download feature; no model or runtime file in the repo')
    }

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L08')) {
        # L08: the decision and the UAT are written down; the reuse smoke and
        # the UAT's test client are present and harmless; the web app has no
        # question box beyond the known fields and no chat or answer page.
        foreach ($doc in 'docs/adr/0011-index-runs-and-read-budget.md', 'docs/uat/lan-mvp.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        foreach ($name in 'smoke-reuse.ps1', 'mcp-probe.ps1') {
            $script = Join-Path $RepoRoot "scripts/$name"
            if (-not (Test-Path -LiteralPath $script)) { $problems.Add("scripts/$name missing"); continue }
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($script, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/$name has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $script -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck|Invoke-WebRequest|Start-BitsTransfer|Disable-NetAdapter|Set-ExecutionPolicy|-ExecutionPolicy|claude(\.exe|\.cmd)?\s+mcp') {
                $problems.Add("$name touches the firewall, a certificate store, a service, the network, a script policy or Claude Code, or downloads")
            }
        }
        $pages = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'apps/web/src') -File -Filter '*.tsx' | Where-Object { $_.Name -notlike '*.test.tsx' })
        foreach ($page in $pages) {
            if ($page.BaseName -match '(?i)chat|ask|answer|conversation|prompt') { $problems.Add("page $($page.Name) looks like a chat or an answer page") }
            foreach ($hit in (Select-String -LiteralPath $page.FullName -Pattern '<textarea|contentEditable' | Where-Object { $page.Name -ne 'Editor.tsx' })) { $problems.Add("a free text field in $($page.Name):$($hit.LineNumber)") }
        }
        $checks.Add('ADR 0011, UAT lan-mvp.md, smoke-reuse.ps1 and mcp-probe.ps1 present and harmless; no chat or answer page and no free text field outside the document editor')
    }

    if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L09')) {
        # L09: the decision and the ChatGPT acceptance are written down; the
        # HTTPS smoke is present and harmless and names no real AI service;
        # the resource server has no way around TLS or the token check; the
        # provider and client of the lab stay in scripts/lab-mcp.
        foreach ($doc in 'docs/adr/0003-oauth.md', 'docs/uat/chatgpt.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        $lab = 'smoke-http-mcp.ps1', 'lab-mcp/idp.mjs', 'lab-mcp/session.mjs'
        foreach ($name in $lab) {
            $path = Join-Path $RepoRoot "scripts/$name"
            if (-not (Test-Path -LiteralPath $path)) { $problems.Add("scripts/$name missing"); continue }
            if ($name -like '*.ps1') {
                $tokens = $null; $parseErrors = $null
                $null = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$parseErrors)
                if ($parseErrors.Count) { $problems.Add("scripts/$name has $($parseErrors.Count) parse error(s)") }
            }
            if ((Get-Content -LiteralPath $path -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck|NODE_TLS_REJECT_UNAUTHORIZED|rejectUnauthorized|Invoke-WebRequest|Start-BitsTransfer|Set-ExecutionPolicy|-ExecutionPolicy|claude(\.exe|\.cmd)?\s+mcp|tunnel-client|openai\.com|chatgpt\.com|claude\.ai') {
                $problems.Add("$name touches the firewall, a certificate store, a service, TLS checks, a script policy, a tunnel or a real AI service")
            }
        }
        $resourceServer = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'crates/mcp-http/src') -Recurse -File -Filter *.rs -ErrorAction SilentlyContinue)
        if ($resourceServer.Count -eq 0) { $problems.Add('crates/mcp-http/src has no Rust source') }
        foreach ($hit in ($resourceServer | Select-String -Pattern '(?i)dangerous\(\)|NoCertificateVerification|danger_accept_invalid|insecure_disable_signature|dangerous_insecure|validate_(aud|exp|nbf)\s*=\s*false')) {
            $problems.Add("TLS or token check bypass: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $labTracked = @(& git -C $RepoRoot ls-files --cached --others --exclude-standard -- 'scripts/lab-mcp')
        if ($LASTEXITCODE -ne 0) { $problems.Add("git ls-files exited $LASTEXITCODE") }
        foreach ($file in ($labTracked | Where-Object { $_ -match 'node_modules|\.(pem|key|sqlite)$' })) { $problems.Add("lab package or key in the repo: $file") }
        foreach ($hit in (Select-String -LiteralPath (Join-Path $WebDir 'package.json') -Pattern 'oidc-provider|@modelcontextprotocol')) { $problems.Add("lab package in the web app: package.json:$($hit.LineNumber)") }
        $checks.Add('ADR 0003, UAT chatgpt.md and smoke-http-mcp.ps1 present and harmless, no real AI service or tunnel in the lab; rag-mcp-http has no TLS or token bypass; lab packages stay in scripts/lab-mcp')
    }

    if ($HasDesktop) {
        # L10: the decision, the guide and the acceptance are written down;
        # the smoke is present and harmless; the window has its own commands
        # and nothing else, loads only what is built in and has no network;
        # the desktop app holds no library, model or browser storage and
        # never lists a folder.
        foreach ($doc in 'docs/adr/0012-desktop-app.md', 'docs/user/desktop.md', 'docs/uat/desktop.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        $smoke = Join-Path $RepoRoot 'scripts/smoke-desktop.ps1'
        if (-not (Test-Path -LiteralPath $smoke)) { $problems.Add('scripts/smoke-desktop.ps1 missing') }
        else {
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/smoke-desktop.ps1 has $($parseErrors.Count) parse error(s)") }
            # With the part it shares with smoke-sync.ps1 (L11).
            $text = (Get-Content -LiteralPath $smoke -Raw) + (Get-Content -LiteralPath (Join-Path $RepoRoot 'scripts/lib/DesktopLab.ps1') -Raw)
            if ($text -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck|ignore-certificate-errors|Invoke-WebRequest|Start-BitsTransfer|Set-ExecutionPolicy|-ExecutionPolicy') {
                $problems.Add('smoke-desktop.ps1 touches the firewall, a certificate store, a service, TLS checks or a script policy, or downloads')
            }
            foreach ($own in 'RAG_DESKTOP_HOME', 'RAG_BRIDGE_HOME', 'RAG_DESKTOP_TEST_OPEN_LOG', '$FakeDir;') { if (-not $text.Contains($own)) { $problems.Add("smoke-desktop.ps1 does not set $own and could reach the person's own files") } }
        }
        $shell = Join-Path $DesktopDir 'src-tauri'
        $commands = @([regex]::Matches(([regex]::Match((Get-Content -LiteralPath (Join-Path $shell 'build.rs') -Raw), '(?s)const COMMANDS[^=]*=\s*&\[(.*?)\];')).Groups[1].Value, '"([a-z_]+)"') | ForEach-Object { 'allow-' + $_.Groups[1].Value.Replace('_', '-') } | Sort-Object)
        $capabilityFiles = @(Get-ChildItem -LiteralPath (Join-Path $shell 'capabilities') -File -Recurse)
        if ($capabilityFiles.Count -ne 1 -or $capabilityFiles[0].Name -ne 'main.json') { $problems.Add('the desktop app has another capability file than capabilities/main.json') }
        $capability = Get-Content -LiteralPath (Join-Path $shell 'capabilities/main.json') -Raw | ConvertFrom-Json -AsHashtable
        if ($commands.Count -eq 0 -or (@($capability.permissions | ForEach-Object { "$_" } | Sort-Object) -join ' ') -cne ($commands -join ' ')) { $problems.Add('capabilities/main.json does not grant exactly the commands of build.rs') }
        if ($capability.ContainsKey('remote') -or (@($capability.windows) -join ' ') -cne 'main') { $problems.Add('capabilities/main.json reaches a remote page or another window') }
        $config = Get-Content -LiteralPath (Join-Path $shell 'tauri.conf.json') -Raw | ConvertFrom-Json -AsHashtable
        if ($config.build.ContainsKey('devUrl') -or $config.build.frontendDist -cne '../dist') { $problems.Add('the desktop window does not load only the built-in files') }
        if ($config.app.withGlobalTauri -or @($config.app.windows).Count) { $problems.Add('tauri.conf.json exposes the Tauri global or opens a window of its own') }
        $csp = "$($config.app.security.csp)"
        if (-not $csp.StartsWith("default-src 'none';") -or -not $csp.Contains('connect-src ipc: http://ipc.localhost;') -or $csp -match "unsafe|https:|\*") { $problems.Add('the desktop content policy is wider than the built-in files and commands') }
        $main = Get-Content -LiteralPath (Join-Path $shell 'src/main.rs') -Raw
        foreach ($guard in '--proxy-server=http://127.0.0.1:1 --proxy-bypass-list=<-loopback>', '.additional_browser_args(WEB_VIEW_SWITCHES)', '.on_navigation(|url| is_own_page(', 'NewWindowResponse::Deny', '.incognito(true)') {
            if (-not $main.Contains($guard)) { $problems.Add("the desktop window lost its guard $guard") }
        }
        $desktopPackage = Get-Content -LiteralPath (Join-Path $DesktopDir 'package.json') -Raw | ConvertFrom-Json -AsHashtable
        foreach ($section in 'dependencies', 'devDependencies') {
            foreach ($dep in $desktopPackage[$section].GetEnumerator()) { if ($dep.Value -notmatch '^\d+\.\d+\.\d+$') { $problems.Add("desktop dependency not pinned exactly: $($dep.Key)@$($dep.Value)") } }
        }
        $ui = @(Get-ChildItem -LiteralPath (Join-Path $DesktopDir 'src'), (Join-Path $RepoRoot 'packages/ui/src') -Recurse -File -Include *.ts, *.tsx | Where-Object { $_.Name -notmatch '\.test\.tsx?$|^testFakes\.ts$' })
        if ($ui.Count -eq 0) { $problems.Add('the desktop UI has no source') }
        foreach ($hit in ($ui | Select-String -Pattern '\b(localStorage|sessionStorage|indexedDB|XMLHttpRequest|WebSocket|EventSource)\b|\bfetch\(|document\.cookie|dangerouslySetInnerHTML|<textarea|contentEditable|<iframe|/ask\b|/chat\b')) {
            $problems.Add("browser storage, network, a free text field or a chat route in the desktop UI: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $native = @(Get-ChildItem -LiteralPath (Join-Path $DesktopDir 'core/src'), (Join-Path $shell 'src') -Recurse -File -Filter *.rs)
        foreach ($hit in ($native | Select-String -Pattern '(?i)\bread_dir\b|\bWalkDir\b|\bnotify::|WebviewUrl::External|dangerous\(\)|NoCertificateVerification|danger_accept_invalid')) {
            $problems.Add("the desktop app lists a folder, opens a remote page or bypasses TLS: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $tree = @(& cargo tree --manifest-path (Join-Path $RepoRoot 'Cargo.toml') -p rag-desktop -e normal --prefix none --locked --offline 2>$null | ForEach-Object { ("$_" -split ' ')[0] } | Sort-Object -Unique)
        if ($LASTEXITCODE -ne 0 -or $tree -notcontains 'rag-desktop-core') { $problems.Add("cargo tree of rag-desktop exited $LASTEXITCODE") }
        # From L11 on it carries rag-sync, which watches and reads the folders a
        # person chose (its own rules are checked below).
        foreach ($crate in ($tree | Where-Object { $_ -match '^(rusqlite|libsqlite3-sys|ort|ort-sys|tokenizers|tantivy|reqwest|axum)$' -or ($_ -match '^rag-' -and $_ -notin 'rag-desktop', 'rag-desktop-core', 'rag-bridge', 'rag-sync', 'rag-core', 'rag-parser') })) { $problems.Add("the desktop app ships $crate") }
        $checks.Add('ADR 0012, desktop guide, UAT desktop.md and smoke-desktop.ps1 present and harmless; the window has exactly its own commands, only built-in files, a closed content policy and no network; dependencies pinned; no database, model, folder listing, browser storage, chat or TLS bypass in the desktop app')
    }

    if ($HasSync) {
        # L11: the decision, the guide and the acceptance are written down;
        # the smoke is present and harmless; what uploads can only compare
        # and store drafts, writes nothing but its own state and starts no
        # program but Git (read only) and CodeGraph's query; the Hub has no
        # folder watcher; this repository gets no CodeGraph index.
        foreach ($doc in 'docs/adr/0013-folder-sync.md', 'docs/user/folder-sync.md', 'docs/uat/folder-sync.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        foreach ($name in 'scripts/smoke-sync.ps1', 'scripts/lib/DesktopLab.ps1') {
            $path = Join-Path $RepoRoot $name
            if (-not (Test-Path -LiteralPath $path)) { $problems.Add("$name missing"); continue }
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("$name has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $path -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck|ignore-certificate-errors|Invoke-WebRequest|Start-BitsTransfer|Set-ExecutionPolicy|-ExecutionPolicy') {
                $problems.Add("$name touches the firewall, a certificate store, a service, TLS checks or a script policy, or downloads")
            }
        }
        # Program text without the unit tests at the end of each file.
        $program = @(foreach ($file in Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'crates/sync/src') -Recurse -File -Filter *.rs) {
                [pscustomobject]@{ Name = $file.Name; Text = ((Get-Content -LiteralPath $file.FullName -Raw) -split '(?m)^#\[cfg\((all\()?test\b')[0] }
            })
        if ($program.Count -lt 10) { $problems.Add('crates/sync/src is incomplete') }
        # One place builds the address, with two endings and no other.
        $routes = @($program | ForEach-Object { [regex]::Matches($_.Text, '/api/v1/[^"]*') } | ForEach-Object { $_.Value })
        $uplink = ($program | Where-Object { $_.Name -eq 'hub.rs' }).Text
        $actions = @([regex]::Matches("$uplink", 'self\.post\("([^"]*)"') | ForEach-Object { $_.Groups[1].Value } | Sort-Object)
        if (($routes -join ' ') -cne '/api/v1/projects/{}/sync/{action}' -or ($actions -join ' ') -cne 'compare drafts') { $problems.Add("the uploader calls other routes than sync/compare and sync/drafts: $((@($routes) + $actions) -join ', ')") }
        foreach ($file in $program) {
            # Opening to read is fine. Only book.rs writes: its own state.
            $writes = 'remove_file|remove_dir|fs::rename|fs::copy|File::create|fs::write|set_permissions|set_len'
            if ($file.Name -ne 'book.rs') { $writes += '|create_dir|write_atomic|\.(write|append|create|create_new|truncate)\(true\)' }
            if ($file.Text -match $writes) { $problems.Add("crates/sync/src/$($file.Name) changes files itself") }
            if ($file.Text -match 'Command::new' -and $file.Name -notin 'git.rs', 'graph.rs') { $problems.Add("crates/sync/src/$($file.Name) starts a program") }
        }
        $book = ($program | Where-Object { $_.Name -eq 'book.rs' }).Text
        $kept = @([regex]::Matches("$book", 'write_atomic\(([^,]*),|\.open\(([^;]*?)\)\n|create_dir_all\(([^)]*)\)') | ForEach-Object { ($_.Groups[1].Value + $_.Groups[2].Value + $_.Groups[3].Value).Trim() } | Sort-Object)
        if (($kept -join ' ') -cne '&self.dir &self.dir.join(FILE) dir.join(LOCK)') { $problems.Add("book.rs writes something other than its own state: $($kept -join ', ')") }
        $git = ($program | Where-Object { $_.Name -eq 'git.rs' }).Text
        if ([regex]::Matches("$git", 'Command::new').Count -ne 1 -or -not "$git".Contains('.args(["ls-tree", "-r", "-z", "--full-tree", &commit])')) { $problems.Add('Git is asked for more than the files of a commit') }
        $graph = ($program | Where-Object { $_.Name -eq 'graph.rs' }).Text
        if (-not $graph -or -not $graph.Contains('"callees"') -or $graph -match '"(init|index|sync|update|watch|serve|install|uninit)"') { $problems.Add('CodeGraph is asked for more than callees, or not at all') }
        $uploads = Get-Content -LiteralPath (Join-Path $RepoRoot 'apps/hub/src/upload_routes.rs') -Raw
        if ($uploads -match 'publish::|withdraw\(|\bcontent:\s*Option') { $problems.Add('the upload routes publish, withdraw or hand out a text') }
        $tree = @(& cargo tree --manifest-path (Join-Path $RepoRoot 'Cargo.toml') -p rag-hub -p rag-mcp -e normal --prefix none --locked --offline 2>$null | ForEach-Object { ("$_" -split ' ')[0] } | Sort-Object -Unique)
        if ($LASTEXITCODE -ne 0 -or $tree -notcontains 'rag-hub') { $problems.Add("cargo tree of rag-hub exited $LASTEXITCODE") }
        foreach ($crate in ($tree | Where-Object { $_ -in 'rag-sync', 'notify', 'ignore' })) { $problems.Add("the Hub or rag-mcp ships $crate") }
        if (Test-Path -LiteralPath (Join-Path $RepoRoot '.codegraph')) { $problems.Add('this repository got a CodeGraph index that nobody asked for') }
        $checks.Add('ADR 0013, folder guide, UAT folder-sync.md and smoke-sync.ps1 present and harmless; the uploader only compares and stores drafts, changes no file of its own accord, runs only Git and codegraph callees; no folder watcher in the Hub or rag-mcp; no CodeGraph index made')
    }

    if ($HasKnowledge) {
        # L12: the decision, the interface, the guide and the acceptance are
        # written down; the smoke is present and harmless; a template is a
        # body only (what governs a document is its profile, which a person
        # approves); no route puts an earlier revision back without a draft;
        # the screens ask nothing and keep no text of their own.
        foreach ($doc in 'docs/adr/0014-knowledge-profiles.md', 'docs/api/knowledge.md', 'docs/user/knowledge.md', 'docs/uat/knowledge.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        $smoke = Join-Path $RepoRoot 'scripts/smoke-knowledge.ps1'
        if (-not (Test-Path -LiteralPath $smoke)) { $problems.Add('scripts/smoke-knowledge.ps1 missing') }
        else {
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("scripts/smoke-knowledge.ps1 has $($parseErrors.Count) parse error(s)") }
            $text = Get-Content -LiteralPath $smoke -Raw
            if ($text -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck|NODE_TLS_REJECT_UNAUTHORIZED|rejectUnauthorized|Invoke-WebRequest|Start-BitsTransfer|Set-ExecutionPolicy|-ExecutionPolicy|claude(\.exe|\.cmd)?\s+mcp|tunnel-client|openai\.com|chatgpt\.com|claude\.ai') {
                $problems.Add('smoke-knowledge.ps1 touches the firewall, a certificate store, a service, TLS checks or a script policy, or downloads')
            }
            if ($text -notmatch 'PATH\s*=\s*\$Empty;\s*USERPROFILE\s*=\s*\$Empty') { $problems.Add('smoke-knowledge.ps1 may run a real Claude Code CLI (no empty PATH and profile)') }
        }
        $templates = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'templates') -File -Recurse -ErrorAction SilentlyContinue)
        if ((@($templates.Name | Sort-Object) -join ' ') -cne 'adr.md api.md bug.md business.md uat.md') { $problems.Add("templates/ does not hold exactly the five kinds: $(@($templates.Name) -join ', ')") }
        foreach ($template in $templates) {
            $body = Get-Content -LiteralPath $template.FullName -Raw
            if (-not $body.StartsWith('# ')) { $problems.Add("templates/$($template.Name) does not begin with its title") }
            if ($body -match '(?im)^\s*(effective_(from|to)|supersedes|requires|owner|status|revision)\s*:') { $problems.Add("templates/$($template.Name) states what only an approved profile decides") }
        }
        $hubSource = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'apps/hub/src') -Recurse -File -Filter *.rs)
        foreach ($hit in ($hubSource | Select-String -Pattern 'request_rollback|"[^"]*/rollback"|\brules::approve\b')) {
            $problems.Add("a route restores a revision without a draft, or approves a rule without a proposal: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $screens = @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'apps/web/src/knowledge') -File | Where-Object { $_.Name -notmatch '\.test\.tsx?$' })
        if ($screens.Count -lt 10) { $problems.Add('apps/web/src/knowledge is incomplete') }
        foreach ($screen in $screens) { if ($screen.BaseName -match '(?i)chat|ask|answer|conversation|prompt') { $problems.Add("$($screen.Name) looks like a chat or an answer page") } }
        foreach ($hit in ($screens | Select-String -Pattern '<textarea|contentEditable|dangerouslySetInnerHTML|/ask\b|/chat\b')) {
            $problems.Add("a free text field, raw HTML or a chat route in the knowledge screens: $(Get-RelativePath $hit.Path):$($hit.LineNumber)")
        }
        $checks.Add('ADR 0014, interface, guide, UAT knowledge.md and smoke-knowledge.ps1 present and harmless; five templates that are bodies only; no route that restores without a draft or approves without a proposal; no free text field or chat route in the knowledge screens')
    }

    if ($HasLoad) {
        # L13: the decision, the report, the interface, the guide and the
        # acceptance are written down; the bench is present and harmless; the
        # retrieval configuration is locked, on a dev set and not on the
        # holdout set, which stays out of the repository; what is measured
        # has no place for a question, a person or a text.
        foreach ($doc in 'docs/adr/0015-load-and-limits.md', 'docs/quality/reports/l13-load.md', 'docs/api/measurements.md', 'docs/user/measurements.md', 'docs/uat/load.md', 'tests/eval/retrieval-config.json') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        foreach ($name in 'scripts/bench.ps1', 'scripts/lib/BenchLoad.ps1') {
            $path = Join-Path $RepoRoot $name
            if (-not (Test-Path -LiteralPath $path)) { $problems.Add("$name missing"); continue }
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("$name has $($parseErrors.Count) parse error(s)") }
            if ((Get-Content -LiteralPath $path -Raw) -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|SkipCertificateCheck|Invoke-WebRequest|Start-BitsTransfer|Set-ExecutionPolicy|-ExecutionPolicy|claude(\.exe|\.cmd)?\s+mcp|openai\.com|chatgpt\.com|claude\.ai') {
                $problems.Add("$name touches the firewall, a certificate store, a service, TLS checks, a script policy or a client's settings, or downloads")
            }
        }
        $tracked = @(& git -C $RepoRoot ls-files --cached --others --exclude-standard)
        if ($LASTEXITCODE -ne 0 -or $tracked.Count -eq 0) { $problems.Add("git ls-files exited $LASTEXITCODE") }
        foreach ($file in ($tracked | Where-Object { $_ -match '(?i)holdout' })) { $problems.Add("$file looks like the holdout set, which stays with the user") }
        $measure = "$(Get-Content -LiteralPath (Join-Path $RepoRoot 'apps/hub/src/measure.rs') -Raw)"
        if (-not $measure -or ($measure -split '#\[cfg\(test\)\]')[0] -match '\b(query|question|excerpt|user_id|login|device_id)\s*:') { $problems.Add('measure.rs keeps a question, a text or a person') }
        $checks.Add('ADR 0015, load report, interface, guide, UAT load.md and bench.ps1 present and harmless; retrieval configuration locked and no holdout file in the repository; no question, text or person among the measurements')
    }

    if ($HasRecovery) {
        # L14: the decision, the report, the guide and the acceptance are
        # written down; the scripts are present, harmless and stay away from
        # a real Hub; the database is copied by SQLite and never as a file;
        # a restore names where the rights come from; nothing about backups
        # can be asked for over the network.
        foreach ($doc in 'docs/adr/0016-backup-and-restore.md', 'docs/operations/recovery.md', 'docs/quality/reports/l14-recovery.md', 'docs/uat/recovery.md') {
            if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $doc))) { $problems.Add("$doc missing") }
        }
        foreach ($name in 'scripts/backup.ps1', 'scripts/restore-lab.ps1', 'scripts/soak.ps1', 'scripts/lib/LabPeople.ps1', 'scripts/lib/BenchLoad.ps1') {
            $path = Join-Path $RepoRoot $name
            if (-not (Test-Path -LiteralPath $path)) { $problems.Add("$name missing"); continue }
            $tokens = $null; $parseErrors = $null
            $null = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count) { $problems.Add("$name has $($parseErrors.Count) parse error(s)") }
            $text = Get-Content -LiteralPath $path -Raw
            if ($text -match '(?i)New-NetFirewallRule|Set-NetFirewall|netsh(\.exe)?\s+(adv)?firewall|Import-Certificate|Cert:\\|X509Store\b|New-Service|sc(\.exe)?\s+create|Register-ScheduledTask|schtasks|SkipCertificateCheck|Start-BitsTransfer|Set-ExecutionPolicy|-ExecutionPolicy|claude(\.exe|\.cmd)?\s+mcp|openai\.com|chatgpt\.com|claude\.ai') {
                $problems.Add("$name touches the firewall, a certificate store, a service, a schedule, TLS checks, a script policy or a client's settings, or downloads")
            }
            foreach ($call in [regex]::Matches($text, 'Invoke-WebRequest\s+"?(\S+)')) { if (-not $call.Groups[1].Value.StartsWith('http://127.0.0.1:')) { $problems.Add("$name asks $($call.Groups[1].Value)") } }
            if ($name -match 'restore-lab|soak' -and $text -match '(?i)ProgramData') { $problems.Add("$name knows the data root of a real Hub") }
            if ($name -match 'backup\.ps1$' -and @([regex]::Matches($text, 'Remove-Item[^\r\n]*') | Where-Object { $_.Value -notmatch '\$partial' }).Count) { $problems.Add('backup.ps1 deletes more than its own unfinished copy') }
        }
        $rustOf = { param($Folder) @(Get-ChildItem -LiteralPath (Join-Path $RepoRoot $Folder) -Recurse -File -Filter *.rs) }
        $copy = "$(Get-Content -LiteralPath (Join-Path $RepoRoot 'crates/store/src/copy.rs') -Raw)"
        if ($copy -notmatch 'rusqlite::backup::\{Backup\b' -or $copy -match 'fs::copy|VACUUM INTO') { $problems.Add('crates/store/src/copy.rs does not copy with the backup API of SQLite') }
        foreach ($hit in ((& $rustOf 'crates/backup/src') | Select-String -Pattern 'fs::copy|TcpStream|reqwest|hyper|Command::new')) { $problems.Add("the backup crate copies a file, talks to a network or starts a program: $(Get-RelativePath $hit.Path):$($hit.LineNumber)") }
        $manifests = @('apps', 'crates' | ForEach-Object { Get-ChildItem -LiteralPath (Join-Path $RepoRoot $_) -Recurse -Depth 3 -File -Filter Cargo.toml } | Where-Object { $_.FullName -notmatch '[\\/](node_modules|target)[\\/]' })
        foreach ($user in ($manifests | Where-Object { (Get-RelativePath $_.FullName) -ne 'apps/hub/Cargo.toml' } | Select-String -Pattern '^\s*rag-backup\b(?=.*=)')) { $problems.Add("only rag-hub may open backups, not $(Get-RelativePath $user.Path)") }
        $recovery = "$(Get-Content -LiteralPath (Join-Path $RepoRoot 'apps/hub/src/recovery.rs') -Raw)"
        if ($recovery -notmatch '#\[group\(required = true, multiple = false\)\]\s*pub struct FromArgs') { $problems.Add('restore apply does not insist on naming where the rights come from') }
        foreach ($hit in ((& $rustOf 'apps/hub/src') | Where-Object { $_.Name -notin 'recovery.rs', 'main.rs', 'admin.rs' } | Select-String -Pattern 'rag_backup|"[^"]*/(backup|restore)s?\b[^"]*"')) { $problems.Add("a route or a worker of the Hub reaches backups: $(Get-RelativePath $hit.Path):$($hit.LineNumber)") }
        $tracked = @(& git -C $RepoRoot ls-files --cached --others --exclude-standard)
        if ($LASTEXITCODE -ne 0 -or $tracked.Count -eq 0) { $problems.Add("git ls-files exited $LASTEXITCODE") }
        foreach ($file in ($tracked | Where-Object { $_ -match '(?i)\.ragb(\.json)?$|(restore|backup)\.key$|restore-report\.json$' })) { $problems.Add("$file is a backup, a key or a restore report") }
        $checks.Add('ADR 0016, recovery guide, report and UAT recovery.md present; backup.ps1, restore-lab.ps1 and soak.ps1 harmless and away from a real Hub; the database copied by SQLite only; a restore names its source of rights; no route reaches backups; no backup or key in the repository')
    }

    [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @($checks); Detail = @($problems) }
}

# ------------------------------------------------------ runtime contracts
function Start-HubProcess {
    param([string]$DataRoot, [string]$Name)
    $exe = Join-Path $TargetDir 'debug/rag-hub.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw "rag-hub.exe not built at $(Get-RelativePath $exe)" }
    $stdout = Join-Path $LogDir "$Name.stdout.log"
    $stderr = Join-Path $LogDir "$Name.stderr.log"
    $arguments = @('run', '--bind', '127.0.0.1:0', '--data-root', "`"$DataRoot`"", '--web-dir', "`"$(Join-Path $WebDir 'dist')`"")
    $process = Start-Process -FilePath $exe -ArgumentList $arguments -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru -WindowStyle Hidden
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline) {
        if ($process.HasExited) { throw "rag-hub exited early with code $($process.ExitCode)" }
        $line = Get-Content -LiteralPath $stdout -TotalCount 1 -ErrorAction SilentlyContinue
        if ($line -match '^listening (http://127\.0\.0\.1:\d+)$') { return [pscustomobject]@{ Process = $process; Url = $Matches[1] } }
        Start-Sleep -Milliseconds 100
    }
    $process.Kill(); throw 'rag-hub did not report its address within 30 s'
}

function Wait-Ready([string]$Url) {
    $deadline = (Get-Date).AddSeconds(30)
    do {
        $response = Invoke-WebRequest -Uri "$Url/readyz" -SkipHttpErrorCheck -TimeoutSec 5
        if ($response.StatusCode -eq 200) { return $response }
        Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $deadline)
    return $response
}

Invoke-Step 'contract-runtime' {
    $checks = [System.Collections.Generic.List[string]]::new()
    $problems = [System.Collections.Generic.List[string]]::new()
    $dataRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-verify-' + [guid]::NewGuid().ToString('N').Substring(0, 10))
    $hub = $null
    try {
        $hub = Start-HubProcess -DataRoot $dataRoot -Name 'hub-1'
        $url = $hub.Url

        $health = Invoke-WebRequest -Uri "$url/healthz" -SkipHttpErrorCheck
        if ($health.StatusCode -ne 200 -or $health.Content -ne '{"status":"ok"}') { $problems.Add("healthz: $($health.StatusCode) $($health.Content)") }
        $checks.Add('healthz is exactly {"status":"ok"}')

        $ready = Wait-Ready $url
        if ($ready.StatusCode -ne 200 -or $ready.Content -ne '{"status":"ready"}') { $problems.Add("readyz: $($ready.StatusCode) $($ready.Content)") }
        $checks.Add('readyz turns ready once the database is open')

        $version = Invoke-RestMethod -Uri "$url/api/v1/version"
        if ($version.version -ne $WorkspaceVersion) { $problems.Add("api version $($version.version) != workspace $WorkspaceVersion") }
        $checks.Add('api version equals the workspace version')

        $page = Invoke-WebRequest -Uri "$url/" -SkipHttpErrorCheck
        if ($page.StatusCode -ne 200 -or $page.Content -notmatch '<div id="root">') { $problems.Add("GET / returned $($page.StatusCode)") }
        if (-not ("$($page.Headers['Content-Security-Policy'])" -match "default-src 'self'")) { $problems.Add('GET / has no CSP') }
        $checks.Add('built web app served by the Hub with CSP')

        foreach ($path in '/ask', '/chat', '/api/v1/ask', '/api/v1/chat') {
            foreach ($method in 'GET', 'POST') {
                $response = Invoke-WebRequest -Uri "$url$path" -Method $method -SkipHttpErrorCheck
                if ($response.StatusCode -ne 404) { $problems.Add("$method $path returned $($response.StatusCode)") }
            }
        }
        $checks.Add('no /ask or /chat route (GET and POST)')

        $exe = Join-Path $TargetDir 'debug/rag-hub.exe'
        $second = Start-Process -FilePath $exe -ArgumentList @('run', '--bind', '127.0.0.1:0', '--data-root', "`"$dataRoot`"") -RedirectStandardOutput (Join-Path $LogDir 'hub-second.stdout.log') -RedirectStandardError (Join-Path $LogDir 'hub-second.stderr.log') -PassThru -Wait -WindowStyle Hidden
        if ($second.ExitCode -ne 3) { $problems.Add("second Hub on the same data root exited $($second.ExitCode), expected 3") }
        $checks.Add('second Hub on the same data root exits 3')

        # Service mode is only for the Service Control Manager (L01-T03).
        $svcMode = Start-Process -FilePath $exe -ArgumentList @('service', '--service-name', 'RAGStudioHubVerify', '--bind', '127.0.0.1:0', '--data-root', "`"$dataRoot`"") -RedirectStandardOutput (Join-Path $LogDir 'hub-service-mode.stdout.log') -RedirectStandardError (Join-Path $LogDir 'hub-service-mode.stderr.log') -PassThru -Wait -WindowStyle Hidden
        if ($svcMode.ExitCode -ne 2) { $problems.Add("service mode outside the SCM exited $($svcMode.ExitCode), expected 2") }
        if ((Invoke-WebRequest -Uri "$url/readyz" -SkipHttpErrorCheck).StatusCode -ne 200) { $problems.Add('first Hub not ready after the service-mode attempt') }
        $checks.Add('service mode outside the Service Control Manager exits 2, first Hub unaffected')

        $browser = Find-EdgeBrowser
        if (-not $browser) { $problems.Add('Microsoft Edge not found: the rendered page cannot be checked') }
        else {
            $rendered = Invoke-RenderedPage -Url "$url/" -BrowserPath $browser -ReadyExpression "document.querySelector('[data-testid=hub-readiness]') && document.querySelector('[data-testid=login-form]')" -Expressions @{
                version        = "document.querySelector('[data-testid=hub-version]')?.textContent ?? null"
                readiness      = "document.querySelector('[data-testid=hub-readiness]')?.textContent ?? null"
                scripts        = "[...document.scripts].map(s => new URL(s.src, location.href).pathname).join(',')"
                editors        = "document.querySelectorAll('textarea, [contenteditable]').length"
                inputs_outside = "[...document.querySelectorAll('input')].filter(i => !i.closest('form[data-testid=login-form]')).length"
                login_inputs   = "[...document.querySelectorAll('form[data-testid=login-form] input')].map(i => i.name + ':' + i.type).join(',')"
            }
            if (-not $rendered.__ready) { $problems.Add('page did not render the Hub status in time') }
            if ($rendered.version -ne $WorkspaceVersion) { $problems.Add("rendered version '$($rendered.version)' != $WorkspaceVersion") }
            if ($rendered.readiness -ne 'Sẵn sàng') { $problems.Add("rendered readiness '$($rendered.readiness)'") }
            if ("$($rendered.scripts)" -match '@vite|/src/') { $problems.Add("page loads dev scripts: $($rendered.scripts)") }
            # ADR 0002: no text area or editable region; inputs only in the sign-in form.
            if ([int]$rendered.editors -ne 0) { $problems.Add("page has $($rendered.editors) textarea/contenteditable element(s)") }
            if ([int]$rendered.inputs_outside -ne 0) { $problems.Add("page has $($rendered.inputs_outside) input(s) outside the sign-in form") }
            if ("$($rendered.login_inputs)" -ne 'login:text,password:password') { $problems.Add("sign-in form fields are '$($rendered.login_inputs)'") }
        }
        $checks.Add('headless Edge renders the real version from the Hub, no Vite, inputs only in the sign-in form')

        # Crash, then restart on the same data root.
        $hub.Process.Kill(); $hub.Process.WaitForExit()
        $hub = Start-HubProcess -DataRoot $dataRoot -Name 'hub-2'
        $ready = Wait-Ready $hub.Url
        if ($ready.StatusCode -ne 200) { $problems.Add("after kill and restart readyz is $($ready.StatusCode)") }
        $checks.Add('killed Hub restarts on the same data root and is ready')
    }
    finally {
        if ($hub -and -not $hub.Process.HasExited) { $hub.Process.Kill(); $hub.Process.WaitForExit() }
        Remove-Item -LiteralPath $dataRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
    [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @($checks); Detail = @($problems) }
}

# ------------------------------------------------ K05 on the dev set (L07)
if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L07')) {
    Invoke-Step 'k05-dev' {
        $evalDir = Join-Path $RunDir 'k05-dev'
        $run = Invoke-Native -LogName 'k05-dev' -Command 'pwsh.exe' -Arguments @('-NoProfile', '-File', (Join-Path $RepoRoot 'scripts/eval.ps1'), '-Mode', 'hybrid', '-Split', 'dev', '-RequireK05', '-OutDir', $evalDir + @(if ($HasLoad) { '-Compare' }))
        $resultFile = Join-Path $evalDir 'result.json'
        $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 10 } else { $null }
        $problems = [System.Collections.Generic.List[string]]::new()
        if ($run.ExitCode -eq 4) { $problems.Add('BLOCKED: real model files missing (RAG_TEST_MODEL_DIR, RAG_TEST_RUNTIME_DIR, RAG_TEST_RERANKER_DIR)') }
        elseif ($run.ExitCode -ne 0) { $problems.Add("eval.ps1 exited $($run.ExitCode)") }
        if (-not $data -or $data.status -ne 'DONE' -or -not $data.k05 -or $data.k05.met -ne $true) { $problems.Add('no result that meets K05') }
        # From L13 on the same run also says whether the reranker is worth its time.
        if ($HasLoad -and (-not $data -or -not $data.PSObject.Properties['rerank_decision'] -or -not $data.rerank_decision -or $data.rerank_decision.keep -ne $true)) { $problems.Add('no comparison with the RRF order that keeps the reranker') }
        $figures = if ($data -and $data.PSObject.Properties['k05'] -and $data.k05) { ($data.k05.checks.PSObject.Properties | ForEach-Object { "$($_.Name) $($_.Value.value)" }) -join ', ' } else { 'none' }
        [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("hybrid on the locked dev set with the real models: $figures"); Detail = @($problems) }
    }
}

# ------------------------------------- reuse over new sessions, real parts (L08)
if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L08')) {
    Invoke-Step 'reuse-smoke' {
        $smokeId = "gate-$RunId"
        $smokeId = $smokeId.Substring(0, [Math]::Min(64, $smokeId.Length))
        $run = Invoke-Native -LogName 'reuse-smoke' -Command 'pwsh.exe' -Arguments @('-NoProfile', '-File', (Join-Path $RepoRoot 'scripts/smoke-reuse.ps1'), '-Profile', 'lab', '-Sessions', '2', '-Queries', '20', '-RunId', $smokeId)
        $resultFile = Join-Path $RepoRoot "artifacts/checks/L08-smoke/$smokeId/result.json"
        $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 10 } else { $null }
        $problems = [System.Collections.Generic.List[string]]::new()
        if ($run.ExitCode -eq 4) { $problems.Add('BLOCKED: real model files missing (RAG_TEST_MODEL_DIR, RAG_TEST_RUNTIME_DIR)') }
        elseif ($run.ExitCode -ne 0) { $problems.Add("smoke-reuse.ps1 exited $($run.ExitCode)") }
        if (-not $data -or $data.result -ne 'PASS' -or $data.total -lt 18 -or $data.passed -ne $data.total) { $problems.Add('no complete result of at least 18 checks') }
        if ($data) { foreach ($check in $data.checks) { if ($check.status -ne 'PASS') { $problems.Add("$($check.name): $($check.detail)") } } }
        $figures = if ($data) { "$($data.passed)/$($data.total) checks, $($data.figures.queries) questions in $($data.figures.sessions) sessions, tool result $($data.figures.tool_bytes_max) bytes at most" } else { 'none' }
        [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("one library, new sessions, a restart, real model and browser: $figures"); Detail = @($problems) }
    }
}

# ------------------------------- MCP over HTTPS next to stdio, real parts (L09)
if ($ImplementedGates.IndexOf($Gate) -ge $ImplementedGates.IndexOf('L09')) {
    Invoke-Step 'http-mcp-smoke' {
        $smokeId = "gate-$RunId"
        $smokeId = $smokeId.Substring(0, [Math]::Min(64, $smokeId.Length))
        $run = Invoke-Native -LogName 'http-mcp-smoke' -Command 'pwsh.exe' -Arguments @('-NoProfile', '-File', (Join-Path $RepoRoot 'scripts/smoke-http-mcp.ps1'), '-Profile', 'lab', '-RunId', $smokeId)
        $resultFile = Join-Path $RepoRoot "artifacts/checks/L09-smoke/$smokeId/result.json"
        $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 10 } else { $null }
        $problems = [System.Collections.Generic.List[string]]::new()
        if ($run.ExitCode -ne 0) { $problems.Add("smoke-http-mcp.ps1 exited $($run.ExitCode)") }
        if (-not $data -or $data.result -ne 'PASS' -or $data.total -lt 21 -or $data.passed -ne $data.total) { $problems.Add('no complete result of at least 21 checks') }
        if ($data) { foreach ($check in $data.checks) { if ($check.status -ne 'PASS') { $problems.Add("$($check.name): $($check.detail)") } } }
        $figures = if ($data) { "$($data.passed)/$($data.total) checks" } else { 'none' }
        [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("both MCP transports against one Hub with a maintained provider library and an independent client: $figures; ChatGPT and the tunnel NOT_RUN"); Detail = @($problems) }
    }
}

# --------------------------------- the desktop app next to a machine without it (L10)
if ($HasDesktop) {
    Invoke-Step 'desktop-smoke' {
        $smokeId = "gate-$RunId"
        $smokeId = $smokeId.Substring(0, [Math]::Min(64, $smokeId.Length))
        $run = Invoke-Native -LogName 'desktop-smoke' -Command 'pwsh.exe' -Arguments @('-NoProfile', '-File', (Join-Path $RepoRoot 'scripts/smoke-desktop.ps1'), '-Profile', 'lab', '-RunId', $smokeId)
        $resultFile = Join-Path $RepoRoot "artifacts/checks/L10-smoke/$smokeId/result.json"
        $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 10 } else { $null }
        $problems = [System.Collections.Generic.List[string]]::new()
        if ($run.ExitCode -ne 0) { $problems.Add("smoke-desktop.ps1 exited $($run.ExitCode)") }
        if (-not $data -or $data.result -ne 'PASS' -or $data.total -lt 24 -or $data.passed -ne $data.total) { $problems.Add('no complete result of at least 24 checks') }
        if ($data) { foreach ($check in $data.checks) { if ($check.status -ne 'PASS') { $problems.Add("$($check.name): $($check.detail)") } } }
        $figures = if ($data) { "$($data.passed)/$($data.total) checks" } else { 'none' }
        [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("the real desktop app next to a machine without it, one Hub: $figures; two machines, Claude Code itself and a person's check of the screen NOT_RUN"); Detail = @($problems) }
    }
}

# ------------------------- folders whose chosen files become drafts (L11)
if ($HasSync) {
    Invoke-Step 'sync-smoke' {
        $smokeId = "gate-$RunId"
        $smokeId = $smokeId.Substring(0, [Math]::Min(64, $smokeId.Length))
        $run = Invoke-Native -LogName 'sync-smoke' -Command 'pwsh.exe' -Arguments @('-NoProfile', '-File', (Join-Path $RepoRoot 'scripts/smoke-sync.ps1'), '-Profile', 'lab', '-RunId', $smokeId)
        $resultFile = Join-Path $RepoRoot "artifacts/checks/L11-smoke/$smokeId/result.json"
        $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 10 } else { $null }
        $problems = [System.Collections.Generic.List[string]]::new()
        if ($run.ExitCode -ne 0) { $problems.Add("smoke-sync.ps1 exited $($run.ExitCode)") }
        if (-not $data -or $data.result -ne 'PASS' -or $data.total -lt 24 -or $data.passed -ne $data.total) { $problems.Add('no complete result of at least 24 checks') }
        if ($data) { foreach ($check in $data.checks) { if ($check.status -ne 'PASS') { $problems.Add("$($check.name): $($check.detail)") } } }
        $figures = if ($data) { "$($data.passed)/$($data.total) checks" } else { 'none' }
        [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("chosen files of a folder become drafts on one Hub, two machines one after the other: $figures; two machines at once, Claude Code itself and the CodeGraph command NOT_RUN"); Detail = @($problems) }
    }
}

# ------------- rules with a profile, history and the way from a bug to a note (L12)
if ($HasKnowledge) {
    Invoke-Step 'knowledge-smoke' {
        $smokeId = "gate-$RunId"
        $smokeId = $smokeId.Substring(0, [Math]::Min(64, $smokeId.Length))
        $run = Invoke-Native -LogName 'knowledge-smoke' -Command 'pwsh.exe' -Arguments @('-NoProfile', '-File', (Join-Path $RepoRoot 'scripts/smoke-knowledge.ps1'), '-Profile', 'lab', '-RunId', $smokeId)
        $resultFile = Join-Path $RepoRoot "artifacts/checks/L12-smoke/$smokeId/result.json"
        $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 10 } else { $null }
        $problems = [System.Collections.Generic.List[string]]::new()
        if ($run.ExitCode -ne 0) { $problems.Add("smoke-knowledge.ps1 exited $($run.ExitCode)") }
        if (-not $data -or $data.result -ne 'PASS' -or $data.total -lt 26 -or $data.passed -ne $data.total) { $problems.Add('no complete result of at least 26 checks') }
        if ($data) { foreach ($check in $data.checks) { if ($check.status -ne 'PASS') { $problems.Add("$($check.name): $($check.detail)") } } }
        $figures = if ($data) { "$($data.passed)/$($data.total) checks" } else { 'none' }
        [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("profiles, approval, history, an earlier text and a bug note over the web, REST and MCP of one Hub: $figures; several machines, Claude Code itself and a person's check of the screens NOT_RUN"); Detail = @($problems) }
    }
}

# ----------------------------- 1, 2 and 10 clients while the library changes (L13)
if ($HasLoad) {
    Invoke-Step 'load-bench' {
        $benchId = "gate-$RunId"
        $benchId = $benchId.Substring(0, [Math]::Min(64, $benchId.Length))
        $run = Invoke-Native -LogName 'load-bench' -Command 'pwsh.exe' -Arguments @('-NoProfile', '-File', (Join-Path $RepoRoot 'scripts/bench.ps1'), '-Profile', 'lab', '-Clients', '10', '-Chunks', '10000', '-Runs', '100', '-RunId', $benchId)
        $resultFile = Join-Path $RepoRoot "artifacts/checks/L13-bench/$benchId/result.json"
        $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 20 } else { $null }
        $problems = [System.Collections.Generic.List[string]]::new()
        if ($run.ExitCode -eq 4) { $problems.Add('BLOCKED: real model files missing (RAG_TEST_MODEL_DIR, RAG_TEST_RUNTIME_DIR, RAG_TEST_RERANKER_DIR)') }
        elseif ($run.ExitCode -ne 0) { $problems.Add("bench.ps1 exited $($run.ExitCode)") }
        if (-not $data -or $data.result -ne 'PASS' -or $data.total -lt 18 -or $data.passed -ne $data.total) { $problems.Add('no complete result of at least 18 checks') }
        if ($data) { foreach ($check in $data.checks) { if ($check.status -ne 'PASS') { $problems.Add("$($check.name): $($check.detail)") } } }
        $figures = if ($data) { "$($data.passed)/$($data.total) checks; p95 " + (@($data.phases | Where-Object { $_.phase -ne 'greedy' } | ForEach-Object { "$($_.phase) $($_.mode) $($_.ms.p95) ms" }) -join ', ') } else { 'none' }
        [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("10 clients, 10000 passages, one machine: $figures; LAN12 on machine H and Claude Code itself NOT_RUN"); Detail = @($problems) }
    }
}

# ----------------- a lost Hub, and a Hub killed again and again (L14)
if ($HasRecovery) {
    foreach ($part in @(
            @{ Step = 'restore-rehearsal'; Script = 'restore-lab.ps1'; Arguments = @('-Isolated'); Folder = 'L14-restore'; Least = 18; Says = 'a library backed up while it changes, lost, and restored to another data root'; Rest = 'a restore on another machine NOT_RUN' }
            @{ Step = 'soak-short'; Script = 'soak.ps1'; Arguments = @('-Minutes', '1', '-Profile', 'lab'); Folder = 'L14-soak'; Least = 15; Says = 'one minute of readers, writers, rights, backups and three kills'; Rest = 'the network was not cut; Claude Code itself NOT_RUN' })) {
        Invoke-Step $part.Step {
            $partId = "gate-$RunId"
            $partId = $partId.Substring(0, [Math]::Min(59, $partId.Length))
            $run = Invoke-Native -LogName $part.Step -Command 'pwsh.exe' -Arguments (@('-NoProfile', '-File', (Join-Path $RepoRoot "scripts/$($part.Script)")) + $part.Arguments + @('-RunId', $partId))
            $resultFile = Join-Path $RepoRoot "artifacts/checks/$($part.Folder)/$partId/result.json"
            $data = if (Test-Path -LiteralPath $resultFile) { Get-Content -LiteralPath $resultFile -Raw | ConvertFrom-Json -Depth 20 } else { $null }
            $problems = [System.Collections.Generic.List[string]]::new()
            if ($run.ExitCode -eq 4) { $problems.Add('BLOCKED: real model files missing (RAG_TEST_MODEL_DIR, RAG_TEST_RUNTIME_DIR, RAG_TEST_RERANKER_DIR)') }
            elseif ($run.ExitCode -ne 0) { $problems.Add("$($part.Script) exited $($run.ExitCode)") }
            if (-not $data -or $data.result -ne 'PASS' -or $data.total -lt $part.Least -or $data.passed -ne $data.total) { $problems.Add("no complete result of at least $($part.Least) checks") }
            if ($data) { foreach ($check in $data.checks) { if ($check.status -ne 'PASS') { $problems.Add("$($check.name): $($check.detail)") } } }
            $figures = if ($data) { "$($data.passed)/$($data.total) checks" } else { 'none' }
            [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @("$($part.Says): $figures; $($part.Rest)"); Detail = @($problems) }
        }
    }
}

# ------------------------------------------------- verifier self-test (L01-T05)
Invoke-Step 'verifier-self-test' {
    $checks = [System.Collections.Generic.List[string]]::new()
    $problems = [System.Collections.Generic.List[string]]::new()

    # 1. Unknown or not-yet-implemented gates are errors, never PASS.
    foreach ($bad in 'L99', 'L15', 'E01', 'l01', 'l02', 'l03', 'l04', 'l05', 'l06', 'l07', 'l08', 'l09', 'l10', 'l11', 'l12', 'l13', 'l14', 'L01;whoami', 'L02;whoami', 'L03;whoami', 'L04;whoami', 'L05;whoami', 'L06;whoami', 'L07;whoami', 'L08;whoami', 'L09;whoami', 'L10;whoami', 'L11;whoami', 'L12;whoami', 'L13;whoami', 'L14;whoami', 'L00') {
        $global:LASTEXITCODE = -999
        $null = & pwsh.exe -NoProfile -File $PSCommandPath -Gate $bad 2>&1
        if ($LASTEXITCODE -ne 2) { $problems.Add("-Gate '$bad' exited $LASTEXITCODE, expected 2") }
    }
    $checks.Add('unknown, lower-case, injected and unimplemented gates exit 2')

    # 2. A deliberately failing Rust test turns the suite red; fixed, it passes.
    $canary = 'rag_core::verify_canary::verify_canary'
    $failRun = Invoke-Native -LogName 'self-rust-canary-fail' -Command 'cargo' -Arguments @('test', '-p', 'rag-core', '--locked', '--lib', 'verify_canary') -Environment @{ RAG_VERIFY_CANARY = 'fail' } -OneStream
    $failParsed = Read-CargoTestOutput -Lines $failRun.Lines
    $failVerdict = Test-SuiteResult -ExitCode $failRun.ExitCode -Passed $failParsed.Summary.passed -Failed $failParsed.Summary.failed -Results $failParsed.Results -MinTests 1 -Required @($canary)
    if ($failRun.ExitCode -eq 0 -or $failVerdict.Status -ne 'FAIL') { $problems.Add("failing Rust canary was not detected (exit $($failRun.ExitCode), verdict $($failVerdict.Status))") }
    $okRun = Invoke-Native -LogName 'self-rust-canary-ok' -Command 'cargo' -Arguments @('test', '-p', 'rag-core', '--locked', '--lib', 'verify_canary') -Environment @{ RAG_VERIFY_CANARY = 'pass' } -OneStream
    $okParsed = Read-CargoTestOutput -Lines $okRun.Lines
    $okVerdict = Test-SuiteResult -ExitCode $okRun.ExitCode -Passed $okParsed.Summary.passed -Failed $okParsed.Summary.failed -Results $okParsed.Results -MinTests 1 -Required @($canary)
    if ($okVerdict.Status -ne 'PASS') { $problems.Add("fixed Rust canary did not pass: $($okVerdict.Problems -join '; ')") }
    $checks.Add('Rust: deliberate failure is FAIL, the fixed run is PASS')

    # 3. A Rust run filtered down to zero tests exits 0 but must be FAIL.
    $emptyRun = Invoke-Native -LogName 'self-rust-empty' -Command 'cargo' -Arguments @('test', '-p', 'rag-core', '--locked', '--lib', '--', 'no_such_test_name_xyz') -OneStream
    $emptyParsed = Read-CargoTestOutput -Lines $emptyRun.Lines
    $emptyVerdict = Test-SuiteResult -ExitCode $emptyRun.ExitCode -Passed $emptyParsed.Summary.passed -Failed $emptyParsed.Summary.failed -Results $emptyParsed.Results -MinTests 1
    if ($emptyRun.ExitCode -ne 0) { $problems.Add("empty Rust run should exit 0 natively, got $($emptyRun.ExitCode)") }
    if ($emptyVerdict.Status -ne 'FAIL') { $problems.Add('empty Rust suite was accepted') }
    $checks.Add('Rust: filtered-to-zero suite (native exit 0) is FAIL')

    # 4. A missing required test is FAIL even when everything else passed.
    if ($script:RustRun) {
        $missingVerdict = Test-SuiteResult -ExitCode 0 -Passed $script:RustRun.Summary.passed -Failed 0 -Results $script:RustRun.Results -MinTests 1 -Required @('rag_core::no_such::test')
        if ($missingVerdict.Status -ne 'FAIL') { $problems.Add('missing required Rust test was accepted') }
    }
    else { $problems.Add('no Rust run to check the required-test rule against') }
    $checks.Add('missing required test is FAIL')

    # 5. Web: deliberate failure, fixed run, filtered-to-zero run.
    $webFail = Invoke-Vitest -LogName 'self-web-canary-fail' -Extra @('src/verify-canary.test.ts') -Environment @{ RAG_VERIFY_CANARY = 'fail' }
    $webFailVerdict = Test-SuiteResult -ExitCode $webFail.Run.ExitCode -Passed $webFail.Parsed.Passed -Failed $webFail.Parsed.Failed -Results $webFail.Parsed.Results -MinTests 1 -Required @('verify canary') -OkValue 'passed'
    if ($webFail.Run.ExitCode -eq 0 -or $webFailVerdict.Status -ne 'FAIL') { $problems.Add("failing web canary was not detected (exit $($webFail.Run.ExitCode))") }
    $webOk = Invoke-Vitest -LogName 'self-web-canary-ok' -Extra @('src/verify-canary.test.ts') -Environment @{ RAG_VERIFY_CANARY = 'pass' }
    $webOkVerdict = Test-SuiteResult -ExitCode $webOk.Run.ExitCode -Passed $webOk.Parsed.Passed -Failed $webOk.Parsed.Failed -Results $webOk.Parsed.Results -MinTests 1 -Required @('verify canary') -OkValue 'passed'
    if ($webOkVerdict.Status -ne 'PASS') { $problems.Add("fixed web canary did not pass: $($webOkVerdict.Problems -join '; ')") }
    $webEmpty = Invoke-Vitest -LogName 'self-web-empty' -Extra @('-t', 'no_such_test_name_xyz', '--passWithNoTests')
    $webEmptyVerdict = Test-SuiteResult -ExitCode $webEmpty.Run.ExitCode -Passed $webEmpty.Parsed.Passed -Failed $webEmpty.Parsed.Failed -Results $webEmpty.Parsed.Results -MinTests 1 -OkValue 'passed'
    if ($webEmptyVerdict.Status -ne 'FAIL') { $problems.Add('empty web suite was accepted') }
    $checks.Add('web: deliberate failure is FAIL, fixed run PASS, filtered-to-zero FAIL')

    [pscustomobject]@{ Status = if ($problems.Count) { 'FAIL' } else { 'PASS' }; Checks = @($checks); Detail = @($problems) }
}

# ------------------------------------------------------------------ verdict
$failed = @($Steps | Where-Object { $_.status -ne 'PASS' })
$result = if ($failed.Count -eq 0) { 'AUTO_PASS' } else { 'FAIL' }
$exitCode = if ($failed.Count -eq 0) { 0 } else { 1 }
$reportPath = Write-Report -Result $result -ExitCode $exitCode

Write-Host ''
Write-Host ("{0} {1}: {2}/{3} steps passed · rust {4} · web {5}{6}" -f $Gate, $result, ($Steps.Count - $failed.Count), $Steps.Count, $Counts['rust_tests_passed'], $Counts['web_tests_passed'], $(if ($HasDesktop) { " · desktop $($Counts['desktop_tests_passed'])" } else { '' }))
Write-Host "report: $(Get-RelativePath $reportPath)"
if ($failed.Count -gt 0) { Write-Host ("failed: " + (($failed | ForEach-Object { $_.name }) -join ', ')) -ForegroundColor Red }
Write-Host 'AUTO_PASS covers automated checks only; manual and network checks of the gate are recorded in STATUS.md.'
exit $exitCode
