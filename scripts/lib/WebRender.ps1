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
    if (-not $BrowserPath) { throw 'Microsoft Edge was not found' }

    $work = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-render-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
    $profileDir = Join-Path $work 'profile'
    New-Item -ItemType Directory -Path $profileDir -Force | Out-Null
    $browserArgs = @(
        '--headless=new', '--disable-gpu', '--no-first-run', '--no-default-browser-check',
        '--disable-extensions', '--disable-sync', '--disable-background-networking',
        '--disable-component-update', '--no-pings', '--metrics-recording-only',
        '--disable-features=msEdgeStartupBoost,msSmartScreenProtection,Translate',
        '--remote-debugging-address=127.0.0.1', '--remote-debugging-port=0',
        "--user-data-dir=$profileDir", 'about:blank'
    )
    $socket = $null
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

        $socket = [System.Net.WebSockets.ClientWebSocket]::new()
        $null = $socket.ConnectAsync([Uri]$page.webSocketDebuggerUrl, [System.Threading.CancellationToken]::None).GetAwaiter().GetResult()
        $id = 1
        $null = Send-CdpCommand -Socket $socket -Id ($id++) -Method 'Page.navigate' -Params @{ url = $Url }

        $ready = $false
        while ([DateTime]::UtcNow -lt $deadline) {
            $reply = Send-CdpCommand -Socket $socket -Id ($id++) -Method 'Runtime.evaluate' -Params @{ expression = "Boolean($ReadyExpression)"; returnByValue = $true }
            if ((Get-CdpEvalValue $reply) -eq $true) { $ready = $true; break }
            Start-Sleep -Milliseconds 200
        }
        $values = @{ __ready = $ready }
        foreach ($name in $Expressions.Keys) {
            $reply = Send-CdpCommand -Socket $socket -Id ($id++) -Method 'Runtime.evaluate' -Params @{ expression = $Expressions[$name]; returnByValue = $true }
            $values[$name] = Get-CdpEvalValue $reply
        }
        try { $null = Send-CdpCommand -Socket $socket -Id ($id++) -Method 'Browser.close' -TimeoutSec 5 } catch { }
        return $values
    }
    finally {
        if ($socket) { $socket.Dispose() }
        Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -and $_.CommandLine.Contains($profileDir) } |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Milliseconds 300
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
