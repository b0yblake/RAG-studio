#Requires -Version 7.2
<#
.SYNOPSIS
L02 end-to-end check: sign-in and access separation over lab HTTPS.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-auth.ps1 -Profile lab

Runs the real rag-hub.exe with the lan profile on loopback only:

- generates a lab CA and a server certificate for rag.lab.test in a
  temporary folder with .NET CertificateRequest (nothing is installed in a
  certificate store, the firewall is not touched);
- refuses to start with an expired certificate or without an operator;
- creates the first operator from the console (password on stdin);
- talks HTTPS through a client that trusts only the lab CA and maps
  rag.lab.test to 127.0.0.1;
- checks sign-in, independent sessions, CSRF and Origin, Host, no CORS,
  project and membership separation, revocation on the next request;
- signs in through the real Web UI in headless Edge over the same HTTPS:
  Edge first refuses the lab certificate (nothing is installed), then runs
  in a throw-away profile that trusts only the lab server key
  (--ignore-certificate-errors-spki-list) and cannot resolve any other host;
- checks that the Hub listens on exactly one port and that logs and the
  database files hold no password, session token or CSRF token.

Exit codes: 0 PASS · 1 FAIL · 2 usage or environment error.
Report: artifacts/checks/L02-smoke/<run>/result.json (filtered paths).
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
. (Join-Path $PSScriptRoot 'lib/WebRender.ps1')

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("smoke-auth: $Message")
    exit 2
}

if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L02-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$HostName = 'rag.lab.test'
$Passwords = @{
    # Lab-only values; the policy refuses passwords that contain the login.
    operator = 'smoke lab passphrase number 01'
    usera    = 'smoke lab passphrase number 02'
    userb    = 'smoke lab passphrase number 03'
    admin1   = 'smoke lab passphrase number 04'
    outsider = 'smoke lab passphrase number 05'
}
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }

$Checks = [System.Collections.Generic.List[object]]::new()
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    $mark = if ($Ok) { 'PASS' } else { 'FAIL' }
    Write-Host ("  {0,-4} {1}{2}" -f $mark, $Name, $(if ($Detail -and -not $Ok) { " — $Detail" } else { '' }))
}

# ------------------------------------------------------------------ build
Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build -p rag-hub --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage "cargo build failed (see $(Join-Path $RunDir 'build.log'))" }
    if (-not (Test-Path -LiteralPath 'apps/web/node_modules')) {
        & npm.cmd --prefix apps/web ci 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8 -Append
        if ($LASTEXITCODE -ne 0) { Exit-Usage 'npm ci for apps/web failed (see build.log)' }
    }
    & npm.cmd --prefix apps/web run build 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8 -Append
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'web build failed (see build.log)' }
}
finally { Pop-Location }
$Exe = Join-Path $metadata.target_directory 'debug/rag-hub.exe'
if (-not (Test-Path -LiteralPath $Exe)) { Exit-Usage 'rag-hub.exe not found after build' }
$WebDir = Join-Path $RepoRoot 'apps/web/dist'
if (-not (Test-Path -LiteralPath (Join-Path $WebDir 'index.html'))) { Exit-Usage 'apps/web/dist/index.html not found after build' }
if (-not (Find-EdgeBrowser)) { Exit-Usage 'Microsoft Edge is needed for the Web UI part of the smoke' }

# ------------------------------------------------------- lab HTTPS client
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Http;
using System.Net.Security;
using System.Net.Sockets;
using System.Security.Cryptography.X509Certificates;
using System.Text;

public sealed class LabReply {
    public int Status;
    public string Body = "";
    public List<string> SetCookies = new List<string>();
    public Dictionary<string, string> Headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
    public string Error = "";
}

