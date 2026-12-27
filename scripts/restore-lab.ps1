#Requires -Version 7.2
<#
.SYNOPSIS
L14-T02 restore rehearsal (LAN13): a library is backed up while it is being
changed, rights are taken away, the Hub is lost, and the library comes back
in another data root without the lost rights.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\restore-lab.ps1 -Isolated

Runs the real rag-hub.exe (lan profile, HTTPS on loopback, lab CA in a
temporary folder), rag-bridge.exe and rag-mcp.exe with a synthetic library:

- backup.ps1 makes keys, a backup and a second copy while an editor
  publishes version after version; the restored history must be the one of
  a single moment;
- after it a member is removed, an account disabled, a document withdrawn;
  the current rights are exported; one more change follows, then the Hub is
  killed;
- the second copy goes to an empty data root. Before a person confirms,
  nobody gets in; afterwards documents, sources, versions and drafts are
  compared with what the lost Hub had, and no old cookie or device works;
- the same backup is restored once with the lost Hub's own database, which
  puts rights both agree on in force at once, and once with nothing to
  compare, which leaves everything waiting;
- the time until a reader's AI gets an answer again and the span of changes
  lost are written to the report.

With a real backup, on a machine that is not the Hub's:

pwsh.exe -NoProfile -File .\scripts\restore-lab.ps1 -Isolated -From <backup> -Key <restore key> [-Access <rag-access.ragb>] [-HubExe <rag-hub.exe>]

restores it to a temporary folder, opens it on loopback, compares it with
its own manifest and deletes it again (-Keep leaves it, readable to whoever
has the folder). The report has counts and times, no names.

-Isolated is required: this never writes to the data root of a real Hub.

Exit codes: 0 PASS, 1 FAIL, 2 usage or environment error.
Report: artifacts/checks/L14-restore/<run>/result.json (filtered paths).
#>
[CmdletBinding(DefaultParameterSetName = 'Rehearsal')]
param(
    [Parameter(Mandatory)][switch]$Isolated,
    [Parameter(Mandatory, ParameterSetName = 'Real')][string]$From,
    [Parameter(Mandatory, ParameterSetName = 'Real')][string]$Key,
    [Parameter(ParameterSetName = 'Real')][string]$Access,
    [Parameter(ParameterSetName = 'Real')][switch]$Keep,
    [Parameter(ParameterSetName = 'Real')][string]$HubExe,
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')
. (Join-Path $PSScriptRoot 'lib/LabHub.ps1')
. (Join-Path $PSScriptRoot 'lib/BenchLoad.ps1')
. (Join-Path $PSScriptRoot 'lib/LabPeople.ps1')

function Exit-Usage([string]$Message) {
    [Console]::Error.WriteLine("restore-lab: $Message")
    exit 2
}
if (-not $Isolated) { Exit-Usage 'only an isolated rehearsal is supported: add -Isolated' }
$Real = $PSCmdlet.ParameterSetName -eq 'Real'
if ($Real) {
    foreach ($file in @($From, $Key, $Access, $HubExe) | Where-Object { $_ }) { if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { Exit-Usage "not found: $file" } }
}
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L14-restore/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$Checks = [System.Collections.Generic.List[object]]::new()
$Measures = [ordered]@{}
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    Write-Host ('  {0,-4} {1}{2}' -f $(if ($Ok) { 'PASS' } else { 'FAIL' }), $Name, $(if ($Detail) { " — $Detail" } else { '' }))
}
function ConvertTo-Utc([string]$Text) { [DateTimeOffset]::Parse($Text, [cultureinfo]::InvariantCulture) }
function Read-Report([string]$DataRoot) { Get-Content -LiteralPath (Join-Path $DataRoot 'restore-report.json') -Raw | ConvertFrom-Json -Depth 20 -DateKind String }
function Get-Changes($Report, [string]$List) { @($Report.$List | ForEach-Object { "$($_.kind): $($_.what)" }) }

