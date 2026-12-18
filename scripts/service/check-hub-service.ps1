#Requires -Version 7.2
#Requires -RunAsAdministrator
<#
.SYNOPSIS
L01-T03 acceptance check: installs a throw-away Hub service, exercises it and
removes it again (service, install directory and test data root).

.DESCRIPTION
Uses its own service name, port, install directory and data root, so it never
touches a real Hub. Loopback only; no firewall, certificate or LAN change.
Checks:
  - service configuration: virtual account, delayed automatic start, restart
    recovery (also on a non-zero exit), unrestricted service SID, one privilege;
  - the service process runs as NT SERVICE\<name> in session 0 (no UI) and
    serves health, readiness, version and the built Web app;
  - ACLs: the data root is closed to other users, the service cannot change
    its own binaries;
  - a second Hub on the same data root exits 3 while the service runs;
  - stop under request load: Stopped with exit code 0, data root released;
  - start again, then kill the service process: SCM restarts it, one writer;
  - uninstall removes everything.
Writes result.json and check.log to -OutDir.

Exit codes: 0 PASS, 1 FAIL, 2 cannot run (preconditions).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $OutDir,

    [ValidatePattern('^[A-Za-z][A-Za-z0-9]{2,63}$')]
    [string] $ServiceName = 'RAGStudioHubTest',

    [string] $Bind = '127.0.0.1:8641'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'ServiceLib.ps1')
. (Join-Path $PSScriptRoot '..\lib\VerifyLib.ps1')

$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$null = New-Item -ItemType Directory -Path $OutDir -Force
$logPath = Join-Path $OutDir 'check.log'
$sourceExe = Join-Path $repoRoot 'target\release\rag-hub.exe'
$webDist = Join-Path $repoRoot 'apps\web\dist'
$installDir = Join-Path $env:ProgramFiles "RAGStudio\$($ServiceName)"
$dataRoot = Join-Path $env:ProgramData "RAGStudio\$($ServiceName)"
$installedExe = Join-Path $installDir 'rag-hub.exe'
$endpoint = Assert-LoopbackBind -Bind $Bind
$baseUrl = "http://$($endpoint.ToString())"
$pwshExe = Join-Path $PSHOME 'pwsh.exe'
$startedAt = Get-Date
$checks = [Collections.Generic.List[object]]::new()

function Write-Log([string] $Message) {
    $line = '{0} {1}' -f (Get-Date -Format 'HH:mm:ss.fff'), (Get-SanitizedText -Text $Message -RepoRoot $repoRoot)
    Add-Content -LiteralPath $logPath -Value $line -Encoding utf8
}

function Add-Check([string] $Name, [bool] $Ok, [string] $Detail) {
    $status = if ($Ok) { 'PASS' } else { 'FAIL' }
    $checks.Add([pscustomobject]@{
            name   = $Name
            status = $status
            detail = (Get-SanitizedText -Text $Detail -RepoRoot $repoRoot)
        })
    Write-Log "$status $Name :: $Detail"
}

function Get-ServiceInfo {
    Get-CimInstance -ClassName Win32_Service -Filter "Name='$ServiceName'"
}

# Count with @(Get-HubProcesses).Count: an empty result unrolls to $null and
# StrictMode refuses .Count on it.
function Get-HubProcesses {
    @(Get-CimInstance -ClassName Win32_Process -Filter "Name='rag-hub.exe'" |
            Where-Object { $_.ExecutablePath -and $_.ExecutablePath -ieq $installedExe })
}

function Test-LockFree([string] $LockFile) {
    if (-not (Test-Path -LiteralPath $LockFile)) { return $true }
    try {
        $stream = [IO.File]::Open($LockFile, 'Open', 'ReadWrite', 'ReadWrite')
        try {
            $stream.Lock(0, 1)
            $stream.Unlock(0, 1)
            return $true
        }
        catch { return $false }
        finally { $stream.Dispose() }
    }
    catch { return $false }
}

function Invoke-Child([string] $Script, [string[]] $Arguments) {
    $output = & $pwshExe -NoProfile -NonInteractive -File (Join-Path $PSScriptRoot $Script) @Arguments 2>&1
    $code = $LASTEXITCODE
    Write-Log "$Script exit $code"
    foreach ($line in ($output | Out-String) -split "`r?`n" | Where-Object { $_.Trim() }) {
        Write-Log "  | $line"
    }
    return $code
}

