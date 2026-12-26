# Load for scripts/bench.ps1 (L13-T02): MCP clients over stdio that time
# every call, a publisher that keeps replacing one document, and a sampler
# of the Hub's CPU and memory. Dot-source lib/LabHub.ps1 first.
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
'@
}
