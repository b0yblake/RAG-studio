#Requires -Version 7.2
<#
.SYNOPSIS
L11 end-to-end check: files of a chosen folder become drafts on the Hub,
with the real rag-studio.exe on "machine A" and then on "machine B".

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-sync.ps1 -Profile lab

Runs the real rag-hub.exe (lan profile, loopback only, lab CA made in a
temporary folder, nothing installed in a certificate store, firewall not
touched) and the real rag-studio.exe, rag-bridge.exe and rag-mcp.exe with
throw-away folders and a Git repository made for the check. The window is
driven through WebView2's DevTools protocol on loopback, at the pace a
person's machine has (no shortened waits). A FAKE claude.cmd stands in for
the Claude Code CLI.

- pairing an AI makes no folder a source; looking at a folder, choosing
  files and pairing send nothing;
- what is excluded or not chosen (a marker of its own in every such file)
  is in no file and no log line of the Hub;
- a draft is seen by its author only, until a person publishes it on the
  Hub; nothing is ever published by the app;
- a hundred saves, a rename, a Hub that is away, another Git branch, a
  change made while the app is closed;
- two machines and two people changing one file: nobody is written over;
- two methods of the same name in two files are found by an AI in the
  right file, class, lines and commit, also while another branch is open;
- a person who lost the project reads nothing at the next call;
- a connection ended while the Hub is away stays ended when both are back.

A window of RAG Studio appears on the screen for about a minute. This is a
loopback lab check on one machine: not two machines, not a run of Claude
Code itself, not the real CodeGraph command. What an embedding model is
given is checked by crates/sync/tests/sync_hub.rs, not here.

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L11-smoke/<run>/result.json (filtered paths).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('lab')][string]$Profile,
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')
. (Join-Path $PSScriptRoot 'lib/LabHub.ps1')
. (Join-Path $PSScriptRoot 'lib/WebRender.ps1')
. (Join-Path $PSScriptRoot 'lib/DesktopLab.ps1')

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("smoke-sync: $Message")
    exit 2
}

if (-not $IsWindows) { Exit-Usage 'this smoke needs Windows (WebView2, DPAPI)' }
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
if (Get-Process -Name 'rag-studio' -ErrorAction SilentlyContinue) { Exit-Usage 'RAG Studio is already running; leave it first (the app runs once per person)' }
$GitExe = (Get-Command 'git.exe' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (-not $GitExe) { Exit-Usage 'git.exe not found' }
$DistIndex = Join-Path $RepoRoot 'apps/desktop/dist/index.html'
if (-not (Test-Path -LiteralPath $DistIndex) -or (Get-Content -LiteralPath $DistIndex -Raw).Contains('ui-not-built')) { Exit-Usage 'the UI is not built: npm.cmd --prefix apps/desktop run build' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L11-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$HostName = '127.0.0.1'
$ProjectName = 'Thanh toán'
$Payment = 'docs/rag/payment.md'
$Refund = 'docs/rag/quy định/hoàn tiền.md'
$RefundNew = 'docs/rag/quy định/hoàn trả.md'
$TextPayment = "# Đối soát`n`n## Nội bộ`nALPHA731 được xử lý sau 24 giờ.`n"
$TextRefund = "# Hoàn tiền`n`nBRAVO942 được hoàn trong 3 ngày làm việc.`n"
$CodePay = "import { db } from './db';`n`nexport class PaymentService {`n  /** Closes the daily batch. */`n  close(day: string) {`n    return db.closePayments(day);`n  }`n}`n"
$CodeRefund = "export class RefundService {`n  /** Closes the daily batch. */`n  close(day: string) {`n    return queue.drain(day);`n  }`n}`n"
$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'folder smoke passphrase no 01'
    admin1   = 'folder smoke passphrase no 02'
    editora  = 'folder smoke passphrase no 03'
    editorb  = 'folder smoke passphrase no 04'
    readerr  = 'folder smoke passphrase no 05'
}
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }

$Checks = [System.Collections.Generic.List[object]]::new()
$Clock = [System.Diagnostics.Stopwatch]::StartNew()
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    $mark = if ($Ok) { 'PASS' } else { 'FAIL' }
    Write-Host ("  {0,5:n1}s {1,-4} {2}{3}" -f $Clock.Elapsed.TotalSeconds, $mark, $Name, $(if ($Detail) { " — $Detail" } else { '' }))
}

# ------------------------------------------------------------------ build
Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build -p rag-hub -p rag-bridge -p rag-mcp -p rag-desktop --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage "cargo build failed (see $(Join-Path $RunDir 'build.log'))" }
}
finally { Pop-Location }
$Exe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-hub.exe'))
$BridgeExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-bridge.exe'))
$StudioExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-studio.exe'))
$Clock.Restart()
foreach ($binary in $Exe, $BridgeExe, $StudioExe) {
    if (-not (Test-Path -LiteralPath $binary)) { Exit-Usage "$([System.IO.Path]::GetFileName($binary)) not found after build" }
}

