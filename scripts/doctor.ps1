<#
.SYNOPSIS
  Read-only check of the RAG Studio development machine (L00-T02).

.DESCRIPTION
  Checks Windows x64, PowerShell 7, Rust MSVC (rustc, cargo, rustfmt, clippy), C++ Build Tools,
  Windows SDK, Git, Node LTS, npm, WebView2 and the Claude CLI, then compiles and runs a minimal
  Rust program in a fresh temporary folder (cargo build --offline) and deletes that folder.

  Every check declares the first phase that needs it. Checks needed at or before -Phase are
  required and decide the exit code; checks for later phases are reported as LATER without
  failing the run. Nothing outside the temporary build folder is written, no setting is changed,
  nothing is installed and no network access is requested.

  Tools are resolved through PATH exactly like a build would, so a fixture that removes a tool
  directory from PATH must make the corresponding check report MISSING.

  Exit code: 0 = every required check is OK, 1 = at least one required check is MISSING or FAIL,
  2 = invalid arguments.

  ASCII-only on purpose so that Windows PowerShell 5.1 and PowerShell 7 parse it identically.

.PARAMETER Phase
  Highest phase to treat as required. Default L00.

.PARAMETER Json
  Print one JSON document instead of the text table.

.PARAMETER SkipBuild
  Skip the Rust compile-and-run probe (reported as NOT_RUN, which fails a required run).

.PARAMETER VsWherePath
  Location of vswhere.exe. Override only in a test fixture.