// HTTPS client for the lab: trusts only the given CA (custom root trust,
// name must match), connects every host name to 127.0.0.1:port.
public static class LabHttp {
    public static HttpClient Create(byte[] caDer, int port) {
        X509Certificate2 ca = X509CertificateLoader.LoadCertificate(caDer);
        var handler = new SocketsHttpHandler {
            UseCookies = false,
            AllowAutoRedirect = false,
            UseProxy = false,
            ConnectCallback = async (context, token) => {
                var socket = new Socket(SocketType.Stream, ProtocolType.Tcp) { NoDelay = true };
                await socket.ConnectAsync(new IPEndPoint(IPAddress.Loopback, port), token);
                return new NetworkStream(socket, true);
            },
            SslOptions = new SslClientAuthenticationOptions {
                RemoteCertificateValidationCallback = (sender, certificate, chain, errors) => Validate(ca, certificate, errors)
            }
        };
        return new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(30) };
    }

    static bool Validate(X509Certificate2 ca, X509Certificate certificate, SslPolicyErrors errors) {
        if (certificate == null) return false;
        if ((errors & (SslPolicyErrors.RemoteCertificateNameMismatch | SslPolicyErrors.RemoteCertificateNotAvailable)) != 0) return false;
        using (var custom = new X509Chain()) {
            custom.ChainPolicy.TrustMode = X509ChainTrustMode.CustomRootTrust;
            custom.ChainPolicy.CustomTrustStore.Add(ca);
            custom.ChainPolicy.RevocationMode = X509RevocationMode.NoCheck;
            return custom.Build(X509CertificateLoader.LoadCertificate(certificate.GetRawCertData()));
        }
    }

    // TLS done here with SNI = tlsName (same validation), so the request may
    // carry any Host header: used to check the Hub's own Host rule. Use an
    // http:// URL with this client; the stream is already TLS.
    public static HttpClient CreateWithTlsName(byte[] caDer, int port, string tlsName) {
        X509Certificate2 ca = X509CertificateLoader.LoadCertificate(caDer);
        var handler = new SocketsHttpHandler {
            UseCookies = false,
            AllowAutoRedirect = false,
            UseProxy = false,
            ConnectCallback = async (context, token) => {
                var socket = new Socket(SocketType.Stream, ProtocolType.Tcp) { NoDelay = true };
                await socket.ConnectAsync(new IPEndPoint(IPAddress.Loopback, port), token);
                var tls = new SslStream(new NetworkStream(socket, true), false, (sender, certificate, chain, errors) => Validate(ca, certificate, errors));
                await tls.AuthenticateAsClientAsync(new SslClientAuthenticationOptions { TargetHost = tlsName }, token);
                return tls;
            }
        };
        return new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(30) };
    }

    public static LabReply Send(HttpClient client, string method, string url, string hostHeader, string body, Dictionary<string, string> headers) {
        var reply = new LabReply();
        try {
            var request = new HttpRequestMessage(new HttpMethod(method), url);
            if (!string.IsNullOrEmpty(hostHeader)) request.Headers.Host = hostHeader;
            foreach (var pair in headers) request.Headers.TryAddWithoutValidation(pair.Key, pair.Value);
            if (body != null) request.Content = new StringContent(body, Encoding.UTF8, "application/json");
            using (var response = client.Send(request)) {
                reply.Status = (int)response.StatusCode;
                foreach (var header in response.Headers) {
                    if (header.Key.Equals("Set-Cookie", StringComparison.OrdinalIgnoreCase)) reply.SetCookies.AddRange(header.Value);
                    else reply.Headers[header.Key] = string.Join(",", header.Value);
                }
                foreach (var header in response.Content.Headers) reply.Headers[header.Key] = string.Join(",", header.Value);
                reply.Body = response.Content.ReadAsStringAsync().GetAwaiter().GetResult();
            }
        } catch (Exception error) {
            reply.Status = 0;
            reply.Error = error.GetType().Name;
        }
        return reply;
    }
}
'@

# ------------------------------------------------------------ lab PKI (.NET)
$X509 = 'System.Security.Cryptography.X509Certificates'
function New-EcKey { [System.Security.Cryptography.ECDsa]::Create([System.Security.Cryptography.ECCurve+NamedCurves]::nistP256) }

function New-LabCa([string]$Name) {
    $key = New-EcKey
    $request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new("CN=$Name", $key, [System.Security.Cryptography.HashAlgorithmName]::SHA256)
    $request.CertificateExtensions.Add((New-Object "$X509.X509BasicConstraintsExtension" $true, $false, 0, $true))
    $usage = [System.Security.Cryptography.X509Certificates.X509KeyUsageFlags]::KeyCertSign -bor [System.Security.Cryptography.X509Certificates.X509KeyUsageFlags]::CrlSign
    $request.CertificateExtensions.Add((New-Object "$X509.X509KeyUsageExtension" $usage, $true))
    $request.CertificateExtensions.Add((New-Object "$X509.X509SubjectKeyIdentifierExtension" $request.PublicKey, $false))
    $now = [DateTimeOffset]::UtcNow
    # Starts in the past so an already-expired leaf can be issued for the test.
    return $request.CreateSelfSigned($now.AddDays(-60), $now.AddDays(30))
}

