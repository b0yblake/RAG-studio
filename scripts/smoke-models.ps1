#Requires -Version 7.2
<#
.SYNOPSIS
L07 end-to-end check with the real models: import, publish, search with
vectors and the reranker, fall back when either is late or broken.

.DESCRIPTION
pwsh.exe -NoProfile -File .\scripts\smoke-models.ps1 -ModelDir <dir> -RuntimeDir <dir> -RerankerDir <dir>

Runs the real rag-hub.exe (release build, dev profile, loopback only) on a
temporary data root:

- previews both imports (nothing is written), then imports and publishes
  multilingual-e5-small and the int8 bge-reranker-v2-m3 from local files
  with the manifests of docs/models;
- starts the Hub, publishes 24 synthetic Vietnamese documents over REST and
  waits for their vectors;
- searches as a reader: an English question, a question typed without marks
  and a question without an answer; every reply must say mode "hybrid" and
  carry no score;
- times 12 different questions, one at a time (PLAN 7: hybrid p95 <= 2.5 s);
- asks 8 questions at the same moment: every one is answered, in time, and
  the ones that were not reranked say so; keyword searches in the meantime
  stay within 500 ms;
- restarts the Hub: same answers without a new document embedding; retires
  and publishes the reranker over REST;
- changes one byte of the installed reranker: the Hub starts, reports
  hash_mismatch and answers with the fused order and reranker_unavailable;
- the Hub opens no connection beyond loopback; logs hold no query, document
  text or password.

Needs the model files outside the repo (or RAG_TEST_MODEL_DIR,
RAG_TEST_RUNTIME_DIR, RAG_TEST_RERANKER_DIR). Nothing is downloaded or
installed; about 1.1 GB is copied to a temporary folder and removed after.
Measurements hold for this machine only, over loopback.

Exit codes: 0 PASS, 1 FAIL, 2 usage or environment error, 4 model files
missing (BLOCKED).
Report: artifacts/checks/L07-smoke/<run>/result.json (filtered paths).
#>
[CmdletBinding()]
param(
    [string]$ModelDir = $env:RAG_TEST_MODEL_DIR,
    [string]$RuntimeDir = $env:RAG_TEST_RUNTIME_DIR,
    [string]$RerankerDir = $env:RAG_TEST_RERANKER_DIR,
    [string]$RunId
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/VerifyLib.ps1')
. (Join-Path $PSScriptRoot 'lib/LabHub.ps1')

function Exit-Usage([string]$Message, [int]$Code = 2) {
    [Console]::Error.WriteLine("smoke-models: $Message")
    exit $Code
}

$missing = @(
    if (-not $ModelDir -or -not (Test-Path -LiteralPath (Join-Path $ModelDir 'model.onnx') -PathType Leaf)) { '-ModelDir with model.onnx' }
    if (-not $RuntimeDir -or -not (Test-Path -LiteralPath (Join-Path $RuntimeDir 'onnxruntime.dll') -PathType Leaf)) { '-RuntimeDir with onnxruntime.dll' }
    if (-not $RerankerDir -or -not (Test-Path -LiteralPath (Join-Path $RerankerDir 'onnx/model_int8.onnx') -PathType Leaf)) { '-RerankerDir with onnx/model_int8.onnx' }
)
if ($missing) { Exit-Usage "BLOCKED, missing $($missing -join ', ')" 4 }

if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 6) }
if ($RunId -notmatch '^[A-Za-z0-9._-]{1,64}$') { Exit-Usage 'RunId may contain only letters, digits, dot, dash and underscore' }
$RunDir = Join-Path $RepoRoot "artifacts/checks/L07-smoke/$RunId"
New-Item -ItemType Directory -Force -Path $RunDir | Out-Null

$Passwords = @{ operator = 'model smoke passphrase 01'; editora = 'model smoke passphrase 02'; readerb = 'model smoke passphrase 03' }
$Secrets = [System.Collections.Generic.List[string]]::new()
foreach ($value in $Passwords.Values) { $Secrets.Add($value) }