.EXAMPLE
  pwsh.exe -NoProfile -File .\scripts\doctor.ps1
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\doctor.ps1 -Phase L01 -Json
#>
[CmdletBinding()]
param(
    [string]$Phase = 'L00',
    [switch]$Json,
    [switch]$SkipBuild,
    [string]$VsWherePath = ''
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

if ($Phase -cnotmatch '^L(0[0-9]|1[0-6])$') {
    Write-Output "Invalid -Phase '$Phase'. Use L00..L16."
    exit 2
}
if (-not $VsWherePath) {
    $VsWherePath = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
}

$script:results = New-Object System.Collections.Generic.List[object]

# ---------------------------------------------------------------- helpers

function Hide-Private([string]$text) {
    # Keep user name, machine name and profile path out of logs that may be pasted into STATUS.md.
    if ($null -eq $text) { return '' }
    $out = $text
    if ($env:USERPROFILE) { $out = $out.Replace($env:USERPROFILE, '%USERPROFILE%') }
    if ($env:USERNAME -and $env:USERNAME.Length -ge 3) { $out = $out.Replace($env:USERNAME, '<user>') }
    if ($env:COMPUTERNAME) { $out = $out.Replace($env:COMPUTERNAME, '<host>') }
    return $out
}

function Add-Result([string]$id, [string]$needAt, [string]$status, [string]$detail) {
    $required = ($needAt -le $Phase)
    $shown = $status
    if (-not $required -and ($status -eq 'MISSING' -or $status -eq 'FAIL' -or $status -eq 'NOT_RUN')) { $shown = 'LATER' }
    $script:results.Add([pscustomobject]@{
        check    = $id
        need_at  = $needAt
        required = $required
        status   = $shown
        detail   = (Hide-Private $detail)
    })
}

function Find-Tool([string]$name) {
    $cmd = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($null -eq $cmd) { return $null }
    return $cmd.Source
}

function Invoke-Tool([string]$file, [string[]]$arguments, [int]$timeoutSec = 60, [string]$workDir = '') {
    # Run a native program without a shell, capture stdout/stderr and the exit code.
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $quoted = @($arguments | ForEach-Object { if ($_ -match '[\s"]') { '"' + ($_ -replace '"', '\"') + '"' } else { $_ } })
    if ($file -match '\.(cmd|bat)$') {
        $psi.FileName = Join-Path $env:SystemRoot 'System32\cmd.exe'
        $psi.Arguments = '/d /c ""' + $file + '" ' + ($quoted -join ' ') + '"'
    } else {
        $psi.FileName = $file
        $psi.Arguments = ($quoted -join ' ')
    }
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    if ($workDir) { $psi.WorkingDirectory = $workDir }
    $p = [System.Diagnostics.Process]::Start($psi)
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    if (-not $p.WaitForExit($timeoutSec * 1000)) {
        try { $p.Kill() } catch { }
        return [pscustomobject]@{ exit = -1; out = ''; err = "timeout after $timeoutSec s" }
    }
    $p.WaitForExit()
    return [pscustomobject]@{ exit = $p.ExitCode; out = $outTask.Result.Trim(); err = $errTask.Result.Trim() }
}

function First-Line([string]$text) {
    if (-not $text) { return '' }
    return ($text -split "`r?`n")[0].Trim()
}

# ---------------------------------------------------------------- checks

# Windows x64
$cv = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' -ErrorAction SilentlyContinue
$arch = $env:PROCESSOR_ARCHITEW6432
if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
$osText = 'unknown'
if ($cv -and $cv.PSObject.Properties['CurrentBuild']) {
    # ProductName still says "Windows 10" on Windows 11, so report the build number instead.
    $family = 'Windows 10'
    if ([int]$cv.CurrentBuild -ge 22000) { $family = 'Windows 11' }
    $ubr = ''
    if ($cv.PSObject.Properties['UBR']) { $ubr = '.' + $cv.UBR }
    $osText = ('{0} build {1}{2}' -f $family, $cv.CurrentBuild, $ubr)
}
if ([Environment]::Is64BitOperatingSystem -and $arch -eq 'AMD64') {
    Add-Result 'windows-x64' 'L00' 'OK' "$osText, $arch"
} else {
    Add-Result 'windows-x64' 'L00' 'FAIL' "$osText, arch=$arch (x64 required)"
}

# PowerShell 7 (pwsh.exe runs doctor.ps1 in the L00 check and verify.ps1 from L01)
$hostVersion = $PSVersionTable.PSVersion.ToString()
$pwsh = Find-Tool 'pwsh.exe'
if ($pwsh) {
    $r = Invoke-Tool $pwsh @('-NoProfile', '-NonInteractive', '-Command', '$PSVersionTable.PSVersion.ToString()')
    $v = First-Line $r.out
    if ($r.exit -eq 0 -and $v -match '^(\d+)\.' -and [int]$Matches[1] -ge 7) {
        Add-Result 'powershell-7' 'L00' 'OK' "pwsh $v (this host: $hostVersion)"
    } else {
        Add-Result 'powershell-7' 'L00' 'FAIL' "pwsh found but version '$v' exit $($r.exit)"
    }
} else {
    Add-Result 'powershell-7' 'L00' 'MISSING' "pwsh.exe not on PATH (this host: Windows PowerShell $hostVersion)"
}

# Rust toolchain
$rustc = Find-Tool 'rustc.exe'
$cargo = Find-Tool 'cargo.exe'
$rustHost = ''
if ($rustc) {
    $r = Invoke-Tool $rustc @('-vV')
    $release = ''
    foreach ($line in ($r.out -split "`r?`n")) {
        if ($line -match '^host:\s*(\S+)') { $rustHost = $Matches[1] }
        if ($line -match '^release:\s*(\S+)') { $release = $Matches[1] }
    }
    if ($r.exit -eq 0 -and $rustHost -like '*-pc-windows-msvc') {
        Add-Result 'rustc-msvc' 'L00' 'OK' "rustc $release host $rustHost"
    } else {
        Add-Result 'rustc-msvc' 'L00' 'FAIL' "rustc exit $($r.exit), host '$rustHost' (need *-pc-windows-msvc)"
    }
} else {
    Add-Result 'rustc-msvc' 'L00' 'MISSING' 'rustc.exe not on PATH (install with rustup, MSVC host)'
}
if ($cargo) {
    $r = Invoke-Tool $cargo @('--version')
    if ($r.exit -eq 0) { Add-Result 'cargo' 'L00' 'OK' (First-Line $r.out) }
    else { Add-Result 'cargo' 'L00' 'FAIL' "cargo --version exit $($r.exit)" }
    $r = Invoke-Tool $cargo @('fmt', '--version')
    if ($r.exit -eq 0) { Add-Result 'rustfmt' 'L01' 'OK' (First-Line $r.out) }
    else { Add-Result 'rustfmt' 'L01' 'MISSING' 'cargo fmt unavailable (rustup component add rustfmt)' }
    $r = Invoke-Tool $cargo @('clippy', '--version')
    if ($r.exit -eq 0) { Add-Result 'clippy' 'L01' 'OK' (First-Line $r.out) }
    else { Add-Result 'clippy' 'L01' 'MISSING' 'cargo clippy unavailable (rustup component add clippy)' }
} else {
    Add-Result 'cargo' 'L00' 'MISSING' 'cargo.exe not on PATH'
    Add-Result 'rustfmt' 'L01' 'MISSING' 'needs cargo on PATH'
    Add-Result 'clippy' 'L01' 'MISSING' 'needs cargo on PATH'
}

# C++ Build Tools (MSVC linker for x64)
$vcOk = $false
if (Test-Path -LiteralPath $VsWherePath -PathType Leaf) {
    $r = Invoke-Tool $VsWherePath @('-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath')
    $vsPath = First-Line $r.out
    if ($r.exit -eq 0 -and $vsPath) {
        $r2 = Invoke-Tool $VsWherePath @('-path', $vsPath, '-property', 'catalog_productDisplayVersion')
        $vsVer = First-Line $r2.out
        $verFile = Join-Path $vsPath 'VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt'
        $link = ''
        if (Test-Path -LiteralPath $verFile) {
            $toolsVer = (Get-Content -LiteralPath $verFile -TotalCount 1).Trim()
            $link = Join-Path $vsPath "VC\Tools\MSVC\$toolsVer\bin\Hostx64\x64\link.exe"
        }
        if ($link -and (Test-Path -LiteralPath $link -PathType Leaf)) {
            $vcOk = $true
            Add-Result 'cpp-build-tools' 'L00' 'OK' "VS $vsVer, MSVC $toolsVer x64 link.exe present"
        } else {
            Add-Result 'cpp-build-tools' 'L00' 'FAIL' "VS at $vsPath but x64 link.exe not found"
        }
    } else {
        Add-Result 'cpp-build-tools' 'L00' 'MISSING' 'no Visual Studio instance with VC.Tools.x86.x64 (Desktop development with C++)'
    }
} else {
    Add-Result 'cpp-build-tools' 'L00' 'MISSING' "vswhere.exe not found at $VsWherePath"
}

# Windows SDK (kernel32.lib for x64)
$sdkKey = 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Microsoft SDKs\Windows\v10.0'
$sdk = Get-ItemProperty -LiteralPath $sdkKey -ErrorAction SilentlyContinue
if ($sdk -and $sdk.PSObject.Properties['InstallationFolder']) {
    $libRoot = Join-Path $sdk.InstallationFolder 'Lib'
    $found = @(Get-ChildItem -LiteralPath $libRoot -Directory -ErrorAction SilentlyContinue |
        Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'um\x64\kernel32.lib') } |
        Sort-Object Name -Descending)
    if ($found.Count -gt 0) {
        Add-Result 'windows-sdk' 'L00' 'OK' ("Windows SDK " + (($found | ForEach-Object { $_.Name }) -join ', '))
    } else {
        Add-Result 'windows-sdk' 'L00' 'MISSING' 'Windows 10/11 SDK registered but no um\x64\kernel32.lib'
    }
} else {
    Add-Result 'windows-sdk' 'L00' 'MISSING' 'Windows 10/11 SDK not registered'
}

