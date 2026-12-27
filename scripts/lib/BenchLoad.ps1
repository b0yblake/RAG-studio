# Load for scripts/bench.ps1 (L13-T02): MCP clients over stdio that time
# every call, a publisher that keeps replacing one document, and a sampler
# of the Hub's CPU and memory. And for scripts/soak.ps1 (L14-T03): readers
# and writers who go on for hours through a Hub that is killed under them.
# Dot-source lib/LabHub.ps1 first.
#
# The times are the client's own (Stopwatch around one tools/call), so they
# hold everything a person waits for: stdio, rag-mcp, TLS, the Hub. The line
# rag-mcp logs for the same call tells its parts apart.

Set-StrictMode -Version Latest

if (-not ('BenchClient' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;

public sealed class BenchSample {
    public string Client = "", Phase = "", Asked = "", ModeUsed = "", Status = "", Code = "", Warnings = "", FirstPath = "";
    public double HostMs, ToolMs = -1, HubMs = -1, NetworkMs = -1;
    public bool Ok, Leak;
    public int Bytes, Hits;
    /// Of the document that keeps changing: the version known to be
    /// published when the question was sent, and the one the answer quotes.
    public int Known = -1, Quoted = -1;
}

public sealed class BenchQuestion {
    public string Query = "";
    /// About the document that keeps changing.
    public bool Live;
}

/// What the publisher has seen published, and how long each one took.
public sealed class BenchLive {
    public volatile int Published;
    public readonly ConcurrentQueue<double> Ms = new ConcurrentQueue<double>();
    public readonly ConcurrentQueue<string> Problems = new ConcurrentQueue<string>();
}

/// One rag-mcp process, spoken to as an AI host does.
public sealed class BenchClient : IDisposable {
    static readonly Regex Line = new Regex(@"-> .+ in ([0-9.]+) ms, \d+ bytes(?:; trace \S+, Hub ([0-9.]+) ms(?:, network ([0-9.]+) ms)?)?");
    static readonly Regex Version = new Regex(@"BENCHLIVE đang ở phiên bản (\d+)");
    readonly Process process;
    readonly ConcurrentDictionary<int, TaskCompletionSource<(long at, string line)>> waiting = new();
    readonly List<Match> logged = new List<Match>();
    readonly Thread reader, errors;
    readonly object writing = new object();
    int next;
    public readonly string Name;
    public readonly List<BenchSample> Samples = new List<BenchSample>();

    public BenchClient(string name, string exe, string binding, string home, string folder) {
        Name = name;
        var info = new ProcessStartInfo(exe) {
            UseShellExecute = false, WorkingDirectory = folder, CreateNoWindow = true,
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = new UTF8Encoding(false), StandardErrorEncoding = new UTF8Encoding(false)
        };
        info.ArgumentList.Add("--binding"); info.ArgumentList.Add(binding);
        info.Environment["RAG_BRIDGE_HOME"] = home;
        info.Environment["CLAUDE_PROJECT_DIR"] = folder;
        process = Process.Start(info);
        reader = new Thread(Read) { IsBackground = true }; reader.Start();
        errors = new Thread(ReadErrors) { IsBackground = true }; errors.Start();
    }

    void Read() {
        string line;
        while ((line = process.StandardOutput.ReadLine()) != null) {
            long at = Stopwatch.GetTimestamp();
            try {
                using (var reply = JsonDocument.Parse(line))
                    if (reply.RootElement.TryGetProperty("id", out var id) && id.TryGetInt32(out int n) && waiting.TryRemove(n, out var call)) call.TrySetResult((at, line));
            } catch (JsonException) { }
        }
        foreach (var call in waiting.Values) call.TrySetException(new IOException("rag-mcp closed stdout"));
    }

    void ReadErrors() {
        string line;
        while ((line = process.StandardError.ReadLine()) != null) {
            var match = Line.Match(line);
            if (match.Success) lock (logged) logged.Add(match);
        }
    }

    (double ms, string line) Call(string method, object args, int timeoutMs) {
        int id = Interlocked.Increment(ref next);
        var call = new TaskCompletionSource<(long at, string line)>(TaskCreationOptions.RunContinuationsAsynchronously);
        waiting[id] = call;
        string message = JsonSerializer.Serialize(new Dictionary<string, object> { ["jsonrpc"] = "2.0", ["id"] = id, ["method"] = method, ["params"] = args });
        long sent = Stopwatch.GetTimestamp();
        lock (writing) { process.StandardInput.WriteLine(message); process.StandardInput.Flush(); }
        if (!call.Task.Wait(timeoutMs)) throw new TimeoutException(method + " had no reply within " + timeoutMs + " ms");
        return (Stopwatch.GetElapsedTime(sent, call.Task.Result.at).TotalMilliseconds, call.Task.Result.line);
    }

    public void Open() {
        Call("initialize", new Dictionary<string, object> { ["protocolVersion"] = "2025-06-18", ["capabilities"] = new Dictionary<string, object>(), ["clientInfo"] = new Dictionary<string, object> { ["name"] = "bench", ["version"] = "0" } }, 30000);
        lock (writing) { process.StandardInput.WriteLine("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}"); process.StandardInput.Flush(); }
    }

    /// One search. An answer that takes longer than timeoutMs is a sample
    /// with code "no_reply", not a missing one.
    public BenchSample Search(string phase, string mode, BenchQuestion question, BenchLive live, string[] secrets, int timeoutMs) {
        var sample = new BenchSample { Client = Name, Phase = phase, Asked = mode, Known = question.Live && live != null ? live.Published : -1 };
        try {
            var (ms, line) = Call("tools/call", new Dictionary<string, object> { ["name"] = "search_knowledge", ["arguments"] = new Dictionary<string, object> { ["query"] = question.Query, ["mode"] = mode } }, timeoutMs);
            sample.HostMs = ms;
            Fill(sample, line, secrets);
        } catch (Exception error) {
            sample.HostMs = timeoutMs;
            sample.Code = (error is AggregateException a ? a.InnerException : error) is TimeoutException ? "no_reply" : "client_closed";
        }
        return sample;
    }

    void Fill(BenchSample sample, string line, string[] secrets) {
        using (var reply = JsonDocument.Parse(line)) {
            if (!reply.RootElement.TryGetProperty("result", out var result)) { sample.Code = "protocol_error"; return; }
            string text = result.GetProperty("content")[0].GetProperty("text").GetString();
            sample.Bytes = Encoding.UTF8.GetByteCount(text);
            sample.Leak = secrets.Any(text.Contains);
            using (var body = JsonDocument.Parse(text)) {
                var root = body.RootElement;
                if (result.TryGetProperty("isError", out var failed) && failed.ValueKind == JsonValueKind.True) {
                    sample.Code = root.GetProperty("error").GetProperty("code").GetString();
                    return;
                }
                sample.Ok = true;
                sample.ModeUsed = root.GetProperty("mode_used").GetString();
                sample.Status = root.GetProperty("status").GetString();
                if (root.TryGetProperty("warnings", out var warnings)) sample.Warnings = string.Join(",", warnings.EnumerateArray().Select(w => w.GetString()));
                var hits = root.GetProperty("hits");
                sample.Hits = hits.GetArrayLength();
                if (sample.Hits > 0) sample.FirstPath = hits[0].GetProperty("path").GetString();
                foreach (var hit in hits.EnumerateArray()) {
                    var version = Version.Match(hit.GetProperty("excerpt").GetString());
                    if (version.Success) sample.Quoted = int.Parse(version.Groups[1].Value, CultureInfo.InvariantCulture);
                }
            }
        }
    }

    /// Asks the questions one after another; the lines rag-mcp logged
    /// meanwhile belong to them in the same order.
    public void Run(string phase, string mode, BenchQuestion[] questions, BenchLive live, string[] secrets, int timeoutMs) {
        int before; lock (logged) before = logged.Count;
        var mine = questions.Select(q => Search(phase, mode, q, live, secrets, timeoutMs)).ToList();
        for (int i = 0; i < 40; i++) { lock (logged) if (logged.Count - before >= mine.Count) break; Thread.Sleep(5); }
        lock (logged) {
            if (logged.Count - before == mine.Count)
                for (int i = 0; i < mine.Count; i++) {
                    mine[i].ToolMs = Number(logged[before + i].Groups[1]);
                    mine[i].HubMs = Number(logged[before + i].Groups[2]);
                    mine[i].NetworkMs = Number(logged[before + i].Groups[3]);
                }
        }
        lock (Samples) Samples.AddRange(mine);
    }

    static double Number(Group group) => group.Success ? double.Parse(group.Value, CultureInfo.InvariantCulture) : -1;

    /// Keeps `parallel` questions open until stopped, without waiting for
    /// anyone; join the threads it returns.
    public Thread[] Flood(string phase, string mode, BenchQuestion[] questions, string[] secrets, int parallel, int timeoutMs, CancellationToken stop) {
        int at = 0;
        var threads = Enumerable.Range(0, parallel).Select(_ => new Thread(() => {
            while (!stop.IsCancellationRequested) {
                var sample = Search(phase, mode, questions[Interlocked.Increment(ref at) % questions.Length], null, secrets, timeoutMs);
                lock (Samples) Samples.Add(sample);
                if (!sample.Ok) Thread.Sleep(200);
            }
        }) { IsBackground = true }).ToArray();
        foreach (var thread in threads) thread.Start();
        return threads;
    }

    public void Dispose() {
        try { process.StandardInput.Close(); if (!process.WaitForExit(3000)) process.Kill(); } catch (Exception) { }
        process.Dispose();
    }
}

public static class BenchLoad {
    /// Runs one list of questions per client at the same time; milliseconds
    /// until the last client is done.
    public static double Together(BenchClient[] clients, string phase, string mode, BenchQuestion[][] questions, BenchLive live, string[] secrets, int timeoutMs) {
        using (var start = new ManualResetEventSlim()) {
            var threads = clients.Select((client, i) => new Thread(() => { start.Wait(); client.Run(phase, mode, questions[i], live, secrets, timeoutMs); }) { IsBackground = true }).ToList();
            threads.ForEach(t => t.Start());
            var watch = Stopwatch.StartNew();
            start.Set();
            threads.ForEach(t => t.Join());
            return watch.Elapsed.TotalMilliseconds;
        }
    }

    /// Publishes version after version of one document until stopped, one at
    /// a time and at most one per `everyMs`. Timed from saving the draft to
    /// seeing the job published, as the person at the editor waits.
    public static Thread Publish(HttpClient http, string origin, string project, string document, string cookie, string csrf, int bytes, BenchLive live, int everyMs, CancellationToken stop) {
        var thread = new Thread(() => {
            string root = "/api/v1/projects/" + project;
            (JsonElement body, string etag) Send(string method, string path, object body, int expected, string ifMatch) {
                using (var request = new HttpRequestMessage(new HttpMethod(method), origin + root + path)) {
                    request.Headers.TryAddWithoutValidation("Cookie", cookie);
                    if (method != "GET") { request.Headers.TryAddWithoutValidation("Origin", origin); request.Headers.TryAddWithoutValidation("X-CSRF-Token", csrf); }
                    if (ifMatch != null) { request.Headers.TryAddWithoutValidation("If-Match", ifMatch); request.Headers.TryAddWithoutValidation("Idempotency-Key", "bench-" + Guid.NewGuid().ToString("N")); }
                    if (body != null) request.Content = new StringContent(JsonSerializer.Serialize(body), Encoding.UTF8, "application/json");
                    using (var response = http.Send(request)) {
                        string text = response.Content.ReadAsStringAsync().GetAwaiter().GetResult();
                        if ((int)response.StatusCode != expected) throw new InvalidOperationException(method + " answered " + (int)response.StatusCode + " " + text);
                        return (JsonDocument.Parse(text).RootElement, response.Headers.ETag?.ToString());
                    }
                }
            }
            while (!stop.IsCancellationRequested) {
                int version = live.Published + 1;
                string content = BenchText.Live(version, bytes);
                var watch = Stopwatch.StartNew();
                try {
                    var draft = Send("POST", "/documents/" + document + "/drafts", new Dictionary<string, object> { ["content"] = content }, 201, null).body.GetProperty("draft").GetProperty("id").GetString();
                    var (meta, etag) = Send("GET", "/documents/" + document, null, 200, null);
                    string head = meta.GetProperty("document").GetProperty("head").GetProperty("revision_id").GetString();
                    string job = Send("POST", "/documents/" + document + "/publish", new Dictionary<string, object> { ["draft_id"] = draft, ["base_revision_id"] = head }, 202, etag).body.GetProperty("job").GetProperty("id").GetString();
                    string state;
                    do {
                        Thread.Sleep(20);
                        state = Send("GET", "/jobs/" + job, null, 200, null).body.GetProperty("job").GetProperty("state").GetString();
                    } while ((state == "queued" || state == "indexing" || state == "validating") && watch.ElapsedMilliseconds < 60000);
                    if (state != "published") throw new InvalidOperationException("the job ended as " + state);
                    live.Ms.Enqueue(watch.Elapsed.TotalMilliseconds);
                    live.Published = version;
                } catch (Exception error) {
                    live.Problems.Enqueue(error.Message);
                    if (live.Problems.Count >= 5) return;
                }
                stop.WaitHandle.WaitOne((int)Math.Max(50, everyMs - watch.ElapsedMilliseconds));
            }
        }) { IsBackground = true };
        thread.Start();
        return thread;
    }

    /// CPU of the process as a share of the whole machine, and its memory,
    /// every 250 ms: rows of (ms since the start, percent, megabytes).
    public static Thread Watch(Process process, ConcurrentQueue<double[]> rows, CancellationToken stop) {
        var thread = new Thread(() => {
            var watch = Stopwatch.StartNew();
            double cpu = process.TotalProcessorTime.TotalMilliseconds, at = 0;
            while (!stop.WaitHandle.WaitOne(250)) {
                try {
                    process.Refresh();
                    double now = watch.Elapsed.TotalMilliseconds, used = process.TotalProcessorTime.TotalMilliseconds;
                    rows.Enqueue(new[] { now, 100 * (used - cpu) / (now - at) / Environment.ProcessorCount, process.WorkingSet64 / 1048576.0 });
                    cpu = used; at = now;
                } catch (InvalidOperationException) { return; }
            }
        }) { IsBackground = true };
        thread.Start();
        return thread;
    }
}

/// The synthetic library: the same text for the same numbers, every run.
public static class BenchText {
    static readonly string[] Topics = { "hoàn tiền", "giao hàng", "bảo hành", "nghỉ phép", "công tác phí", "mua sắm", "kiểm kê kho", "tuyển dụng", "đào tạo", "an toàn lao động", "sao lưu dữ liệu", "cấp quyền truy cập", "xử lý khiếu nại", "thanh toán nhà cung cấp", "bảo trì thiết bị", "ký hợp đồng", "đón khách tham quan", "làm thêm giờ", "thu hồi tài sản", "báo cáo sự cố" };
    static readonly string[] Places = { "Hà Nội", "Đà Nẵng", "Cần Thơ", "Hải Phòng", "Nha Trang", "Vinh", "Huế", "Biên Hòa" };
    static readonly string[] Aspects = { "thời hạn xử lý", "người phê duyệt", "hạn mức chi", "hồ sơ cần nộp", "cách tính phí", "trường hợp ngoại lệ", "mức phạt", "nơi lưu bản gốc", "lịch rà soát", "kênh liên hệ", "điều kiện áp dụng", "cách ghi nhận" };
    static readonly string[] Units = { "giờ làm việc", "ngày", "triệu đồng", "bản sao", "người", "lần mỗi quý", "phần trăm", "tuần" };
    static readonly string[] Notes = {
        "Trưởng bộ phận theo dõi việc thực hiện và báo cáo vào cuối tháng.",
        "Nếu quá hạn, người phụ trách phải nêu lý do bằng văn bản và đề xuất ngày hoàn thành mới.",
        "Mọi thay đổi được ghi vào sổ theo dõi, có chữ ký của hai bên liên quan.",
        "Trường hợp khẩn cấp có thể làm trước, bổ sung hồ sơ trong ngày làm việc kế tiếp.",
        "Bộ phận kiểm soát nội bộ chọn mẫu để kiểm tra lại, tối thiểu một phần mười số hồ sơ.",
        "Bản điện tử có giá trị như bản giấy khi có mã xác nhận của hệ thống.",
        "Nhân viên mới được hướng dẫn quy định này trong tuần đầu tiên.",
        "Các chi nhánh có thể đặt mức chặt hơn nhưng không được nới lỏng."
    };

    static string Pick(string[] from, int n) => from[(int)((uint)n % from.Length)];
    static int Mix(int doc, int section) => (int)((uint)(doc * 7919 + section * 104729 + 17) % 1000003);
    public static string Topic(int doc) => Pick(Topics, doc) + " tại " + Pick(Places, doc / Topics.Length);
    static string Aspect(int section) => Pick(Aspects, section);
    static string Code(int doc, int section) => "QT-" + (1000 + doc) + "-" + (100 + section);

    public static string Section(int doc, int section, int edition) {
        int n = Mix(doc, section + 1000 * edition);
        var text = new StringBuilder();
        text.Append("## ").Append(Code(doc, section)).Append(" · ").Append(Aspect(section)).Append(", nhóm ").Append(1 + section / Aspects.Length).Append("\n");
        text.Append("Với ").Append(Topic(doc)).Append(", ").Append(Aspect(section)).Append(" là ").Append(2 + n % 89).Append(' ').Append(Pick(Units, n / 89)).Append(", tính từ lúc nhận đủ hồ sơ. ");
        for (int i = 0; i < 1 + n % 5; i++) text.Append(Pick(Notes, n / 7 + i)).Append(i % 2 == 1 ? "\n" : " ");
        return text.Append("\n\n").ToString();
    }

    public static string Document(int doc, int sections) {
        var text = new StringBuilder("# Quy trình " + Topic(doc) + "\n\n");
        for (int i = 0; i < sections; i++) text.Append(Section(doc, i, 0));
        return text.ToString();
    }

    /// The document that keeps changing, about `bytes` long: its version and
    /// two of its sections are new every time.
    public static string Live(int version, int bytes) {
        var text = new StringBuilder("# Sổ theo dõi BENCHLIVE\n\n## Phiên bản hiện hành\nBENCHLIVE đang ở phiên bản " + version + ".\n\n");
        for (int i = 0; Encoding.UTF8.GetByteCount(text.ToString()) < bytes; i++) text.Append(Section(9000, i, i == 3 || i == 40 ? version : 0));
        return text.ToString();
    }

    /// A question about one section, in the words of the text or by code.
    public static string Question(int n, int documents, int sections) {
        int doc = Mix(n, 3) % documents, section = Mix(n, 5) % sections;
        switch (n % 4) {
            case 0: return "Khi " + Topic(doc) + " thì " + Aspect(section) + " là bao nhiêu?";
            case 1: return Aspect(section) + " của quy trình " + Topic(doc);
            case 2: return Code(doc, section) + " quy định gì?";
            default: return "Quá hạn " + Topic(doc) + " thì người phụ trách phải làm gì?";
        }
    }
}

// ---------------------------------------------------- soak.ps1 (L14-T03) ----

/// What all of them share: whether the Hub is there, and the text that
/// nobody may be given from now on.
public sealed class SoakState {
    public volatile bool Up = true;
    /// One more just before the Hub goes away, and once it is back.
    public volatile int Turns;
    public volatile string[] Forbidden = new string[0];
}

public sealed class SoakAnswer {
    public double Minute, Ms;
    public string Client = "", Mode = "", ModeUsed = "", Expected = "", Code = "", Query = "";
    public bool Ok, Leak;
    public int Hits, Bytes, Known, Quoted;
    /// How often the client asked again because the library had moved.
    public int Again;
    /// The answer was not what had to come at that moment.
    public string Wrong = "";
}

/// One AI client that asks for hours. What must come back depends on the
/// state in which the question was asked and answered: with a right and a
/// Hub an answer, without either an error and not one passage. A question
/// during which something changed only has to keep the secrets.
public sealed class SoakReader {
    /// How often one question is asked again after stale_snapshot.
    public const int AskAgain = 2;
    readonly BenchClient client;
    readonly string name;
    readonly string[] own;
    volatile bool open = true;
    volatile int changes;
    public readonly ConcurrentQueue<SoakAnswer> Answers = new ConcurrentQueue<SoakAnswer>();

    /// `own`: text this reader may never see, whatever happens.
    public SoakReader(BenchClient client, string name, string[] own) { this.client = client; this.name = name; this.own = own; }

    /// Call it before the right changes and after the Hub confirmed it.
    public void Changing() { changes++; }
    public void Settled(bool open) { this.open = open; changes++; }

    public Thread Start(BenchQuestion[] questions, string[] modes, BenchLive live, SoakState state, int everyMs, DateTime started, CancellationToken stop) {
        var thread = new Thread(() => {
            for (int i = 0; !stop.IsCancellationRequested; i++) {
                var watch = Stopwatch.StartNew();
                var question = questions[i % questions.Length];
                bool up = state.Up, allowed = open;
                int turns = state.Turns, before = changes;
                var forbidden = own.Concat(state.Forbidden).ToArray();
                var sample = client.Search("soak", modes[i % modes.Length], question, live, forbidden, 60000);
                // What the tool tells an AI to do: when the library moved
                // while the Hub was searching, search again. Not for ever.
                double ms = sample.HostMs;
                bool leak = sample.Leak;
                int again = 0;
                while (sample.Code == "stale_snapshot" && again < AskAgain && !stop.IsCancellationRequested) {
                    again++;
                    sample = client.Search("soak", modes[i % modes.Length], question, live, forbidden, 60000);
                    ms += sample.HostMs;
                    leak |= sample.Leak;
                }
                bool steady = up == state.Up && turns == state.Turns && (turns % 2 == 0) == up && before == changes && before % 2 == 0;
                var answer = new SoakAnswer {
                    Minute = (DateTime.UtcNow - started).TotalMinutes, Ms = ms, Client = name, Mode = sample.Asked, ModeUsed = sample.ModeUsed,
                    Expected = !steady ? "any" : up && allowed ? "answer" : "refusal", Code = sample.Code, Query = question.Query,
                    Ok = sample.Ok, Leak = leak, Again = again, Hits = sample.Hits, Bytes = sample.Bytes, Known = sample.Known, Quoted = sample.Quoted
                };
                answer.Wrong = leak ? "leak"
                    : sample.Code == "no_reply" || sample.Code == "client_closed" || sample.Code == "protocol_error" ? sample.Code
                    : answer.Expected == "answer" && !sample.Ok ? "refused"
                    : answer.Expected == "refusal" && (sample.Ok || sample.Hits > 0) ? "answered"
                    : sample.Ok && question.Live && sample.Quoted < sample.Known ? "stale" : "";
                Answers.Enqueue(answer);
                stop.WaitHandle.WaitOne((int)Math.Max(50, everyMs - watch.ElapsedMilliseconds));
            }
        }) { IsBackground = true };
        thread.Start();
        return thread;
    }
}

/// A version the Hub said is published: it must never be missing again.
public sealed class SoakPublished {
    public string Document = "", Revision = "", Sha256 = "";
    public DateTime At;
}

/// One person who publishes version after version of a document. When the
/// Hub goes away in the middle, the same request with the same key is sent
/// again until it answers, as the Web page does.
public sealed class SoakWriter {
    readonly HttpClient http;
    readonly string origin, root, document, cookie, csrf;
    readonly Func<int, string> text;
    readonly BenchLive live;
    public volatile string Doing = "";
    public volatile int Resent, Crossed, DraftsKept;
    public readonly ConcurrentQueue<SoakPublished> Published = new ConcurrentQueue<SoakPublished>();
    public readonly ConcurrentQueue<double> Ms = new ConcurrentQueue<double>();
    public readonly ConcurrentQueue<string> Problems = new ConcurrentQueue<string>();

    public SoakWriter(HttpClient http, string origin, string project, string document, string token, string csrf, Func<int, string> text, BenchLive live) {
        this.http = http; this.origin = origin; root = "/api/v1/projects/" + project; this.document = document;
        cookie = "__Host-rag_session=" + token; this.csrf = csrf; this.text = text; this.live = live;
    }

    public static string Sha(string text) => Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();

    (int status, string body, string etag) Once(string method, string path, object body, string ifMatch, string key) {
        using (var request = new HttpRequestMessage(new HttpMethod(method), origin + root + path)) {
            request.Headers.TryAddWithoutValidation("Cookie", cookie);
            if (method != "GET") { request.Headers.TryAddWithoutValidation("Origin", origin); request.Headers.TryAddWithoutValidation("X-CSRF-Token", csrf); }
            if (ifMatch != null) request.Headers.TryAddWithoutValidation("If-Match", ifMatch);
            if (key != null) request.Headers.TryAddWithoutValidation("Idempotency-Key", key);
            if (body != null) request.Content = new StringContent(JsonSerializer.Serialize(body), Encoding.UTF8, "application/json");
            try {
                using (var response = http.Send(request))
                    return ((int)response.StatusCode, response.Content.ReadAsStringAsync().GetAwaiter().GetResult(), response.Headers.ETag?.ToString());
            } catch (Exception error) when (error is HttpRequestException || error is IOException || error is TaskCanceledException) { return (0, "", null); }
        }
    }

    /// Sends until the Hub answers; `crossed` tells that it was away.
    (JsonElement body, string etag) Send(string method, string path, object body, int expected, ref bool crossed, string ifMatch = null, string key = null) {
        var watch = Stopwatch.StartNew();
        while (true) {
            var (status, reply, etag) = Once(method, path, body, ifMatch, key);
            if (status == expected) return (JsonDocument.Parse(reply).RootElement, etag);
            if (status != 0 && status != 503) throw new InvalidOperationException(method + " " + path.Split('/').Last() + " answered " + status + " " + reply);
            if (watch.Elapsed.TotalSeconds > 90) throw new TimeoutException("the Hub did not come back within 90 s");
            crossed = true; Resent++;
            Thread.Sleep(200);
        }
    }

    public Thread Start(int everyMs, CancellationToken stop) {
        var thread = new Thread(() => {
            for (int version = 1; !stop.IsCancellationRequested; version++) {
                var watch = Stopwatch.StartNew();
                try { Publish(version, watch); }
                catch (Exception error) {
                    Problems.Enqueue("version " + version + ": " + error.Message);
                    if (Problems.Count >= 5) return;
                }
                Doing = "";
                stop.WaitHandle.WaitOne((int)Math.Max(50, everyMs - watch.ElapsedMilliseconds));
            }
        }) { IsBackground = true };
        thread.Start();
        return thread;
    }

    void Publish(int version, Stopwatch watch) {
        string content = text(version);
        bool crossed = false;
        Doing = "draft";
        string draft = Send("POST", "/documents/" + document + "/drafts", new Dictionary<string, object> { ["content"] = content }, 201, ref crossed).body.GetProperty("draft").GetProperty("id").GetString();
        bool since = false;
        var (meta, etag) = Send("GET", "/documents/" + document, null, 200, ref since);
        if (since) {
            // Saved before the Hub went away: the text must be there.
            if (Send("GET", "/drafts/" + draft, null, 200, ref since).body.GetProperty("content").GetString() != content) throw new InvalidOperationException("a saved draft came back with other text");
            DraftsKept++;
        }
        string head = meta.GetProperty("document").GetProperty("head").GetProperty("revision_id").GetString();
        Doing = "publishing";
        string job = Send("POST", "/documents/" + document + "/publish", new Dictionary<string, object> { ["draft_id"] = draft, ["base_revision_id"] = head }, 202, ref since, etag, "soak-" + Guid.NewGuid().ToString("N")).body.GetProperty("job").GetProperty("id").GetString();
        JsonElement state;
        do {
            Thread.Sleep(20);
            state = Send("GET", "/jobs/" + job, null, 200, ref since).body.GetProperty("job");
            if (watch.Elapsed.TotalSeconds > 120) throw new TimeoutException("a job is stuck as " + state.GetProperty("state").GetString());
        } while (new[] { "queued", "indexing", "validating" }.Contains(state.GetProperty("state").GetString()));
        if (state.GetProperty("state").GetString() != "published") throw new InvalidOperationException("a job ended as " + state.GetProperty("state").GetString());
        Published.Enqueue(new SoakPublished { Document = document, Revision = state.GetProperty("revision_id").GetString(), Sha256 = Sha(content), At = DateTime.UtcNow });
        if (live != null) live.Published = version;
        if (crossed || since) Crossed++; else Ms.Enqueue(watch.Elapsed.TotalMilliseconds);
    }

    /// Reads versions back through the API: those that are missing or hold
    /// other bytes.
    public static string[] Missing(HttpClient http, string origin, string project, string token, IEnumerable<SoakPublished> published) {
        var bad = new ConcurrentQueue<string>();
        Parallel.ForEach(published, new ParallelOptions { MaxDegreeOfParallelism = 4 }, one => {
            using (var request = new HttpRequestMessage(HttpMethod.Get, origin + "/api/v1/projects/" + project + "/documents/" + one.Document + "/revisions/" + one.Revision + "/source")) {
                request.Headers.TryAddWithoutValidation("Cookie", "__Host-rag_session=" + token);
                try {
                    using (var response = http.Send(request)) {
                        string body = response.Content.ReadAsStringAsync().GetAwaiter().GetResult();
                        if ((int)response.StatusCode != 200) bad.Enqueue(one.Revision + " answered " + (int)response.StatusCode);
                        else if (Sha(body) != one.Sha256) bad.Enqueue(one.Revision + " holds other text");
                    }
                } catch (HttpRequestException error) { bad.Enqueue(one.Revision + " " + error.Message); }
            }
        });
        return bad.ToArray();
    }

    /// What a writer publishes, as C# functions: a script block cannot run
    /// on a writer's thread.
    public static Func<int, string> LiveText(int bytes) => version => BenchText.Live(version, bytes);
    public static Func<int, string> DiaryText() => Diary;

    /// A second document that changes, in the words of the library.
    public static string Diary(int version) => "# Nhật ký SOAKDIARY\n\n## Bản hiện hành\nSOAKDIARY đang ở bản " + version + ".\n\n" + BenchText.Section(8000, version % 9, version) + BenchText.Section(8000, 20, 0);
}

/// Notices when this machine slept: a run that did cannot count its hours.
public sealed class SoakClock {
    public double LongestGapSeconds;
    public SoakClock(CancellationToken stop) {
        var thread = new Thread(() => {
            var last = DateTime.UtcNow;
            while (!stop.WaitHandle.WaitOne(1000)) {
                var now = DateTime.UtcNow;
                LongestGapSeconds = Math.Max(LongestGapSeconds, (now - last).TotalSeconds - 1);
                last = now;
            }
        }) { IsBackground = true, Priority = ThreadPriority.AboveNormal };
        thread.Start();
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll")]
    static extern uint SetThreadExecutionState(uint flags);
    /// While true, Windows does not put the machine to sleep by itself.
    public static void KeepAwake(bool on) { SetThreadExecutionState(on ? 0x80000003u : 0x80000000u); }
}
'@
}
