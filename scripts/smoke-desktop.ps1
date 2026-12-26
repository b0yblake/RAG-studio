#Requires -Version 7.2
<#
.SYNOPSIS
L10 end-to-end check: the real rag-studio.exe on "machine A" next to a
"machine B" without it, against the real rag-hub.exe over lab HTTPS.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-desktop.ps1 -Profile lab

Runs the real rag-hub.exe (lan profile, loopback only, lab CA made in a
temporary folder, nothing installed in a certificate store, firewall not
touched) and the real rag-studio.exe, rag-bridge.exe and rag-mcp.exe with
throw-away folders. The window is driven through WebView2's DevTools
protocol on loopback, with key events for one whole connection. A FAKE
claude.cmd stands in for the Claude Code CLI and the browser is replaced by
a log file (debug builds only).

- the window runs only the files built into the program: no Hub page, no
  request of its own to the Hub, no Tauri command outside its list;
- a Hub is trusted only with the CA that signed its certificate;
- two folders called "app" on A reach two projects of the same name, each
  its own; B reaches the first project without any desktop app;
- the window works from the keyboard and at 150% scale;
- closing to the tray, a second start and leaving the app; the Hub and
  every open MCP session go on, and a version published afterwards arrives;
- machine A keeps no document text, vector, model or plain credential;
- roles and channels of the projects are the same before and after.

A window of RAG Studio appears on the screen for a short time. This is a
loopback lab check on one machine: not two machines, not a run of Claude
Code itself, not a person's check of the tray icon, the native folder
picker or a monitor set to 150%.

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L10-smoke/<run>/result.json (filtered paths).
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

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("smoke-desktop: $Message")
    exit 2
}

if (-not $IsWindows) { Exit-Usage 'this smoke needs Windows (WebView2, DPAPI)' }
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
if (Get-Process -Name 'rag-studio' -ErrorAction SilentlyContinue) { Exit-Usage 'RAG Studio is already running; leave it first (the app runs once per person)' }
$DistIndex = Join-Path $RepoRoot 'apps/desktop/dist/index.html'
if (-not (Test-Path -LiteralPath $DistIndex) -or (Get-Content -LiteralPath $DistIndex -Raw).Contains('ui-not-built')) { Exit-Usage 'the UI is not built: npm.cmd --prefix apps/desktop run build' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L10-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null
Add-Type -AssemblyName System.Security.Cryptography.ProtectedData
# The app's real window. Its helper windows also count as visible to Windows,
# so Process.MainWindowHandle would keep finding one of them.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class StudioWindow {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
    static IntPtr Find(int process) {
        IntPtr window = IntPtr.Zero;
        while ((window = FindWindowEx(IntPtr.Zero, window, "Tauri Window", "RAG Studio")) != IntPtr.Zero) {
            uint pid; GetWindowThreadProcessId(window, out pid);
            if (pid == process) return window;
        }
        return IntPtr.Zero;
    }
    public static string State(int process) {
        IntPtr window = Find(process);
        return window == IntPtr.Zero ? "none" : IsWindowVisible(window) ? "shown" : "hidden";
    }
    // What the X button and Alt+F4 send.
    public static bool Close(int process) { return PostMessage(Find(process), 0x0010, IntPtr.Zero, IntPtr.Zero); }
}
'@

$HostName = '127.0.0.1'
$ProjectName = 'Thanh toán'
$Text24 = "# Đối soát`n`n## Nội bộ`nALPHA731 được xử lý sau 24 giờ.`n"
$Text48 = $Text24.Replace('24 giờ', '48 giờ')
$TextMore = "# Hạn mức`n`n## Mức`nDELTA208 có hạn mức 5 triệu đồng.`n"
$TextP2 = "# Đối soát`n`n## Liên ngân hàng`nBRAVO942 được xử lý sau 10 phút.`n"
$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'desktop smoke passphrase no 01'
    admin1   = 'desktop smoke passphrase no 02'
    admin2   = 'desktop smoke passphrase no 03'
    readera  = 'desktop smoke passphrase no 04'
    readerb  = 'desktop smoke passphrase no 05'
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

# A property that may be absent (Set-StrictMode refuses a missing one).
function Get-Field($Object, [string]$Name) {
    if ($null -eq $Object) { return $null }
    $property = $Object.PSObject.Properties[$Name]
    if ($property) { $property.Value } else { $null }
}

function Get-Bytes([object[]]$Files) { $sum = [long]0; foreach ($file in $Files) { $sum += $file.Length }; $sum }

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
$McpExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-mcp.exe'))
$StudioExe = [System.IO.Path]::GetFullPath((Join-Path $metadata.target_directory 'debug/rag-studio.exe'))
foreach ($binary in $Exe, $BridgeExe, $McpExe, $StudioExe) {
    if (-not (Test-Path -LiteralPath $binary)) { Exit-Usage "$([System.IO.Path]::GetFileName($binary)) not found after build" }
}