# Minimal Rust program: link and run in a fresh temporary folder
if ($SkipBuild) {
    Add-Result 'rust-build-run' 'L00' 'NOT_RUN' 'skipped by -SkipBuild'
} elseif (-not ($cargo -and $rustc)) {
    Add-Result 'rust-build-run' 'L00' 'NOT_RUN' 'cargo/rustc not on PATH'
} else {
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-doctor-' + [guid]::NewGuid().ToString('N'))
    try {
        New-Item -ItemType Directory -Path (Join-Path $tmp 'src') -Force | Out-Null
        $nonce = [guid]::NewGuid().ToString('N').Substring(0, 12)
        $utf8 = New-Object System.Text.UTF8Encoding($false)
        [System.IO.File]::WriteAllText((Join-Path $tmp 'Cargo.toml'),
            "[package]`nname = `"rag_doctor_probe`"`nversion = `"0.0.0`"`nedition = `"2021`"`npublish = false`n`n[workspace]`n", $utf8)
        [System.IO.File]::WriteAllText((Join-Path $tmp 'src\main.rs'),
            "fn main() {`n    let bits = std::mem::size_of::<usize>() * 8;`n    println!(`"rag-doctor-ok $nonce {} {}`", std::env::consts::OS, bits);`n}`n", $utf8)
        $target = Join-Path $tmp 'target'
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $b = Invoke-Tool $cargo @('build', '--offline', '--quiet', '--manifest-path', (Join-Path $tmp 'Cargo.toml'), '--target-dir', $target) 300 $tmp
        $sw.Stop()
        $exe = Join-Path $target 'debug\rag_doctor_probe.exe'
        if ($b.exit -ne 0 -or -not (Test-Path -LiteralPath $exe -PathType Leaf)) {
            Add-Result 'rust-build-run' 'L00' 'FAIL' ("cargo build exit $($b.exit): " + (First-Line $b.err))
        } else {
            $run = Invoke-Tool $exe @() 30 $tmp
            $expect = "rag-doctor-ok $nonce windows 64"
            if ($run.exit -eq 0 -and (First-Line $run.out) -eq $expect) {
                Add-Result 'rust-build-run' 'L00' 'OK' ("cargo build --offline exit 0 in {0:N1}s, program exit 0, output matched" -f $sw.Elapsed.TotalSeconds)
            } else {
                Add-Result 'rust-build-run' 'L00' 'FAIL' "program exit $($run.exit), output '$(First-Line $run.out)'"
            }
        }
    } catch {
        Add-Result 'rust-build-run' 'L00' 'FAIL' ("probe error: " + $_.Exception.Message)
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
    }
}