# Synthetic documents. Every one is a long passage (about the longest chunk
# of the Hub), so a question makes the reranker read 10 long passages.
$Topics = [ordered]@{
    'hoan-tien'      = 'Khách hàng được hoàn tiền trong 24 giờ sau khi bộ phận đối soát xác nhận giao dịch lỗi.'
    'giao-hang'      = 'Đơn hàng từ 300.000 đồng được miễn phí vận chuyển trong nội thành.'
    'nghi-phep'      = 'Nhân viên chính thức có 14 ngày nghỉ phép hưởng lương mỗi năm.'
    'thu-viec'       = 'Thời gian thử việc của nhân viên văn phòng là 60 ngày.'
    'mat-khau'       = 'Mật khẩu tài khoản nội bộ phải đổi sau mỗi 90 ngày.'
    'bao-hanh'       = 'Sản phẩm điện tử được bảo hành 24 tháng kể từ ngày mua.'
    'kiem-ke'        = 'Kho hàng được kiểm kê vào ngày làm việc cuối cùng của mỗi quý.'
    'cong-tac'       = 'Chi phí khách sạn khi đi công tác được thanh toán tối đa 900.000 đồng mỗi đêm.'
    'dao-tao'        = 'Mỗi nhân viên có ngân sách đào tạo 5 triệu đồng mỗi năm.'
    'lam-them'       = 'Làm thêm giờ vào cuối tuần được trả 200% lương giờ.'
    'hoa-don'        = 'Hóa đơn điện tử được gửi qua email trong vòng một ngày làm việc.'
    'doi-hang'       = 'Khách được đổi kích cỡ quần áo một lần trong 7 ngày.'
    'phong-hop'      = 'Phòng họp phải được đặt trước ít nhất hai giờ.'
    'khach-tham'     = 'Khách tham quan phải đeo thẻ và có nhân viên đi cùng.'
    'sao-luu'        = 'Cơ sở dữ liệu được sao lưu lúc 2 giờ sáng hằng ngày.'
    'nhat-ky'        = 'Nhật ký truy cập được lưu 180 ngày rồi xóa.'
    'the-qua-tang'   = 'Thẻ quà tặng có giá trị sử dụng trong 12 tháng.'
    'tra-gop'        = 'Trả góp áp dụng cho đơn hàng từ 3 triệu đồng.'
    'nha-cung-cap'   = 'Nhà cung cấp mới phải có hai người phê duyệt.'
    'laptop-mat'     = 'Khi mất máy tính xách tay, phải báo cho bộ phận kỹ thuật trong một giờ.'
    'thuong-tet'     = 'Thưởng Tết được trả trước kỳ nghỉ ít nhất mười ngày.'
    'gui-xe'         = 'Nhân viên được gửi xe miễn phí ở tầng hầm B2.'
    'suat-an'        = 'Phụ cấp ăn trưa là 40.000 đồng cho mỗi ngày làm việc.'
    'lam-tu-xa'      = 'Nhân viên được làm việc từ xa tối đa hai ngày mỗi tuần.'
}
$Filler = 'Quy định này áp dụng cho mọi chi nhánh, do trưởng bộ phận theo dõi và được rà soát định kỳ. '

$English = @{ query = 'How many paid vacation days do employees get each year?'; path = 'quy-dinh/nghi-phep.md' }
$NoMarks = @{ query = 'thoi gian thu viec cua nhan vien van phong'; path = 'quy-dinh/thu-viec.md' }
$Nothing = 'Giá cổ phiếu của công ty hôm nay là bao nhiêu?'
$Timed = @(
    'How long is the probation period?', 'When is stock counted in the warehouse?',
    'Đi công tác ở khách sạn thì được trả bao nhiêu?', 'Bao lâu phải thay mật khẩu một lần?',
    'What should I do if my laptop is lost?', 'Mua đồ điện tử hỏng thì được sửa miễn phí bao lâu?',
    'How much is the lunch allowance?', 'Cuối tuần đi làm được tính lương thế nào?',
    'Can I work from home?', 'Áo chật quá thì đổi được không?',
    'How long are access logs kept?', 'Mua hàng bao nhiêu tiền thì được trả góp?'
)

$Checks = [System.Collections.Generic.List[object]]::new()
function Add-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $Checks.Add([pscustomobject]@{ name = $Name; status = if ($Ok) { 'PASS' } else { 'FAIL' }; detail = $Detail })
    Write-Host ("  {0,-4} {1}{2}" -f $(if ($Ok) { 'PASS' } else { 'FAIL' }), $Name, $(if ($Detail) { " ($Detail)" } else { '' }))
}

