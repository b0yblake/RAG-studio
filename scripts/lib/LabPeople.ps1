# A lab site for restore-lab.ps1 and soak.ps1 (L14): the real rag-hub.exe on
# loopback with a lab CA, people over REST, and AI clients with the real
# rag-bridge.exe and rag-mcp.exe. Dot-source lib/LabHub.ps1 and
# lib/BenchLoad.ps1 first. The caller's $Site holds the state.

Set-StrictMode -Version Latest

function New-LabSite {
    param([Parameter(Mandatory)][string]$WorkDir, [Parameter(Mandatory)][string]$HostName, [Parameter(Mandatory)][string]$ExeDir)
    $ca = New-LabCa 'RAG Studio lab CA'
    $leaf = New-LabLeaf $ca $HostName
    $files = @{}
    foreach ($item in @(@('ca.pem', $ca.ExportCertificatePem()), @('server.pem', $leaf.CertPem), @('server.key', $leaf.KeyPem))) {
        $files[$item[0]] = Join-Path $WorkDir $item[0]
        Set-Content -LiteralPath $files[$item[0]] -Value $item[1] -Encoding ascii -NoNewline
    }
    $port = Get-FreeLoopbackPort
    [pscustomobject]@{
        WorkDir   = $WorkDir
        Ca        = $ca
        Files     = $files
        HostName  = $HostName
        Port      = $port
        Origin    = "https://${HostName}:$port"
        Client    = [LabHttp]::Create($ca.RawData, $port)
        Exe       = Join-Path $ExeDir 'rag-hub.exe'
        BridgeExe = Join-Path $ExeDir 'rag-bridge.exe'
        McpExe    = Join-Path $ExeDir 'rag-mcp.exe'
        Logs      = [System.Collections.Generic.List[string]]::new()
        Passwords = @{}
        # Everything that must never be in a log, a report or a backup.
        Secrets   = [System.Collections.Generic.List[string]]::new()
    }
}

function Get-LabPassword([string]$Login) {
    if (-not $Site.Passwords.ContainsKey($Login)) {
        # The policy refuses passwords that contain the login.
        $Site.Passwords[$Login] = "lab phrase $([guid]::NewGuid().ToString('N').Substring(0, 12)) no $($Site.Passwords.Count + 10)"
        $Site.Secrets.Add($Site.Passwords[$Login])
    }
    $Site.Passwords[$Login]
}

function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}) {
    $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
    foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
    [LabHttp]::Send($Site.Client, $Method, "$($Site.Origin)$Path", $(if ($Body) { $Body } else { [NullString]::Value }), $dict)
}

