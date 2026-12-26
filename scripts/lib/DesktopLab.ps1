# Shared by the smokes that drive the real desktop app (smoke-desktop.ps1,
# smoke-sync.ps1): its window over WebView2's DevTools protocol, the Hub's
# REST, rag-bridge.exe and rag-mcp.exe, and a FAKE claude.cmd. Dot-source it;
# the functions read these variables of the script that uses them: $Origin,
# $client, $WorkDir, $DesktopHome, $Homes, $OpenLog, $RunDir, $files,
# $Passwords, $Secrets, $Devices, $Sessions, $processOutput, $StudioExe,
# $BridgeExe, $script:Studios and $script:View.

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

# A property that may be absent (Set-StrictMode refuses a missing one).
function Get-Field($Object, [string]$Name) {
    if ($null -eq $Object) { return $null }
    $property = $Object.PSObject.Properties[$Name]
    if ($property) { $property.Value } else { $null }
}

function Get-Bytes([object[]]$Files) { $sum = [long]0; foreach ($file in $Files) { $sum += $file.Length }; $sum }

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

function Install-FakeClaude {
    $script:FakeDir = Join-Path $WorkDir 'fake-claude'
    New-Item -ItemType Directory -Path $FakeDir | Out-Null
    $script:FakeCmd = Join-Path $FakeDir 'claude.cmd'
    Set-Content -LiteralPath (Join-Path $FakeDir 'fake-claude.ps1') -Value $FakeScript -Encoding utf8
    $pwshExe = (Get-Process -Id $PID).Path
    Set-Content -LiteralPath $FakeCmd -Value "@`"$pwshExe`" -NoProfile -NonInteractive -File `"%~dp0fake-claude.ps1`" %*" -Encoding ascii
    $script:StatePath = Join-Path $FakeDir 'state.json'
}

# ------------------------------------------------------------- the window
$script:StudioMachine = 'A'
function Start-Studio([string]$BrowserArgs = '') {
    # The app as a person starts it, with throw-away folders, the fake CLI
    # first on PATH and WebView2's DevTools port open on loopback.
    $info = [System.Diagnostics.ProcessStartInfo]::new($StudioExe)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $WorkDir
    $info.Environment['RAG_DESKTOP_HOME'] = $DesktopHome
    $info.Environment['RAG_BRIDGE_HOME'] = $Homes[$script:StudioMachine]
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
# Controls and texts that run off the side of the window, 0 when none does.
function Get-Overflow {
    Js "(() => { const w = document.documentElement.clientWidth; const out = [...document.querySelectorAll('button, input, select, code, dd, td, th')].filter(e => { const r = e.getBoundingClientRect(); return r.width > 0 && (r.right > w + 1 || r.left < -1); }).length; return document.documentElement.scrollWidth > w ? out + 1 : out; })()"
}
function Save-Picture([string]$Name) {
    $shot = Invoke-EdgeCdp $script:View 'Page.captureScreenshot' @{ format = 'png' }
    [System.IO.File]::WriteAllBytes((Join-Path $RunDir "$Name.png"), [Convert]::FromBase64String($shot.result.data))
}
function Wait-Until([scriptblock]$Look, [int]$TimeoutSec = 15) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    do { if (& $Look) { return $true }; Start-Sleep -Milliseconds 100 } while ((Get-Date) -lt $deadline)
    $false
}

function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}) {
    $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
    foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
    [LabHttp]::Send($client, $Method, "$Origin$Path", $Body, $dict)
}
# ------------------------------------------------------------------- REST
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
    $key = 'smoke-' + [guid]::NewGuid().ToString('N')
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

# ----------------------------------------- rag-bridge.exe and rag-mcp.exe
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
    $init = Invoke-Rpc $session 'initialize' ([ordered]@{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'smoke-lab'; version = '0' } })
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