# ------------------------------------------------------ the person's folder
function Write-File([string]$Root, [string]$Rel, [string]$Text) {
    $path = Join-Path $Root $Rel
    $null = [System.IO.Directory]::CreateDirectory((Split-Path -Parent $path))
    [System.IO.File]::WriteAllText($path, $Text, [System.Text.UTF8Encoding]::new($false))
}
function Git([string]$Root, [string[]]$Arguments) {
    # Without the person's own Git settings or hooks.
    $info = [System.Diagnostics.ProcessStartInfo]::new($GitExe)
    $info.WorkingDirectory = $Root
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in @('-c', 'user.name=lab', '-c', 'user.email=lab@example.invalid', '-c', 'core.autocrlf=false', '-c', 'commit.gpgsign=false', '-c', 'core.hooksPath=none') + $Arguments) { $info.ArgumentList.Add($argument) }
    foreach ($key in @($info.Environment.Keys | Where-Object { $_ -like 'GIT_*' })) { $null = $info.Environment.Remove($key) }
    $info.Environment['GIT_CONFIG_GLOBAL'] = 'NUL'
    $info.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
    $process = [System.Diagnostics.Process]::Start($info)
    $err = $process.StandardError.ReadToEndAsync()
    $out = $process.StandardOutput.ReadToEnd()
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) { throw "git $($Arguments -join ' '): $($err.Result)" }
    $out.Trim()
}
function New-PersonFolder([string]$Root, [string]$Outside) {
    # What may be sent, and one of every kind that never is. Each of those
    # holds MARKER and a name of its own.
    Write-File $Root '.gitignore' "riêng/`n*.local.md`n"
    Write-File $Root 'AGENTS.md' "# Quy tắc cho AI trong kho này: MARKER-ROOTRULES`n"
    Write-File $Root $Payment $TextPayment
    Write-File $Root $Refund $TextRefund
    Write-File $Root 'src/payments.ts' $CodePay
    Write-File $Root 'src/refunds.ts' $CodeRefund
    $null = Git $Root @('init', '-q', '-b', 'main')
    $null = Git $Root @('add', '.')
    $null = Git $Root @('commit', '-q', '-m', 'MARKER-COMMITTEXT')
    $rag = Join-Path $Root 'docs/rag'
    [System.IO.File]::AppendAllText((Join-Path $Root '.git/info/exclude'), "bản nháp.md`n")
    # Offered, and not chosen by the person.
    Write-File $Root 'docs/rag/UNCHOSEN771.md' "# MARKER-UNCHOSEN`n"
    Write-File $Root 'src/UNCHOSEN772.ts' "export const unchosen = 'MARKER-UNCHOSENCODE';`n"
    Write-File $Root 'docs/rag/.env' "KEY=MARKER-ENV`n"
    Write-File $Root 'docs/rag/.ghi-chu.md' "# MARKER-DOTFILE`n"
    Write-File $Root 'docs/rag/AGENTS.md' "# MARKER-AGENTS`n"
    Write-File $Root 'docs/rag/an.md' "# MARKER-HIDDEN`n"
    (Get-Item -LiteralPath (Join-Path $rag 'an.md')).Attributes = 'Hidden'
    Write-File $Root 'docs/rag/anh.png' "MARKER-PNG`n"
    Write-File $Root 'docs/rag/bản nháp.md' "# MARKER-EXCLUDE`n"
    Write-File $Root 'docs/rag/x.local.md' "# MARKER-LOCAL`n"
    Write-File $Root 'docs/rag/build/ra.md' "# MARKER-BUILD`n"
    Write-File $Root 'docs/rag/cloned/.git/HEAD' "ref: refs/heads/main`n"
    Write-File $Root 'docs/rag/cloned/khác.md' "# MARKER-CLONED`n"
    Write-File $Root 'docs/rag/khoa.pem' "MARKER-PEM`n"
    Write-File $Root 'docs/rag/khóa trong bài.md' "# MARKER-KEYTEXT`ntoken $('ghp' + '_' + ('aB3' * 12))`n"
    [System.IO.File]::WriteAllBytes((Join-Path $rag 'latin1.md'), [System.Text.Encoding]::Latin1.GetBytes("# MARKER-LATIN1 é`n"))
    Write-File $Outside 'ngoài.md' "# MARKER-OUTSIDE`n"
    $null = New-Item -ItemType Junction -Path (Join-Path $rag 'linked') -Target $Outside
    Write-File $Outside 'cứng.md' "# MARKER-HARDLINK`n"
    $null = New-Item -ItemType HardLink -Path (Join-Path $rag 'hard.md') -Target (Join-Path $Outside 'cứng.md')
    Write-File $Root 'docs/rag/lon.md' ("# MARKER-LARGE`n" + ('x' * 524288))
    Write-File $Root 'docs/rag/node_modules/p/readme.md' "# MARKER-DEPENDENCY`n"
    Write-File $Root 'docs/rag/riêng/lương.md' "# MARKER-IGNORED`n"
    Write-File $Root 'docs/rag/sinh.md' "<!-- @generated -->`n# MARKER-GENERATED`n"
    Write-File $Root 'docs/rag/tên lạ [1].md' "# MARKER-NAME`n"
    Write-File $Root 'docs/rag/trống.md' " `n"
    # Beside docs/rag, never looked at for documents.
    Write-File $Root 'README.md' "# MARKER-README`n"
    Write-File $Root 'docs/khác/ghi chú.md' "# MARKER-OTHERDOCS`n"
    Write-File $Root 'src/keys.ts' "export const key = ``-----BEGIN PRIVATE KEY-----`nMARKER-CODEKEY``;`n"
    Write-File $Root 'src/vendor.min.js' "MARKER-MIN`n"
    Write-File $Root 'dist/out.js' "MARKER-DIST`n"
}

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-sync-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$WorkDir = (Get-Item -LiteralPath $WorkDir).FullName
$hub = $null
$script:View = $null
$script:Studios = [System.Collections.Generic.List[object]]::new()
$Sessions = [System.Collections.Generic.List[object]]::new()
$logs = [System.Collections.Generic.List[string]]::new()
$processOutput = [System.Collections.Generic.List[string]]::new()
$Homes = [ordered]@{}
$OpenLog = Join-Path $WorkDir 'opened.txt'
$Figures = [ordered]@{}
$MachineDirs = [ordered]@{}
function Use-Machine([string]$Name) {
    # Which machine's own folders the next start of the app gets.
    $script:StudioMachine = $Name
    $script:DesktopHome = Join-Path $WorkDir "machine-$($Name.ToLowerInvariant())/desktop"
    $Homes[$Name] = Join-Path $WorkDir "machine-$($Name.ToLowerInvariant())/bridge"
    $Homes["$Name-sync"] = Join-Path $script:DesktopHome 'sync'
    $MachineDirs[$Name] = Join-Path $WorkDir "machine-$($Name.ToLowerInvariant())"
}
function Open-Studio {
    $script:Studio = Start-Studio
    $script:View = Connect-Studio $script:Studio
}
function Close-Studio {
    Open-Tab 'settings'
    $null = Js "$(Find 'quit').click()"
    $script:View.Socket.Dispose(); $script:View = $null
    if (-not $script:Studio.WaitForExit(15000)) { throw 'the app did not end' }
}
function Add-Hub {
    Open-Tab 'settings'
    Fill 'hub-address' $Origin
    Fill 'hub-ca' $files['ca.pem']
    Click 'hub-check'
    if (-not (Wait-Js (Find 'hub-trust'))) { throw "Hub not accepted: $(Read-Text 'hub-form-problem')" }
    Click 'hub-trust'
    if (-not (Wait-Js (Find 'hub-added'))) { throw 'the Hub was not added' }
}
# ----------------------------------------------------- the tab "Nguồn đồng bộ"
function Block([string]$Kind) { "[...document.querySelectorAll('[data-testid=source]')].find(e => e.querySelector('h3').textContent.includes('$(if ($Kind -eq 'code') { 'mã nguồn' } else { 'docs/rag' })'))" }
function Phase([string]$Kind) { Js "$(Block $Kind)?.querySelector('[data-testid=source-phase]').textContent ?? null" }
function Wait-Phase([string]$Kind, [string]$Words, [int]$TimeoutSec = 20) {
    if (-not (Wait-Until { "$(Phase $Kind)".Contains($Words) } $TimeoutSec)) { throw "the $Kind source never says '$Words'; it says '$(Phase $Kind)'" }
}
function Press-In([string]$Kind, [string]$Id) {
    if (-not (Wait-Js "$(Block $Kind) && !$(Block $Kind).querySelector('[data-testid=$Id]').disabled")) { throw "$Id is not there or disabled" }
    $null = Js "$(Block $Kind).querySelector('[data-testid=$Id]').click()"
}
function Row([string]$Rel) {
    Js "(() => { const r = [...document.querySelectorAll('[data-testid=source-file]')].find(e => e.querySelector('th code').textContent === $(Quote $Rel)); if (!r) return null; const c = [...r.querySelectorAll('td')].map(e => e.innerText); return { state: r.dataset.state, here: c[0], draft: c[1], published: c[2], text: c[3] }; })()"
}
function Wait-Row([string]$Rel, [string]$State, [int]$TimeoutSec = 20) {
    $script:Seen = $null
    if (-not (Wait-Until { $script:Seen = Row $Rel; $script:Seen -and $script:Seen.state -ceq $State } $TimeoutSec)) {
        throw "$Rel is never $State; now $($script:Seen | ConvertTo-Json -Compress), $(Phase 'docs')"
    }
    $script:Seen
}
function Open-Preview([string]$Kind, [string]$Dir) {
    Open-Tab 'sources'
    Click 'add-source'
    $null = Wait-Js (Find 'source-dir')
    $null = Js "document.querySelector('input[name=kind][value=$Kind]').click()"
    Fill 'source-dir' $Dir
    Click 'source-preview'
    if (-not (Wait-Js (Find 'choose'))) { throw "no preview: $(Read-Text 'wizard-problem')" }
}
function Get-NarrowOverflow([string]$Picture) {
    # The smallest window at 150% scale.
    $null = Invoke-EdgeCdp $script:View 'Emulation.setDeviceMetricsOverride' @{ width = 480; height = 400; deviceScaleFactor = 1.5; mobile = $false }
    $off = Get-Overflow
    Save-Picture $Picture
    $null = Invoke-EdgeCdp $script:View 'Emulation.clearDeviceMetricsOverride'
    $off
}
function Get-Choices { @(Js "[...document.querySelectorAll('[data-testid=choice]')].map(e => ({ rel: e.closest('label').querySelector('code').textContent, on: e.checked }))") }
function Set-Choices([string[]]$Rels) {
    $null = Js "(() => { const want = $(ConvertTo-Json -InputObject @($Rels) -Compress); for (const e of document.querySelectorAll('[data-testid=choice]')) if (e.checked !== want.includes(e.closest('label').querySelector('code').textContent)) e.click(); })()"
}
function Pair-Folder($Session, [string]$Label) {
    # The code comes from the Web page's own request, for this one purpose.
    $issued = As $Session 'POST' '/api/v1/pairings' (@{ project_id = $Project; channel = 'internal'; device_label = $Label; purpose = 'sync' } | ConvertTo-Json -Compress)
    if ($issued.Status -ne 201) { throw "issue pairing: $($issued.Status)" }
    $pairing = ($issued.Body | ConvertFrom-Json).pairing
    $Secrets.Add($pairing.code); $Secrets.Add($pairing.code.Replace('-', ''))
    Fill 'pair-paste' "rag-bridge pair --hub $Origin --project $Project --device-name `"$Label`""
    Fill 'pair-code' $pairing.code
    Click 'pair-start'
    if (-not (Wait-Js "$(Find 'pair-waiting')?.textContent.includes('Xác nhận thiết bị')")) { throw "the window does not wait: $(Read-Text 'wizard-problem')" }
    $null = As $Session 'POST' "/api/v1/pairings/$($pairing.id)/confirm" (@{ project_id = $Project } | ConvertTo-Json -Compress)
    if (-not (Wait-Js (Find 'send'))) { throw "not paired: $(Read-Text 'wizard-problem')" }
    $home2 = "$($script:StudioMachine)-sync"
    $binding = @((Get-Content -LiteralPath (Join-Path $Homes[$home2] 'bindings.json') -Raw | ConvertFrom-Json).bindings)[0].binding_id
    Read-Stored $home2 $binding
    $binding
}
# --------------------------------------------------------- what the Hub has
function Get-Documents($Session) { @(((As $Session 'GET' "/api/v1/projects/$Project/documents").Body | ConvertFrom-Json -Depth 20).documents) }
function Get-Document($Session, [string]$Path) { Get-Documents $Session | Where-Object { $_.path -ceq $Path } | Select-Object -First 1 }
function Get-Draft($Session, [string]$Path) {
    $listed = Get-Field (Get-Document $Session $Path) 'my_draft'
    if (-not $listed) { return $null }
    (As $Session 'GET' "/api/v1/projects/$Project/drafts/$($listed.draft.id)").Body | ConvertFrom-Json -Depth 20
}
function Wait-Draft($Session, [string]$Path, [string]$Text, [int]$TimeoutSec = 20) {
    if (-not (Wait-Until { $draft = Get-Draft $Session $Path; $draft -and $draft.content -ceq $Text } $TimeoutSec)) { throw "the draft of $Path never got the saved text; the app says '$(Phase 'docs')'" }
}
function Get-PublishedText($Session, [string]$Path) {
    $document = Get-Document $Session $Path
    if (-not $document -or -not $document.head) { return $null }
    ((As $Session 'GET' "/api/v1/projects/$Project/documents/$($document.id)").Body | ConvertFrom-Json -Depth 20).content
}
function Publish-Draft($Session, [string]$Path) {
    # As a person does on the Web page.
    $document = Get-Document $Session $Path
    $job = Publish-Rest $Session $Project $document.id $document.my_draft.draft.id
    if ($job.state -ne 'published') { throw "publish of $Path ended as $($job.state)" }
}
$Cloud = @{ channels = @('claude_cloud') } | ConvertTo-Json -Compress
function Share-Document([string]$Path) {
    # The project admin allows one published document for Claude Code.
    $reply = As $admin 'PUT' "/api/v1/projects/$Project/documents/$((Get-Document $admin $Path).id)/channels" $Cloud
    if ($reply.Status -ne 200) { throw "share ${Path}: $($reply.Status)" }
}
function Start-Hub {
    $out = Join-Path $WorkDir "hub-$($logs.Count).stdout.log"; $err = Join-Path $WorkDir "hub-$($logs.Count).stderr.log"
    $logs.Add($out); $logs.Add($err)
    $script:hub = Start-LabHub -Exe $Exe -Arguments $HubArgs -StdoutLog $out -StderrLog $err
    if (-not (Wait-Until { (Send 'GET' '/readyz').Status -eq 200 } 30)) { throw 'the Hub did not become ready' }
}

try {
    Write-Host "smoke-sync -Profile $Profile · run $RunId"
    $ca = New-LabCa 'RAG Studio folder smoke CA'
    $leaf = New-LabLeaf $ca $HostName
    $files = @{}
    foreach ($item in @(@('ca.pem', $ca.ExportCertificatePem()), @('server.pem', $leaf.CertPem), @('server.key', $leaf.KeyPem))) {
        $path = Join-Path $WorkDir $item[0]
        Set-Content -LiteralPath $path -Value $item[1] -Encoding ascii -NoNewline
        $files[$item[0]] = $path
    }
    Install-FakeClaude
    Use-Machine 'A'
    $RepoA = (New-Item -ItemType Directory -Path (Join-Path $MachineDirs.A 'work/kho')).FullName
    $RepoB = Join-Path $WorkDir 'machine-b/work/kho'
    New-PersonFolder $RepoA (Join-Path $MachineDirs.A 'ngoai')
    $null = New-Item -ItemType Directory -Path (Split-Path -Parent $RepoB)
    $null = Git $WorkDir @('clone', '-q', '--no-hardlinks', $RepoA, $RepoB)
    $FirstCommit = Git $RepoA @('rev-parse', 'HEAD')

    $Port = Get-FreeLoopbackPort
    $Origin = "https://${HostName}:$Port"
    $DataRoot = Join-Path $WorkDir 'hub'
    $HubArgs = @('run', '--profile', 'lan', '--bind', "127.0.0.1:$Port", '--public-origin', $Origin, '--allow-subnet', '127.0.0.0/8',
        '--tls-cert', $files['server.pem'], '--tls-key', $files['server.key'], '--tls-ca', $files['ca.pem'], '--data-root', $DataRoot)
    $run = Invoke-LabHubCommand -Exe $Exe -Arguments @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) -StdIn $Passwords.operator
    if ($run.Code -ne 0) { throw "create-operator exit $($run.Code)" }
    $client = [LabHttp]::Create($ca.RawData, $Port)
    Start-Hub

    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'editora', 'editorb', 'readerr') {
        $r = As $op 'POST' '/api/v1/users' (@{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $ids[$login] = ($r.Body | ConvertFrom-Json).user.id }
    }
    $r = As $op 'POST' '/api/v1/projects' (@{ name = $ProjectName; admin_user_id = $ids.admin1 } | ConvertTo-Json -Compress)
    $Project = ($r.Body | ConvertFrom-Json).project.id
    $admin = Sign-In 'admin1'
    $added = 0
    foreach ($member in @(@('editora', 'editor'), @('editorb', 'editor'), @('readerr', 'reader'))) {
        if ((As $admin 'POST' "/api/v1/projects/$Project/members" (@{ login = $member[0]; role = $member[1] } | ConvertTo-Json -Compress)).Status -eq 201) { $added++ }
    }
    # Synthetic text only: this lab project may be read by Claude Code.
    $opened = (As $admin 'PUT' "/api/v1/projects/$Project/channels" $Cloud).Status
    $a = Sign-In 'editora'; $b = Sign-In 'editorb'; $reader = Sign-In 'readerr'
    Add-Check 'lan Hub over HTTPS on loopback; two editors and a reader; a Git repository on A and a clone of it on B' ($ids.Count -eq 4 -and $added -eq 3 -and $opened -eq 200 -and $FirstCommit.Length -eq 40)

    # ------------------------------------------------- L11-T01 · preview
    Pair 'A' $a $Project 'LaptopA' 'claude_cloud'
    $joined = Bridge 'A' @('connect', '--binding', $Devices.A, '--dir', $RepoA, '--claude', $FakeCmd, '--apply')
    Open-Studio
    Add-Hub
    Open-Tab 'sources'
    $none = Wait-Js (Find 'no-sources')
    Add-Check 'an AI paired and connected in the very same folder made no source: nothing to send, nothing on the Hub' ($joined.Code -eq 0 -and $none -and -not (Js "!!$(Find 'uplink')") -and @(Get-Documents $a).Count -eq 0) "connect exit $($joined.Code)"

    Open-Preview 'docs' $RepoA
    $offered = Get-Choices
    $said = Js "({ nothing: $(Find 'nothing-sent')?.textContent, branch: $(Find 'choose-branch')?.textContent, left: $(Find 'left-out')?.innerText ?? $(Find 'left-out')?.textContent, rules: [...document.querySelectorAll('[data-testid=instructions] summary code')].map(e => e.textContent).join(), locked: $(Find 'choose-confirm').disabled })"
    $leftOut = [int]([regex]::Match("$($said.left)", '^\s*(\d+)').Groups[1].Value)
    $Figures.left_out = $leftOut
    Save-Picture 'preview'
    $narrow = @(Get-NarrowOverflow 'preview-narrow')
    Add-Check 'the preview offers the three plain Markdown files of docs/rag, names what is left out, and says nothing was sent' ((@($offered.rel | Sort-Object) -join '|') -ceq (@($Payment, $Refund, 'docs/rag/UNCHOSEN771.md' | Sort-Object) -join '|') -and $leftOut -eq 20 -and "$($said.nothing)".Contains('Chưa có gì được gửi') -and "$($said.branch)".Contains("main · $($FirstCommit.Substring(0, 8))")) "offered $($offered.Count), left out $leftOut"
    Add-Check 'the repository''s own rules for AI are shown and must be read before going on' ("$($said.rules)".Contains('AGENTS.md') -and $said.locked)
    Set-Choices @($Payment, $Refund)
    Click 'instructions-read'
    Click 'choose-confirm'
    $null = Wait-Js (Find 'send-to')
    $afterChoice = @(Get-Documents $a).Count
    $bindingA = Pair-Folder $a 'A-PC'
    Start-Sleep -Seconds 2
    $afterPair = @(Get-Documents $a).Count
    Add-Check 'looking, choosing and pairing sent nothing' ($afterChoice -eq 0 -and $afterPair -eq 0)
    Click 'send'
    if (-not (Wait-Js (Find 'sources-note'))) { throw "not sent: $(Read-Text 'wizard-problem')" }
    $row = Wait-Row $Payment 'drafted'
    $null = Wait-Row $Refund 'drafted'
    $sent = @(Get-Documents $a)
    Save-Picture 'drafted'
    Add-Check 'after the person''s click the two chosen files are drafts, marked with where they came from; the window tells file, draft and published version apart' ($sent.Count -eq 2 -and @($sent | Where-Object { $_.head }).Count -eq 0 -and @($sent | Where-Object { $_.my_draft.draft.source -ceq 'sync' -and $_.my_draft.draft.git.commit -ceq $FirstCommit -and -not $_.my_draft.draft.git.modified }).Count -eq 2 -and $row.here -ceq 'Đã khớp lần gửi cuối' -and $row.draft -ceq 'Giống bản trên máy' -and $row.published -ceq 'Chưa có') "$($sent.path -join ', ')"

    # ------------------------------- who sees it, and when · one real MCP reader
    Pair 'R' $reader $Project 'LaptopR' 'claude_cloud'
    $RepoR = (New-Item -ItemType Directory -Path (Join-Path $WorkDir 'machine-r/app')).FullName
    $RepoR = ((Bridge 'R' @('connect', '--binding', $Devices.R, '--dir', $RepoR, '--claude', $FakeCmd, '--apply')).Out | ConvertFrom-Json).dir
    $mcp = Open-Mcp 'R' $RepoR
    $early = Invoke-Tool $mcp 'search_knowledge' @{ query = 'ALPHA731' }
    $earlyReader = (As $reader 'POST' "/api/v1/projects/$Project/search" (@{ query = 'ALPHA731' } | ConvertTo-Json -Compress)).Body | ConvertFrom-Json
    # Another editor sees that the name is taken, never the text.
    $mine = (Get-Document $a 'payment.md').my_draft.draft.id
    $toEditor = @(Get-Documents $b)
    $hidden = @($toEditor | Where-Object { $_.head -or $_.my_draft }).Count -eq 0 -and (As $b 'GET' "/api/v1/projects/$Project/drafts/$mine").Status -eq 404 -and -not (Get-PublishedText $b 'payment.md') -and @(Get-Documents $reader).Count -eq 0
    Publish-Draft $a 'payment.md'
    Publish-Draft $a 'quy định/hoàn tiền.md'
    $closed = Invoke-Tool $mcp 'search_knowledge' @{ query = 'ALPHA731' }
    Share-Document 'payment.md'
    $later = Invoke-Tool $mcp 'search_knowledge' @{ query = 'ALPHA731' }
    Press-In 'docs' 'source-check'
    $row = Wait-Row $Payment 'published'
    Add-Check 'nobody else and no AI reads a draft: another editor sees only that the name is taken, a reader sees nothing; once a person published it and the project admin shared it, the AI reads it and the window says so' ($early.Body.status -eq 'no_match' -and $earlyReader.status -eq 'no_match' -and $closed.Body.status -eq 'no_match' -and $hidden -and @($later.Body.hits).Count -ge 1 -and $row.draft -ceq 'Chưa có' -and $row.published -ceq 'Giống bản trên máy') "before: $($early.Body.status)"

    # ------------------------------------------------ L11-T02 · the watcher
    $versions = [System.Collections.Generic.HashSet[string]]::new()
    for ($i = 1; $i -le 100; $i++) {
        $last = $TextPayment.Replace('24 giờ', "$i phút")
        Write-File $RepoA $Payment $last
        if ($i % 10 -eq 0) { $draft = Get-Field (Get-Document $a 'payment.md') 'my_draft'; if ($draft) { $null = $versions.Add($draft.draft.sha256) } }
        Start-Sleep -Milliseconds 20
    }
    $lastSave = [System.Diagnostics.Stopwatch]::StartNew()
    if (-not (Wait-Until { $draft = Get-Field (Get-Document $a 'payment.md') 'my_draft'; if ($draft) { $null = $versions.Add($draft.draft.sha256) }; $now = Get-Draft $a 'payment.md'; $now -and $now.content -ceq $last } 20)) { throw 'the last save never arrived' }
    $Figures.seconds_after_last_save = [Math]::Round($lastSave.Elapsed.TotalSeconds, 1)
    $Figures.versions_of_100_saves = $versions.Count
    Add-Check 'a hundred saves arrive as the last text in at most three versions, and the published version stays what the person published' ($versions.Count -le 3 -and (Get-PublishedText $reader 'payment.md') -ceq $TextPayment) "$($versions.Count) version(s), $($Figures.seconds_after_last_save) s after the last save"

    Stop-LabHub $hub
    $away = $TextPayment.Replace('24 giờ', '36 giờ')
    Write-File $RepoA $Payment $away
    Wait-Phase 'docs' 'Thay đổi được giữ trên máy'
    Save-Picture 'away'
    Start-Hub
    $back = [System.Diagnostics.Stopwatch]::StartNew()
    Wait-Draft $a 'payment.md' $away 40
    $Figures.seconds_after_hub_back = [Math]::Round($back.Elapsed.TotalSeconds, 1)
    $kept = (Row $Payment).state
    Add-Check 'a change made while the Hub was away is announced as waiting here and arrives by itself once the Hub is back' ($kept -in 'drafted', 'waiting' -and (Get-PublishedText $reader 'payment.md') -ceq $TextPayment) "$($Figures.seconds_after_hub_back) s after the Hub was ready"

    # ------------------------------------------------- L11-T03 · source code
    Open-Preview 'code' $RepoA
    $codeOffered = Get-Choices
    $graph = Read-Text 'graph-state'
    Save-Picture 'preview-code'
    Add-Check 'for code nothing is chosen beforehand and only TypeScript and JavaScript is offered; without a CodeGraph index none is made' ((@($codeOffered.rel | Sort-Object) -join '|') -ceq 'src/payments.ts|src/refunds.ts|src/UNCHOSEN772.ts' -and @($codeOffered | Where-Object { $_.on }).Count -eq 0 -and "$graph".Length -gt 0 -and -not (Test-Path -LiteralPath (Join-Path $RepoA '.codegraph'))) "$graph"
    Set-Choices @('src/payments.ts', 'src/refunds.ts')
    Click 'instructions-read'
    Click 'choose-confirm'
    Click 'send'
    $null = Wait-Row 'src/refunds.ts' 'drafted'
    $null = Wait-Row 'src/payments.ts' 'drafted'
    Publish-Draft $a 'code/kho/src/payments.ts'
    Publish-Draft $a 'code/kho/src/refunds.ts'
    Share-Document 'code/kho/src/payments.ts'
    Share-Document 'code/kho/src/refunds.ts'
    function Read-Symbol {
        $found = Invoke-Tool $mcp 'search_knowledge' @{ query = 'RefundService.close' }
        $hit = @($found.Body.hits)[0]
        $opened = Invoke-Tool $mcp 'get_chunk' @{ snapshot = $found.Body.snapshot; chunk_id = $hit.chunk_id }
        [pscustomobject]@{ Hit = $hit; Text = "$($opened.Body.text)"; Paths = @($found.Body.hits | Where-Object { $_.section_path -like '* > close' } | ForEach-Object { $_.path } | Sort-Object -Unique) }
    }
    $symbol = Read-Symbol
    Add-Check 'two methods named close in two files: over MCP the AI gets the right file, class, lines and the Git commit it was sent from' ($symbol.Hit.path -ceq 'code/kho/src/refunds.ts' -and $symbol.Hit.section_path -ceq 'RefundService > close' -and $symbol.Hit.locator.line_start -eq 2 -and $symbol.Hit.locator.line_end -eq 5 -and $symbol.Hit.git.commit -ceq $FirstCommit -and $symbol.Text.Contains('queue.drain') -and -not $symbol.Text.Contains('closePayments') -and $symbol.Paths.Count -eq 2) "$($symbol.Hit.path) lines $($symbol.Hit.locator.line_start)-$($symbol.Hit.locator.line_end)"

    # ------------------------------------------------------ another branch
    $null = Git $RepoA @('commit', '-q', '-m', 'two', '--', $Payment)
    $SecondCommit = Git $RepoA @('rev-parse', 'HEAD')
    $marked = Wait-Until { $draft = Get-Draft $a 'payment.md'; $draft -and $draft.draft.git.commit -ceq $SecondCommit -and -not $draft.draft.git.modified }
    $null = Git $RepoA @('switch', '-q', '-c', 'thu-nghiem')
    Write-File $RepoA $Payment "# MARKER-BRANCHTEXT`n"
    Write-File $RepoA 'src/refunds.ts' $CodeRefund.Replace('queue.drain(day)', "'MARKER-BRANCHCODE'")
    $null = Git $RepoA @('commit', '-q', '-m', 'MARKER-BRANCHCOMMIT', '--', $Payment, 'src/refunds.ts')
    Wait-Phase 'docs' 'nhánh Git khác'
    Wait-Phase 'code' 'nhánh Git khác'
    foreach ($kind in 'docs', 'code') { Press-In $kind 'source-check' }
    Start-Sleep -Seconds 3
    Save-Picture 'other-branch'
    $held = "$(Phase 'docs')".Contains('chỉ gửi từ nhánh main') -and "$(Phase 'code')".Contains('chỉ gửi từ nhánh main')
    $during = Read-Symbol
    $draftHeld = (Get-Draft $a 'payment.md').content -ceq $away
    $null = Git $RepoA @('switch', '-q', 'main')
    Wait-Phase 'docs' 'Đang theo dõi thay đổi'
    Wait-Phase 'code' 'Đang theo dõi thay đổi'
    Add-Check 'a commit marks the draft; on another branch both folders stop and say so, the AI keeps the published text and commit, and main goes on by itself' ($marked -and $held -and $draftHeld -and $during.Hit.git.commit -ceq $FirstCommit -and $during.Text.Contains('queue.drain') -and (Get-Draft $a 'payment.md').content -ceq $away)

    # ------------------------------------------------------ a renamed file
    $count = @(Get-Documents $a).Count
    Move-Item -LiteralPath (Join-Path $RepoA $Refund) -Destination (Join-Path $RepoA $RefundNew)
    $row = Wait-Row $Refund 'missing'
    $null = Wait-Until { "$(Read-Text 'new-files')".Contains('hoàn trả.md') }
    $newText = Read-Text 'new-files'
    Save-Picture 'renamed'
    Add-Check 'a renamed file only suggests what to do: the Hub keeps the published document, gets no new one, and the new name waits for the person' ($row.text.Contains('hãy nhờ quản trị project thu hồi') -and "$newText".Contains('có vẻ đổi tên từ') -and @(Get-Documents $a).Count -eq $count -and (Get-PublishedText $reader 'quy định/hoàn tiền.md') -ceq $TextRefund)
    Publish-Draft $a 'payment.md'
    Press-In 'docs' 'source-check'
    $null = Wait-Row $Payment 'published'
    Close-Studio

    # -------------------------------------------- machine B, another person
    Use-Machine 'B'
    $null = Git $RepoB @('pull', '-q', '--ff-only', $RepoA, 'main')
    Open-Studio
    Add-Hub
    Open-Preview 'docs' $RepoB
    Set-Choices @($Payment)
    Click 'instructions-read'
    Click 'choose-confirm'
    $null = Wait-Js (Find 'send-to')
    $null = Pair-Folder $b 'B-PC'
    Click 'send'
    $same = Wait-Row $Payment 'published'
    $textB = $TextPayment.Replace('24 giờ', '48 giờ')
    Write-File $RepoB $Payment $textB
    $null = Wait-Row $Payment 'drafted'
    Publish-Draft $b 'payment.md'
    Press-In 'docs' 'source-check'
    $null = Wait-Row $Payment 'published'
    Close-Studio
    Add-Check 'machine B starts from the same file without sending it again, then sends and publishes its own change' ($same.published -ceq 'Giống bản trên máy' -and (Get-PublishedText $reader 'payment.md') -ceq $textB)

    # -------------- back on A: a change made with the app closed, now behind B
    $textA = $TextPayment.Replace('24 giờ', '72 giờ')
    Write-File $RepoA $Payment $textA
    Use-Machine 'A'
    Open-Studio
    Open-Tab 'sources'
    $row = Wait-Row $Payment 'conflict'
    Save-Picture 'conflict'
    $narrow += Get-NarrowOverflow 'conflict-narrow'
    $untouched = (Get-PublishedText $reader 'payment.md') -ceq $textB -and -not (Get-Draft $a 'payment.md')
    Add-Check 'a change made while the app was closed is found; as B published in between, A sends nothing and asks, and B''s text stands' ($untouched -and $row.here -ceq 'Có thay đổi chưa gửi' -and $row.published -ceq 'Khác bản trên máy') "$($row.text.Split("`n")[0])"
    $null = Js "[...document.querySelectorAll('[data-testid=source-file]')].find(e => e.dataset.state === 'conflict').querySelector('button').click()"
    $row = Wait-Row $Payment 'drafted'
    Add-Check 'when the person decides, A''s text becomes a draft next to B''s published version' ((Get-Draft $a 'payment.md').content -ceq $textA -and (Get-PublishedText $reader 'payment.md') -ceq $textB -and $row.draft -ceq 'Giống bản trên máy' -and $row.published -ceq 'Khác bản trên máy')

    Add-Check 'the preview and the state of the files fit the smallest window at 150% scale' (($narrow -join ',') -eq '0,0') "off the side: $($narrow -join ', ')"

    # ------------------------------------------- rights are asked every time
    $before = Read-Symbol
    $removed = As $admin 'DELETE' "/api/v1/projects/$Project/members/$($ids.readerr)"
    $after = Invoke-Tool $mcp 'search_knowledge' @{ query = 'RefundService.close' }
    Add-Check 'a reader who lost the project after the upload gets nothing at the next call of the same session' ($before.Text.Contains('queue.drain') -and $removed.Status -in 200, 204 -and $after.IsError -and -not "$($after.Body | ConvertTo-Json -Depth 20)".Contains('refunds.ts')) "$($after.Code)"

    # ---------------------------------------- an ended connection stays ended
    Stop-LabHub $hub
    Write-File $RepoA $Payment "# MARKER-ENDEDONE`n"
    Click 'disconnect'
    Click 'disconnect-confirm'
    $stopped = Wait-Js (Find 'uplink-stopped')
    Save-Picture 'ended'
    Close-Studio
    Start-Hub
    $stillActive = Get-BindingStatus $a $bindingA
    Open-Studio
    Open-Tab 'sources'
    Write-File $RepoA $Payment "# MARKER-ENDEDTWO`n"
    Write-File $RepoA 'src/refunds.ts' "// MARKER-ENDEDTHREE`n"
    $told = Wait-Until { (Get-BindingStatus $a $bindingA) -like 'revoked/*' } 40
    $forgotten = Wait-Js (Find 'no-sources')
    Start-Sleep -Seconds 4
    Add-Check 'a connection ended while the Hub was away sends nothing after both are back: the Hub is told, the draft stays as it was, the credential is gone from A' ($stopped -and $stillActive -like 'active/*' -and $told -and $forgotten -and (Get-Draft $a 'payment.md').content -ceq $textA -and @(Get-ChildItem -LiteralPath $Homes['A-sync'] -Recurse -Force -File -Filter '*.dpapi').Count -eq 0)
    Close-Studio
    $documents = @(Get-Documents $admin)
    Add-Check 'only the four chosen files ever became documents' ((@($documents.path | Sort-Object) -join '|') -ceq (@('payment.md', 'quy định/hoàn tiền.md', 'code/kho/src/payments.ts', 'code/kho/src/refunds.ts' | Sort-Object) -join '|')) "$($documents.Count) documents"
    $null = Close-Mcp $mcp
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -RepoRoot $RepoRoot)
    if ($script:View) { try { Save-Picture 'failure' } catch { } }
}
finally {
    if ($script:View) { $script:View.Socket.Dispose() }
    foreach ($process in $script:Studios) { if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() } }
    foreach ($session in @($Sessions)) { if (-not $session.Process.HasExited) { $session.Process.Kill() } }
    if ($hub) { Stop-LabHub $hub }
}