function Wait-Until([scriptblock] $Condition, [int] $TimeoutSeconds) {
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    do {
        if (& $Condition) { return $true }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    return $false
}

function Write-Result([int] $ExitCode, [string] $Outcome) {
    $workspaceVersion = Get-WorkspaceVersion
    $report = [ordered]@{
        schema      = 'rag-hub-service-check/1'
        task        = 'L01-T03'
        started_at  = $startedAt.ToString('yyyy-MM-ddTHH:mm:sszzz')
        finished_at = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
        result      = $Outcome
        exit_code   = $ExitCode
        environment = [ordered]@{
            os         = [Environment]::OSVersion.VersionString
            pwsh       = $PSVersionTable.PSVersion.ToString()
            elevated   = $true
            hub        = $workspaceVersion
        }
        service     = [ordered]@{
            name        = $ServiceName
            bind        = $endpoint.ToString()
            install_dir = $installDir
            data_root   = $dataRoot
        }
        counts      = [ordered]@{
            total  = $checks.Count
            passed = @($checks | Where-Object status -EQ 'PASS').Count
            failed = @($checks | Where-Object status -EQ 'FAIL').Count
        }
        checks      = $checks
    }
    $json = $report | ConvertTo-Json -Depth 6
    Set-Content -LiteralPath (Join-Path $OutDir 'result.json') -Value $json -Encoding utf8
}

function Get-WorkspaceVersion {
    $toml = Get-Content -LiteralPath (Join-Path $repoRoot 'Cargo.toml') -Raw
    if ($toml -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"(?<v>[^"]+)"') { return $Matches.v }
    return $null
}

Set-Content -LiteralPath $logPath -Value "check-hub-service $ServiceName $($endpoint.ToString())" -Encoding utf8

# ---- Preconditions (nothing installed yet) ----------------------------------
$problems = @()
if (-not (Test-Path -LiteralPath $sourceExe -PathType Leaf)) { $problems += 'release build missing (cargo build --release --locked -p rag-hub)' }
if (-not (Test-Path -LiteralPath (Join-Path $webDist 'index.html'))) { $problems += 'web build missing (npm.cmd --prefix apps/web run build)' }
if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) { $problems += "service $ServiceName already exists" }
if (Test-Path -LiteralPath $installDir) { $problems += 'test install directory already exists' }
if (Test-Path -LiteralPath $dataRoot) { $problems += 'test data root already exists' }
if (Get-NetTCPConnection -LocalPort $endpoint.Port -State Listen -ErrorAction SilentlyContinue) { $problems += "port $($endpoint.Port) in use" }
if ($problems) {
    Add-Check 'preconditions' $false ($problems -join '; ')
    Write-Result -ExitCode 2 -Outcome 'NOT_RUN'
    exit 2
}
Add-Check 'preconditions' $true 'release exe and web build present; no service, folders or listener for the test name'