# ------------------------------------------------------- fake Claude Code CLI
# Lab stand-in for `claude mcp get|add|remove`: local-scope entries per
# folder in state.json (the real CLI keeps them in ~/.claude.json), every
# call (argument array and working folder) in calls.jsonl.
$FakeScript = @'
$ErrorActionPreference = 'Stop'
$statePath = Join-Path $PSScriptRoot 'state.json'
$cwd = [System.IO.Directory]::GetCurrentDirectory()
$logged = [ordered]@{ args = @($args); cwd = $cwd } | ConvertTo-Json -Compress -Depth 4
[System.IO.File]::AppendAllText((Join-Path $PSScriptRoot 'calls.jsonl'), $logged + "`n")
$state = if (Test-Path -LiteralPath $statePath) { Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json -AsHashtable } else { $null }
if ($null -eq $state) { $state = @{} }
function Save-State { $state | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $statePath -Encoding utf8 }
function Get-Key([string]$Name) { $cwd.ToLowerInvariant() + '|' + $Name }
$a = @($args)
if ($a.Count -eq 3 -and $a[0] -ceq 'mcp' -and $a[1] -ceq 'get') {
    $key = Get-Key $a[2]
    if (-not $state.ContainsKey($key)) { [Console]::Error.WriteLine("No MCP server found with name: $($a[2])"); exit 1 }
    $entry = $state[$key]
    [Console]::Out.Write("$($a[2]):`n  Scope: Local config (private to you in this project)`n  Status: Connected`n  Type: stdio`n  Command: $($entry.command)`n  Args: $(@($entry.args) -join ' ')`n  Environment:`n`nTo remove this server, run: claude mcp remove `"$($a[2])`" -s local`n")
    exit 0
}
if ($a.Count -ge 9 -and $a[0] -ceq 'mcp' -and $a[1] -ceq 'add' -and $a[2] -ceq '--scope' -and $a[3] -ceq 'local' -and $a[4] -ceq '--transport' -and $a[5] -ceq 'stdio' -and $a[7] -ceq '--') {
    $key = Get-Key $a[6]
    if ($state.ContainsKey($key)) { [Console]::Error.WriteLine("MCP server $($a[6]) already exists in local config"); exit 1 }
    $state[$key] = [ordered]@{ command = $a[8]; args = @($a | Select-Object -Skip 9) }
    Save-State
    [Console]::Out.WriteLine("Added stdio MCP server $($a[6]) to local config")
    exit 0
}
if ($a.Count -eq 5 -and $a[0] -ceq 'mcp' -and $a[1] -ceq 'remove' -and $a[2] -ceq '--scope' -and $a[3] -ceq 'local') {
    $key = Get-Key $a[4]
    if (-not $state.ContainsKey($key)) { [Console]::Error.WriteLine("No local-scoped MCP server found with name: $($a[4])"); exit 1 }
    $state.Remove($key)
    Save-State
    [Console]::Out.WriteLine("Removed MCP server $($a[4]) from local config")
    exit 0
}
[Console]::Error.WriteLine('fake claude: unexpected arguments')
exit 2
'@


# ------------------------------------------------------------- the window
function Start-Studio([string]$BrowserArgs = '') {
    # The app as a person starts it, with throw-away folders, the fake CLI
    # first on PATH and WebView2's DevTools port open on loopback.
    $info = [System.Diagnostics.ProcessStartInfo]::new($StudioExe)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $WorkDir
    $info.Environment['RAG_DESKTOP_HOME'] = $DesktopHome
    $info.Environment['RAG_BRIDGE_HOME'] = $Homes['A']
    $info.Environment['RAG_DESKTOP_TEST_OPEN_LOG'] = $OpenLog
    $info.Environment['RAG_DESKTOP_TEST_BACKGROUND'] = '1'
    $info.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = "--remote-debugging-port=0 $BrowserArgs".Trim()
    $info.Environment['PATH'] = "$FakeDir;$($info.Environment['PATH'])"
    $process = [System.Diagnostics.Process]::Start($info)
    $script:Studios.Add($process)
    $process
}
function Connect-Studio($Process, [int]$TimeoutSec = 30) {
    $portFile = Join-Path $DesktopHome 'webview/EBWebView/DevToolsActivePort'
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        if ($Process.HasExited) { throw "rag-studio ended with code $($Process.ExitCode)" }
        $port = Get-Content -LiteralPath $portFile -ErrorAction SilentlyContinue | Select-Object -First 1
        $page = if ($port) {
            try { (Invoke-RestMethod -Uri "http://127.0.0.1:$port/json/list" -TimeoutSec 3) | Where-Object { $_.type -eq 'page' } | Select-Object -First 1 } catch { $null }
        }
        if ($page) {
            $view = [pscustomobject]@{ Socket = [System.Net.WebSockets.ClientWebSocket]::new(); Id = 1 }
            $null = $view.Socket.ConnectAsync([Uri]$page.webSocketDebuggerUrl, [System.Threading.CancellationToken]::None).GetAwaiter().GetResult()
            # The page acts as if its window had the keyboard, without taking it.
            $null = Invoke-EdgeCdp $view 'Emulation.setFocusEmulationEnabled' @{ enabled = $true }
            if (-not (Wait-EdgeCondition $view "document.querySelector('[role=tab]') && !document.querySelector('[role=tabpanel] > [role=status]')")) { throw 'the window shows no tabs' }
            return $view
        }
        Start-Sleep -Milliseconds 150
    }
    throw 'the window did not open'
}
function Js([string]$Expression) { Invoke-EdgeEval $script:View $Expression }
function JsAsync([string]$Expression) {
    Get-CdpEvalValue (Invoke-EdgeCdp $script:View 'Runtime.evaluate' @{ expression = $Expression; returnByValue = $true; awaitPromise = $true } -TimeoutSec 20)
}
function Wait-Js([string]$Expression, [int]$TimeoutSec = 15) { Wait-EdgeCondition $script:View $Expression -TimeoutSec $TimeoutSec }
function Quote([string]$Text) { ConvertTo-Json -InputObject $Text -Compress }
function Find([string]$Id) { "document.querySelector('[data-testid=$Id]')" }
function Read-Text([string]$Id) { Js "$(Find $Id)?.textContent ?? null" }
function Press([string]$Key, [switch]$Shift) {
    $codes = @{ Tab = 9; Enter = 13; ' ' = 32; ArrowLeft = 37; ArrowRight = 39; ArrowDown = 40 }
    $down = @{ type = 'rawKeyDown'; key = $Key; code = $(if ($Key -eq ' ') { 'Space' } else { $Key }); windowsVirtualKeyCode = $codes[$Key]; modifiers = $(if ($Shift) { 8 } else { 0 }) }
    if ($Key -in 'Enter', ' ') { $down.type = 'keyDown'; $down.text = $(if ($Key -eq 'Enter') { "`r" } else { ' ' }) }
    $null = Invoke-EdgeCdp $script:View 'Input.dispatchKeyEvent' $down
    $null = Invoke-EdgeCdp $script:View 'Input.dispatchKeyEvent' @{ type = 'keyUp'; key = $Key; code = $down.code; windowsVirtualKeyCode = $codes[$Key] }
}
function Type-Text([string]$Text) { $null = Invoke-EdgeCdp $script:View 'Input.insertText' @{ text = $Text } }
$script:FocusHidden = [System.Collections.Generic.List[string]]::new()
function Tab-To([string]$Id) {
    # Reaches a control with the Tab key alone; notes any stop without a
    # visible focus mark.
    for ($i = 0; $i -lt 60; $i++) {
        $stop = Js "(() => { const e = document.activeElement; const s = getComputedStyle(e); return { id: e.dataset.testid ?? e.id ?? '', tag: e.tagName, mark: e === document.body || e.tagName === 'H2' || (s.outlineStyle !== 'none' && parseFloat(s.outlineWidth) > 0) }; })()"
        if ($stop -and -not $stop.mark) { $script:FocusHidden.Add("$($stop.tag)#$($stop.id)") }
        if ($stop -and $stop.id -ceq $Id) { return }
        Press 'Tab'
    }
    throw "the Tab key never reaches $Id"
}
function Click([string]$Id) {
    if (-not (Wait-Js "$(Find $Id) && !$(Find $Id).disabled")) { throw "$Id is not there or disabled" }
    $null = Js "$(Find $Id).click()"
}
function Fill([string]$Id, [string]$Text) {
    if (-not (Wait-Js (Find $Id))) { throw "$Id is not there" }
    $null = Js "(() => { const e = $(Find $Id); e.focus(); e.select(); })()"
    Type-Text $Text
}
function Open-Tab([string]$Id) { $null = Js "document.getElementById('tab-$Id').click()" }
function Save-Picture([string]$Name) {
    $shot = Invoke-EdgeCdp $script:View 'Page.captureScreenshot' @{ format = 'png' }
    [System.IO.File]::WriteAllBytes((Join-Path $RunDir "$Name.png"), [Convert]::FromBase64String($shot.result.data))
}
function Wait-Until([scriptblock]$Look, [int]$TimeoutSec = 15) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    do { if (& $Look) { return $true }; Start-Sleep -Milliseconds 100 } while ((Get-Date) -lt $deadline)
    $false
}

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-desktop-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$WorkDir = (Get-Item -LiteralPath $WorkDir).FullName
$hub = $null
$held = $null
$trap = $null
$script:View = $null
$script:Studios = [System.Collections.Generic.List[object]]::new()
$Sessions = [System.Collections.Generic.List[object]]::new()
$logs = [System.Collections.Generic.List[string]]::new()
$processOutput = [System.Collections.Generic.List[string]]::new()
$Homes = [ordered]@{ A = (Join-Path $WorkDir 'machine-a/bridge') }
$DesktopHome = Join-Path $WorkDir 'machine-a/desktop'
$OpenLog = Join-Path $WorkDir 'opened.txt'
$Figures = [ordered]@{}
try {
    Write-Host "smoke-desktop -Profile $Profile · run $RunId"
    $ca = New-LabCa 'RAG Studio desktop smoke CA'
    $otherCa = New-LabCa 'RAG Studio desktop smoke untrusted CA'
    $leaf = New-LabLeaf $ca $HostName
    $files = @{}
    foreach ($item in @(@('ca.pem', $ca.ExportCertificatePem()), @('other-ca.pem', $otherCa.ExportCertificatePem()), @('server.pem', $leaf.CertPem), @('server.key', $leaf.KeyPem))) {
        $path = Join-Path $WorkDir $item[0]
        Set-Content -LiteralPath $path -Value $item[1] -Encoding ascii -NoNewline
        $files[$item[0]] = $path
    }
    $FakeDir = Join-Path $WorkDir 'fake-claude'
    New-Item -ItemType Directory -Path $FakeDir | Out-Null
    $FakeCmd = Join-Path $FakeDir 'claude.cmd'
    Set-Content -LiteralPath (Join-Path $FakeDir 'fake-claude.ps1') -Value $FakeScript -Encoding utf8
    $pwshExe = (Get-Process -Id $PID).Path
    Set-Content -LiteralPath $FakeCmd -Value "@`"$pwshExe`" -NoProfile -NonInteractive -File `"%~dp0fake-claude.ps1`" %*" -Encoding ascii
    $StatePath = Join-Path $FakeDir 'state.json'
    # Three clones, all called "app"; a file inside one is held open by
    # another program and must never be needed.
    $Repos = [ordered]@{}
    foreach ($name in 'machine-a/work/app', 'machine-a/home/app', 'machine-b/work/app') {
        $Repos[$name] = (New-Item -ItemType Directory -Force -Path (Join-Path $WorkDir $name)).FullName
        Set-Content -LiteralPath (Join-Path $Repos[$name] 'notes.txt') -Value 'LOCALONLY-617' -Encoding ascii
    }
    $held = [System.IO.File]::Open((Join-Path $Repos['machine-a/work/app'] 'notes.txt'), 'Open', 'Read', 'None')

    $Port = Get-FreeLoopbackPort
    $Origin = "https://${HostName}:$Port"
    $DataRoot = Join-Path $WorkDir 'hub'
    $HubArgs = @('run', '--profile', 'lan', '--bind', "127.0.0.1:$Port", '--public-origin', $Origin, '--allow-subnet', '127.0.0.0/8',
        '--tls-cert', $files['server.pem'], '--tls-key', $files['server.key'], '--tls-ca', $files['ca.pem'], '--data-root', $DataRoot)
    $run = Invoke-LabHubCommand -Exe $Exe -Arguments @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) -StdIn $Passwords.operator
    if ($run.Code -ne 0) { throw "create-operator exit $($run.Code)" }
    $client = [LabHttp]::Create($ca.RawData, $Port)
    function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}) {
        $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
        foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
        [LabHttp]::Send($client, $Method, "$Origin$Path", $Body, $dict)
    }
    $out = Join-Path $WorkDir 'hub.stdout.log'; $err = Join-Path $WorkDir 'hub.stderr.log'
    $logs.Add($out); $logs.Add($err)
    $hub = Start-LabHub -Exe $Exe -Arguments $HubArgs -StdoutLog $out -StderrLog $err
    if (-not (Wait-Until { (Send 'GET' '/readyz').Status -eq 200 } 30)) { throw 'the Hub did not become ready' }

    # ---------------------------------------------------------- REST setup
    function Sign-In([string]$Login) {
        $body = @{ login = $Login; password = $Passwords[$Login] } | ConvertTo-Json -Compress
        $reply = Send 'POST' '/api/v1/auth/login' $body @{ Origin = $Origin }
        $cookie = $reply.SetCookies | Where-Object { $_ -like '__Host-rag_session=*' } | Select-Object -First 1
        $token = if ($cookie) { ($cookie -split ';')[0].Substring('__Host-rag_session='.Length) } else { $null }
        $csrf = if ($reply.Status -eq 200) { ($reply.Body | ConvertFrom-Json).csrf_token } else { $null }
        if ($token) { $Secrets.Add($token) }
        if ($csrf) { $Secrets.Add($csrf) }
        if (-not $token) { throw "REST sign-in failed for $Login (status $($reply.Status))" }
        [pscustomobject]@{ Token = $token; Csrf = $csrf }
    }
    function As($Session, [string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Extra = @{}) {
        $headers = @{ Cookie = "__Host-rag_session=$($Session.Token)" }
        if ($Method -ne 'GET') { $headers.Origin = $Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
        foreach ($key in $Extra.Keys) { $headers[$key] = $Extra[$key] }
        Send $Method $Path $Body $headers
    }
    function Wait-Job($Session, [string]$Project, [string]$JobId) {
        $deadline = (Get-Date).AddSeconds(20)
        do {
            $job = ((As $Session 'GET' "/api/v1/projects/$Project/jobs/$JobId").Body | ConvertFrom-Json).job
            if ($job.state -notin 'queued', 'indexing', 'validating') { return $job }
            Start-Sleep -Milliseconds 50
        } while ((Get-Date) -lt $deadline)
        throw "job $JobId still pending"
    }
    function Publish-Rest($Session, [string]$Project, [string]$DocId, [string]$DraftId) {
        $meta = As $Session 'GET' "/api/v1/projects/$Project/documents/$DocId"
        $base = ($meta.Body | ConvertFrom-Json).document.head
        $baseId = if ($base) { $base.revision_id } else { $null }
        $body = @{ draft_id = $DraftId; base_revision_id = $baseId } | ConvertTo-Json -Compress
        $key = 'smoke-desktop-' + [guid]::NewGuid().ToString('N')
        $reply = As $Session 'POST' "/api/v1/projects/$Project/documents/$DocId/publish" $body @{ 'If-Match' = $meta.Headers['ETag']; 'Idempotency-Key' = $key }
        if ($reply.Status -ne 202) { throw "publish refused: $($reply.Status)" }
        Wait-Job $Session $Project ($reply.Body | ConvertFrom-Json).job.id
    }
    function New-Published($Session, [string]$Project, [string]$Path, [string]$Text) {
        $reply = As $Session 'POST' "/api/v1/projects/$Project/documents" (@{ path = $Path; content = $Text } | ConvertTo-Json -Compress)
        if ($reply.Status -ne 201) { throw "create document: $($reply.Status)" }
        $created = $reply.Body | ConvertFrom-Json
        $job = Publish-Rest $Session $Project $created.document.id $created.draft.id
        [pscustomobject]@{ Id = $created.document.id; Job = $job }
    }

    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'admin2', 'readera', 'readerb') {
        $r = As $op 'POST' '/api/v1/users' (@{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $ids[$login] = ($r.Body | ConvertFrom-Json).user.id }
    }
    $P = @{}
    foreach ($pair in @(@('P1', 'admin1'), @('P2', 'admin2'))) {
        $r = As $op 'POST' '/api/v1/projects' (@{ name = $ProjectName; admin_user_id = $ids[$pair[1]] } | ConvertTo-Json -Compress)
        $P[$pair[0]] = if ($r.Status -eq 201) { ($r.Body | ConvertFrom-Json).project.id } else { throw "project: $($r.Status)" }
    }
    $admin1 = Sign-In 'admin1'
    $admin2 = Sign-In 'admin2'
    $added = 0
    foreach ($member in @(@($admin1, 'P1', 'readera'), @($admin2, 'P2', 'readera'), @($admin1, 'P1', 'readerb'))) {
        $r = As $member[0] 'POST' "/api/v1/projects/$($P[$member[1]])/members" (@{ login = $member[2]; role = 'reader' } | ConvertTo-Json -Compress)
        if ($r.Status -eq 201) { $added++ }
    }
    $doc1 = New-Published $admin1 $P.P1 'nghiep-vu/doi-soat.md' $Text24
    $docMore = New-Published $admin1 $P.P1 'nghiep-vu/han-muc.md' $TextMore
    $doc2 = New-Published $admin2 $P.P2 'nghiep-vu/doi-soat.md' $TextP2
    $cloud = @{ channels = @('claude_cloud') } | ConvertTo-Json -Compress
    $opened = 0
    foreach ($step in @(@($admin1, "/api/v1/projects/$($P.P1)/channels"), @($admin2, "/api/v1/projects/$($P.P2)/channels"),
            @($admin1, "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)/channels"), @($admin1, "/api/v1/projects/$($P.P1)/documents/$($docMore.Id)/channels"),
            @($admin2, "/api/v1/projects/$($P.P2)/documents/$($doc2.Id)/channels"))) {
        if ((As $step[0] 'PUT' $step[1] $cloud).Status -eq 200) { $opened++ }
    }
    Add-Check 'lan Hub over HTTPS on loopback; two projects with the same name, reader A in both, reader B in the first' ($ids.Count -eq 4 -and $added -eq 3 -and $opened -eq 5) "accounts $($ids.Count), members $added, channel changes $opened/5"
    $a = Sign-In 'readera'
    $b = Sign-In 'readerb'
    function Get-Rights {
        (@(@($admin1, $P.P1), @($admin2, $P.P2)) | ForEach-Object {
            (As $_[0] 'GET' "/api/v1/projects/$($_[1])/members").Body
            (As $_[0] 'GET' "/api/v1/projects/$($_[1])/channels").Body
        }) -join "`n"
    }
    $rightsBefore = Get-Rights

    # -------------------------------------------- machine B, no desktop app
    function Start-Child([string]$Program, [string[]]$Arguments, [string]$BridgeHome, [hashtable]$Environment = @{}, [string]$Directory = $WorkDir) {
        $info = [System.Diagnostics.ProcessStartInfo]::new($Program)
        foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
        $info.UseShellExecute = $false
        $info.RedirectStandardInput = $true
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        $info.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false)
        $info.WorkingDirectory = $Directory
        foreach ($key in @($info.Environment.Keys | Where-Object { $_ -like 'RAG_BRIDGE_TEST_*' -or $_ -like 'RAG_MCP_TEST_*' -or $_ -eq 'CLAUDE_PROJECT_DIR' })) { $null = $info.Environment.Remove($key) }
        $info.Environment['RAG_BRIDGE_HOME'] = $BridgeHome
        foreach ($key in $Environment.Keys) { $info.Environment[$key] = [string]$Environment[$key] }
        [System.Diagnostics.Process]::Start($info)
    }
    function Bridge([string]$Name, [string[]]$Arguments, [string]$StdIn = '', [hashtable]$Environment = @{}) {
        $process = Start-Child $BridgeExe $Arguments $Homes[$Name] $Environment
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        if ($StdIn) { $process.StandardInput.Write($StdIn) }
        $process.StandardInput.Close()
        if (-not $process.WaitForExit(90000)) { $process.Kill(); throw 'rag-bridge did not exit' }
        $process.WaitForExit()
        $result = [pscustomobject]@{ Code = $process.ExitCode; Out = $out.Result; Err = $err.Result }
        $processOutput.Add($result.Out); $processOutput.Add($result.Err)
        $result
    }
    function Read-Stored([string]$Name, [string]$BindingId) {
        $blob = [System.IO.File]::ReadAllBytes((Join-Path $Homes[$Name] "secrets/$BindingId.dpapi"))
        $plain = [System.Security.Cryptography.ProtectedData]::Unprotect($blob, [System.Text.Encoding]::UTF8.GetBytes($BindingId), 'CurrentUser')
        try { $opened = [System.Text.Encoding]::UTF8.GetString($plain) | ConvertFrom-Json }
        finally { [Array]::Clear($plain, 0, $plain.Length) }
        $Secrets.Add($opened.access_token); $Secrets.Add($opened.refresh_token)
    }
    $Devices = [ordered]@{}
    function Pair([string]$Name, $Session, [string]$Project, [string]$Label, [string]$Channel) {
        $Homes[$Name] = Join-Path $WorkDir "bridge-$Name"
        $issued = As $Session 'POST' '/api/v1/pairings' (@{ project_id = $Project; channel = $Channel; device_label = $Label } | ConvertTo-Json -Compress)
        if ($issued.Status -ne 201) { throw "issue pairing for ${Name}: $($issued.Status)" }
        $pairing = ($issued.Body | ConvertFrom-Json).pairing
        $Secrets.Add($pairing.code); $Secrets.Add($pairing.code.Replace('-', ''))
        $process = Start-Child $BridgeExe @('pair', '--hub', $Origin, '--project', $Project, '--device-name', "$Label-PC", '--ca-file', $files['ca.pem']) $Homes[$Name]
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        $process.StandardInput.WriteLine($pairing.code)
        $process.StandardInput.Close()
        $claimed = $false
        $deadline = (Get-Date).AddSeconds(20)
        do {
            Start-Sleep -Milliseconds 100
            $claimed = ((As $Session 'GET' "/api/v1/pairings/$($pairing.id)").Body | ConvertFrom-Json).pairing.state -eq 'claimed'
        } while (-not $claimed -and -not $process.HasExited -and (Get-Date) -lt $deadline)
        if (-not $claimed) { throw "$Name never claimed" }
        $null = As $Session 'POST' "/api/v1/pairings/$($pairing.id)/confirm" (@{ project_id = $Project } | ConvertTo-Json -Compress)
        if (-not $process.WaitForExit(30000)) { $process.Kill(); throw "$Name pair did not exit" }
        $process.WaitForExit()
        $processOutput.Add($out.Result); $processOutput.Add($err.Result)
        if ($process.ExitCode -ne 0) { throw "$Name pair exit $($process.ExitCode)" }
        $reply = $out.Result | ConvertFrom-Json
        Read-Stored $Name $reply.binding_id
        $Devices[$Name] = $reply.binding_id
    }
    function Get-BindingStatus($Session, [string]$Binding) {
        $rows = @(((As $Session 'GET' '/api/v1/bindings').Body | ConvertFrom-Json).bindings)
        $row = $rows | Where-Object { $_.id -eq $Binding } | Select-Object -First 1
        if ($row) { "$(Get-Field $row 'status')/$(Get-Field $row 'channel')" } else { 'missing' }
    }
    function Get-State {
        if (-not (Test-Path -LiteralPath $StatePath)) { return @{} }
        Get-Content -LiteralPath $StatePath -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    }
    # ------------------------------------------------------------ MCP stdio
    function Start-Mcp([string]$Name, [string]$Directory) {
        $current = Get-State
        $registered = $current[$Directory.ToLowerInvariant() + '|rag-studio']
        $process = Start-Child $registered.command @($registered.args) $Homes[$Name] @{ CLAUDE_PROJECT_DIR = $Directory } $Directory
        $session = [pscustomobject]@{ Process = $process; Err = $process.StandardError.ReadToEndAsync(); Lines = [System.Collections.Generic.List[string]]::new(); Pending = $null; NextId = 1; Stderr = '' }
        $Sessions.Add($session)
        $session
    }
    function Send-Line($Session, $Message) {
        $Session.Process.StandardInput.WriteLine(($Message | ConvertTo-Json -Depth 20 -Compress))
        $Session.Process.StandardInput.Flush()
    }
    function Invoke-Rpc($Session, [string]$Method, $Params, [int]$TimeoutMs = 60000) {
        $id = $Session.NextId
        $Session.NextId++
        $message = [ordered]@{ jsonrpc = '2.0'; id = $id; method = $Method }
        if ($null -ne $Params) { $message.params = $Params }
        Send-Line $Session $message
        $deadline = (Get-Date).AddMilliseconds($TimeoutMs)
        while ((Get-Date) -lt $deadline) {
            if (-not $Session.Pending) { $Session.Pending = $Session.Process.StandardOutput.ReadLineAsync() }
            $left = [int][Math]::Max(1, ($deadline - (Get-Date)).TotalMilliseconds)
            if (-not $Session.Pending.Wait($left)) { break }
            $line = $Session.Pending.Result
            $Session.Pending = $null
            if ($null -eq $line) { throw "rag-mcp closed stdout during $Method" }
            $Session.Lines.Add($line)
            $reply = $line | ConvertFrom-Json -Depth 64
            if ((Get-Field $reply 'id') -eq $id) { return $reply }
        }
        throw "no reply to $Method"
    }
    function Open-Mcp([string]$Name, [string]$Directory) {
        $session = Start-Mcp $Name $Directory
        $init = Invoke-Rpc $session 'initialize' ([ordered]@{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'smoke-desktop'; version = '0' } })
        Send-Line $session ([ordered]@{ jsonrpc = '2.0'; method = 'notifications/initialized' })
        $session | Add-Member -NotePropertyName Init -NotePropertyValue $init
        $session
    }
    function Invoke-Tool($Session, [string]$Tool, [hashtable]$Arguments = @{}) {
        $reply = Invoke-Rpc $Session 'tools/call' ([ordered]@{ name = $Tool; arguments = $Arguments })
        $result = Get-Field $reply 'result'
        if (-not $result) { return [pscustomobject]@{ IsError = $true; Body = $null; Code = 'protocol_error'; Bytes = 0 } }
        $text = @($result.content)[0].text
        $body = $text | ConvertFrom-Json -Depth 64
        $code = if ((Get-Field $body 'status') -eq 'error') { $body.error.code } else { $null }
        [pscustomobject]@{ IsError = [bool](Get-Field $result 'isError'); Body = $body; Code = $code; Bytes = [System.Text.Encoding]::UTF8.GetByteCount($text) }
    }
    function Close-Mcp($Session, [int]$TimeoutMs = 8000) {
        $Session.Process.StandardInput.Close()
        $exited = $Session.Process.WaitForExit($TimeoutMs)
        if (-not $exited) { $Session.Process.Kill(); $Session.Process.WaitForExit() }
        if ($Session.Pending) {
            if ($Session.Pending.Wait(2000) -and $null -ne $Session.Pending.Result) { $Session.Lines.Add($Session.Pending.Result) }
            $Session.Pending = $null
        }
        foreach ($line in ($Session.Process.StandardOutput.ReadToEnd() -split "`n")) { if ($line.Trim()) { $Session.Lines.Add($line.TrimEnd("`r")) } }
        $Session.Stderr = $Session.Err.Result
        $processOutput.Add(($Session.Lines -join "`n")); $processOutput.Add($Session.Stderr)
        $exited
    }

    Pair 'B' $b $P.P1 'LaptopB' 'claude_cloud'
    $FolderB = $Repos['machine-b/work/app']
    $joined = Bridge 'B' @('connect', '--binding', $Devices.B, '--dir', $FolderB, '--claude', $FakeCmd, '--apply')
    $FolderB = ($joined.Out | ConvertFrom-Json).dir
    $mcpB = Open-Mcp 'B' $FolderB
    $fromB = Invoke-Tool $mcpB 'index_status'
    Add-Check 'machine B has no desktop app: rag-bridge and rag-mcp alone read the first project; its MCP session stays open from here on' (-not $fromB.IsError -and $fromB.Body.project_id -eq $P.P1 -and $fromB.Body.documents -eq 2) "documents $(Get-Field $fromB.Body 'documents')"

    # ------------------------------------------------------ L10-T01 · shell
    $studio = Start-Studio
    $script:View = Connect-Studio $studio
    $Figures.scale_here = Js 'devicePixelRatio'
    $page = Js "({ origin: location.origin, scripts: [...document.scripts].map(s => new URL(s.src, location.href).origin).join(), global: typeof window.__TAURI__, frames: document.querySelectorAll('iframe, webview, textarea, [contenteditable]').length, empty: !!document.querySelector('[data-testid=no-hub]') })"
    # A port that notices any connection at all.
    $trap = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $trap.Start()
    $trapUrl = "http://127.0.0.1:$($trap.LocalEndpoint.Port)/"
    $probe = JsAsync "(async () => {
        const invoke = window.__TAURI_INTERNALS__.invoke;
        const refused = async (command, args) => { try { await invoke(command, args); return 'ALLOWED'; } catch (error) { return String(error?.message ?? error); } };
        const out = { fetch: await fetch('$Origin/api/v1/version').then(() => 'ALLOWED', () => 'blocked') };
        for (const command of ['plugin:window|close', 'plugin:event|emit', 'plugin:webview|create_webview_window', 'plugin:path|resolve_directory', 'plugin:shell|execute', 'plugin:fs|read_text_file', 'no_such_command']) out[command] = await refused(command, {});
        out.open = window.open('$trapUrl') === null ? 'blocked' : 'ALLOWED';
        return out;
    })()"
    $answers = @($probe.PSObject.Properties | ForEach-Object { $_.Value })
    Add-Check 'the window runs only its built-in files: no dev server, no Tauri global, no frame or editor; its page cannot reach the Hub or a Tauri command outside the list' ($page.origin -eq 'http://tauri.localhost' -and $page.scripts -eq 'http://tauri.localhost' -and $page.global -eq 'undefined' -and $page.frames -eq 0 -and $answers.Count -eq 9 -and $answers -notcontains 'ALLOWED') "page $($page.origin), refused $(@($answers | Where-Object { $_ -ne 'ALLOWED' }).Count)/9"
    $stayed = foreach ($target in $trapUrl, "$Origin/") {
        $null = Js "void (location.href = '$target')"
        Start-Sleep -Milliseconds 700
        (Js 'location.origin') -eq 'http://tauri.localhost' -and (Js "!!document.querySelector('[role=tab]')")
    }
    $called = $trap.Pending()
    $trap.Stop()
    Add-Check 'a navigation to another page or to the Hub neither happens in this window nor sends anything' ($stayed -notcontains $false -and -not $called) "stayed $($stayed -join '/'), connection seen $called"

    Open-Tab 'settings'
    $tried = foreach ($wrong in '', $files['other-ca.pem']) {
        Fill 'hub-address' $Origin
        Fill 'hub-ca' "$wrong "
        Click 'hub-check'
        if (-not (Wait-Js (Find 'hub-form-problem'))) { throw 'no answer about the Hub' }
        [pscustomobject]@{ Text = Read-Text 'hub-form-problem'; Offer = Js "!!$(Find 'hub-trust')" }
    }
    Add-Check 'without the CA, or with another one, the Hub is refused in plain words and no way around is offered' (@($tried | Where-Object { $_.Text.Contains('không tin chứng chỉ') -and -not $_.Offer }).Count -eq 2)
    Fill 'hub-address' $Origin
    Fill 'hub-ca' $files['ca.pem']
    Click 'hub-check'
    if (-not (Wait-Js (Find 'hub-trust'))) { throw "Hub not accepted: $(Read-Text 'hub-form-problem')" }
    $shownPrint = "$(Read-Text 'hub-fingerprint')".Replace(':', '')
    $savedBefore = Test-Path -LiteralPath (Join-Path $DesktopHome 'settings.json')
    Click 'hub-trust'
    if (-not (Wait-Js (Find 'hub-added'))) { throw 'the Hub was not added' }
    Add-Check 'with the CA the window shows its SHA-256 fingerprint first; the Hub is stored only after the person trusts it' ($shownPrint -eq $ca.GetCertHashString([System.Security.Cryptography.HashAlgorithmName]::SHA256) -and -not $savedBefore)
    Open-Tab 'home'
    $healthy = Wait-Js "$(Find 'hub-readiness')?.textContent === 'Sẵn sàng'"
    $version = ((Send 'GET' '/api/v1/version').Body | ConvertFrom-Json).version
    Add-Check 'Tổng quan shows the health and version the Hub reports' ($healthy -and (Read-Text 'hub-version') -eq $version) "version $(Read-Text 'hub-version')"
    Click 'open-web'
    $null = Wait-Until { Test-Path -LiteralPath $OpenLog }
    $openedLines = @(Get-Content -LiteralPath $OpenLog -ErrorAction SilentlyContinue)
    Add-Check 'Mở Web hands the browser the front page of the trusted Hub and nothing else' ($openedLines.Count -eq 1 -and $openedLines[0] -ceq "$Origin/")

    # -------------------------------------------------- L10-T02 · bindings
    function New-Code([string]$Project, [string]$Label) {
        $issued = As $a 'POST' '/api/v1/pairings' (@{ project_id = $Project; channel = 'claude_cloud'; device_label = $Label } | ConvertTo-Json -Compress)
        if ($issued.Status -ne 201) { throw "issue pairing: $($issued.Status)" }
        $pairing = ($issued.Body | ConvertFrom-Json).pairing
        $Secrets.Add($pairing.code); $Secrets.Add($pairing.code.Replace('-', ''))
        $pairing
    }
    function Confirm-Device($Pairing, [string]$Project) {
        if (-not (Wait-Js "$(Find 'pair-waiting')?.textContent.includes('Xác nhận thiết bị')")) { throw "the window does not wait: $(Read-Text 'wizard-problem')" }
        $null = As $a 'POST' "/api/v1/pairings/$($Pairing.id)/confirm" (@{ project_id = $Project } | ConvertTo-Json -Compress)
        if (-not (Wait-Js "$(Find 'wizard')?.dataset.step === 'folder'")) { throw "not paired: $(Read-Text 'wizard-problem')" }
    }
    function Get-BindingsA { @((Get-Content -LiteralPath (Join-Path $Homes.A 'bindings.json') -Raw | ConvertFrom-Json).bindings) }
    $FolderA1 = $Repos['machine-a/work/app']; $FolderA2 = $Repos['machine-a/home/app']

    # The first connection with the keyboard alone, from the tabs on.
    $code1 = New-Code $P.P1 'LaptopA'
    $null = Js "document.getElementById('tab-home').focus()"
    Press 'ArrowRight'
    Tab-To 'add-connection'; Press 'Enter'
    $null = Wait-Js "$(Find 'wizard')?.dataset.step === 'hub'"
    $headed = Js "document.activeElement?.id === 'wizard-heading'"
    Tab-To 'wizard-next'; Press 'Enter'
    $null = Wait-Js "$(Find 'wizard')?.dataset.step === 'ai'"
    Tab-To 'wizard-next'; Press 'Enter'
    $null = Wait-Js "$(Find 'wizard')?.dataset.step === 'project'"
    Tab-To 'pair-paste'; Type-Text "rag-bridge pair --hub $Origin --project $($P.P1) --device-name `"LaptopA`""
    Tab-To 'pair-code'; Type-Text $code1.code; Press 'Enter'
    Confirm-Device $code1 $P.P1
    Tab-To 'folder-dir'; Type-Text $FolderA1; Press 'Enter'
    if (-not (Wait-Js (Find 'preview'))) { throw "no preview: $(Read-Text 'wizard-problem')" }
    $previewed = [pscustomobject]@{ Project = Read-Text 'preview-project'; Command = Read-Text 'preview-command'; Entries = (Get-State).Count; Roots = @(Get-Field (Get-BindingsA)[0] 'roots' | Where-Object { $_ }).Count }
    Save-Picture 'preview'
    Tab-To 'folder-connect'; Press 'Enter'
    if (-not (Wait-Js "$(Find 'check-state')")) { throw "not connected: $(Read-Text 'wizard-problem')" }
    $checkText = Read-Text 'check-state'; $claudeText = Read-Text 'claude-unverified'
    Tab-To 'wizard-close'; Press 'Enter'
    $bindingA1 = (Get-BindingsA)[0].binding_id
    Add-Check 'one whole connection by keyboard: pairing confirmed on the Hub, a preview that changes nothing, then claude mcp add --scope local and a read through rag-mcp.exe' ($previewed.Project -eq $P.P1 -and $previewed.Command.Contains('mcp add --scope local --transport stdio rag-studio') -and $previewed.Command.Contains($bindingA1) -and $previewed.Entries -eq 1 -and $previewed.Roots -eq 0 -and "$checkText".Contains('đúng project, 3 công cụ chỉ đọc, 2 tài liệu') -and (Get-State).Count -eq 2) "$checkText"
    Add-Check 'every stop of the Tab key has a visible focus mark, and each step moves the keyboard to its heading' ($headed -and $script:FocusHidden.Count -eq 0) "unmarked: $($script:FocusHidden -join ', ')"
    Add-Check 'the window says Claude Code itself is not verified' ("$claudeText".Contains('chưa xác minh'))

    # The second one, to the other project, from the other folder "app".
    $code2 = New-Code $P.P2 'LaptopA'
    Click 'add-connection'; Click 'wizard-next'; Click 'wizard-next'; Click 'project-new'
    Fill 'pair-project' $P.P2
    Fill 'pair-device' 'A-PC'
    Fill 'pair-code' $code2.code
    Click 'pair-start'
    Confirm-Device $code2 $P.P2
    Fill 'folder-dir' $FolderA2
    Click 'folder-preview'
    if (-not (Wait-Js (Find 'preview'))) { throw "no preview: $(Read-Text 'wizard-problem')" }
    $secondProject = Read-Text 'preview-project'
    Click 'folder-connect'
    if (-not (Wait-Js "$(Find 'check-state')")) { throw "not connected: $(Read-Text 'wizard-problem')" }
    Click 'wizard-close'
    $stored = Get-BindingsA
    foreach ($binding in $stored) { Read-Stored 'A' $binding.binding_id }
    $byProject = @{}; foreach ($binding in $stored) { $byProject[$binding.project_id] = $binding }
    $FolderA1 = @($byProject[$P.P1].roots)[0]; $FolderA2 = @($byProject[$P.P2].roots)[0]
    $mcpA1 = Open-Mcp 'A' $FolderA1
    $mcpA2 = Open-Mcp 'A' $FolderA2
    $one = Invoke-Tool $mcpA1 'search_knowledge' @{ query = 'ALPHA731' }
    $two = Invoke-Tool $mcpA2 'search_knowledge' @{ query = 'BRAVO942' }
    $crossed = Invoke-Tool $mcpA2 'search_knowledge' @{ query = 'ALPHA731' }
    Add-Check 'two folders named "app" on A, two projects named alike: each session reads its own project only; A and B share the first' ($secondProject -eq $P.P2 -and (Split-Path -Leaf $FolderA1) -eq (Split-Path -Leaf $FolderA2) -and (Split-Path -Leaf $FolderB) -eq 'app' -and
        $one.Body.project_id -eq $P.P1 -and @($one.Body.hits).Count -ge 1 -and $two.Body.project_id -eq $P.P2 -and @($two.Body.hits).Count -ge 1 -and $crossed.Body.status -eq 'no_match')
    Open-Tab 'home'
    $null = Wait-Js "$(Find 'project-select')?.options.length === 2 && $(Find 'index-documents')"
    $seen = @{}
    foreach ($binding in $stored) {
        $null = Js "(() => { const e = $(Find 'project-select'); Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(e, '$($binding.binding_id)'); e.dispatchEvent(new Event('change', { bubbles: true })); })()"
        $null = Wait-Js "$(Find 'project-id')?.textContent === '$($binding.project_id)' && $(Find 'index-documents')"
        $seen[(Read-Text 'project-id')] = Read-Text 'index-documents'
    }
    Add-Check 'changing the project on Tổng quan shows the index of that project, read from the Hub' ($seen[$P.P1] -eq '2' -and $seen[$P.P2] -eq '1') "documents $($seen[$P.P1]) and $($seen[$P.P2])"
    Save-Picture 'home'

    Open-Tab 'connections'
    Click 'add-connection'; Click 'wizard-next'
    $null = Js "document.querySelector('input[name=ai][value=chatgpt]').click()"
    Click 'wizard-next'
    Fill 'chatgpt-project' $P.P1
    Click 'chatgpt-ask'
    $null = Wait-Js (Find 'chatgpt-hub')
    $chatgpt = Js "({ state: $(Find 'chatgpt-state')?.textContent, hub: $(Find 'chatgpt-hub')?.textContent, inputs: [...document.querySelectorAll('input')].map(i => i.dataset.testid).join() })"
    Add-Check 'ChatGPT has its own step: conditions, not verified, what the Hub says; no folder and no key asked for' ("$($chatgpt.state)".Contains('chưa xác minh') -and "$($chatgpt.hub)".Contains('chưa bật MCP qua HTTPS') -and $chatgpt.inputs -eq 'chatgpt-project')
    Click 'wizard-close'

    # ----------------------------------------------------- L10-T03 · tray
    $bystanders = { @($mcpB, $mcpA1, $mcpA2 | Where-Object { $_.Process.HasExited -or (Invoke-Tool $_ 'index_status').IsError }).Count -eq 0 }
    Open-Tab 'settings'
    Click 'close-to-tray'
    $null = Wait-Js "$(Find 'close-to-tray').checked"
    $shown = [StudioWindow]::State($studio.Id)
    $null = [StudioWindow]::Close($studio.Id)
    $hidden = Wait-Until { [StudioWindow]::State($studio.Id) -eq 'hidden' }
    $kept = $hidden -and -not $studio.HasExited
    $second = Start-Studio
    $gone = $second.WaitForExit(15000)
    $back = Wait-Until { [StudioWindow]::State($studio.Id) -eq 'shown' }
    Add-Check 'with the option on, closing the window keeps the app in the tray; a second start ends by itself and shows the same window' ($shown -eq 'shown' -and $kept -and $gone -and $back) "hidden $hidden, second start ended $gone, window back $back"
    $webviews = @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { "$($_.CommandLine)".Contains($DesktopHome) } | ForEach-Object { $_.ProcessId })
    $remote = @(Get-NetTCPConnection -OwningProcess (@($studio.Id) + $webviews) -ErrorAction SilentlyContinue | Where-Object { $_.State -eq 'Established' -and $_.RemoteAddress -notin '127.0.0.1', '::1' })
    $Figures.outside_connections = $remote.Count
    $null = Js "$(Find 'quit').click()"
    $script:View.Socket.Dispose(); $script:View = $null
    $left = $studio.WaitForExit(15000)
    $viewsGone = Wait-Until { @($webviews | Where-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }).Count -eq 0 }
    $alive = & $bystanders
    Add-Check 'Thoát ends the app and its own web view only: the Hub, the session on B and both sessions on A go on answering' ($left -and $studio.ExitCode -eq 0 -and $viewsGone -and $alive -and (Send 'GET' '/readyz').Status -eq 200) "ended $left, web view gone $viewsGone, sessions alive $alive"

    $draft = As $admin1 'POST' "/api/v1/projects/$($P.P1)/documents/$($doc1.Id)/drafts" (@{ content = $Text48 } | ConvertTo-Json -Compress)
    $job = if ($draft.Status -eq 201) { Publish-Rest $admin1 $P.P1 $doc1.Id ($draft.Body | ConvertFrom-Json).draft.id } else { $null }
    $after = foreach ($session in $mcpB, $mcpA1) { ((Invoke-Tool $session 'search_knowledge' @{ query = 'ALPHA731' }).Body | ConvertTo-Json -Depth 20) }
    Add-Check 'a version published while no desktop app runs reaches B and A from the Hub' ($job -and $job.state -eq 'published' -and @($after | Where-Object { $_.Contains('48 giờ') -and -not $_.Contains('24 giờ') }).Count -eq 2)

    # ---------------------------------------------------- 150%, option off
    $studio = Start-Studio '--force-device-scale-factor=1.5'
    $script:View = Connect-Studio $studio
    $ratio = Js 'devicePixelRatio'
    $wide = [System.Collections.Generic.List[string]]::new()
    foreach ($size in @(@(0, 0), @(480, 400))) {
        if ($size[0]) { $null = Invoke-EdgeCdp $script:View 'Emulation.setDeviceMetricsOverride' @{ width = $size[0]; height = $size[1]; deviceScaleFactor = 1.5; mobile = $false } }
        foreach ($tab in 'home', 'connections', 'settings') {
            Open-Tab $tab
            if ($tab -eq 'home') { $null = Wait-Js (Find 'index-documents') }
            $bad = Js "(() => { const w = document.documentElement.clientWidth; const out = [...document.querySelectorAll('button, input, select, code, dd')].filter(e => { const r = e.getBoundingClientRect(); return r.width > 0 && (r.right > w + 1 || r.left < -1); }).length; return document.documentElement.scrollWidth > w ? out + 1 : out; })()"
            if ($bad -ne 0) { $wide.Add("$tab at $($size[0]): $bad") }
            Save-Picture "scale150-$tab$(if ($size[0]) { '-narrow' })"
        }
    }
    $null = Invoke-EdgeCdp $script:View 'Emulation.clearDeviceMetricsOverride'
    Add-Check 'at 150% scale, in the normal and in the smallest window, no tab runs off the side' ($ratio -eq 1.5 -and $wide.Count -eq 0) "scale $ratio; $($wide -join '; ')"
    Open-Tab 'settings'
    if (Js "$(Find 'close-to-tray').checked") { Click 'close-to-tray'; $null = Wait-Js "!$(Find 'close-to-tray').checked" }
    # Revoking from the window, on a connection in use.
    Open-Tab 'connections'
    $card = "document.querySelector('[data-testid=connection][data-project=`"$($P.P1)`"]')"
    $null = Js "$card.querySelector('[data-testid=revoke]').click()"
    $null = Wait-Js "$card.querySelector('[data-testid=revoke-confirm]')"
    $null = Js "$card.querySelector('[data-testid=revoke-confirm]').click()"
    $noted = Wait-Js (Find 'connections-note')
    $cut = Invoke-Tool $mcpA1 'index_status'
    $still = -not (Invoke-Tool $mcpA2 'index_status').IsError -and -not (Invoke-Tool $mcpB 'index_status').IsError
    $ourEntries = @((Get-State).Keys | Where-Object { $_.StartsWith($FolderA1.ToLowerInvariant() + '|') }).Count
    Add-Check 'revoking one connection in the window ends it at the Hub and in the running session, removes its entry and secret, and leaves A''s other project and B alone' ($noted -and $cut.IsError -and $still -and (Get-BindingStatus $a $bindingA1) -like 'revoked/*' -and (Get-BindingStatus $b $Devices.B) -like 'active/*' -and $ourEntries -eq 0 -and -not (Test-Path -LiteralPath (Join-Path $Homes.A "secrets/$bindingA1.dpapi"))) "session on A now $($cut.Code)"
    $script:View.Socket.Dispose(); $script:View = $null
    $null = [StudioWindow]::Close($studio.Id)
    $left = $studio.WaitForExit(15000)
    Add-Check 'with the option off, closing the window leaves the app' ($left -and $studio.ExitCode -eq 0)

    Add-Check 'members, roles and open channels of both projects are what they were before the app was used' ((Get-Rights) -ceq $rightsBefore)
    $held.Dispose()
    $inRepos = @(foreach ($dir in $Repos.Values) { Get-ChildItem -LiteralPath $dir -Recurse -Force -File })
    Add-Check 'nothing was written into the three folders, and a file another program held was never needed' ($inRepos.Count -eq 3 -and @($inRepos | Where-Object { $_.Name -ne 'notes.txt' }).Count -eq 0)
    foreach ($session in $mcpA1, $mcpA2, $mcpB) { $null = Close-Mcp $session }
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -RepoRoot $RepoRoot)
    if ($script:View) { try { Save-Picture 'failure' } catch { } }
}
finally {
    if ($held) { $held.Dispose() }
    if ($trap) { $trap.Stop() }
    if ($script:View) { $script:View.Socket.Dispose() }
    foreach ($process in $script:Studios) { if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() } }
    foreach ($session in @($Sessions)) { if (-not $session.Process.HasExited) { $session.Process.Kill() } }
    if ($hub) { Stop-LabHub $hub }
}

