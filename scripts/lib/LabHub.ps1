# Lab helpers for end-to-end smokes over HTTPS on loopback (L04 onwards):
# a lab CA and server certificate made with .NET in a temporary folder
# (never installed in a certificate store), an HTTPS client that trusts only
# that CA and connects every host name to 127.0.0.1, and a way to run the
# real rag-hub.exe with the lan profile. Nothing here touches the firewall,
# a service or a certificate store.
#
# smoke-auth.ps1 (L02) carries its own copy of the same pieces.

Set-StrictMode -Version Latest

if (-not ('LabHttp' -as [type])) {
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

    public static LabReply Send(HttpClient client, string method, string url, string body, Dictionary<string, string> headers) {
        var reply = new LabReply();
        try {
            var request = new HttpRequestMessage(new HttpMethod(method), url);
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
}

$script:LabX509 = 'System.Security.Cryptography.X509Certificates'

function New-LabEcKey { [System.Security.Cryptography.ECDsa]::Create([System.Security.Cryptography.ECCurve+NamedCurves]::nistP256) }

function New-LabCa([string]$Name) {
    $key = New-LabEcKey
    $request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new("CN=$Name", $key, [System.Security.Cryptography.HashAlgorithmName]::SHA256)
    $request.CertificateExtensions.Add((New-Object "$script:LabX509.X509BasicConstraintsExtension" $true, $false, 0, $true))
    $usage = [System.Security.Cryptography.X509Certificates.X509KeyUsageFlags]::KeyCertSign -bor [System.Security.Cryptography.X509Certificates.X509KeyUsageFlags]::CrlSign
    $request.CertificateExtensions.Add((New-Object "$script:LabX509.X509KeyUsageExtension" $usage, $true))
    $request.CertificateExtensions.Add((New-Object "$script:LabX509.X509SubjectKeyIdentifierExtension" $request.PublicKey, $false))
    $now = [DateTimeOffset]::UtcNow
    return $request.CreateSelfSigned($now.AddDays(-1), $now.AddDays(30))
}

function New-LabLeaf($Ca, [string]$Name) {
    $key = New-LabEcKey
    $request = [System.Security.Cryptography.X509Certificates.CertificateRequest]::new("CN=$Name", $key, [System.Security.Cryptography.HashAlgorithmName]::SHA256)
    $san = [System.Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder]::new()
    $address = $null
    if ([System.Net.IPAddress]::TryParse($Name, [ref]$address)) { $san.AddIpAddress($address) } else { $san.AddDnsName($Name) }
    $request.CertificateExtensions.Add($san.Build($true))
    $request.CertificateExtensions.Add((New-Object "$script:LabX509.X509BasicConstraintsExtension" $false, $false, 0, $true))
    $request.CertificateExtensions.Add((New-Object "$script:LabX509.X509KeyUsageExtension" ([System.Security.Cryptography.X509Certificates.X509KeyUsageFlags]::DigitalSignature), $true))
    $eku = [System.Security.Cryptography.OidCollection]::new()
    $null = $eku.Add([System.Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.1'))
    $request.CertificateExtensions.Add((New-Object "$script:LabX509.X509EnhancedKeyUsageExtension" $eku, $false))
    $request.CertificateExtensions.Add([System.Security.Cryptography.X509Certificates.X509AuthorityKeyIdentifierExtension]::CreateFromCertificate($Ca, $true, $false))
    $now = [DateTimeOffset]::UtcNow
    $serial = [byte[]]::new(16); [System.Security.Cryptography.RandomNumberGenerator]::Fill($serial); $serial[0] = $serial[0] -band 0x7f
    $cert = $request.Create($Ca, $now.AddDays(-1), $now.AddDays(7), $serial)
    # SHA-256 of the SubjectPublicKeyInfo, base64: the pin format Edge takes.
    $spki = [Convert]::ToBase64String([System.Security.Cryptography.SHA256]::HashData($cert.PublicKey.ExportSubjectPublicKeyInfo()))
    [pscustomobject]@{ CertPem = $cert.ExportCertificatePem(); KeyPem = $key.ExportPkcs8PrivateKeyPem(); Spki = $spki }
}

function Get-FreeLoopbackPort {
    $probe = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $probe.Start()
    try { return $probe.LocalEndpoint.Port } finally { $probe.Stop() }
}

function Invoke-LabHubCommand {
    # Runs rag-hub.exe to completion (admin commands); stdin optional.
    param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string[]]$Arguments, [string]$StdIn = $null, [int]$TimeoutSec = 60)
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

function Start-LabHub {
    # Starts the lan Hub in the background; logs are appended to the given
    # files. Returns the Process (its Handle is taken so ExitCode stays readable).
    param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string[]]$Arguments, [Parameter(Mandatory)][string]$StdoutLog, [Parameter(Mandatory)][string]$StderrLog)
    $savedLog = $env:RAG_HUB_LOG; $savedRoot = $env:RAG_HUB_DATA_ROOT
    $env:RAG_HUB_LOG = 'debug'; $env:RAG_HUB_DATA_ROOT = $null
    try {
        $quoted = $Arguments | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }
        $process = Start-Process -FilePath $Exe -ArgumentList $quoted -RedirectStandardOutput $StdoutLog -RedirectStandardError $StderrLog -PassThru -WindowStyle Hidden
        $null = $process.Handle
        return $process
    }
    finally { $env:RAG_HUB_LOG = $savedLog; $env:RAG_HUB_DATA_ROOT = $savedRoot }
}

function Stop-LabHub($Process) {
    if ($Process -and -not $Process.HasExited) { $Process.Kill(); $Process.WaitForExit() }
}