# Node LTS and npm (Web build from L01)
$node = Find-Tool 'node.exe'
if ($node) {
    $r = Invoke-Tool $node @('-p', "process.version + ' ' + (process.release.lts || 'non-LTS')")
    $line = First-Line $r.out
    if ($r.exit -eq 0 -and $line -notmatch 'non-LTS$') { Add-Result 'node-lts' 'L01' 'OK' "node $line" }
    else { Add-Result 'node-lts' 'L01' 'FAIL' "node '$line' is not an LTS release" }
} else {
    Add-Result 'node-lts' 'L01' 'MISSING' 'node.exe not on PATH'
}
$npm = Find-Tool 'npm.cmd'
if ($npm) {
    $r = Invoke-Tool $npm @('--version')
    if ($r.exit -eq 0) { Add-Result 'npm' 'L01' 'OK' ("npm " + (First-Line $r.out)) }
    else { Add-Result 'npm' 'L01' 'FAIL' "npm --version exit $($r.exit)" }
} else {
    Add-Result 'npm' 'L01' 'MISSING' 'npm.cmd not on PATH'
}

# Git (source sync and repo binding tests from L11; repo itself may run without Git)
$git = Find-Tool 'git.exe'
if ($git) {
    $r = Invoke-Tool $git @('--version')
    if ($r.exit -eq 0) { Add-Result 'git' 'L11' 'OK' (First-Line $r.out) }
    else { Add-Result 'git' 'L11' 'FAIL' "git --version exit $($r.exit)" }
} else {
    Add-Result 'git' 'L11' 'MISSING' 'git.exe not on PATH'
}