# The raw reply of a request made as a signed-in person.
function Send-As($Session, [string]$Method, [string]$Path, $Body = $null, [hashtable]$Extra = @{}) {
    $headers = @{ Cookie = "__Host-rag_session=$($Session.Token)" } + $Extra
    if ($Method -ne 'GET') { $headers.Origin = $Site.Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
    Send $Method $Path $(if ($null -ne $Body) { $Body | ConvertTo-Json -Compress -Depth 8 }) $headers
}

# The same, with the status it must have. Returns the parsed body and ETag.
function As($Session, [string]$Method, [string]$Path, $Body = $null, [int]$Expected = 200, [hashtable]$Extra = @{}) {
    $reply = Send-As $Session $Method $Path $Body $Extra
    if ($reply.Status -ne $Expected) { throw "$Method $(($Path -split '/')[-1]) answered $($reply.Status) $($reply.Error), expected $Expected" }
    [pscustomobject]@{ Json = $(if ($reply.Body) { $reply.Body | ConvertFrom-Json -Depth 30 }); ETag = $reply.Headers['ETag'] }
}

function Send-Login([string]$Login) {
    Send 'POST' '/api/v1/auth/login' (@{ login = $Login; password = Get-LabPassword $Login } | ConvertTo-Json -Compress) @{ Origin = $Site.Origin }
}

function Sign-In([string]$Login) {
    $reply = Send-Login $Login
    if ($reply.Status -ne 200) { throw "sign-in of $Login answered $($reply.Status) $($reply.Error)" }
    $cookie = $reply.SetCookies | Where-Object { $_ -like '__Host-rag_session=*' } | Select-Object -First 1
    $session = [pscustomobject]@{ Login = $Login; Token = ($cookie -split ';')[0].Substring('__Host-rag_session='.Length); Csrf = [string]($reply.Body | ConvertFrom-Json).csrf_token }
    $Site.Secrets.Add($session.Token); $Site.Secrets.Add($session.Csrf)
    $session
}

function Start-Hub([string]$DataRoot, [hashtable]$Environment = @{}, [switch]$MayFail) {
    $name = "hub-$($Site.Logs.Count)"
    $out = Join-Path $Site.WorkDir "$name.stdout.log"; $err = Join-Path $Site.WorkDir "$name.stderr.log"
    $Site.Logs.Add($out); $Site.Logs.Add($err)
    $saved = @{}
    foreach ($key in $Environment.Keys) { $saved[$key] = [Environment]::GetEnvironmentVariable($key); [Environment]::SetEnvironmentVariable($key, $Environment[$key]) }
    try {
        $process = Start-LabHub -Exe $Site.Exe -StdoutLog $out -StderrLog $err -Arguments @('run', '--profile', 'lan', '--bind', "127.0.0.1:$($Site.Port)", '--public-origin', $Site.Origin,
            '--allow-subnet', '127.0.0.0/8', '--tls-cert', $Site.Files['server.pem'], '--tls-key', $Site.Files['server.key'], '--tls-ca', $Site.Files['ca.pem'], '--data-root', $DataRoot)
    }
    finally { foreach ($key in $saved.Keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key]) } }
    $deadline = (Get-Date).AddSeconds(30)
    do { Start-Sleep -Milliseconds 100; $ready = Send 'GET' '/readyz' } while ($ready.Status -ne 200 -and -not $process.HasExited -and (Get-Date) -lt $deadline)
    if ($ready.Status -ne 200) {
        if ($MayFail) { return $process }
        Stop-LabHub $process
        throw "the Hub did not become ready: status $($ready.Status)"
    }
    $process
}

function New-LabUser($Operator, [string]$Login) {
    [string](As $Operator 'POST' '/api/v1/users' @{ login = $Login; display_name = $Login; password = Get-LabPassword $Login } 201).Json.user.id
}

function Wait-LabJob($Session, [string]$Project, [string]$Job, [int]$Seconds = 30) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    do {
        $state = [string](As $Session 'GET' "/api/v1/projects/$Project/jobs/$Job").Json.job.state
        if ($state -notin 'queued', 'indexing', 'validating') { return $state }
        Start-Sleep -Milliseconds 30
    } while ($watch.Elapsed.TotalSeconds -lt $Seconds)
    throw "a job is still $state after $Seconds s"
}

# Publishes a draft of a document and waits for it.
function Publish-Draft($Session, [string]$Project, [string]$Document, [string]$Draft) {
    $meta = As $Session 'GET' "/api/v1/projects/$Project/documents/$Document"
    $head = $meta.Json.document.head
    $job = (As $Session 'POST' "/api/v1/projects/$Project/documents/$Document/publish" @{ draft_id = $Draft; base_revision_id = $(if ($head) { $head.revision_id }) } 202 @{ 'If-Match' = $meta.ETag; 'Idempotency-Key' = 'lab-' + [guid]::NewGuid().ToString('N') }).Json.job.id
    $state = Wait-LabJob $Session $Project $job
    if ($state -ne 'published') { throw "publishing ended as $state" }
}

function New-Published($Session, [string]$Project, [string]$Path, [string]$Text, [bool]$Restricted = $false) {
    $made = (As $Session 'POST' "/api/v1/projects/$Project/documents" @{ path = $Path; content = $Text; restricted = $Restricted } 201).Json
    Publish-Draft $Session $Project $made.document.id $made.draft.id
    [string]$made.document.id
}

function Publish-Again($Session, [string]$Project, [string]$Document, [string]$Text) {
    $draft = [string](As $Session 'POST' "/api/v1/projects/$Project/documents/$Document/drafts" @{ content = $Text } 201).Json.draft.id
    Publish-Draft $Session $Project $Document $draft
}