try {
    # Latin-1 maps every byte to one character, so any text stays findable.
    $latin = [System.Text.Encoding]::Latin1
    function Find-In([object[]]$Files, [string[]]$Needles) {
        $forms = foreach ($needle in $Needles) {
            [pscustomobject]@{ Needle = $needle; Utf8 = $latin.GetString([System.Text.Encoding]::UTF8.GetBytes($needle)); Utf16 = $latin.GetString([System.Text.Encoding]::Unicode.GetBytes($needle)) }
        }
        foreach ($file in $Files) {
            $text = [System.IO.File]::ReadAllText($file.FullName, $latin)
            foreach ($form in $forms) { if ($text.Contains($form.Utf8, 'OrdinalIgnoreCase') -or $text.Contains($form.Utf16, 'OrdinalIgnoreCase')) { "$($form.Needle) in $($file.Name)" } }
        }
    }
    $onHub = @(Get-ChildItem -LiteralPath $DataRoot -Recurse -Force -File) + @($logs | ForEach-Object { Get-Item -LiteralPath $_ })
    $wal = @($onHub | Where-Object { $_.Name -like '*-wal' -and $_.Length -gt 0 }).Count
    $inHub = @(Find-In $onHub @('MARKER', 'UNCHOSEN77', 'hoàn trả', 'lương.md', $RepoA, $RepoB))
    $known = @(Find-In $onHub @('ALPHA731', 'queue.drain'))
    Add-Check 'no excluded, unchosen, other-branch or later text, no such file name and no folder of the person is in any file or log of the Hub, its write-ahead log included' ($known.Count -ge 2 -and $wal -ge 1 -and $inHub.Count -eq 0) "$($onHub.Count) files searched; $($inHub -join ', ')"
    $hubLogs = @($logs | ForEach-Object { Get-Item -LiteralPath $_ })
    $needles = @($Secrets | Where-Object { $_ } | Select-Object -Unique)
    $inLogs = @(Find-In $hubLogs ($needles + @('ALPHA731', 'BRAVO942', 'queue.drain')))
    Add-Check 'no password, session token, pairing code, device token or document text in the Hub log' ($needles.Count -ge 15 -and $inLogs.Count -eq 0)
    $onMachines = @(Get-ChildItem -LiteralPath @($MachineDirs.Values | ForEach-Object { Join-Path $_ 'desktop'; Join-Path $_ 'bridge' } | Where-Object { Test-Path -LiteralPath $_ }) -Recurse -Force -File)
    $tokens = @($needles | Where-Object { $Passwords.Values -notcontains $_ })
    $inMachines = @(Find-In $onMachines ($tokens + @('rgu_', 'ALPHA731', 'queue.drain', 'MARKER')))
    $own = @($onMachines | Where-Object { $_.FullName -notmatch '[\\/]webview[\\/]' })
    $Figures.own_files_on_machines = $own.Count
    $Figures.own_bytes_on_machines = Get-Bytes $own
    Add-Check 'the machines keep no plain credential or code and no text of any file, only names and fingerprints' ($own.Count -ge 4 -and $inMachines.Count -eq 0 -and $Figures.own_bytes_on_machines -lt 65536) "$($own.Count) own files, $($Figures.own_bytes_on_machines) bytes; $($inMachines -join ', ')"
    if (Test-Path -LiteralPath $RepoA) {
        $added = @(Git $RepoA @('status', '--porcelain', '-uall') -split "`n" | Where-Object { $_ -match 'codegraph|rag-studio|\.rag' })
        Add-Check 'the app wrote nothing into the person''s folders' ($added.Count -eq 0 -and -not (Test-Path -LiteralPath (Join-Path $RepoA '.codegraph')))
    }
}
catch { Add-Check 'scan completed' $false (Get-SanitizedText -Text "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -RepoRoot $RepoRoot) }
finally {
    # The web view lets go of its folder a moment after it ends. The junction
    # is removed first, as a link.
    foreach ($dir in $MachineDirs.Values) { $link = Join-Path $dir 'work/kho/docs/rag/linked'; if (Test-Path -LiteralPath $link) { [System.IO.Directory]::Delete($link) } }
    $null = Wait-Until { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue; -not (Test-Path -LiteralPath $WorkDir) } 10
}

$Figures.seconds = [int]$Clock.Elapsed.TotalSeconds
$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check    = 'smoke-sync'
    profile  = $Profile
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    figures  = $Figures
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'loopback lab on one machine: lan Hub with a lab CA in a temporary folder, no certificate store, no firewall change; the real rag-studio.exe (debug build) once with the folders of machine A and once with those of machine B, never both at the same time; a Git repository and accounts made for the check; a FAKE claude.cmd. The Hub has no embedding model here. Not two machines, not Claude Code itself, not the CodeGraph command.'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-sync {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
if ($result -ne 'PASS') { exit 1 }
exit 0
