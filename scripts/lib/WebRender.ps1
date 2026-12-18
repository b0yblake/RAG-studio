# Renders a page in headless Microsoft Edge and evaluates JavaScript
# expressions in it through the DevTools protocol (CDP).
#
# Edge's launcher exits immediately, so `--dump-dom` output is lost on this
# platform; CDP over a loopback WebSocket is used instead. Edge runs with a
# throw-away profile and with background networking disabled. Only loopback
# URLs are accepted.

Set-StrictMode -Version Latest

function Find-EdgeBrowser {
    $candidates = @(
        (Join-Path ${env:ProgramFiles(x86)} 'Microsoft\Edge\Application\msedge.exe'),
        (Join-Path $env:ProgramFiles 'Microsoft\Edge\Application\msedge.exe')
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate)) { return $candidate }
    }
    return $null
}

function Send-CdpCommand {
    param(
        [Parameter(Mandatory)][System.Net.WebSockets.ClientWebSocket]$Socket,
        [Parameter(Mandatory)][int]$Id,
        [Parameter(Mandatory)][string]$Method,
        [hashtable]$Params = @{},
        [int]$TimeoutSec = 15
    )
    $payload = @{ id = $Id; method = $Method; params = $Params } | ConvertTo-Json -Depth 8 -Compress
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($payload)
    $cts = [System.Threading.CancellationTokenSource]::new([TimeSpan]::FromSeconds($TimeoutSec))
    try {
        $null = $Socket.SendAsync([ArraySegment[byte]]::new($bytes), [System.Net.WebSockets.WebSocketMessageType]::Text, $true, $cts.Token).GetAwaiter().GetResult()
        $buffer = [byte[]]::new(1048576)
        while ($true) {
            $stream = [System.IO.MemoryStream]::new()
            do {
                $result = $Socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), $cts.Token).GetAwaiter().GetResult()
                $stream.Write($buffer, 0, $result.Count)
            } while (-not $result.EndOfMessage)
            $message = [System.Text.Encoding]::UTF8.GetString($stream.ToArray()) | ConvertFrom-Json -Depth 20
            # Skip events; return the reply that matches this command.
            if ($message.PSObject.Properties['id'] -and $message.id -eq $Id) { return $message }
        }
    }
    finally { $cts.Dispose() }
}

function Get-CdpEvalValue {
    # Value of a Runtime.evaluate reply, or $null when the page was not ready
    # (navigation in progress, exception, missing context).
    param($Reply)
    if ($null -eq $Reply -or -not $Reply.PSObject.Properties['result']) { return $null }
    $outer = $Reply.result
    if (-not $outer.PSObject.Properties['result'] -or $outer.PSObject.Properties['exceptionDetails']) { return $null }
    $inner = $outer.result
    if (-not $inner.PSObject.Properties['value']) { return $null }
    return $inner.value
}

function Start-EdgeSession {
    <#
    .SYNOPSIS
    Starts headless Edge with a throw-away profile and returns a session
    object (Socket, Work, ProfileDir, Id) attached to its page over CDP.
    $ExtraArgs are added to the command line (e.g. host mapping rules).
    Always pair with Stop-EdgeSession.
    #>
    param(
        [string[]]$ExtraArgs = @(),
        [string]$BrowserPath = (Find-EdgeBrowser),
        [int]$TimeoutSec = 30
    )
    if (-not $BrowserPath) { throw 'Microsoft Edge was not found' }
    $work = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-render-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
    $profileDir = Join-Path $work 'profile'
    New-Item -ItemType Directory -Path $profileDir -Force | Out-Null
    $session = [pscustomobject]@{ Socket = $null; Work = $work; ProfileDir = $profileDir; Id = 1 }
    $browserArgs = @(
        '--headless=new', '--disable-gpu', '--no-first-run', '--no-default-browser-check',
        '--disable-extensions', '--disable-sync', '--disable-background-networking',
        '--disable-component-update', '--no-pings', '--metrics-recording-only',
        '--disable-features=msEdgeStartupBoost,msSmartScreenProtection,Translate',
        '--remote-debugging-address=127.0.0.1', '--remote-debugging-port=0',
        "--user-data-dir=$profileDir"
    ) + $ExtraArgs + @('about:blank')
    try {
        Start-Process -FilePath $BrowserPath -ArgumentList $browserArgs -WindowStyle Hidden | Out-Null
        $portFile = Join-Path $profileDir 'DevToolsActivePort'
        $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
        while (-not (Test-Path -LiteralPath $portFile)) {
            if ([DateTime]::UtcNow -gt $deadline) { throw 'Edge did not open a DevTools port' }
            Start-Sleep -Milliseconds 100
        }
        $port = $null
        while (-not $port) {
            $port = (Get-Content -LiteralPath $portFile -ErrorAction SilentlyContinue | Select-Object -First 1)
            if (-not $port) { Start-Sleep -Milliseconds 50 }
        }
        $targets = Invoke-RestMethod -Uri "http://127.0.0.1:$port/json/list" -TimeoutSec 10
        $page = @($targets | Where-Object { $_.type -eq 'page' })[0]
        if (-not $page) { throw 'no page target in Edge' }
        $session.Socket = [System.Net.WebSockets.ClientWebSocket]::new()
        $null = $session.Socket.ConnectAsync([Uri]$page.webSocketDebuggerUrl, [System.Threading.CancellationToken]::None).GetAwaiter().GetResult()
        return $session
    }
    catch {
        Stop-EdgeSession $session
        throw
    }
}