$installed = $false
try {
    # ---- Install ------------------------------------------------------------
    $code = Invoke-Child 'install-hub-service.ps1' @(
        '-ServiceName', $ServiceName, '-SourceExe', $sourceExe, '-WebDist', $webDist,
        '-InstallDir', $installDir, '-DataRoot', $dataRoot, '-Bind', $endpoint.ToString())
    $installed = [bool](Get-Service -Name $ServiceName -ErrorAction SilentlyContinue)
    Add-Check 'install' ($code -eq 0 -and $installed) "install-hub-service.ps1 exit $code; service present: $installed"
    if (-not $installed) { throw 'install failed' }

    # ---- Configuration ------------------------------------------------------
    $svc = Get-ServiceInfo
    $qfailure = Invoke-Sc -Arguments @('qfailure', $ServiceName)
    $qflag = Invoke-Sc -Arguments @('qfailureflag', $ServiceName)
    $qsid = Invoke-Sc -Arguments @('qsidtype', $ServiceName)
    $qprivs = Invoke-Sc -Arguments @('qprivs', $ServiceName)
    $restarts = ([regex]::Matches($qfailure, 'RESTART -- Delay = (\d+) milliseconds') | ForEach-Object { $_.Groups[1].Value }) -join '/'
    $privs = @([regex]::Matches($qprivs, 'Se\w+Privilege') | ForEach-Object Value)
    $configOk = $svc.StartMode -eq 'Auto' -and $svc.DelayedAutoStart -and
        $svc.StartName -eq "NT SERVICE\$ServiceName" -and
        $restarts -eq '5000/30000/60000' -and $qfailure -match 'RESET_PERIOD \(in seconds\)\s*:\s*86400' -and
        $qflag -match 'NON_?CRASH_FAILURES\s*:\s*TRUE' -and $qsid -match 'UNRESTRICTED' -and
        $privs.Count -eq 1 -and $privs[0] -eq 'SeChangeNotifyPrivilege'
    Add-Check 'service-config' $configOk ("start={0} delayed={1} account={2} restart={3} ms reset=86400 s on-nonzero-exit={4} sid={5} privileges={6}" -f
        $svc.StartMode, $svc.DelayedAutoStart, $svc.StartName, $restarts,
        ($qflag -match 'TRUE'), ($(if ($qsid -match 'UNRESTRICTED') { 'unrestricted' } else { 'other' })), ($privs -join ','))

    # ---- Running without UI -------------------------------------------------
    $ready = Wait-HubReady -BaseUrl $baseUrl -TimeoutSeconds 30
    $svc = Get-ServiceInfo
    $proc = Get-CimInstance -ClassName Win32_Process -Filter "ProcessId=$($svc.ProcessId)"
    $owner = Invoke-CimMethod -InputObject $proc -MethodName GetOwner
    $identityOk = $svc.State -eq 'Running' -and $owner.Domain -eq 'NT SERVICE' -and $owner.User -eq $ServiceName -and
        $proc.SessionId -eq 0 -and $proc.ExecutablePath -ieq $installedExe
    Add-Check 'process-identity' $identityOk ("state={0} owner={1}\{2} session={3} exe=install dir" -f
        $svc.State, $owner.Domain, $owner.User, $proc.SessionId)

    $health = Invoke-HubGet -Url "$baseUrl/healthz"
    $readyz = Invoke-HubGet -Url "$baseUrl/readyz"
    $version = Invoke-HubGet -Url "$baseUrl/api/v1/version"
    $page = Invoke-HubGet -Url "$baseUrl/"
    $versionValue = if ($version.Status -eq 200) { ($version.Body | ConvertFrom-Json).version } else { $null }
    $csp = if ($page.Headers -and $page.Headers['Content-Security-Policy']) { "$($page.Headers['Content-Security-Policy'])" } else { '' }
    $forbidden = foreach ($path in '/ask', '/chat', '/api/v1/ask', '/api/v1/chat') {
        foreach ($method in 'GET', 'POST') { (Invoke-HubGet -Url "$baseUrl$path" -Method $method).Status }
    }
    $healthOk = $ready -and $health.Status -eq 200 -and $health.Body -ceq '{"status":"ok"}' -and
        $readyz.Status -eq 200 -and $versionValue -eq (Get-WorkspaceVersion) -and
        $page.Status -eq 200 -and $page.Body -match '<div id="root">' -and $csp -match "default-src 'self'" -and
        @($forbidden | Where-Object { $_ -ne 404 }).Count -eq 0
    Add-Check 'health-without-ui' $healthOk ("healthz {0} {1}; readyz {2}; version {3}; web {4} csp={5}; ask/chat {6}" -f
        $health.Status, $health.Body, $readyz.Status, $versionValue, $page.Status, [bool]$csp, (($forbidden | Sort-Object -Unique) -join ','))

    # ---- ACLs ---------------------------------------------------------------
    $serviceSid = (Get-ServiceSid -ServiceName $ServiceName).Value
    $allowedData = @($Script:SidSystem.Value, $Script:SidAdministrators.Value, $serviceSid)
    $dataAcl = Get-AclSummary -Path $dataRoot
    $dataSids = @($dataAcl.Rules | ForEach-Object Sid | Sort-Object -Unique)
    $svcData = @($dataAcl.Rules | Where-Object Sid -EQ $serviceSid)
    $modify = [Security.AccessControl.FileSystemRights]::Modify
    $dangerous = [Security.AccessControl.FileSystemRights]'ChangePermissions, TakeOwnership'
    $dataOk = $dataAcl.Protected -and @($dataSids | Where-Object { $allowedData -notcontains $_ }).Count -eq 0 -and
        $svcData.Count -ge 1 -and (($svcData[0].Rights -band $modify) -eq $modify) -and (($svcData[0].Rights -band $dangerous) -eq 0)
    $principals = ($dataSids | ForEach-Object { if ($_ -eq $serviceSid) { 'NT SERVICE\' + $ServiceName } else { $_ } }) -join ','
    $serviceRights = ($svcData | ForEach-Object Rights) -join ','
    Add-Check 'acl-data-root' $dataOk ("protected={0} principals={1} service={2}" -f $dataAcl.Protected, $principals, $serviceRights)

    $installAcl = Get-AclSummary -Path $installDir
    $writeBits = [Security.AccessControl.FileSystemRights]'WriteData, AppendData, Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership, WriteAttributes, WriteExtendedAttributes'
    $svcInstall = @($installAcl.Rules | Where-Object { $_.Sid -eq $serviceSid -or $_.Sid -eq $Script:SidUsers.Value })
    $installOk = $installAcl.Protected -and $svcInstall.Count -ge 2 -and
        @($svcInstall | Where-Object { ($_.Rights -band $writeBits) -ne 0 }).Count -eq 0
    Add-Check 'acl-install-dir' $installOk ("protected={0} service and Users rights={1}" -f
        $installAcl.Protected, (($svcInstall | ForEach-Object Rights | Sort-Object -Unique) -join ','))

    # ---- Log file -----------------------------------------------------------
    $logs = @(Get-ChildItem -LiteralPath (Join-Path $dataRoot 'logs') -Filter 'hub*.log' -ErrorAction SilentlyContinue)
    $logText = ($logs | ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw }) -join "`n"
    Add-Check 'service-log' ($logs.Count -ge 1 -and $logText -match 'hub service running') ("{0} log file(s) in data root\logs; 'hub service running' present: {1}" -f
        $logs.Count, ($logText -match 'hub service running'))

    # ---- Second writer ------------------------------------------------------
    $pidBefore = (Get-ServiceInfo).ProcessId
    $errFile = Join-Path $OutDir 'second-hub.err.txt'
    $second = Start-Process -FilePath $installedExe -ArgumentList @('run', '--data-root', "`"$dataRoot`"", '--bind', '127.0.0.1:0') `
        -NoNewWindow -PassThru -RedirectStandardError $errFile -RedirectStandardOutput (Join-Path $OutDir 'second-hub.out.txt')
    $exited = $second.WaitForExit(20000)
    if (-not $exited) { Stop-Process -Id $second.Id -Force }
    $secondCode = if ($exited) { $second.ExitCode } else { 'running' }
    Remove-Item -LiteralPath $errFile, (Join-Path $OutDir 'second-hub.out.txt') -ErrorAction SilentlyContinue
    $stillReady = (Invoke-HubGet -Url "$baseUrl/readyz").Status -eq 200
    $samePid = (Get-ServiceInfo).ProcessId -eq $pidBefore
    Add-Check 'second-writer' ($exited -and $secondCode -eq 3 -and $stillReady -and $samePid) ("console Hub on the service data root: exit {0}; service still ready: {1}; same process: {2}" -f
        $secondCode, $stillReady, $samePid)

    # ---- Stop under load ----------------------------------------------------
    $load = Start-ThreadJob -ArgumentList $baseUrl -ScriptBlock {
        param($url)
        $codes = @{}
        $until = [DateTime]::UtcNow.AddSeconds(12)
        while ([DateTime]::UtcNow -lt $until) {
            foreach ($path in '/readyz', '/api/v1/version', '/healthz') {
                try {
                    $r = Invoke-WebRequest -Uri "$url$path" -NoProxy -SkipHttpErrorCheck -TimeoutSec 3 -UseBasicParsing
                    $key = "$([int]$r.StatusCode)"
                }
                catch { $key = 'refused' }
                $codes[$key] = 1 + [int]$codes[$key]
            }
        }
        $codes
    }
    Start-Sleep -Seconds 2
    $stopWatch = [Diagnostics.Stopwatch]::StartNew()
    Stop-Service -Name $ServiceName
    (Get-Service -Name $ServiceName).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(60))
    $stopWatch.Stop()
    $svc = Get-ServiceInfo
    $loadCodes = Receive-Job -Job $load -Wait -AutoRemoveJob
    # No data from the load job is no evidence: count it as unexpected.
    if ($loadCodes -isnot [hashtable]) { $loadCodes = @{ 'no-data' = 1 } }
    $unexpected = @($loadCodes.Keys | Where-Object { @('200', '503', 'refused') -notcontains $_ })
    $down = (Invoke-HubGet -Url "$baseUrl/healthz").Status -eq 0
    $lockFree = Test-LockFree -LockFile (Join-Path $dataRoot 'hub.lock')
    $noProcess = @(Get-HubProcesses).Count -eq 0
    Add-Check 'stop-under-load' ($svc.State -eq 'Stopped' -and $svc.ExitCode -eq 0 -and $svc.ServiceSpecificExitCode -eq 0 -and
        $unexpected.Count -eq 0 -and $down -and $lockFree -and $noProcess) ("stopped in {0} ms; exit {1}/{2}; responses {3}; listener closed: {4}; data root lock free: {5}; no process left: {6}" -f
        $stopWatch.ElapsedMilliseconds, $svc.ExitCode, $svc.ServiceSpecificExitCode,
        (($loadCodes.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Name)x$($_.Value)" }) -join ' '), $down, $lockFree, $noProcess)

    # ---- Start again --------------------------------------------------------
    Start-Service -Name $ServiceName
    $readyAgain = Wait-HubReady -BaseUrl $baseUrl -TimeoutSeconds 30
    $dbPresent = Test-Path -LiteralPath (Join-Path $dataRoot 'db\hub.sqlite3')
    $one = @(Get-HubProcesses).Count
    Add-Check 'restart-after-stop' ($readyAgain -and $dbPresent -and $one -eq 1) ("ready: {0}; same database reopened: {1}; hub processes: {2}" -f
        $readyAgain, $dbPresent, $one)

    # ---- Kill -> SCM recovery ----------------------------------------------
    $killedPid = (Get-ServiceInfo).ProcessId
    $killAt = Get-Date
    Stop-Process -Id $killedPid -Force
    $recovered = Wait-Until -TimeoutSeconds 60 -Condition {
        $s = Get-ServiceInfo
        $s.State -eq 'Running' -and $s.ProcessId -ne 0 -and $s.ProcessId -ne $killedPid -and
        (Invoke-HubGet -Url "$baseUrl/readyz").Status -eq 200
    }
    $recoverySeconds = [math]::Round(((Get-Date) - $killAt).TotalSeconds, 1)
    $writers = @(Get-HubProcesses).Count
    $scmEvents = @(Get-WinEvent -FilterHashtable @{ LogName = 'System'; ProviderName = 'Service Control Manager'; Id = 7031; StartTime = $killAt } -ErrorAction SilentlyContinue |
            Where-Object { $_.Message -match [regex]::Escape($ServiceName) }).Count
    Add-Check 'kill-recovery' ($recovered -and $writers -eq 1) ("killed service process; SCM restarted it and ready after {0} s: {1}; hub processes: {2}; SCM event 7031: {3}" -f
        $recoverySeconds, $recovered, $writers, $scmEvents)

    # ---- Final stop ---------------------------------------------------------
    Stop-Service -Name $ServiceName
    (Get-Service -Name $ServiceName).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(60))
    $svc = Get-ServiceInfo
    Add-Check 'final-stop' ($svc.State -eq 'Stopped' -and $svc.ExitCode -eq 0) ("state {0}, exit {1}" -f $svc.State, $svc.ExitCode)
}
catch {
    Add-Check 'unexpected-error' $false $_.Exception.Message
}
finally {
    if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
        $code = Invoke-Child 'uninstall-hub-service.ps1' @('-ServiceName', $ServiceName, '-RemoveData')
        $gone = -not (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) -and
            -not (Test-Path -LiteralPath $installDir) -and -not (Test-Path -LiteralPath $dataRoot) -and
            -not (Get-NetTCPConnection -LocalPort $endpoint.Port -State Listen -ErrorAction SilentlyContinue)
        Add-Check 'uninstall' ($code -eq 0 -and $gone) ("uninstall-hub-service.ps1 -RemoveData exit {0}; service, install dir, data root and listener gone: {1}" -f $code, $gone)
    }
    elseif ($installed) {
        Add-Check 'uninstall' $false 'service disappeared before uninstall'
    }
}

$failed = @($checks | Where-Object status -EQ 'FAIL').Count
if ($failed -eq 0) {
    Write-Result -ExitCode 0 -Outcome 'PASS'
    exit 0
}
Write-Result -ExitCode 1 -Outcome 'FAIL'
exit 1