function New-LabLeaf($Ca, [string]$Name, [switch]$Expired) {
    $key = New-EcKey
    $request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new("CN=$Name", $key, [System.Security.Cryptography.HashAlgorithmName]::SHA256)
    $san = [System.Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder]::new()
    $san.AddDnsName($Name)
    $request.CertificateExtensions.Add($san.Build($true))
    $request.CertificateExtensions.Add((New-Object "$X509.X509BasicConstraintsExtension" $false, $false, 0, $true))
    $request.CertificateExtensions.Add((New-Object "$X509.X509KeyUsageExtension" ([System.Security.Cryptography.X509Certificates.X509KeyUsageFlags]::DigitalSignature), $true))
    $eku = [System.Security.Cryptography.OidCollection]::new()
    $null = $eku.Add([System.Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.1'))
    $request.CertificateExtensions.Add((New-Object "$X509.X509EnhancedKeyUsageExtension" $eku, $false))
    $request.CertificateExtensions.Add([System.Security.Cryptography.X509Certificates.X509AuthorityKeyIdentifierExtension]::CreateFromCertificate($Ca, $true, $false))
    $now = [DateTimeOffset]::UtcNow
    $notBefore, $notAfter = if ($Expired) { $now.AddDays(-20), $now.AddDays(-10) } else { $now.AddDays(-1), $now.AddDays(7) }
    $serial = [byte[]]::new(16); [System.Security.Cryptography.RandomNumberGenerator]::Fill($serial); $serial[0] = $serial[0] -band 0x7f
    $cert = $request.Create($Ca, $notBefore, $notAfter, $serial)
    # SHA-256 of the SubjectPublicKeyInfo, base64: the pin format Edge takes.
    $spki = [Convert]::ToBase64String([System.Security.Cryptography.SHA256]::HashData($cert.PublicKey.ExportSubjectPublicKeyInfo()))
    [pscustomobject]@{ CertPem = $cert.ExportCertificatePem(); KeyPem = $key.ExportPkcs8PrivateKeyPem(); Spki = $spki }
}

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ("rag-smoke-" + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$hub = $null
$result = 'FAIL'
try {
    Write-Host "smoke-auth -Profile $Profile · run $RunId"
    $ca = New-LabCa 'RAG Studio smoke CA'
    $otherCa = New-LabCa 'Unrelated smoke CA'
    $leaf = New-LabLeaf $ca $HostName
    $expired = New-LabLeaf $ca $HostName -Expired
    $files = @{}
    foreach ($item in @(@('ca.pem', $ca.ExportCertificatePem()), @('server.pem', $leaf.CertPem), @('server.key', $leaf.KeyPem), @('expired.pem', $expired.CertPem), @('expired.key', $expired.KeyPem))) {
        $path = Join-Path $WorkDir $item[0]
        Set-Content -LiteralPath $path -Value $item[1] -Encoding ascii -NoNewline
        $files[$item[0]] = $path
    }
    Add-Check 'lab CA and server certificate generated in a temporary folder (no certificate store)' $true

    $probe = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $probe.Start(); $Port = $probe.LocalEndpoint.Port; $probe.Stop()
    $Origin = "https://${HostName}:$Port"
    $DataRoot = Join-Path $WorkDir 'hub'

    function Get-LanArgs([string]$Cert, [string]$Key, [string]$Root) {
        @('run', '--profile', 'lan', '--bind', "127.0.0.1:$Port", '--public-origin', $Origin, '--allow-subnet', '127.0.0.0/8',
            '--tls-cert', $Cert, '--tls-key', $Key, '--tls-ca', $files['ca.pem'], '--data-root', $Root, '--web-dir', $WebDir)
    }

    function Invoke-Hub([string[]]$Arguments, [string]$StdIn = $null, [int]$TimeoutSec = 60) {
        $info = [System.Diagnostics.ProcessStartInfo]::new($Exe)
        foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
        $info.UseShellExecute = $false
        $info.RedirectStandardInput = $true
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        $info.Environment.Remove('RAG_HUB_DATA_ROOT') | Out-Null
        $process = [System.Diagnostics.Process]::Start($info)
        if ($null -ne $StdIn) { $process.StandardInput.WriteLine($StdIn) }
        $process.StandardInput.Close()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutSec * 1000)) { $process.Kill(); throw "rag-hub $($Arguments[0]) did not exit" }
        [pscustomobject]@{ Code = $process.ExitCode; Out = $stdout.Result; Err = $stderr.Result }
    }

    # ----------------------------------------- configuration checked first
    $run = Invoke-Hub (Get-LanArgs $files['expired.pem'] $files['expired.key'] $DataRoot)
    Add-Check 'expired certificate: Hub refuses to start (exit 4)' ($run.Code -eq 4) "exit $($run.Code)"
    $run = Invoke-Hub (Get-LanArgs $files['server.pem'] $files['server.key'] $DataRoot)
    Add-Check 'no Hub operator yet: lan profile refuses to start (exit 4)' ($run.Code -eq 4) "exit $($run.Code)"

    $run = Invoke-Hub @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) 'short'
    Add-Check 'weak first-operator password refused (exit 2)' ($run.Code -eq 2) "exit $($run.Code)"
    $run = Invoke-Hub @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) $Passwords.operator
    Add-Check 'first operator created from the local console (exit 0)' ($run.Code -eq 0) "exit $($run.Code): $(($run.Err -split "`n")[0])"

    # ----------------------------------------------------------- start Hub
    $stdoutLog = Join-Path $WorkDir 'hub.stdout.log'
    $stderrLog = Join-Path $WorkDir 'hub.stderr.log'
    $savedLog = $env:RAG_HUB_LOG; $savedRoot = $env:RAG_HUB_DATA_ROOT
    $env:RAG_HUB_LOG = 'debug'; $env:RAG_HUB_DATA_ROOT = $null
    try {
        $hub = Start-Process -FilePath $Exe -ArgumentList ((Get-LanArgs $files['server.pem'] $files['server.key'] $DataRoot) | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }) `
            -RedirectStandardOutput $stdoutLog -RedirectStandardError $stderrLog -PassThru -WindowStyle Hidden
    }
    finally { $env:RAG_HUB_LOG = $savedLog; $env:RAG_HUB_DATA_ROOT = $savedRoot }

    $caDer = $ca.RawData
    $client = [LabHttp]::Create($caDer, $Port)
    function Send([string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Headers = @{}, [string]$HostHeader = $null, $Client = $client, [string]$Url = $null) {
        $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
        foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
        $target = if ($Url) { $Url } else { "$Origin$Path" }
        [LabHttp]::Send($Client, $Method, $target, $HostHeader, $Body, $dict)
    }

    $deadline = (Get-Date).AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 200
        $ready = Send 'GET' '/readyz'
    } while ($ready.Status -ne 200 -and -not $hub.HasExited -and (Get-Date) -lt $deadline)
    Add-Check 'lan Hub ready over HTTPS with the lab CA' ($ready.Status -eq 200) "status $($ready.Status) $($ready.Error)"
    if ($ready.Status -ne 200) { throw 'Hub did not become ready' }

    $listening = @(Get-NetTCPConnection -State Listen -OwningProcess $hub.Id -ErrorAction SilentlyContinue | Select-Object -ExpandProperty LocalPort -Unique)
    Add-Check 'Hub process listens on exactly one port (no DB, model or worker port)' ($listening.Count -eq 1 -and $listening[0] -eq $Port) "ports: $($listening -join ',')"
    $listenAddr = @(Get-NetTCPConnection -State Listen -OwningProcess $hub.Id -ErrorAction SilentlyContinue | Select-Object -ExpandProperty LocalAddress -Unique)
    Add-Check 'the only listener is on loopback in the lab' ($listenAddr.Count -eq 1 -and $listenAddr[0] -eq '127.0.0.1') "addresses: $($listenAddr -join ',')"

    $run = Invoke-Hub @('admin', 'create-operator', '--login', 'second-op', '--password-stdin', '--data-root', $DataRoot) $Passwords.operator
    Add-Check 'console admin refused while the Hub runs (exit 3)' ($run.Code -eq 3) "exit $($run.Code)"

    # ------------------------------------------------- TLS, Host, CORS
    $distrust = [LabHttp]::Create($otherCa.RawData, $Port)
    $r = Send 'GET' '/healthz' -Client $distrust
    Add-Check 'client trusting another CA cannot connect' ($r.Status -eq 0) "status $($r.Status)"
    $r = Send 'GET' '/healthz' -Url "https://other.lab.test:$Port/healthz"
    Add-Check 'certificate for the wrong host name is refused by the client' ($r.Status -eq 0) "status $($r.Status)"
    $r = Send 'GET' '/healthz'
    Add-Check 'HSTS sent over lab HTTPS' ($r.Status -eq 200 -and $r.Headers['Strict-Transport-Security'] -eq 'max-age=31536000') "status $($r.Status)"
    $sniClient = [LabHttp]::CreateWithTlsName($caDer, $Port, $HostName)
    $r = Send 'GET' '/healthz' -Client $sniClient -Url "http://${HostName}:$Port/healthz"
    $control = $r.Status
    $r = Send 'GET' '/healthz' -Client $sniClient -Url "http://${HostName}:$Port/healthz" -HostHeader 'evil.example'
    Add-Check 'valid TLS but another Host header is refused by the Hub (421)' ($control -eq 200 -and $r.Status -eq 421) "control $control, evil host $($r.Status)"
    $r = Send 'OPTIONS' '/api/v1/auth/login' -Headers @{ Origin = 'https://evil.example'; 'Access-Control-Request-Method' = 'POST' }
    Add-Check 'preflight from another origin gets no CORS header' ($r.Status -ge 400 -and -not $r.Headers.ContainsKey('Access-Control-Allow-Origin')) "status $($r.Status)"
    foreach ($path in '/internal', '/debug/vars', '/metrics', '/api/v1/admin') {
        $r = Send 'GET' $path
        if ($r.Status -ne 404) { break }
    }
    Add-Check 'internal-looking endpoints are 404' ($r.Status -eq 404) "status $($r.Status)"

    # --------------------------------------------------------- sessions
    function Sign-In([string]$Login, [string]$Password, [string]$FromOrigin = $Origin) {
        $body = @{ login = $Login; password = $Password } | ConvertTo-Json -Compress
        $reply = Send 'POST' '/api/v1/auth/login' $body @{ Origin = $FromOrigin }
        $cookie = $reply.SetCookies | Where-Object { $_ -like '__Host-rag_session=*' } | Select-Object -First 1
        $token = if ($cookie) { ($cookie -split ';')[0].Substring('__Host-rag_session='.Length) } else { $null }
        $csrf = if ($reply.Status -eq 200) { ($reply.Body | ConvertFrom-Json).csrf_token } else { $null }
        if ($token) { $Secrets.Add($token) }
        if ($csrf) { $Secrets.Add($csrf) }
        [pscustomobject]@{ Reply = $reply; Cookie = $cookie; Token = $token; Csrf = $csrf }
    }
    function As($Session, [string]$Method, [string]$Path, [string]$Body = $null, [hashtable]$Extra = @{}) {
        $headers = @{ Cookie = "__Host-rag_session=$($Session.Token)" }
        if ($Method -ne 'GET') { $headers.Origin = $Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
        foreach ($key in $Extra.Keys) { if ($null -eq $Extra[$key]) { $headers.Remove($key) } else { $headers[$key] = $Extra[$key] } }
        Send $Method $Path $Body $headers
    }

    $bad = Sign-In 'operator' 'wrong smoke passphrase 99'
    $unknown = Sign-In 'nobody' $Passwords.operator
    Add-Check 'wrong password and unknown login get the same 401 answer' ($bad.Reply.Status -eq 401 -and $unknown.Reply.Status -eq 401 -and ($bad.Reply.Body | ConvertFrom-Json).error.code -eq 'invalid_credentials' -and ($bad.Reply.Body | ConvertFrom-Json).error.message -eq ($unknown.Reply.Body | ConvertFrom-Json).error.message) "status $($bad.Reply.Status)/$($unknown.Reply.Status)"
    $Secrets.Add('wrong smoke passphrase 99')
    $foreign = Sign-In 'operator' $Passwords.operator 'https://evil.example'
    Add-Check 'sign-in from another origin is refused (403)' ($foreign.Reply.Status -eq 403 -and -not $foreign.Token) "status $($foreign.Reply.Status)"

    $op = Sign-In 'operator' $Passwords.operator
    $flags = if ($op.Cookie) { $op.Cookie -split ';\s*' } else { @() }
    $csrfCookie = $op.Reply.SetCookies | Where-Object { $_ -like '__Host-rag_csrf=*' } | Select-Object -First 1
    Add-Check 'operator signs in; session cookie is __Host-, Secure, HttpOnly, SameSite=Strict, Path=/' ($op.Reply.Status -eq 200 -and ($flags -contains 'Secure') -and ($flags -contains 'HttpOnly') -and ($flags -contains 'SameSite=Strict') -and ($flags -contains 'Path=/') -and -not ($op.Cookie -match 'Domain=')) "status $($op.Reply.Status)"
    Add-Check 'CSRF cookie is Secure and readable by the page (not HttpOnly)' ($csrfCookie -and $csrfCookie -match '; Secure' -and $csrfCookie -notmatch 'HttpOnly')

    $ids = @{}
    foreach ($login in 'usera', 'userb', 'admin1', 'outsider') {
        $body = @{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress
        $r = As $op 'POST' '/api/v1/users' $body
        if ($r.Status -eq 201) { $ids[$login] = ($r.Body | ConvertFrom-Json).user.id }
    }
    Add-Check 'operator creates four lab accounts' ($ids.Count -eq 4) "created $($ids.Count)"
    $r = As $op 'POST' '/api/v1/projects' (@{ name = 'Smoke project'; admin_user_id = $ids.admin1 } | ConvertTo-Json -Compress)
    $project = if ($r.Status -eq 201) { ($r.Body | ConvertFrom-Json).project.id } else { $null }
    Add-Check 'operator creates a project with another account as admin' ([bool]$project) "status $($r.Status)"
    $r = As $op 'GET' "/api/v1/projects/$project"
    Add-Check 'operator role gives no project content (404)' ($r.Status -eq 404) "status $($r.Status)"

    $admin = Sign-In 'admin1' $Passwords.admin1
    $addA = As $admin 'POST' "/api/v1/projects/$project/members" (@{ login = 'usera'; role = 'editor' } | ConvertTo-Json -Compress)
    $addB = As $admin 'POST' "/api/v1/projects/$project/members" (@{ login = 'userb'; role = 'reader' } | ConvertTo-Json -Compress)
    Add-Check 'project admin adds an editor and a reader' ($addA.Status -eq 201 -and $addB.Status -eq 201) "status $($addA.Status)/$($addB.Status)"

    $a = Sign-In 'usera' $Passwords.usera
    $b = Sign-In 'userb' $Passwords.userb
    $meA = As $a 'GET' '/api/v1/me'; $meB = As $b 'GET' '/api/v1/me'
    Add-Check 'A and B are signed in at the same time with different sessions' ($meA.Status -eq 200 -and $meB.Status -eq 200 -and $a.Token -ne $b.Token -and ($meA.Body | ConvertFrom-Json).user.login -eq 'usera' -and ($meB.Body | ConvertFrom-Json).user.login -eq 'userb')

    $r = As $b 'POST' '/api/v1/me/password' '{"current_password":"x","new_password":"y"}' @{ Origin = 'https://evil.example' }
    Add-Check 'state-changing request from another origin fails (403 origin_rejected)' ($r.Status -eq 403 -and $r.Body -match 'origin_rejected') "status $($r.Status)"
    $r = As $b 'POST' '/api/v1/me/password' '{"current_password":"x","new_password":"y"}' @{ 'X-CSRF-Token' = $null }
    Add-Check 'state-changing request without the CSRF token fails (403 csrf_rejected)' ($r.Status -eq 403 -and $r.Body -match 'csrf_rejected') "status $($r.Status)"

    $outsider = Sign-In 'outsider' $Passwords.outsider
    $list = As $outsider 'GET' '/api/v1/projects'
    $real = As $outsider 'GET' "/api/v1/projects/$project"
    $fake = As $outsider 'GET' '/api/v1/projects/00000000-0000-4000-8000-000000000000'
    Add-Check 'outsider: empty list; known and random project IDs both 404' ($list.Status -eq 200 -and ($list.Body | ConvertFrom-Json).projects.Count -eq 0 -and $real.Status -eq 404 -and $fake.Status -eq 404 -and $real.Body -notmatch 'Smoke project') "list $($list.Status), real $($real.Status), fake $($fake.Status)"
    $r = As $b 'GET' "/api/v1/projects/$project/members"
    Add-Check 'reader cannot list members (403)' ($r.Status -eq 403) "status $($r.Status)"

    $before = (As $a 'GET' "/api/v1/projects/$project").Body | ConvertFrom-Json
    $r = As $admin 'PUT' "/api/v1/projects/$project/members/$($ids.usera)" '{"role":"reader"}'
    $after = (As $a 'GET' "/api/v1/projects/$project").Body | ConvertFrom-Json
    Add-Check "role change applies to A's existing session on the next request, policy_rev raised" ($r.Status -eq 200 -and $before.project.role -eq 'editor' -and $after.project.role -eq 'reader' -and $after.project.policy_rev -gt $before.project.policy_rev) "role $($before.project.role) -> $($after.project.role)"
    $r = As $admin 'DELETE' "/api/v1/projects/$project/members/$($ids.usera)"
    $gone = As $a 'GET' "/api/v1/projects/$project"
    Add-Check 'removed member gets 404 on the next request' ($r.Status -eq 204 -and $gone.Status -eq 404) "status $($r.Status)/$($gone.Status)"

    $r = As $op 'PATCH' "/api/v1/users/$($ids.userb)" '{"status":"disabled"}'
    $meB = As $b 'GET' '/api/v1/me'
    Add-Check "disabling B blocks B's existing session (401)" ($r.Status -eq 200 -and $meB.Status -eq 401) "status $($r.Status)/$($meB.Status)"

    $out = As $a 'POST' '/api/v1/auth/logout'
    $meA = As $a 'GET' '/api/v1/me'
    $meAdmin = As $admin 'GET' '/api/v1/me'
    Add-Check 'A signs out; A is 401, other sessions unaffected' ($out.Status -eq 204 -and $meA.Status -eq 401 -and $meAdmin.Status -eq 200) "status $($out.Status)/$($meA.Status)/$($meAdmin.Status)"

    # ------------------------------------- real Web UI in headless Edge
    # Edge resolves only the lab name (to 127.0.0.1); every other name fails,
    # so nothing leaves the machine. Its profile is thrown away afterwards.
    $resolver = "--host-resolver-rules=`"MAP $HostName 127.0.0.1,MAP * ~NOTFOUND`""
    function Enter-UiText($Session, [string]$Selector, [string]$Text) {
        $focused = Invoke-EdgeEval $Session "(() => { const el = document.querySelector('$Selector'); if (!el) return false; el.focus(); el.select(); return document.activeElement === el; })()"
        if ($focused -ne $true) { throw "Web UI field not found: $Selector" }
        $null = Invoke-EdgeCdp $Session 'Input.insertText' @{ text = $Text }
    }
    function Invoke-UiSignIn($Session, [string]$Login, [string]$Password) {
        if (-not (Wait-EdgeCondition $Session "document.querySelector('[data-testid=login-form]')")) { return $false }
        Enter-UiText $Session '[data-testid=login-form] input[name=login]' $Login
        Enter-UiText $Session '[data-testid=login-form] input[name=password]' $Password
        $null = Invoke-EdgeEval $Session "document.querySelector('[data-testid=login-form] button[type=submit]').click()"
        Wait-EdgeCondition $Session "document.querySelector('[data-testid=session-user]')"
    }
    function Get-UiCookies($Session) {
        $reply = Invoke-EdgeCdp $Session 'Network.getCookies' @{ urls = @("$Origin/") }
        $found = @($reply.result.cookies)
        foreach ($cookie in $found) { if ($cookie.value) { $Secrets.Add([string]$cookie.value) } }
        $found
    }

    $edge = $null
    try {
        $edge = Start-EdgeSession -ExtraArgs @($resolver)
        $nav = Invoke-EdgeCdp $edge 'Page.navigate' @{ url = "$Origin/" }
        $navError = if ($nav.PSObject.Properties['result'] -and $nav.result.PSObject.Properties['errorText']) { [string]$nav.result.errorText } else { '' }
        Add-Check 'Edge without a pin refuses the lab certificate (nothing installed in a certificate store)' ($navError -match 'CERT') "navigation error: '$navError'"
    }
    catch { Add-Check 'Edge certificate refusal check completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
    finally { Stop-EdgeSession $edge; $edge = $null }

    try {
        $edge = Start-EdgeSession -ExtraArgs @($resolver, "--ignore-certificate-errors-spki-list=$($leaf.Spki)")
        $null = Invoke-EdgeCdp $edge 'Network.enable'
        $null = Invoke-EdgeCdp $edge 'Page.navigate' @{ url = "$Origin/" }
        $formShown = Wait-EdgeCondition $edge "location.protocol === 'https:' && window.isSecureContext && document.querySelector('[data-testid=login-form]')"
        Add-Check 'Edge trusting only the lab server key shows the sign-in form over HTTPS (secure context)' $formShown

        $signedIn = Invoke-UiSignIn $edge 'admin1' $Passwords.admin1
        $who = [string](Invoke-EdgeEval $edge "document.querySelector('[data-testid=session-user]')?.textContent ?? ''")
        $listed = [string](Invoke-EdgeEval $edge "document.querySelector('[data-testid=project-list]')?.textContent ?? ''")
        Add-Check 'project admin signs in through the Web UI and sees the project' ($signedIn -and $who -match 'admin1' -and $listed -match 'Smoke project') "signed in $signedIn"

        $cookies = Get-UiCookies $edge
        $sessionCookie = $cookies | Where-Object { $_.name -eq '__Host-rag_session' } | Select-Object -First 1
        $pageCookies = [string](Invoke-EdgeEval $edge 'document.cookie')
        $cookieOk = $sessionCookie -and $sessionCookie.secure -and $sessionCookie.httpOnly -and $sessionCookie.sameSite -eq 'Strict' -and
            $sessionCookie.path -eq '/' -and $sessionCookie.domain -eq $HostName -and $pageCookies -match '__Host-rag_csrf=' -and $pageCookies -notmatch '__Host-rag_session'
        Add-Check 'Edge keeps the session cookie __Host-, Secure, HttpOnly, SameSite=Strict, host-only; page script cannot read it' $cookieOk "cookies: $(@($cookies | ForEach-Object { $_.name }) -join ',')"

        $uiToken = if ($sessionCookie) { [string]$sessionCookie.value } else { '' }
        $null = Invoke-EdgeEval $edge "document.querySelector('section[aria-labelledby=session-heading] button[type=button]').click()"
        $signedOut = Wait-EdgeCondition $edge "document.querySelector('[data-testid=login-form]')"
        $old = Send 'GET' '/api/v1/me' -Headers @{ Cookie = "__Host-rag_session=$uiToken" }
        $left = @(Get-UiCookies $edge | Where-Object { $_.name -eq '__Host-rag_session' })
        Add-Check 'signing out in the Web UI ends the session on the Hub and clears the cookie' ($signedOut -and $uiToken -and $old.Status -eq 401 -and $left.Count -eq 0) "signed out $signedOut, old cookie $($old.Status), cookies left $($left.Count)"

        $outsiderIn = Invoke-UiSignIn $edge 'outsider' $Passwords.outsider
        $none = Invoke-EdgeEval $edge "Boolean(document.querySelector('[data-testid=project-empty]')) && !document.body.textContent.includes('Smoke project')"
        $null = Get-UiCookies $edge
        Add-Check 'outsider signs in through the Web UI and sees no project' ($outsiderIn -and $none -eq $true) "signed in $outsiderIn"
    }
    catch { Add-Check 'Web UI check completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot) }
    finally { Stop-EdgeSession $edge; $edge = $null }

    # ------------------------------------------- stop, then scan for secrets
    $hub.Kill(); $hub.WaitForExit()
    $leaks = [System.Collections.Generic.List[string]]::new()
    $logText = (Get-Content -LiteralPath $stdoutLog -Raw -ErrorAction SilentlyContinue) + (Get-Content -LiteralPath $stderrLog -Raw -ErrorAction SilentlyContinue)
    Add-Check 'Hub debug log captured' ($logText -match 'hub listening')
    # Latin-1 maps every byte to one character, so ASCII secrets stay findable.
    $dbFiles = @(Get-ChildItem -LiteralPath (Join-Path $DataRoot 'db') -File)
    $dbText = ($dbFiles | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName, [System.Text.Encoding]::Latin1) }) -join "`n"
    Add-Check 'database files read after stop' ($dbFiles.Count -ge 1 -and $dbText.Length -gt 0) "files $($dbFiles.Count)"
    foreach ($secret in ($Secrets | Select-Object -Unique)) {
        if ($logText.Contains($secret)) { $leaks.Add('log') }
        if ($dbText.Contains($secret)) { $leaks.Add('database') }
    }
    Add-Check 'no password, session token or CSRF token in logs or database files' ($leaks.Count -eq 0) "found in: $(($leaks | Select-Object -Unique) -join ', ')"
    Add-Check 'no raw Cookie header in logs' (-not ($logText -match '(?i)cookie:\s'))

    $result = if (@($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot)
    $result = 'FAIL'
}
finally {
    if ($hub -and -not $hub.HasExited) { $hub.Kill(); $hub.WaitForExit() }
    Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue
}

$report = [ordered]@{
    check      = 'smoke-auth'
    profile    = $Profile
    run_id     = $RunId
    result     = $result
    finished   = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed     = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total      = $Checks.Count
    checks     = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope      = 'loopback only, lab CA in a temporary folder, no certificate store, no firewall change; headless Edge in a throw-away profile that trusts only the lab server key and resolves only the lab name'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-auth {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