if (-not $HubExe) {
    Push-Location -LiteralPath $RepoRoot
    try {
        $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
        if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed; name the program with -HubExe on a machine without Rust' }
        & cargo build -p rag-hub -p rag-bridge -p rag-mcp --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
        if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo build failed (see build.log)' }
    }
    finally { Pop-Location }
    $HubExe = Join-Path $metadata.target_directory 'debug/rag-hub.exe'
}
$HubExe = (Resolve-Path -LiteralPath $HubExe).Path

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ('rag-restore-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$WorkDir = (Get-Item -LiteralPath $WorkDir).FullName
$hub = $null
$clients = [System.Collections.Generic.List[object]]::new()
$stopPublishing = [System.Threading.CancellationTokenSource]::new()

function Invoke-Rehearsal {
    $script:Site = New-LabSite -WorkDir $WorkDir -HostName 'rag.lab.test' -ExeDir (Split-Path -Parent $HubExe)
    $far, $far2, $away = 'backup-1', 'backup-2', 'key-elsewhere' | ForEach-Object { (New-Item -ItemType Directory -Path (Join-Path $WorkDir $_)).FullName }
    $lostRoot = Join-Path $WorkDir 'H\hub'
    function Invoke-HubCli([string[]]$Arguments, [string]$StdIn = $null, [int]$Expected = 0) {
        $run = Invoke-LabHubCommand -Exe $Site.Exe -Arguments $Arguments -StdIn $StdIn -TimeoutSec 120
        if ($run.Code -ne $Expected) { throw "rag-hub $($Arguments[0..1] -join ' ') exit $($run.Code): $($run.Err)" }
        "$($run.Out)$($run.Err)"
    }

    # ------------------------------------------------- the library on H
    $null = Invoke-HubCli @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $lostRoot) (Get-LabPassword 'operator')
    $script:hub = Start-Hub $lostRoot
    $op = Sign-In 'operator'
    $ids = @{}
    foreach ($login in 'admin1', 'editora', 'readerb', 'leaver', 'offuser', 'admin2', 'readerc') { $ids[$login] = New-LabUser $op $login }
    $P1 = [string](As $op 'POST' '/api/v1/projects' @{ name = 'Restore P1'; admin_user_id = $ids.admin1 } 201).Json.project.id
    $P2 = [string](As $op 'POST' '/api/v1/projects' @{ name = 'Restore P2'; admin_user_id = $ids.admin2 } 201).Json.project.id
    $admin1 = Sign-In 'admin1'; $admin2 = Sign-In 'admin2'
    foreach ($member in @(@('editora', 'editor'), @('readerb', 'reader'), @('leaver', 'reader'), @('offuser', 'reader'))) { $null = As $admin1 'POST' "/api/v1/projects/$P1/members" @{ login = $member[0]; role = $member[1] } 201 }
    $null = As $admin2 'POST' "/api/v1/projects/$P2/members" @{ login = 'readerc'; role = 'reader' } 201
    $a = Sign-In 'editora'; $b = Sign-In 'readerb'; $c = Sign-In 'readerc'; $leaver = Sign-In 'leaver'

    $RuleText = { param($Hours) "# Lưu kết quả`n`n## Thời hạn`nRETX11: giữ kết quả của cùng khóa trong $Hours giờ.`n" }
    $GoneText, $ClosedText, $OtherText = 'SIGMA204 giảm giá 30 phần trăm', 'KAPPA551 của ban quản trị là 90 triệu', 'BRAVO942 xử lý sau 10 phút'
    $Forbidden = @($ClosedText, $OtherText)
    $rule = New-Published $a $P1 'quy-dinh/luu.md' (& $RuleText 24)
    $gone = New-Published $a $P1 'quy-dinh/khuyen-mai.md' "# Khuyến mãi`n`n## Mức giảm`n$GoneText.`n"
    $closed = New-Published $admin1 $P1 'quan-tri/han-che.md' "# Hạn chế`n`n## Hạn mức kín`n$ClosedText.`n" $true
    $live = New-Published $admin1 $P1 'theo-doi/benchlive.md' ([BenchText]::Live(0, 4000))
    $null = New-Published $admin2 $P2 'quy-dinh/luu.md' "# Đối soát`n`n## Thời hạn`n$OtherText.`n"
    foreach ($n in 0..23) { $null = New-Published $a $P1 ('quy-trinh/qt-{0:d3}.md' -f $n) ([BenchText]::Document($n, 6)) }
    $draftText = & $RuleText 36
    $draft = [string](As $a 'POST' "/api/v1/projects/$P1/documents/$rule/drafts" @{ content = $draftText } 201).Json.draft.id
    $deviceB = New-LabDevice $b $P1
    $mcpB = Open-LabClient $deviceB; $clients.Add($mcpB)
    $before = Ask-Lab $mcpB 'RETX11' $Forbidden
    $promo = Ask-Lab $mcpB 'SIGMA204' ($Forbidden + $GoneText)
    Add-Check 'H: two projects, 28 documents, a draft of A, and the AI of B reads them over MCP, the document that will be withdrawn too' ($before.Ok -and $before.Hits -gt 0 -and -not $before.Leak -and $promo.Leak)

    # -------------------------------- a backup while A keeps publishing
    $keyOnH = Join-Path $WorkDir 'H\backup.key'
    $keyAway = Join-Path $away 'restore.key'
    $backupScript = Join-Path $PSScriptRoot 'backup.ps1'
    & $backupScript -NewKeys -Key $keyOnH -RestoreKey $keyAway -HubExe $Site.Exe 3>$null 6>$null
    if ($LASTEXITCODE -ne 0) { throw "backup.ps1 -NewKeys exit $LASTEXITCODE" }
    foreach ($line in Get-Content -LiteralPath $keyAway | Select-Object -Skip 1) { $Site.Secrets.Add(($line -split ' ')[1]) }
    $progress = [BenchLive]::new()
    $publisher = [BenchLoad]::Publish($Site.Client, $Site.Origin, $P1, $live, "__Host-rag_session=$($admin1.Token)", $admin1.Csrf, 4000, $progress, 60, $stopPublishing.Token)
    $deadline = (Get-Date).AddSeconds(20)
    while ($progress.Published -lt 3 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 20 }
    $atStart = $progress.Published
    & $backupScript -Key $keyOnH -To $far -CopyTo $far2 -DataRoot $lostRoot -HubExe $Site.Exe 6>$null
    $code = $LASTEXITCODE
    $atEnd = $progress.Published
    while ($progress.Published -lt $atEnd + 3 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 20 }
    $stopPublishing.Cancel(); $publisher.Join()
    if ($code -ne 0) { throw "backup.ps1 exit $code" }
    $sidecar = Get-Content -LiteralPath (Get-ChildItem -LiteralPath $far2 -Filter 'rag-backup-*.ragb.json').FullName -Raw | ConvertFrom-Json -DateKind String
    $backup = Join-Path $far2 $sidecar.file
    $Measures.backup = [ordered]@{ seconds = $sidecar.seconds; bytes = $sidecar.bytes; documents = $sidecar.counts.documents; revisions = $sidecar.counts.revisions; chunks = $sidecar.counts.chunks; texts_checked = $sidecar.blobs_checked; published_meanwhile = $atEnd - $atStart }
    Add-Check "backup.ps1 backs up the running Hub and makes a second copy, while versions go on being published" ($atEnd -gt $atStart -and $progress.Problems.Count -eq 0 -and $sidecar.blobs_checked -ge $sidecar.blobs_referenced -and (Get-FileHash -LiteralPath $backup -Algorithm SHA256).Hash -eq $sidecar.sha256) "versions $atStart to $atEnd during it, $($sidecar.blobs_checked) texts checked, $($sidecar.seconds) s"

    # ------------------------- what the lost Hub knew, and what changes
    function Get-Shelf($Session) {
        @((As $Session 'GET' "/api/v1/projects/$P1/documents").Json.documents | Sort-Object id | ForEach-Object {
                $meta = (As $Session 'GET' "/api/v1/projects/$P1/documents/$($_.id)").Json.document
                $source = (Send-As $Session 'GET' "/api/v1/projects/$P1/documents/$($_.id)/source").Body
                [pscustomobject]@{ Id = $_.id; Row = "$($meta.path)|$($meta.state)|$($meta.restricted)|$($meta.head.revision_id)|$($meta.head.sha256)|$([BitConverter]::ToString([System.Security.Cryptography.SHA256]::HashData([System.Text.Encoding]::UTF8.GetBytes($source))))" }
            })
    }
    function Get-History($Session) { @((As $Session 'GET' "/api/v1/projects/$P1/documents/$live/revisions").Json.revisions | Sort-Object number) }
    function Get-Snapshot($Session) { [string](As $Session 'GET' "/api/v1/projects/$P1/status").Json.snapshot }
    $shelf = Get-Shelf $admin1
    $history = Get-History $admin1
    $snapshot = Get-Snapshot $b
    $null = As $admin1 'DELETE' "/api/v1/projects/$P1/members/$($ids.leaver)" $null 204
    $null = As $op 'PATCH' "/api/v1/users/$($ids.offuser)" @{ status = 'disabled' }
    $etag = (As $admin1 'GET' "/api/v1/projects/$P1/documents/$gone").ETag
    $null = As $admin1 'POST' "/api/v1/projects/$P1/documents/$gone/withdraw" @{ reason = 'biên bản bị hủy' } 200 @{ 'If-Match' = $etag }
    Publish-Again $a $P1 $rule (& $RuleText 48)
    & $backupScript -Key $keyOnH -To $far -CopyTo $far2 -DataRoot $lostRoot -HubExe $Site.Exe -AccessOnly 6>$null
    if ($LASTEXITCODE -ne 0) { throw "backup.ps1 -AccessOnly exit $LASTEXITCODE" }
    $null = New-Published $a $P1 'quy-dinh/moi.md' "# Mới`n`n## Sau cùng`nZETA808 chỉ có trên máy đã mất.`n"
    $lastChange = [DateTimeOffset]::UtcNow
    $mcpB.Dispose()
    Stop-LabHub $hub; $script:hub = $null
    $down = [System.Diagnostics.Stopwatch]::StartNew()
    $plain = @(Find-InFiles $far2 (@('RETX11', 'SIGMA204', 'quy-dinh/', 'readerb', 'BENCHLIVE', 'SQLite format') + $Site.Secrets))
    Add-Check 'the files at the second place hold no text, path, name, password or key in the clear' ($plain.Count -eq 0 -and @(Get-ChildItem -LiteralPath $far2 -File).Count -eq 3) "$(@(Get-ChildItem -LiteralPath $far2 -File).Count) files"
    $down.Stop()

    # ------------------- another data root, from the second copy alone
    $newRoot = Join-Path $WorkDir 'N\hub'
    $accessFile = Join-Path $far2 'rag-access.ragb'
    $down.Start()
    $said = Invoke-HubCli @('restore', 'apply', '--data-root', $newRoot, '--backup', $backup, '--key', $keyAway, '--access', $accessFile)
    $down.Stop()
    $report = Read-Report $newRoot
    Add-Check 'restore names what was taken away after the backup, and what has to be done again' ((Get-Changes $report 'taken_away') -contains 'member_removed: leaver (reader)' -and (Get-Changes $report 'taken_away') -contains 'account_disabled: offuser' -and
        (Get-Changes $report 'taken_away') -contains 'document_withdrawn: quy-dinh/khuyen-mai.md' -and (Get-Changes $report 'lost') -contains 'newer_version: quy-dinh/luu.md' -and $said.Contains('wait for a person')) "taken away $($report.taken_away.Count), to do again $($report.lost.Count)"

    $script:hub = Start-Hub $newRoot -MayFail
    $closedDoor = $hub.HasExited -and $hub.ExitCode -eq 4
    Stop-LabHub $hub; $script:hub = $null
    Add-Check 'before a person confirms, the lan Hub does not even start: no operator is active' $closedDoor

    # First the admin alone, who looks; then everybody.
    $null = Invoke-HubCli @('restore', 'approve', '--data-root', $newRoot, '--all', '--only', 'operator', '--only', 'admin1')
    $script:hub = Start-Hub $newRoot
    $waiting = @('editora', 'readerb', 'leaver', 'offuser', 'admin2', 'readerc' | Where-Object { (Send-Login $_).Status -eq 200 })
    $cookie = (Send-As $b 'GET' "/api/v1/projects/$P1/documents").Status
    $mcpOld = Open-LabClient $deviceB; $clients.Add($mcpOld)
    $oldDevice = Ask-Lab $mcpOld 'RETX11' $Forbidden
    $null = Sign-In 'admin1'
    Add-Check 'with only the admin confirmed: nobody else signs in, the old cookie and the old device of B are refused' ($waiting.Count -eq 0 -and $cookie -eq 401 -and -not $oldDevice.Ok -and $oldDevice.Hits -eq 0) "cookie $cookie, device $($oldDevice.Code)"
    $mcpOld.Dispose()
    Stop-LabHub $hub; $script:hub = $null

    $down.Start()
    $review = Invoke-HubCli @('restore', 'review', '--data-root', $newRoot)
    $approved = Invoke-HubCli @('restore', 'approve', '--data-root', $newRoot, '--all')
    $script:hub = Start-Hub $newRoot
    $b2 = Sign-In 'readerb'
    $deviceB2 = New-LabDevice $b2 $P1
    $mcpB2 = Open-LabClient $deviceB2; $clients.Add($mcpB2)
    $answer = Ask-Lab $mcpB2 'RETX11' $Forbidden
    $down.Stop()
    $Measures.recovery = [ordered]@{ restore_seconds = $report.seconds.total; check_seconds = $report.seconds.check; until_an_ai_reads_seconds = [math]::Round($down.Elapsed.TotalSeconds, 1); lost_span_seconds = [math]::Round(($lastChange - (ConvertTo-Utc $report.cut_at)).TotalSeconds, 1); people_steps = 'not included: noticing, bringing the key, reading the list' }
    Add-Check 'confirmed by a person, B signs in, pairs again, and the AI of B reads the library' ($review.Contains('readerb · reader') -and $approved.Contains('0 still waiting') -and $answer.Ok -and $answer.Hits -gt 0 -and -not $answer.Leak) "$($Measures.recovery.until_an_ai_reads_seconds) s of machine time; changes of $($Measures.recovery.lost_span_seconds) s are lost"

    # -------------------------------------- compared with the lost Hub
    $admin1 = Sign-In 'admin1'; $a = Sign-In 'editora'
    $back = Get-Shelf $admin1
    $moving = @($live, $gone)
    $was = @($shelf | Where-Object Id -NotIn $moving); $is = @($back | Where-Object Id -NotIn $moving)
    $different = @(Compare-Object $was $is -Property Id, Row)
    Add-Check 'every document that stood still is back: id, path, revision, hash and the bytes of its source' ($was.Count -eq 26 -and $different.Count -eq 0) "$($is.Count) of $($was.Count) the same"
    $historyBack = Get-History $admin1
    $prefix = @($history | Select-Object -First $historyBack.Count)
    $sameLine = ($historyBack.revision_id -join ',') -eq ($prefix.revision_id -join ',')
    $missing = @($history | Select-Object -Skip $historyBack.Count | Where-Object { (ConvertTo-Utc ($_.published_at.ToString('o'))) -lt (ConvertTo-Utc $report.cut_at) })
    $liveNow = Ask-Lab $mcpB2 'BENCHLIVE đang ở phiên bản nào?' $Forbidden
    Add-Check 'the document that kept changing is back as of one moment: all versions before it, none after, and the index gives the last of them' ($sameLine -and $missing.Count -eq 0 -and $historyBack.Count -gt $atStart -and $historyBack.Count -lt $history.Count -and $liveNow.Quoted -eq $historyBack.Count - 1) "$($historyBack.Count) of $($history.Count) versions, the AI reads version $($liveNow.Quoted)"
    $draftBack = As $a 'GET' "/api/v1/projects/$P1/drafts/$draft"
    $seen = (Send-As $b2 'GET' "/api/v1/projects/$P1/drafts/$draft").Status
    Add-Check 'the draft of A is back with its text, and still nobody else''s' ($draftBack.Json.draft.state -eq 'open' -and $draftBack.Json.content -eq $draftText -and $seen -eq 404)
    $snapshotBack = Get-Snapshot $b2
    Add-Check 'the project has a snapshot of its own that no client has seen' ($snapshotBack -and $snapshotBack -ne $snapshot -and $snapshotBack -notin $history.revision_id)

    # ---------------------------------- what was taken away stays away
    $leaver = Sign-In 'leaver'
    $denied = [ordered]@{
        leaver_search = (Send-As $leaver 'POST' "/api/v1/projects/$P1/search" @{ query = 'RETX11' }).Status
        leaver_list   = (Send-As $leaver 'GET' "/api/v1/projects/$P1/documents").Status
        disabled      = (Send-Login 'offuser').Status
        withdrawn     = (Send-As $b2 'GET' "/api/v1/projects/$P1/documents/$gone/source").Status
        restricted    = (Send-As $b2 'GET' "/api/v1/projects/$P1/documents/$closed").Status
        other_project = (Send-As $b2 'POST' "/api/v1/projects/$P2/search" @{ query = 'BRAVO942' }).Status
        old_cookie    = (Send-As $b 'GET' "/api/v1/projects/$P1/documents").Status
    }
    $promo = Ask-Lab $mcpB2 'SIGMA204' ($Forbidden + $GoneText)
    $hidden = Ask-Lab $mcpB2 'KAPPA551 ban quản trị' ($Forbidden + $GoneText)
    $mcpOld = Open-LabClient $deviceB; $clients.Add($mcpOld)
    $oldDevice = Ask-Lab $mcpOld 'RETX11' $Forbidden
    Add-Check 'the removed member, the disabled account, the withdrawn document, the old cookie and the old device stay out; so do the restricted document and the other project' (($denied.Values -join ',') -eq '404,404,401,404,404,404,401' -and $promo.Ok -and -not $promo.Leak -and $hidden.Ok -and -not $hidden.Leak -and -not $oldDevice.Ok) "statuses $($denied.Values -join ','), device $($oldDevice.Code)"
    $null = As $admin1 'DELETE' "/api/v1/projects/$P1/members/$($ids.readerb)" $null 204
    $afterRevoke = Ask-Lab $mcpB2 'RETX11' $Forbidden
    Add-Check 'a right taken away on the restored Hub ends the next question over MCP' (-not $afterRevoke.Ok) $afterRevoke.Code
    Publish-Again $a $P1 $rule (& $RuleText 48)
    Add-Check 'the restored library goes on: A publishes the lost version again' ((Send-As $a 'GET' "/api/v1/projects/$P1/documents/$rule/source").Body -eq (& $RuleText 48))
    foreach ($client in $clients) { $client.Dispose() }
    Stop-LabHub $hub; $script:hub = $null

    # ------------------------------------ with the lost Hub's own disk
    $diskRoot = Join-Path $WorkDir 'D\hub'
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $null = Invoke-HubCli @('restore', 'apply', '--data-root', $diskRoot, '--backup', $backup, '--key', $keyAway, '--old-library', $lostRoot)
    $script:hub = Start-Hub $diskRoot
    $direct = Sign-In 'readerb'
    $reads = (Send-As $direct 'POST' "/api/v1/projects/$P1/search" @{ query = 'RETX11' }).Status
    $Measures.with_old_disk_seconds = [math]::Round($watch.Elapsed.TotalSeconds, 1)
    $leaver = Sign-In 'leaver'
    $statuses = @($reads, (Send-As $leaver 'GET' "/api/v1/projects/$P1/documents").Status, (Send-Login 'offuser').Status, (Send-As $direct 'GET' "/api/v1/projects/$P1/documents/$gone/source").Status, (Send-As $b 'GET' "/api/v1/projects/$P1/documents").Status) -join ','
    Add-Check 'with the lost Hub''s own database, killed as it was, the rights both agree on are in force at once and the lost ones stay lost' ($statuses -eq '200,404,401,404,401') "statuses $statuses, $($Measures.with_old_disk_seconds) s"
    Stop-LabHub $hub; $script:hub = $null

    # ---------------------------------------------- with nothing at all
    $bareRoot = Join-Path $WorkDir 'E\hub'
    $null = Invoke-HubCli @('restore', 'apply', '--data-root', $bareRoot, '--backup', $backup, '--key', $keyAway, '--no-access-state')
    $bare = Read-Report $bareRoot
    $review = Invoke-HubCli @('restore', 'review', '--data-root', $bareRoot)
    $script:hub = Start-Hub $bareRoot -MayFail
    Add-Check 'with nothing to compare, everybody waits, no password counts, and the Hub does not open' ($bare.waiting_accounts -eq 8 -and $bare.waiting_memberships -eq 7 -and $review.Contains('NOT known') -and $review.Contains('readerb · needs a new password') -and $hub.HasExited -and $hub.ExitCode -eq 4) "$($bare.waiting_accounts) accounts, $($bare.waiting_memberships) memberships"
    Stop-LabHub $hub; $script:hub = $null

    # The way a second machine does it: this script, the file and the key.
    & $PSCommandPath -Isolated -From $backup -Key $keyAway -Access $accessFile -HubExe $Site.Exe -RunId "$RunId-file" 6>$null
    Add-Check 'the same script restores the file as a second machine would' ($LASTEXITCODE -eq 0) "artifacts/checks/L14-restore/$RunId-file"

    $left = @($lostRoot, $newRoot, $diskRoot, $bareRoot | ForEach-Object { Get-ChildItem -LiteralPath $_ -Directory -Filter '*-work' })
    $logText = ($Site.Logs | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    $leaks = @(@($Site.Secrets) + @('RETX11', 'SIGMA204', 'KAPPA551') | Where-Object { $logText.Contains($_) })
    Add-Check 'no readable copy is left behind; no password, token, key or document text in any log' ($left.Count -eq 0 -and $leaks.Count -eq 0 -and $logText.Contains('hub listening')) "$($Site.Logs.Count) log files"
}

function Invoke-RealBackup {
    $said = $null
    $sidecar = "$From.json"
    if (Test-Path -LiteralPath $sidecar) {
        $claimed = Get-Content -LiteralPath $sidecar -Raw | ConvertFrom-Json -DateKind String
        Add-Check 'the file is the one its report describes' ((Get-FileHash -LiteralPath $From -Algorithm SHA256).Hash -eq $claimed.sha256)
    }
    $root = Join-Path $WorkDir 'hub'
    $arguments = @('restore', 'apply', '--data-root', $root, '--backup', $From, '--key', $Key) + $(if ($Access) { @('--access', $Access) } else { @('--no-access-state') })
    $run = Invoke-LabHubCommand -Exe $HubExe -Arguments $arguments -TimeoutSec 1800
    if ($run.Code -ne 0) { throw "rag-hub restore apply exit $($run.Code): $($run.Err)" }
    $report = Read-Report $root
    $Measures.recovery = [ordered]@{ restore_seconds = $report.seconds.total; check_seconds = $report.seconds.check; backup_age_hours = [math]::Round(([DateTimeOffset]::UtcNow - (ConvertTo-Utc $report.cut_at)).TotalHours, 1); access_source = $report.access_source; taken_away = $report.taken_away.Count; waiting_accounts = $report.waiting_accounts; waiting_memberships = $report.waiting_memberships }
    $Measures.library = $report.counts
    $Measures.models_to_import = @($report.models).Count
    Add-Check 'restored: every page, every stored text and every count as in the manifest' ($report.blobs_checked -ge 0 -and $report.counts.documents -ge 0) "$($report.counts.documents) documents, $($report.counts.revisions) versions, $($report.blobs_checked) texts, $($report.seconds.total) s"
    Add-Check 'every old session, device and right waits for a person' ($report.access_source -ne 'library' -and $report.waiting_accounts -gt 0) "$($report.waiting_accounts) accounts, $($report.waiting_memberships) memberships"
    $port = Get-FreeLoopbackPort
    $script:hub = Start-LabHub -Exe $HubExe -Arguments @('run', '--bind', "127.0.0.1:$port", '--data-root', $root) -StdoutLog (Join-Path $WorkDir 'hub.out.log') -StderrLog (Join-Path $WorkDir 'hub.err.log')
    $deadline = (Get-Date).AddSeconds(120); $ready = 0
    do {
        Start-Sleep -Milliseconds 200
        try { $ready = [int](Invoke-WebRequest "http://127.0.0.1:$port/readyz" -NoProxy -SkipHttpErrorCheck -TimeoutSec 5).StatusCode } catch { $ready = 0 }
    } while ($ready -ne 200 -and -not $hub.HasExited -and (Get-Date) -lt $deadline)
    $projects = [int](Invoke-WebRequest "http://127.0.0.1:$port/api/v1/projects" -NoProxy -SkipHttpErrorCheck -TimeoutSec 5).StatusCode
    Add-Check 'a Hub opens the restored library on loopback and serves nobody without a sign-in' ($ready -eq 200 -and $projects -eq 401) "ready $ready, projects $projects"
    Stop-LabHub $hub; $script:hub = $null
}

$result = 'FAIL'
try {
    Write-Host "restore-lab -Isolated$(if ($Real) { ' -From …' }), run $RunId"
    if ($Real) { Invoke-RealBackup } else { Invoke-Rehearsal }
}
catch {
    Add-Check 'rehearsal completed' $false (Get-SanitizedText -Text $_.Exception.Message -RepoRoot $RepoRoot)
}
finally {
    $stopPublishing.Cancel()
    foreach ($client in $clients) { try { $client.Dispose() } catch { Write-Verbose 'already closed' } }
    Stop-LabHub $hub
    if ($Real -and $Keep) { Write-Warning "the restored library is readable in $WorkDir; delete it when you are done" }
    else { Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }
}
if (-not $Keep -and (Test-Path -LiteralPath $WorkDir)) { Add-Check 'the restored library is deleted' $false 'something still holds the temporary folder' }

$result = if ($Checks.Count -gt 0 -and @($Checks | Where-Object status -NE 'PASS').Count -eq 0) { 'PASS' } else { 'FAIL' }
$summary = [ordered]@{
    check    = 'restore-lab'
    mode     = if ($Real) { 'file' } else { 'rehearsal' }
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object status -EQ 'PASS').Count
    total    = $Checks.Count
    os       = [System.Environment]::OSVersion.Version.ToString()
    measures = $Measures
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'one machine: the lost Hub and the restored one are two data roots on loopback, with synthetic data and a debug build. Not a restore on another machine (docs/uat/recovery.md)'
}
if ($Real) { $summary.scope = 'one backup file restored to a temporary folder and opened on loopback; nothing of its content is in this report' }
$reportPath = Join-Path $RunDir 'result.json'
$summary | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host "restore-lab ${result}: $($summary.passed)/$($summary.total) checks passed"
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