try {
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $latin = [System.Text.Encoding]::Latin1
    $onA = @(Get-ChildItem -LiteralPath $DesktopHome, $Homes.A -Recurse -Force -File -ErrorAction SilentlyContinue)
    $needles = @($Secrets | Where-Object { $_ } | Select-Object -Unique) + @('ALPHA731', 'BRAVO942', 'DELTA208', 'LOCALONLY-617')
    $foundOnA = [System.Collections.Generic.List[string]]::new()
    foreach ($file in $onA) {
        $text = [System.IO.File]::ReadAllText($file.FullName, $latin)
        foreach ($needle in $needles) {
            if ($text.Contains($needle) -or $text.Contains($latin.GetString([System.Text.Encoding]::Unicode.GetBytes($needle)))) { $foundOnA.Add($file.Name) }
        }
    }
    $own = @($onA | Where-Object { -not $_.FullName.StartsWith((Join-Path $DesktopHome 'webview')) })
    $stores = @($own | Where-Object { $_.Extension -notin '.json', '.pem', '.dpapi', '.lock' }) + @($onA | Where-Object { $_.Extension -in '.onnx', '.safetensors', '.gguf' })
    $Figures.own_bytes_on_a = Get-Bytes $own
    $Figures.web_view_bytes_on_a = (Get-Bytes $onA) - $Figures.own_bytes_on_a
    Add-Check 'machine A keeps settings, bindings, one CA copy and sealed credentials: no document text, plain token, code or password, no database, vector or model' ($own.Count -ge 3 -and $own.Count -le 12 -and $foundOnA.Count -eq 0 -and $stores.Count -eq 0 -and $Figures.own_bytes_on_a -lt 65536 -and $Figures.web_view_bytes_on_a -lt 52428800) "own files $($own.Count), $($Figures.own_bytes_on_a) bytes; other kinds: $(($stores | ForEach-Object { $_.Name } | Select-Object -Unique) -join ', '); found in: $(($foundOnA | Select-Object -Unique) -join ', ')"
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    $leaks = @($needles | Where-Object { $logText.Contains($_) })
    Add-Check 'no password, session token, pairing code, device token or document text in the Hub log' ($logText.Contains('hub listening') -and $leaks.Count -eq 0)
}
catch { Add-Check 'scan completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
finally {
    # The web view lets go of its folder a moment after it ends.
    $null = Wait-Until { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue; -not (Test-Path -LiteralPath $WorkDir) } 10
}

$Figures.seconds = [int]$Clock.Elapsed.TotalSeconds
$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
$report = [ordered]@{
    check    = 'smoke-desktop'
    profile  = $Profile
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    figures  = $Figures
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'loopback lab on one machine: lan Hub with a lab CA in a temporary folder, no certificate store, no firewall change; the real rag-studio.exe (debug build), rag-bridge.exe and rag-mcp.exe with throw-away folders; a FAKE claude.cmd and a file in place of the browser. Not two machines, not Claude Code itself, not a person''s check of the tray icon, the native pickers or a monitor set to 150%.'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-desktop {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
if ($result -ne 'PASS') { exit 1 }
exit 0