# A device of one person for one project: a code on the Web, claimed by
# rag-bridge.exe, confirmed on the Web. Returns what rag-mcp.exe needs.
function New-LabDevice($Session, [string]$Project) {
    $pairing = (As $Session 'POST' '/api/v1/pairings' @{ project_id = $Project; channel = 'internal'; device_label = $Session.Login } 201).Json.pairing
    $Site.Secrets.Add($pairing.code)
    $bridgeHome = Join-Path $Site.WorkDir ('bridge-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
    $folder = "$bridgeHome-repo"
    $null = New-Item -ItemType Directory -Path $folder
    $info = [System.Diagnostics.ProcessStartInfo]::new($Site.BridgeExe)
    foreach ($argument in @('pair', '--hub', $Site.Origin, '--project', $Project, '--device-name', $Session.Login, '--ca-file', $Site.Files['ca.pem'], '--resolve', '127.0.0.1')) { $info.ArgumentList.Add($argument) }
    $info.UseShellExecute = $false; $info.RedirectStandardInput = $true; $info.RedirectStandardOutput = $true; $info.RedirectStandardError = $true
    $info.Environment['RAG_BRIDGE_HOME'] = $bridgeHome
    $process = [System.Diagnostics.Process]::Start($info)
    $out = $process.StandardOutput.ReadToEndAsync(); $err = $process.StandardError.ReadToEndAsync()
    try {
        $process.StandardInput.WriteLine($pairing.code); $process.StandardInput.Close()
        $deadline = (Get-Date).AddSeconds(20)
        while ((As $Session 'GET' "/api/v1/pairings/$($pairing.id)").Json.pairing.state -ne 'claimed') {
            if ($process.HasExited -or (Get-Date) -gt $deadline) { throw "$($Session.Login) never claimed its code: $($err.Result)" }
            Start-Sleep -Milliseconds 50
        }
        $null = As $Session 'POST' "/api/v1/pairings/$($pairing.id)/confirm" @{ project_id = $Project } 201
        if (-not $process.WaitForExit(30000)) { throw 'rag-bridge pair did not exit' }
        if ($process.ExitCode -ne 0) { throw "rag-bridge pair exit $($process.ExitCode)" }
    }
    finally { if (-not $process.HasExited) { $process.Kill() } }
    $binding = [string]($out.Result | ConvertFrom-Json).binding_id
    # `rag-bridge connect` approves folders for cloud hosts only; a lab
    # client on channel internal gets its folder approved here.
    $bindings = Join-Path $bridgeHome 'bindings.json'
    $stored = Get-Content -LiteralPath $bindings -Raw | ConvertFrom-Json -Depth 20
    foreach ($row in $stored.bindings) { $row | Add-Member -NotePropertyName roots -NotePropertyValue @($folder) -Force }
    [System.IO.File]::WriteAllText($bindings, ($stored | ConvertTo-Json -Depth 20))
    [pscustomobject]@{ Name = $Session.Login; Binding = $binding; Home = $bridgeHome; Folder = $folder }
}

# rag-mcp.exe on that device, spoken to as an AI host does.
function Open-LabClient($Device) {
    $client = [BenchClient]::new($Device.Name, $Site.McpExe, $Device.Binding, $Device.Home, $Device.Folder)
    $client.Open()
    $client
}

# One search over MCP. `Leak` tells whether one of $Forbidden came back.
function Ask-Lab($Client, [string]$Query, [string[]]$Forbidden = @(), [string]$Mode = 'keyword') {
    $question = [BenchQuestion]::new(); $question.Query = $Query
    $Client.Search('lab', $Mode, $question, $null, [string[]]$Forbidden, 30000)
}

# Files under a folder whose bytes hold one of the words. Latin-1 maps every
# byte to one character, so UTF-8 words are looked up byte by byte.
function Find-InFiles([string]$Folder, [string[]]$Words) {
    $latin = [System.Text.Encoding]::Latin1
    $needles = @($Words | Where-Object { $_ } | Select-Object -Unique | ForEach-Object { $latin.GetString([System.Text.Encoding]::UTF8.GetBytes($_)) })
    foreach ($file in Get-ChildItem -LiteralPath $Folder -File -Recurse -ErrorAction SilentlyContinue) {
        $stream = [System.IO.FileStream]::new($file.FullName, 'Open', 'Read', 'ReadWrite,Delete')
        try { $bytes = [byte[]]::new($stream.Length); $null = $stream.ReadAtLeast($bytes, $bytes.Length, $false) } finally { $stream.Dispose() }
        $text = $latin.GetString($bytes)
        foreach ($needle in $needles) { if ($text.Contains($needle, [StringComparison]::Ordinal)) { $file.FullName; break } }
    }
}