Push-Location -LiteralPath $RepoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked 2>$null | ConvertFrom-Json -Depth 30
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo metadata failed' }
    & cargo build --release -p rag-hub --locked 2>&1 | Out-File -LiteralPath (Join-Path $RunDir 'build.log') -Encoding utf8
    if ($LASTEXITCODE -ne 0) { Exit-Usage 'cargo build failed (build.log)' }
}
finally { Pop-Location }
$Exe = Join-Path $metadata.target_directory 'release/rag-hub.exe'

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ("rag-mod-" + [guid]::NewGuid().ToString('N').Substring(0, 12))
New-Item -ItemType Directory -Path $WorkDir | Out-Null
$DataRoot = Join-Path $WorkDir 'hub'
$Docs = Join-Path $RepoRoot 'docs/models'
$script:Origin = ''
$hub = $null
$runs = 0
$Figures = [ordered]@{}
$result = 'FAIL'
$client = [System.Net.Http.HttpClient]::new([System.Net.Http.SocketsHttpHandler]@{ UseCookies = $false; UseProxy = $false; AllowAutoRedirect = $false })
$client.Timeout = [timespan]::FromSeconds(30)

function Send([string]$Method, [string]$Target, [string]$Body = $null, [hashtable]$Headers = @{}) {
    $dict = [System.Collections.Generic.Dictionary[string, string]]::new()
    foreach ($key in $Headers.Keys) { $dict[$key] = [string]$Headers[$key] }
    [LabHttp]::Send($client, $Method, "$($script:Origin)$Target", $(if ($Body) { $Body } else { [NullString]::Value }), $dict)
}
function As($Session, [string]$Method, [string]$Target, [string]$Body = $null, [hashtable]$Extra = @{}) {
    $headers = @{ Cookie = "rag_session=$($Session.Token)" } + $Extra
    if ($Method -ne 'GET') { $headers.Origin = $script:Origin; $headers['X-CSRF-Token'] = $Session.Csrf }
    Send $Method $Target $Body $headers
}
function Read-Json($Reply) { if ($Reply.Body) { $Reply.Body | ConvertFrom-Json -Depth 30 } }
function Assert-Status($Reply, [int]$Expected, [string]$What) {
    if ($Reply.Status -ne $Expected) { throw "$What answered $($Reply.Status), expected $Expected" }
    Read-Json $Reply
}
function Sign-In([string]$Login) {
    $reply = Send 'POST' '/api/v1/auth/login' (@{ login = $Login; password = $Passwords[$Login] } | ConvertTo-Json -Compress) @{ Origin = $script:Origin }
    $json = Assert-Status $reply 200 "sign-in of $Login"
    $cookie = $reply.SetCookies | Where-Object { $_ -like 'rag_session=*' } | Select-Object -First 1
    $token = ($cookie -split ';')[0].Substring('rag_session='.Length)
    $Secrets.Add($token); $Secrets.Add([string]$json.csrf_token)
    [pscustomobject]@{ Token = $token; Csrf = [string]$json.csrf_token }
}
function Start-Hub {
    $script:runs += 1
    $out = Join-Path $WorkDir "hub$($script:runs).stdout.log"
    $process = Start-LabHub -Exe $Exe -Arguments @('run', '--bind', '127.0.0.1:0', '--data-root', $DataRoot) -StdoutLog $out -StderrLog (Join-Path $WorkDir "hub$($script:runs).stderr.log")
    $deadline = (Get-Date).AddSeconds(30)
    $script:Origin = ''
    while ((Get-Date) -lt $deadline -and -not $process.HasExited) {
        $text = Get-Content -LiteralPath $out -Raw -ErrorAction SilentlyContinue
        if ($text -and $text -match '(?m)^listening (http://127\.0\.0\.1:\d+)\r?$') { $script:Origin = $Matches[1] }
        if ($script:Origin -and (Send 'GET' '/readyz').Status -eq 200) { return $process }
        Start-Sleep -Milliseconds 100
    }
    throw 'the Hub did not become ready'
}
function Get-Models($Session) { Assert-Status (As $Session 'GET' '/api/v1/admin/models') 200 'model list' }
function Wait-Loaded($Session, [string]$Reranking) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    while ($watch.Elapsed.TotalSeconds -lt 60) {
        $models = Get-Models $Session
        if ($models.loaded.state -eq 'ready' -and $models.reranking.state -eq $Reranking) {
            return [pscustomobject]@{ Models = $models; Ms = $watch.ElapsedMilliseconds }
        }
        if ($models.loaded.state -eq 'failed') { throw "model failed to load: $($models.loaded.error_code)" }
        Start-Sleep -Milliseconds 100
    }
    throw "reranking is $($models.reranking.state), expected $Reranking"
}
function Find($Session, [string]$Query) {
    $reply = As $Session 'POST' "/api/v1/projects/$Project/search" (@{ query = $Query } | ConvertTo-Json -Compress)
    [pscustomobject]@{ Raw = $reply.Body; Json = (Assert-Status $reply 200 'search') }
}
function Get-Ids($Found) { @($Found.Json.hits | ForEach-Object { $_.chunk_id }) -join ',' }
function Get-First($Found) { if (@($Found.Json.hits).Count) { [string]$Found.Json.hits[0].path } else { '' } }
function Invoke-Import([string]$Kind, [string]$Dir, [string]$Manifest, [string[]]$More = @()) {
    Invoke-LabHubCommand -Exe $Exe -TimeoutSec 180 -Arguments (@($Kind, 'import', '--data-root', $DataRoot, '--model-dir', $Dir, '--runtime-dir', $RuntimeDir,
            '--manifest', (Join-Path $Docs $Manifest), '--runtime-manifest', (Join-Path $Docs 'onnxruntime-1.31.0-win-x64.runtime.json')) + $More)
}
function Get-Percentile([double[]]$Values, [double]$P) { ($Values | Sort-Object)[[math]::Max(0, [math]::Ceiling($P / 100 * $Values.Count) - 1)] }

