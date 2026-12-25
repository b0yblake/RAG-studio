#Requires -Version 5.1
<#
.SYNOPSIS
A small MCP test client for the UAT (LAN07): starts rag-mcp.exe in a folder
that is already approved and calls the three read-only tools once.

.DESCRIPTION
.\mcp-probe.ps1 -Binding <binding id> -Dir D:\work\payment-service -Query "ALPHA731" -Expect "48"

Run it on machine B, next to rag-mcp.exe (or give -McpExe), with the binding
that `rag-bridge connect --apply` approved for the folder. It calls
index_status, search_knowledge and get_chunk for the first hit, and prints
one JSON object: project, channel, snapshot, path, revision, lines, bytes and
milliseconds of each call, whether -Expect was in the sources, and every
address rag-mcp.exe connected to, read from the TCP table without a pause. With
-AlsoWatch it lists the addresses of another process on this machine too, such
as a lab Hub. It is not an AI and needs no Internet:
with the WAN cut and the LAN kept, it must still answer.

It changes nothing, on this machine or on the Hub, and never prints a token.
The source text is printed only with -ShowText.

Exit codes: 0 every tool answered (and -Expect was found) - 1 otherwise -
2 usage error.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9-]{8,64}$')][string]$Binding,
    [Parameter(Mandatory)][string]$Dir,
    [Parameter(Mandatory)][ValidateLength(1, 512)][string]$Query,
    [string]$Expect,
    [string]$McpExe = (Join-Path $PSScriptRoot 'rag-mcp.exe'),
    [int]$AlsoWatch = 0,
    [switch]$ShowText
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
$utf8 = New-Object System.Text.UTF8Encoding($false)
try { [Console]::OutputEncoding = $utf8 } catch { }

foreach ($path in $McpExe, $Dir) {
    if (-not (Test-Path -LiteralPath $path)) {
        [Console]::Error.WriteLine("mcp-probe: not found: $path")
        exit 2
    }
}
function Get-Field($Object, [string]$Name) {
    if ($null -eq $Object) { return $null }
    $property = $Object.PSObject.Properties[$Name]
    if ($property) { $property.Value } else { $null }
}

# Remote addresses of up to two processes, IPv4 and IPv6. rag-mcp connects
# anew for each call, for a few milliseconds: the cmdlets are too slow, and
# a pause between two looks would be too long. The probe runs for seconds.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Net;
using System.Runtime.InteropServices;
using System.Threading;

public sealed class ProbeTcpWatch {
    [DllImport("iphlpapi.dll")]
    static extern uint GetExtendedTcpTable(IntPtr table, ref int size, bool order, int family, int tableClass, uint reserved);

    readonly int first, second;
    readonly SortedDictionary<string, int> seen = new SortedDictionary<string, int>();
    readonly Thread thread;
    volatile bool stop;
    public int Looks;
    public int Failures;

    public ProbeTcpWatch(int first, int second) {
        this.first = first; this.second = second;
        thread = new Thread(Run); thread.IsBackground = true; thread.Start();
    }
    void Run() {
        while (!stop) { Look(2, 24, 20, 12, 4); Look(23, 56, 52, 24, 16); Looks++; Thread.Sleep(0); }
    }
    // Row layouts: MIB_TCPROW_OWNER_PID and MIB_TCP6ROW_OWNER_PID.
    void Look(int family, int rowSize, int pidAt, int remoteAt, int addressSize) {
        int size = 0;
        GetExtendedTcpTable(IntPtr.Zero, ref size, false, family, 5, 0);
        size += 8192;
        IntPtr table = Marshal.AllocHGlobal(size);
        try {
            if (GetExtendedTcpTable(table, ref size, false, family, 5, 0) != 0) { Failures++; return; }
            int rows = Marshal.ReadInt32(table);
            for (int i = 0; i < rows; i++) {
                IntPtr row = IntPtr.Add(table, 4 + i * rowSize);
                int pid = Marshal.ReadInt32(row, pidAt);
                if (pid == 0 || (pid != first && pid != second)) continue;
                byte[] bytes = new byte[addressSize];
                Marshal.Copy(IntPtr.Add(row, remoteAt), bytes, 0, addressSize);
                IPAddress address = new IPAddress(bytes);
                if (address.Equals(IPAddress.Any) || address.Equals(IPAddress.IPv6Any)) continue;
                string key = pid + " " + address;
                lock (seen) { int n; seen.TryGetValue(key, out n); seen[key] = n + 1; }
            }
        } finally { Marshal.FreeHGlobal(table); }
    }
    public string[] Addresses(int pid) {
        List<string> found = new List<string>();
        lock (seen) foreach (string key in seen.Keys) if (key.StartsWith(pid + " ")) found.Add(key.Substring(key.IndexOf(' ') + 1));
        return found.ToArray();
    }
    public void Stop() { stop = true; thread.Join(2000); }
}
'@

$info = New-Object System.Diagnostics.ProcessStartInfo((Resolve-Path -LiteralPath $McpExe).ProviderPath)
$info.Arguments = "--binding $Binding"
$info.WorkingDirectory = (Resolve-Path -LiteralPath $Dir).ProviderPath
$info.EnvironmentVariables['CLAUDE_PROJECT_DIR'] = $info.WorkingDirectory
$info.UseShellExecute = $false
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$info.RedirectStandardError = $true
$info.StandardOutputEncoding = $utf8
$info.StandardErrorEncoding = $utf8
$process = [System.Diagnostics.Process]::Start($info)
$stderr = $process.StandardError.ReadToEndAsync()
$watcher = New-Object ProbeTcpWatch($process.Id, $AlsoWatch)
$script:id = 0