function Invoke-EdgeCdp {
    # One CDP command on the session's page; returns the raw reply.
    param(
        [Parameter(Mandatory)]$Session,
        [Parameter(Mandatory)][string]$Method,
        [hashtable]$Params = @{},
        [int]$TimeoutSec = 15
    )
    $id = $Session.Id
    $Session.Id = $id + 1
    Send-CdpCommand -Socket $Session.Socket -Id $id -Method $Method -Params $Params -TimeoutSec $TimeoutSec
}

function Invoke-EdgeEval {
    # Value of a JavaScript expression in the page, or $null if not ready.
    param([Parameter(Mandatory)]$Session, [Parameter(Mandatory)][string]$Expression)
    Get-CdpEvalValue (Invoke-EdgeCdp $Session 'Runtime.evaluate' @{ expression = $Expression; returnByValue = $true })
}

function Wait-EdgeCondition {
    # $true once the expression is truthy, $false after the timeout.
    param([Parameter(Mandatory)]$Session, [Parameter(Mandatory)][string]$Expression, [int]$TimeoutSec = 20)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
    while ([DateTime]::UtcNow -lt $deadline) {
        if ((Invoke-EdgeEval $Session "Boolean($Expression)") -eq $true) { return $true }
        Start-Sleep -Milliseconds 200
    }
    return $false
}

function Stop-EdgeSession {
    param($Session)
    if (-not $Session) { return }
    if ($Session.Socket) {
        try { $null = Invoke-EdgeCdp $Session 'Browser.close' -TimeoutSec 5 } catch { }
        $Session.Socket.Dispose()
    }
    $profileDir = $Session.ProfileDir
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($profileDir) } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 300
    Remove-Item -LiteralPath $Session.Work -Recurse -Force -ErrorAction SilentlyContinue
}

function Invoke-RenderedPage {
    <#
    .SYNOPSIS
    Opens $Url in headless Edge, waits until $ReadyExpression is truthy (or
    times out) and returns a hashtable with the value of each expression in
    $Expressions (name -> JavaScript expression returning a JSON value).
    #>
    param(
        [Parameter(Mandatory)][string]$Url,
        [Parameter(Mandatory)][string]$ReadyExpression,
        [Parameter(Mandatory)][hashtable]$Expressions,
        [string]$BrowserPath = (Find-EdgeBrowser),
        [int]$TimeoutSec = 30
    )
    $uri = [Uri]$Url
    if (-not $uri.IsLoopback) { throw "Invoke-RenderedPage only opens loopback URLs, got $Url" }
    $session = $null
    try {
        $session = Start-EdgeSession -BrowserPath $BrowserPath -TimeoutSec $TimeoutSec
        $null = Invoke-EdgeCdp $session 'Page.navigate' @{ url = $Url }
        $values = @{ __ready = (Wait-EdgeCondition $session $ReadyExpression -TimeoutSec $TimeoutSec) }
        foreach ($name in $Expressions.Keys) {
            $values[$name] = Invoke-EdgeEval $session $Expressions[$name]
        }
        return $values
    }
    finally {
        Stop-EdgeSession $session
    }
}