try {
    Write-Host "smoke-models, run $RunId"

    # ------------------------------------------------ import and publish
    $previews = @(
        (Invoke-Import 'model' $ModelDir 'multilingual-e5-small.model.json'),
        (Invoke-Import 'reranker' $RerankerDir 'bge-reranker-v2-m3-int8.reranker.json')
    )
    Add-Check 'both previews pass and write nothing' (@($previews | Where-Object { $_.Code -ne 0 }).Count -eq 0 -and -not (Test-Path -LiteralPath $DataRoot)) "exit $($previews.Code -join '/')"
    if ("$($previews[1].Out)" -match 'slowest question here: (\d+) ms') { $Figures.slowest_question_ms = [int]$Matches[1] }
    Add-Check 'the reranker preview times the slowest question' ($Figures.Contains('slowest_question_ms')) "$($Figures.slowest_question_ms) ms"

    $run = Invoke-LabHubCommand -Exe $Exe -Arguments @('admin', 'create-operator', '--login', 'operator', '--password-stdin', '--data-root', $DataRoot) -StdIn $Passwords.operator
    if ($run.Code -ne 0) { throw "create-operator exit $($run.Code)" }
    $ids = @{}
    foreach ($kind in 'model', 'reranker') {
        $applied = if ($kind -eq 'model') { Invoke-Import $kind $ModelDir 'multilingual-e5-small.model.json' @('--apply') } else { Invoke-Import $kind $RerankerDir 'bge-reranker-v2-m3-int8.reranker.json' @('--apply') }
        if ("$($applied.Out)" -match 'publish with `rag-hub \w+ publish (\w+)`') { $ids[$kind] = $Matches[1] }
        $published = if ($ids[$kind]) { Invoke-LabHubCommand -Exe $Exe -TimeoutSec 120 -Arguments @($kind, 'publish', '--data-root', $DataRoot, $ids[$kind]) } else { $null }
        Add-Check "$kind imported and published from the console" ($applied.Code -eq 0 -and $published -and $published.Code -eq 0) "$($ids[$kind])"
    }

    # ------------------------------------------------ Hub, documents, vectors
    $hub = Start-Hub
    $op = Sign-In 'operator'
    $loaded = Wait-Loaded $op 'ready'
    $Figures.load_ms = $loaded.Ms
    Add-Check 'the Hub is ready first and loads model and reranker after' ($loaded.Models.reranking.reranker_id -eq $ids.reranker -and $loaded.Models.loaded.model_id -eq $ids.model) "$($loaded.Ms) ms"
    $users = @{}
    foreach ($login in 'editora', 'readerb') {
        $users[$login] = [string](Assert-Status (As $op 'POST' '/api/v1/users' (@{ login = $login; display_name = $login; password = $Passwords[$login] } | ConvertTo-Json -Compress)) 201 'new user').user.id
    }
    $Project = [string](Assert-Status (As $op 'POST' '/api/v1/projects' (@{ name = 'Lab'; admin_user_id = $users.editora } | ConvertTo-Json -Compress)) 201 'new project').project.id
    $a = Sign-In 'editora'
    $null = Assert-Status (As $a 'POST' "/api/v1/projects/$Project/members" '{"login":"readerb","role":"reader"}') 201 'new member'
    $b = Sign-In 'readerb'
    foreach ($name in $Topics.Keys) {
        $text = "# Quy định`n`n## $($name.Replace('-', ' '))`n`n$($Topics[$name]) $($Filler * 8)`n"
        $made = Assert-Status (As $a 'POST' "/api/v1/projects/$Project/documents" (@{ path = "quy-dinh/$name.md"; content = $text; restricted = $false } | ConvertTo-Json -Compress)) 201 'new document'
        $doc = "/api/v1/projects/$Project/documents/$($made.document.id)"
        $etag = (As $a 'GET' $doc).Headers['ETag']
        $sent = As $a 'POST' "$doc/publish" (@{ draft_id = $made.draft.id; base_revision_id = $null } | ConvertTo-Json -Compress) @{ 'If-Match' = $etag; 'Idempotency-Key' = "smoke-$([guid]::NewGuid().ToString('N'))" }
        $null = Assert-Status $sent 202 'publish'
    }
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 200
        $status = Assert-Status (As $b 'GET' "/api/v1/projects/$Project/status") 200 'status'
    } until (($status.documents -eq $Topics.Count -and $status.fresh -and @($status.modes) -contains 'hybrid') -or $watch.Elapsed.TotalSeconds -gt 60)
    Add-Check "$($Topics.Count) documents published over REST have their vectors" ($status.documents -eq $Topics.Count -and @($status.modes) -contains 'hybrid') "$($status.chunks) chunks, $($watch.ElapsedMilliseconds) ms after the last publish"
    $embeddings = (Get-Models $op).embedding.document_embeddings

    # ------------------------------------------------ answers
    $en = Find $b $English.query
    Add-Check 'an English question finds the Vietnamese rule first' ((Get-First $en) -eq $English.path -and $en.Json.mode_used -eq 'hybrid') "$(Get-First $en), $($en.Json.mode_used), warnings [$($en.Json.warnings -join ',')]"
    $plain = Find $b $NoMarks.query
    Add-Check 'a question typed without marks finds its rule first' ((Get-First $plain) -eq $NoMarks.path -and $plain.Json.mode_used -eq 'hybrid') (Get-First $plain)
    $none = Find $b $Nothing
    Add-Check 'a question the store cannot answer gets no_match' ($none.Json.status -eq 'no_match' -and @($none.Json.hits).Count -eq 0) $none.Json.status
    Add-Check 'no reply carries a score or a rank' (-not (@($en, $plain, $none) | Where-Object { $_.Raw -match '"(score|similarity|rank|reranked|reranker)"' }))
    $after = (Get-Models $op).reranking
    Add-Check 'the three questions were reranked in time' ($after.questions -eq 3 -and ($after.timeouts + $after.busy + $after.failures) -eq 0) "questions $($after.questions), timeouts $($after.timeouts)"

    # ------------------------------------------------ one user, 12 questions
    $partial = 0
    $ms = foreach ($query in $Timed) {
        $watch = [System.Diagnostics.Stopwatch]::StartNew()
        $found = Find $b $query
        $watch.Elapsed.TotalMilliseconds
        if (@($found.Json.warnings) -contains 'rerank_partial') { $partial += 1 }
    }
    $Figures.partial_one_user = $partial
    $Figures.search_ms_p50 = [math]::Round((Get-Percentile $ms 50)); $Figures.search_ms_p95 = [math]::Round((Get-Percentile $ms 95)); $Figures.search_ms_max = [math]::Round(($ms | Measure-Object -Maximum).Maximum)
    $one = (Get-Models $op).reranking
    $Figures.timeouts_one_user = $one.timeouts - $after.timeouts
    Add-Check 'one user, 12 questions over long passages: p95 within 2,500 ms' ($Figures.search_ms_p95 -le 2500) "p50 $($Figures.search_ms_p50) ms, p95 $($Figures.search_ms_p95) ms, max $($Figures.search_ms_max) ms, 8 or 9 of 10 passages read: $partial, not reranked in time: $($Figures.timeouts_one_user)"

    # ------------------------------------------------ 8 questions at once
    $url = "$($script:Origin)/api/v1/projects/$Project/search"
    $tasks = foreach ($query in ($Timed | Select-Object -First 8)) {
        $request = [System.Net.Http.HttpRequestMessage]::new('POST', $url)
        $null = $request.Headers.TryAddWithoutValidation('Cookie', "rag_session=$($b.Token)")
        $null = $request.Headers.TryAddWithoutValidation('Origin', $script:Origin)
        $null = $request.Headers.TryAddWithoutValidation('X-CSRF-Token', $b.Csrf)
        $request.Content = [System.Net.Http.StringContent]::new((@{ query = $query } | ConvertTo-Json -Compress), [System.Text.Encoding]::UTF8, 'application/json')
        , $client.SendAsync($request)
    }
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    # The reranker takes every core: keyword searches must stay quick.
    $keyword = foreach ($i in 1..5) {
        $one_ms = [System.Diagnostics.Stopwatch]::StartNew()
        $null = Assert-Status (As $a 'POST' "/api/v1/projects/$Project/search" '{"query":"đối soát hoàn tiền","mode":"keyword"}') 200 'keyword search'
        $one_ms.Elapsed.TotalMilliseconds
    }
    $Figures.keyword_ms_max_while_reranking = [math]::Round(($keyword | Measure-Object -Maximum).Maximum)
    $null = [System.Threading.Tasks.Task]::WaitAll([System.Threading.Tasks.Task[]]$tasks, 30000)
    $Figures.eight_at_once_ms = $watch.ElapsedMilliseconds
    $replies = foreach ($task in $tasks) { [pscustomobject]@{ Status = [int]$task.Result.StatusCode; Json = ($task.Result.Content.ReadAsStringAsync().Result | ConvertFrom-Json -Depth 30) } }
    $many = (Get-Models $op).reranking
    $told = @($replies | Where-Object { @($_.Json.warnings) -match '^rerank_(busy|timeout)$' }).Count
    $late = ($many.timeouts - $one.timeouts) + ($many.busy - $one.busy)
    $Figures.eight_at_once_reranked = $many.questions - $one.questions
    Add-Check '8 questions at once: all answered as hybrid within 3.5 s' (@($replies | Where-Object { $_.Status -eq 200 -and $_.Json.mode_used -eq 'hybrid' }).Count -eq 8 -and $Figures.eight_at_once_ms -le 3500) "$($Figures.eight_at_once_ms) ms"
    Add-Check 'keyword searches in the meantime stay within 500 ms' ($Figures.keyword_ms_max_while_reranking -le 500) "slowest of 5: $($Figures.keyword_ms_max_while_reranking) ms"
    Add-Check 'each one that was not reranked says so, and only those' ($told -eq $late -and ($late + $Figures.eight_at_once_reranked) -eq 8) "reranked $($Figures.eight_at_once_reranked), late or turned away $late, warned $told"

    $hub.Refresh()
    $Figures.peak_memory_mb = [math]::Round($hub.PeakWorkingSet64 / 1MB)
    $remote = @(Get-NetTCPConnection -OwningProcess $hub.Id -ErrorAction SilentlyContinue | Where-Object { $_.LocalAddress -ne '127.0.0.1' -or $_.RemoteAddress -notin '127.0.0.1', '0.0.0.0' })
    Add-Check 'the Hub holds no socket beyond loopback' ($remote.Count -eq 0) "$($remote.Count)"

    # ------------------------------------------------ restart, retire, publish
    Stop-LabHub $hub
    $hub = Start-Hub
    $loaded = Wait-Loaded $op 'ready'
    $Figures.reload_ms = $loaded.Ms
    $again = Find $b $English.query
    $counts = (Get-Models $op).embedding
    Add-Check 'after a restart: same hits, no new document embedding' ((Get-Ids $en) -and (Get-Ids $again) -eq (Get-Ids $en) -and $counts.document_embeddings -eq 0 -and $counts.pending -eq 0 -and $embeddings -gt 0) "embeddings: first run $embeddings, after restart $($counts.document_embeddings), pending $($counts.pending); same hits $((Get-Ids $again) -eq (Get-Ids $en)), warnings [$($again.Json.warnings -join ',')]"
    $retired = As $op 'POST' "/api/v1/admin/rerankers/$($ids.reranker)/retire"
    $without = Find $b $English.query
    Add-Check 'retired over REST: hybrid goes on without it and without a warning' ($retired.Status -eq 200 -and (Get-Models $op).reranking.state -eq 'off' -and $without.Json.mode_used -eq 'hybrid' -and @($without.Json.warnings).Count -eq 0) "status $($retired.Status)"
    $denied = As $a 'POST' "/api/v1/admin/rerankers/$($ids.reranker)/publish"
    $republished = As $op 'POST' "/api/v1/admin/rerankers/$($ids.reranker)/publish"
    Add-Check 'only an operator publishes it again' ($denied.Status -in 403, 404 -and $republished.Status -eq 200 -and (Get-Models $op).reranking.state -eq 'ready') "editor $($denied.Status), operator $($republished.Status)"

    # ------------------------------------------------ a changed file
    Stop-LabHub $hub
    $installed = Get-ChildItem -LiteralPath $DataRoot -Recurse -File -Filter 'model_int8.onnx' | Select-Object -First 1
    $stream = [System.IO.File]::Open($installed.FullName, 'Open', 'ReadWrite')
    try { $null = $stream.Seek(1000, 'Begin'); $byte = $stream.ReadByte(); $null = $stream.Seek(1000, 'Begin'); $stream.WriteByte($byte -bxor 1) } finally { $stream.Dispose() }
    $hub = Start-Hub
    $loaded = Wait-Loaded $op 'failed'
    $broken = Find $b $English.query
    Add-Check 'one changed byte: hash_mismatch, searches keep the fused order and say reranker_unavailable' ($loaded.Models.reranking.error_code -eq 'hash_mismatch' -and $broken.Json.mode_used -eq 'hybrid' -and (@($broken.Json.warnings) -join ',') -eq 'reranker_unavailable') "$($loaded.Models.reranking.error_code), [$($broken.Json.warnings -join ',')]"

    # ------------------------------------------------ logs
    Stop-LabHub $hub
    $logText = (Get-ChildItem -LiteralPath $WorkDir -Filter '*.log' -File | ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw -Encoding utf8 }) -join "`n"
    $words = @($Secrets) + @($Timed) + @($English.query, $NoMarks.query, $Nothing) + @($Topics.Values)
    $found = @($words | Where-Object { $logText.Contains($_) })
    Add-Check 'logs hold no password, token, question or document text' ($logText.Length -gt 0 -and $found.Count -eq 0) "$($found.Count) found"

    $result = if (@($Checks | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'FAIL' }
}
catch {
    Add-Check 'smoke run completed' $false (Get-SanitizedText -Text "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" -RepoRoot $RepoRoot)
}
finally {
    Stop-LabHub $hub
    $client.Dispose()
    Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue
}

$report = [ordered]@{
    check    = 'smoke-models'
    run_id   = $RunId
    result   = $result
    finished = (Get-Date).ToString('yyyy-MM-ddTHH:mm:sszzz')
    passed   = @($Checks | Where-Object { $_.status -eq 'PASS' }).Count
    total    = $Checks.Count
    figures  = $Figures
    checks   = @($Checks | ForEach-Object { [ordered]@{ name = $_.name; status = $_.status; detail = (Get-SanitizedText -Text $_.detail -RepoRoot $RepoRoot) } })
    scope    = 'release build, dev profile, loopback only, one machine, synthetic documents, real models from local files; no LAN, no other machine, network not cut'
}
$reportPath = Join-Path $RunDir 'result.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding utf8
Write-Host ''
Write-Host ("smoke-models {0}: {1}/{2} checks passed" -f $result, $report.passed, $report.total)
Write-Host "report: $([System.IO.Path]::GetRelativePath($RepoRoot, $reportPath).Replace('\', '/'))"
exit $(if ($result -eq 'PASS') { 0 } else { 1 })