# Claude CLI (claude mcp add on machine B from L06)
$claude = Find-Tool 'claude.exe'
if (-not $claude) { $claude = Find-Tool 'claude.cmd' }
if ($claude) {
    $r = Invoke-Tool $claude @('--version') 30
    if ($r.exit -eq 0) { Add-Result 'claude-cli' 'L06' 'OK' ("claude " + (First-Line $r.out)) }
    else { Add-Result 'claude-cli' 'L06' 'FAIL' "claude --version exit $($r.exit)" }
} else {
    $ext = @(Get-ChildItem -LiteralPath (Join-Path $env:USERPROFILE '.vscode\extensions') -Directory -Filter 'anthropic.claude-code*' -ErrorAction SilentlyContinue)
    $note = 'claude not on PATH'
    if ($ext.Count -gt 0) { $note += "; VS Code extension present ($($ext[-1].Name)), CLI command still unavailable" }
    Add-Result 'claude-cli' 'L06' 'MISSING' $note
}

# WebView2 runtime (Tauri client from L10)
$wvKeys = @(
    'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
    'HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
    'HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
)
$wv = ''
foreach ($k in $wvKeys) {
    $p = Get-ItemProperty -LiteralPath $k -ErrorAction SilentlyContinue
    if ($p -and $p.PSObject.Properties['pv'] -and $p.pv -and $p.pv -ne '0.0.0.0') { $wv = $p.pv; break }
}
if ($wv) { Add-Result 'webview2' 'L10' 'OK' "Evergreen runtime $wv" }
else { Add-Result 'webview2' 'L10' 'MISSING' 'WebView2 Evergreen runtime not registered' }

# Repository location (advice only, never fails the run)
$repoRoot = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$synced = $false
foreach ($v in @($env:OneDrive, $env:OneDriveConsumer, $env:OneDriveCommercial)) {
    if ($v -and $repoRoot.StartsWith($v, [System.StringComparison]::OrdinalIgnoreCase)) { $synced = $true }
}
if ($synced) {
    $script:results.Add([pscustomobject]@{ check = 'repo-location'; need_at = 'L01'; required = $false; status = 'WARN'
        detail = 'repo is inside a OneDrive folder: keep cargo target-dir, SQLite and Hub data outside synced folders (PLAN 3.2)' })
} else {
    $script:results.Add([pscustomobject]@{ check = 'repo-location'; need_at = 'L01'; required = $false; status = 'OK'; detail = 'not inside a OneDrive folder' })
}

# ---------------------------------------------------------------- report

$failed = @($script:results | Where-Object { $_.required -and $_.status -ne 'OK' })
$verdict = 'PASS'
if ($failed.Count -gt 0) { $verdict = 'FAIL' }

if ($Json) {
    [pscustomobject]@{
        tool          = 'scripts/doctor.ps1'
        generated_utc = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        phase         = $Phase
        host          = "PowerShell $hostVersion"
        result        = $verdict
        failed        = @($failed | ForEach-Object { $_.check })
        checks        = $script:results
    } | ConvertTo-Json -Depth 4
} else {
    Write-Output ("RAG Studio doctor  phase<={0}  host=PowerShell {1}" -f $Phase, $hostVersion)
    Write-Output ''
    Write-Output ('{0,-16} {1,-5} {2,-8} {3}' -f 'check', 'need', 'status', 'detail')
    foreach ($r in $script:results) {
        Write-Output ('{0,-16} {1,-5} {2,-8} {3}' -f $r.check, $r.need_at, $r.status, $r.detail)
    }
    Write-Output ''
    if ($verdict -eq 'PASS') { Write-Output "RESULT PASS (all checks needed by $Phase are OK)" }
    else { Write-Output ("RESULT FAIL (needed by {0}: {1})" -f $Phase, (($failed | ForEach-Object { $_.check }) -join ', ')) }
}

if ($verdict -eq 'PASS') { exit 0 }
exit 1