function Send-Message($Message) {
    $bytes = $utf8.GetBytes((ConvertTo-Json -InputObject $Message -Depth 10 -Compress) + "`n")
    $process.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
    $process.StandardInput.BaseStream.Flush()
}
function Invoke-Rpc([string]$Method, $Params) {
    $script:id++
    Send-Message @{ jsonrpc = '2.0'; id = $script:id; method = $Method; params = $Params }
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    while ($true) {
        $read = $process.StandardOutput.ReadLineAsync()
        $left = [int][Math]::Max(1, ($deadline - [DateTime]::UtcNow).TotalMilliseconds)
        if (-not $read.Wait($left)) { throw "no reply to $Method within 60 s" }
        if ($null -eq $read.Result) { throw "rag-mcp stopped: $($stderr.Result.Trim())" }
        $reply = $read.Result | ConvertFrom-Json
        if ((Get-Field $reply 'id') -eq $script:id) { return $reply }
    }
}
function Invoke-Tool([string]$Name, [hashtable]$Arguments) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $reply = Invoke-Rpc 'tools/call' @{ name = $Name; arguments = $Arguments }
    $ms = $watch.ElapsedMilliseconds
    $result = Get-Field $reply 'result'
    if ($null -eq $result) { throw "$Name was refused by the MCP server" }
    $text = [string]@($result.content)[0].text
    $body = $text | ConvertFrom-Json
    $failed = [bool](Get-Field $result 'isError')
    New-Object PSObject -Property @{ Ok = -not $failed; Code = $(if ($failed) { [string]$body.error.code } else { $null }); Body = $body; Text = $text; Bytes = $utf8.GetByteCount($text); Ms = $ms }
}

$report = [ordered]@{ checked_at = [DateTimeOffset]::Now.ToString('yyyy-MM-ddTHH:mm:sszzz'); ok = $false }
$passed = $false
try {
    $null = Invoke-Rpc 'initialize' @{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'mcp-probe'; version = '1' } }
    Send-Message @{ jsonrpc = '2.0'; method = 'notifications/initialized' }
    $report.tools = @((Invoke-Rpc 'tools/list' @{}).result.tools | ForEach-Object { $_.name } | Sort-Object)

    $status = Invoke-Tool 'index_status' @{}
    $report.index_status = [ordered]@{ error = $status.Code; ms = $status.Ms; bytes = $status.Bytes }
    if ($status.Ok) {
        foreach ($name in 'project_id', 'channel', 'snapshot', 'fresh', 'documents', 'chunks', 'modes', 'warnings') { $report.index_status[$name] = Get-Field $status.Body $name }
    }
    $sources = ''
    $search = Invoke-Tool 'search_knowledge' @{ query = $Query }
    $hits = @(if ($search.Ok) { Get-Field $search.Body 'hits' | Where-Object { $_ } })
    $report.search_knowledge = [ordered]@{ error = $search.Code; ms = $search.Ms; bytes = $search.Bytes; status = $(if ($search.Ok) { $search.Body.status }); mode_used = $(if ($search.Ok) { $search.Body.mode_used }); snapshot = $(if ($search.Ok) { $search.Body.snapshot })
        hits = @($hits | ForEach-Object {
                $sources += $_.excerpt + "`n"
                $hit = [ordered]@{ path = $_.path; revision = $_.revision; lines = "$($_.locator.line_start)-$($_.locator.line_end)"; partial = [bool](Get-Field $_ 'partial') }
                if ($ShowText) { $hit.excerpt = $_.excerpt }
                $hit
            })
    }
    $opened = $null
    if ($hits.Count) {
        $opened = Invoke-Tool 'get_chunk' @{ chunk_id = $hits[0].chunk_id; snapshot = $search.Body.snapshot }
        $report.get_chunk = [ordered]@{ error = $opened.Code; ms = $opened.Ms; bytes = $opened.Bytes }
        if ($opened.Ok) {
            $sources += $opened.Body.text
            $report.get_chunk.path = $opened.Body.path
            $report.get_chunk.revision = $opened.Body.revision
            $report.get_chunk.lines = "$($opened.Body.locator.line_start)-$($opened.Body.locator.line_end)"
            if ($ShowText) { $report.get_chunk.text = $opened.Body.text }
        }
    }
    $found = if ($Expect) { $sources.Contains($Expect) } else { $null }
    $report.expected_found = $found
    $passed = $status.Ok -and $search.Ok -and $null -ne $opened -and $opened.Ok -and $found -ne $false
}
catch { $report.failure = [string]$_.Exception.Message }
finally {
    $process.StandardInput.Close()
    if (-not $process.WaitForExit(8000)) { $process.Kill() }
    $watcher.Stop()
}
$report.connected_to = @($watcher.Addresses($process.Id))
if ($AlsoWatch) { $report.also_connected_to = @($watcher.Addresses($AlsoWatch)) }
$report.looks = $watcher.Looks
$report.failed_looks = $watcher.Failures
$report.ok = [bool]$passed
ConvertTo-Json -InputObject $report -Depth 10
if ($passed) { exit 0 }
exit 1
