"""Architecture diagrams of the README, in Vietnamese, English and Chinese.

    python docs/diagrams/build.py          write docs/diagrams/<name>.<lang>.html
    python docs/diagrams/build.py --png    also render docs/assets/diagrams/<name>.<lang>.png
                                           (only diagrams that changed or have no PNG)

Every fact drawn here comes from the code. Dashed parts are the exception: they
are in PLAN.md and have not been tried with the real service. The look and the
drawing rules follow the diagram-design skill (MIT),
https://github.com/cathrynlavery/diagram-design, default light skin. PNG
rendering needs Microsoft Edge or Chrome; nothing else is required.
"""

import html
import re
import subprocess
import sys
import tempfile
import unicodedata
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
PNG_DIR = HERE.parent / "assets" / "diagrams"
LANGS = ("vi", "en", "zh-CN")
BROWSERS = (
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
)

PAPER, INK, MUTED, SOFT = "#f5f5f5", "#2d3142", "#4f5d75", "#5a6580"
ZONE = "#f1f1f1"
ACCENT, LINK = "#bf4520", "#2e5aa8"
SANS = "'Geist', 'Noto Sans SC', 'Microsoft YaHei', system-ui, sans-serif"
MONO = "'Geist Mono', 'Noto Sans SC', ui-monospace, monospace"
FONTS = (
    "https://fonts.googleapis.com/css2?family=Instrument+Serif&family=Geist:wght@400;500;600"
    "&family=Geist+Mono:wght@400;500&family=Noto+Serif&family=Noto+Sans+SC:wght@400;500;600"
    "&family=Noto+Serif+SC&display=swap"
)
# kind -> fill, stroke, dash
KINDS = {
    "solid": ("#ffffff", INK, ""),
    "store": ("#ebebed", MUTED, ""),
    "input": ("#e4e6e9", SOFT, ""),
    "focal": ("#f1e7e4", ACCENT, ""),
    "plan": ("#f1f1f2", SOFT, "4,3"),
}
STROKES = {"flow": (MUTED, "arrow"), "link": (LINK, "arrow-link"), "focal": (ACCENT, "arrow-accent")}

lang = 0


def t(*texts):
    """The text of the current language: t(vi, en, zh), or t(same_for_all)."""
    return texts[lang] if len(texts) > 1 else texts[0]


def width(text, size, mono=False):
    wide = sum(unicodedata.east_asian_width(c) in "WF" for c in text)
    return size * (wide + (len(text) - wide) * (0.62 if mono else 0.60))


class Canvas:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.zones, self.lines, self.labels, self.nodes = [], [], [], []

    @staticmethod
    def text(x, y, s, size=11, fill=MUTED, weight=400, anchor="middle", mono=False):
        return (
            f'<text x="{x}" y="{y}" fill="{fill}" font-size="{size}" font-weight="{weight}" '
            f'font-family="{MONO if mono else SANS}" text-anchor="{anchor}">{html.escape(s)}</text>'
        )

    def fit(self, s, size, room, mono=False):
        if width(s, size, mono) > room:
            print(f"  wide [{LANGS[lang]}] {s!r}: {width(s, size, mono):.0f} > {room}")

    def zone(self, x, y, w, h, label):
        self.zones.append(
            f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="{ZONE}" '
            f'stroke="rgba(45,49,66,0.22)" stroke-width="1"/>'
            + self.text(x + 16, y + 20, label, fill=SOFT, weight=500, anchor="start")
        )

    def node(self, x, y, w, h, name, subs=(), kind="solid", tag="", mono=()):
        """A box; `subs` are lines under the name, `mono` the indexes set in mono."""
        fill, stroke, dash = KINDS[kind]
        dashed = f' stroke-dasharray="{dash}"' if dash else ""
        cx, top = x + w / 2, y + (h - 16 * len(subs)) / 2 + 4
        out = [
            f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="6" fill="{fill}" stroke="{stroke}"{dashed}/>',
            self.text(cx, top, name, 14, INK, 600),
        ]
        self.fit(name, 14, w - 12)
        for i, sub in enumerate(subs):
            self.fit(sub, 11, w - 8, i in mono)
            out.append(self.text(cx, top + 17 + 16 * i, sub, mono=i in mono))
        if tag:
            tw = round(width(tag, 9, True)) + 8
            out.append(
                f'<rect x="{x + w - tw - 6}" y="{y + 6}" width="{tw}" height="14" rx="2" fill="{PAPER}" stroke="{stroke}" stroke-width="0.8"/>'
                + self.text(x + w - tw / 2 - 6, y + 16, tag, 9, MUTED, 500, mono=True)
            )
        self.nodes.append("".join(out))

    def arrow(self, points, style="flow", dash=False, hop=None):
        """Orthogonal path with rounded corners; `hop` = y where a vertical first leg jumps a line."""
        color, marker = STROKES[style]
        d = [f"M {points[0][0]},{points[0][1]}"]
        if hop is not None:
            x = points[0][0]
            d.append(f"V {hop - 8} a 8,8 0 0,0 0,16")
        for (ax, ay), (bx, by), (cx, cy) in zip(points, points[1:], points[2:]):
            sx, sy = (bx > ax) - (bx < ax), (by > ay) - (by < ay)
            ex, ey = (cx > bx) - (cx < bx), (cy > by) - (cy < by)
            d.append(f"L {bx - 8 * sx},{by - 8 * sy} Q {bx},{by} {bx + 8 * ex},{by + 8 * ey}")
        d.append(f"L {points[-1][0]},{points[-1][1]}")
        dashed = ' stroke-dasharray="5,4"' if dash else ""
        self.lines.append(
            f'<path d="{" ".join(d)}" fill="none" stroke="{color}" stroke-width="1.3"{dashed} marker-end="url(#{marker})"/>'
        )

    def label(self, cx, line_y, s, mono=False, fill=SOFT, side="", ground=PAPER):
        """Text on a `ground` mask above a line at `line_y`, or beside a vertical one."""
        w = round(width(s, 11, mono)) + 8
        if side:
            x, y = (cx + 8 if side == "right" else cx - 8 - w), line_y - 8
        else:
            x, y = cx - w / 2, line_y - 24
        self.labels.append(
            f'<rect x="{x}" y="{y}" width="{w}" height="16" rx="2" fill="{ground}"/>'
            + self.text(*((x + w - 4, y + 12, s) if side == "left" else (x + 4, y + 12, s) if side else (x + w / 2, y + 12, s)),
                        fill=fill, weight=400 if mono else 500, mono=mono,
                        anchor={"left": "end", "right": "start"}.get(side, "middle"))
        )

    def columns(self, x, y, w, h, columns):
        """A panel of short text columns: [(heading, [lines])]."""
        self.zones.append(
            f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="#ffffff" stroke="rgba(45,49,66,0.12)"/>'
        )
        step = w / len(columns)
        for i, (heading, lines) in enumerate(columns):
            left = x + 16 + step * i
            self.nodes.append(self.text(left, y + 24, heading, 12, INK, 600, "start"))
            for j, line in enumerate(lines):
                self.fit(line, 11, step - 16)
                self.nodes.append(self.text(left, y + 44 + 17 * j, line, anchor="start"))

    def legend(self, items):
        y = self.h - 28
        out = [f'<line x1="24" y1="{y - 20}" x2="{self.w - 24}" y2="{y - 20}" stroke="rgba(45,49,66,0.12)"/>']
        x = 24
        for kind, s in items:
            if kind in KINDS:
                fill, stroke, dash = KINDS[kind]
                dashed = f' stroke-dasharray="{dash}"' if dash else ""
                out.append(f'<rect x="{x}" y="{y - 6}" width="24" height="12" rx="3" fill="{fill}" stroke="{stroke}"{dashed}/>')
            else:
                style, _, dashes = kind.partition("-")
                dashed = ' stroke-dasharray="5,4"' if dashes else ""
                out.append(f'<line x1="{x}" y1="{y}" x2="{x + 24}" y2="{y}" stroke="{STROKES[style][0]}" stroke-width="1.3"{dashed}/>')
            out.append(self.text(x + 32, y + 4, s, anchor="start"))
            x += 32 + round(width(s, 11)) + 20
        if x > self.w:
            print(f"  legend too wide [{LANGS[lang]}]: {x}")
        self.nodes.append("".join(out))

    def lifelines(self, actors, top, bottom):
        for x, name, sub, kind in actors:
            self.zones.append(
                f'<line x1="{x}" y1="{top + 56}" x2="{x}" y2="{bottom}" stroke="rgba(45,49,66,0.28)" stroke-dasharray="3,3"/>'
            )
            self.node(x - 92, top, 184, 56, name, (sub,), kind)

    def message(self, y, a, b, s, style="flow", dash=False, mono=False):
        end = b - 4 if b > a else b + 4
        self.arrow([(a, y), (end, y)], style, dash)
        self.fit(s, 11, abs(b - a) - 12, mono)
        self.label((a + b) / 2, y, s, mono, ACCENT if style == "focal" else INK)

    def inside(self, y, x, s):
        """Work done by one actor: a loop back to its own lifeline."""
        self.arrow([(x, y), (x + 36, y), (x + 36, y + 24), (x + 4, y + 24)])
        self.nodes.append(self.text(x + 46, y + 16, s, fill=INK, weight=500, anchor="start"))

    def svg(self, slug, title, desc):
        markers = "".join(
            f'<marker id="{m}" markerWidth="8" markerHeight="6" refX="7" refY="3" orient="auto"><polygon points="0 0, 8 3, 0 6" fill="{c}"/></marker>'
            for c, m in STROKES.values()
        )
        body = "\n".join(self.zones + self.lines + self.labels + self.nodes)
        return (
            f'<svg viewBox="0 0 {self.w} {self.h}" xmlns="http://www.w3.org/2000/svg" role="img" '
            f'aria-labelledby="{slug}-title {slug}-desc">\n<title id="{slug}-title">{html.escape(title)}</title>\n'
            f'<desc id="{slug}-desc">{html.escape(desc)}</desc>\n<defs>{markers}</defs>\n'
            f'<rect width="100%" height="100%" fill="{PAPER}"/>\n{body}\n</svg>'
        )


TODAY = ("solid", "store")


def untried():
    return t("Phần Hub đã có, chưa thử với dịch vụ thật", "Hub side built, real service not tried", "Hub 端已实现，未用真实服务验证")


def system():
    c = Canvas(960, 772)
    c.zone(24, 24, 264, 124, t("Máy A · Người biên tập", "Machine A · Editor", "机器 A · 编辑者"))
    c.zone(24, 168, 264, 316, t("Máy B · Người dùng AI", "Machine B · AI user", "机器 B · AI 用户"))
    c.zone(24, 504, 264, 200, t("Ngoài LAN · không thuộc bản đầu", "Outside the LAN · not in the first release", "局域网之外 · 不在首个版本内"))
    c.zone(400, 24, 536, 680, t("Máy H · rag-hub.exe · Windows Service", "Machine H · rag-hub.exe · Windows Service", "机器 H · rag-hub.exe · Windows 服务"))
    c.node(40, 56, 232, 76, t("Trình duyệt Web", "Web browser", "Web 浏览器"),
           (t("React do Hub phục vụ", "React app served by the Hub", "由 Hub 提供的 React 页面"),
            t("Sửa nháp, công bố, cấp quyền", "Drafts, publishing, access", "草稿、发布、授权")), "input")
    c.node(40, 200, 232, 68, "Claude Code", (t("Nơi hỏi và nhận câu trả lời", "Where people ask and get answers", "提问并获得回答的地方"),), "input")
    c.node(40, 312, 232, 68, "rag-mcp.exe", (t("3 công cụ chỉ đọc · không DB", "3 read-only tools · no DB", "3 个只读工具 · 无数据库"),))
    c.node(40, 400, 232, 68, "rag-studio.exe", (t("Tùy chọn · ghép máy, nối thư mục", "Optional · pairing and folders", "可选 · 配对、连接文件夹"),))
    c.node(40, 532, 232, 64, "ChatGPT Web", (t("Qua tunnel được tổ chức duyệt", "Through an approved tunnel", "经组织批准的隧道"),), "plan", "L09")
    c.node(40, 632, 232, 60, t("Máy chủ đăng nhập", "Identity provider", "身份提供方"),
           (t("OAuth, do tổ chức vận hành", "OAuth, run by your organization", "OAuth，由组织运营"),), "plan")
    c.node(424, 308, 168, 180, t("Cổng vào chung", "Single entry point", "统一入口"),
           ("Axum · TLS · REST · MCP", t("Danh tính, quyền,", "Identity, access,", "身份、权限、"), t("kênh, hạn mức, audit", "channel, limits, audit", "渠道、限额、审计")), "focal")
    c.node(656, 56, 256, 76, t("Tài liệu và worker", "Documents and worker", "文档与 worker"),
           (t("Nháp, phiên bản, công bố,", "Drafts, revisions, publishing,", "草稿、版本、发布、"), t("lập chỉ mục, đồng bộ, dọn dẹp", "indexing, sync, clean-up", "建索引、同步、清理")))
    c.node(656, 236, 256, 76, "SQLite · FTS5", (t("Một file, chỉ Hub mở", "One file, opened only by the Hub", "单个文件，仅 Hub 打开"), r"db\hub.sqlite3"), "store", mono=(1,))
    c.node(656, 420, 256, 76, t("Truy xuất", "Retrieval", "检索"),
           (t("Lọc quyền trước, BM25 và vector,", "Access first, BM25 and vectors,", "先过滤权限，再用 BM25 与向量，"), t("mặc định 3 trích đoạn", "3 excerpts by default", "默认最多 3 条摘录")))
    c.node(656, 600, 256, 76, t("Embedding và reranker", "Embeddings and reranker", "嵌入与重排序"),
           (t("ONNX Runtime CPU, trong Hub", "ONNX Runtime CPU, inside the Hub", "ONNX Runtime CPU，在 Hub 内"), t("Chưa có model: chỉ dùng BM25", "Without a model: BM25 only", "没有模型时：仅用 BM25")))
    c.arrow([(272, 94), (508, 94), (508, 308)], "link")
    c.label(344, 94, "HTTPS", True)
    c.arrow([(156, 268), (156, 312)])
    c.label(156, 290, "MCP stdio", True, side="right", ground=ZONE)
    c.arrow([(272, 346), (424, 346)], "link")
    c.label(344, 346, "HTTPS Bearer", True)
    c.arrow([(272, 434), (424, 434)], "link")
    c.label(344, 434, "HTTPS", True)
    c.arrow([(272, 564), (476, 564), (476, 488)], "link", True)
    c.label(344, 564, "MCP HTTPS", True)
    c.arrow([(156, 596), (156, 632)], "link", True)
    c.label(156, 614, t("đăng nhập", "sign-in", "登录"), side="right", ground=ZONE)
    c.arrow([(540, 488), (540, 662), (272, 662)], "link", True)
    c.label(344, 662, t("khóa công khai", "public keys", "签名公钥"))
    c.arrow([(592, 346), (624, 346), (624, 94), (656, 94)])
    c.arrow([(592, 458), (656, 458)])
    c.arrow([(784, 132), (784, 236)])
    c.label(784, 184, t("ghi", "writes", "写入"), side="right", ground=ZONE)
    c.arrow([(784, 420), (784, 312)])
    c.label(784, 366, t("đọc", "reads", "读取"), side="right", ground=ZONE)
    c.arrow([(784, 496), (784, 600)])
    c.label(784, 548, t("câu hỏi, đoạn", "query, passages", "问题、文本块"), side="right", ground=ZONE)
    c.legend([("solid", t("Đã có code", "Built", "已实现")), ("plan", untried()),
              ("focal", t("Mọi yêu cầu đều qua đây", "Every request passes here", "所有请求必经之处")),
              ("link", t("Đi qua mạng", "Crosses the network", "经过网络"))])
    return c, t("Kiến trúc tổng thể", "System overview", "总体架构"), t(
        "Máy A và máy B gọi một Hub trong LAN qua HTTPS. Hub kiểm quyền ở một cổng chung, giữ tài liệu và chỉ mục trong SQLite. Embedding và reranker chạy trong Hub. Ứng dụng rag-studio.exe là tùy chọn, dùng để ghép máy và nối thư mục; Claude Code đọc kho qua rag-mcp.exe, không qua ứng dụng. ChatGPT Web gọi MCP qua HTTPS và mỗi người đăng nhập ở máy chủ của tổ chức; đường này nằm ngoài bản đầu và chưa thử với dịch vụ thật.",
        "Machines A and B call one Hub in the LAN over HTTPS. The Hub checks access at a single entry point and keeps documents and index in SQLite. Embeddings and the reranker run inside the Hub. The rag-studio.exe app is optional and is used to pair the machine and connect folders; Claude Code reads through rag-mcp.exe, not through the app. ChatGPT Web calls MCP over HTTPS and each person signs in at the organization's identity provider; this path is not in the first release and has not been tried with the real services.",
        "机器 A 和 B 通过 HTTPS 调用局域网内的同一个 Hub。Hub 在统一入口检查权限，并在 SQLite 中保存文档与索引。嵌入与重排序在 Hub 内运行。rag-studio.exe 应用是可选的，用于配对机器和连接文件夹；Claude Code 通过 rag-mcp.exe 读取，不经过该应用。ChatGPT Web 通过 HTTPS 调用 MCP，每个人在组织的身份提供方登录；这条路径不在首个版本内，也尚未用真实服务验证。")


def ask():
    c = Canvas(960, 576)
    a, h, m, b = 116, 356, 616, 844
    c.lifelines([
        (a, t("Người biên tập", "Editor", "编辑者"), t("Máy A · Web", "Machine A · Web", "机器 A · Web"), "input"),
        (h, "Hub", t("Máy H · rag-hub.exe", "Machine H · rag-hub.exe", "机器 H · rag-hub.exe"), "focal"),
        (m, "Claude Code", t("Máy B · qua rag-mcp", "Machine B · via rag-mcp", "机器 B · 经 rag-mcp"), "solid"),
        (b, t("Đồng nghiệp", "Teammate", "同事"), t("Máy B", "Machine B", "机器 B"), "input"),
    ], 24, 524)
    c.message(124, a, h, t("Công bố v2: giữ 48 giờ", "Publish v2: keep 48 hours", "发布 v2：保留 48 小时"), "link")
    c.inside(144, h, t("Lập chỉ mục bản mới, đổi snapshot", "Index new version, swap snapshot", "索引新版本，切换快照"))
    c.message(212, h, a, t("published", "published", "published"), dash=True, mono=True)
    c.message(264, b, m, t("Khóa được giữ bao lâu?", "How long is a key kept?", "密钥保留多久？"))
    c.message(312, m, h, "search_knowledge", "link", mono=True)
    c.inside(336, h, t("Kiểm quyền, kênh và hiệu lực", "Check access, channel, validity", "检查权限、渠道与有效性"))
    c.message(412, h, m, t("≤ 3 trích đoạn + bản + dòng", "≤ 3 excerpts + revision + line", "≤ 3 条摘录 + 版本 + 行号"), "focal", True)
    c.message(468, m, b, t("48 giờ, kèm trích dẫn", "48 hours, with citation", "48 小时，附引用"), dash=True)
    c.legend([("link", t("Gọi Hub qua HTTPS", "Call to the Hub over HTTPS", "经 HTTPS 调用 Hub")),
              ("flow-dash", t("Phản hồi", "Reply", "响应")),
              ("focal-dash", t("Phần AI thực nhận", "What the AI actually receives", "AI 实际收到的内容"))])
    return c, t("Từ công bố đến câu trả lời", "From publishing to an answer", "从发布到回答"), t(
        "Người biên tập công bố bản mới. Đồng nghiệp hỏi Claude Code, công cụ chỉ đọc lấy tối đa 3 trích đoạn từ Hub, AI trả lời kèm trích dẫn.",
        "An editor publishes a new version. A teammate asks Claude Code, a read-only tool fetches up to 3 excerpts from the Hub, and the AI answers with a citation.",
        "编辑者发布新版本。同事向 Claude Code 提问，只读工具从 Hub 获取最多 3 条摘录，AI 附引用作答。")


def publish():
    c = Canvas(960, 592)
    c.zone(208, 40, 740, 168, t("Worker trong Hub · mỗi mũi tên là một giao dịch ghi", "Worker inside the Hub · each arrow is one write transaction", "Hub 内的 worker · 每个箭头是一个写事务"))
    for x, name, subs, kind in (
        (28, t("Nháp", "Draft", "草稿"), (t("Chỉ tác giả và", "Author and", "仅作者与"), t("admin thấy", "admins only", "管理员可见")), "input"),
        (220, "queued", (t("Job đã lưu", "Job is saved", "任务已保存"),), "solid"),
        (416, "indexing", (t("Chia đoạn,", "Chunks and", "切分并"), t("ghi FTS5", "FTS5 rows", "写入 FTS5")), "solid"),
        (612, "validating", (t("Kiểm lại", "Check again", "再次检查"), t("trước khi đổi", "before the swap", "然后切换")), "solid"),
        (808, "published", (t("Snapshot mới", "New snapshot", "新快照"), t("có hiệu lực", "is live", "已生效")), "focal"),
    ):
        c.node(x, 96, 128, 88, name, subs, kind)
    for x, s, mono in ((156, "202", True), (348, t("nhận", "claim", "领取"), False),
                       (544, t("lưu đoạn", "chunk set", "存文本块"), False), (740, t("kích hoạt", "activate", "激活"), False)):
        end = x + (64 if x == 156 else 68)
        c.arrow([(x, 140), (end, 140)], "link" if x == 156 else "focal" if x == 740 else "flow")
        c.label(182 if x == 156 else (x + end) / 2, 140, s, mono, ground=PAPER if x == 156 else ZONE)
    c.node(424, 320, 152, 76, "conflict", ("base_changed", t("Không tự ghép", "Never auto-merged", "不自动合并")), mono=(0,))
    c.node(600, 320, 152, 76, "cancelled", (t("Tài liệu đã bị rút", "Document withdrawn", "文档已撤回"),))
    c.node(776, 320, 152, 76, "failed", (t("Kèm mã lỗi", "With an error code", "附错误代码"),))
    c.arrow([(644, 184), (644, 256), (500, 256), (500, 320)])
    c.arrow([(676, 184), (676, 320)])
    c.arrow([(708, 184), (708, 256), (852, 256), (852, 320)])
    c.label(568, 256, t("bản gốc đã đổi", "base moved on", "基准版本已变"))
    c.label(676, 288, t("đã rút", "withdrawn", "已撤回"), side="right")
    c.label(784, 256, t("lỗi xử lý", "error", "处理出错"))
    c.arrow([(424, 358), (92, 358), (92, 184)], dash=True)
    c.label(250, 358, t("nháp mở lại để làm trên bản mới", "draft reopens on the new head", "草稿重新打开，基于新版本修改"))
    c.columns(24, 424, 912, 104, [
        (t("Khi nhận yêu cầu", "When a request arrives", "收到请求时"),
         [t("If-Match: chặn ghi đè im lặng", "If-Match: no silent overwrite", "If-Match：防止静默覆盖"),
          t("Idempotency-Key: gửi lại nhận", "Idempotency-Key: a retry gets", "Idempotency-Key：重试得到"),
          t("đúng job cũ", "the same job back", "同一个任务")]),
        (t("Trong giao dịch kích hoạt", "Inside the activation", "激活事务之内"),
         [t("Tạo revision, đổi head,", "Write revision, move head,", "写入版本，移动 head，"),
          t("dựng snapshot, chuyển project.", "build snapshot, switch project.", "构建快照，切换项目。"),
          t("Người đọc thấy bản cũ hoặc mới", "Readers see old or new, never half", "读者只见旧版或新版")]),
        (t("Khi Hub bị ngắt giữa chừng", "If the Hub stops midway", "Hub 中途停止时"),
         [t("Job tiếp tục từ bước đã lưu.", "The job resumes where it stopped.", "任务从已保存的步骤继续。"),
          t("Cùng nội dung và đường dẫn thì", "Same content and path reuse the", "内容与路径相同时"),
          t("dùng lại bộ đoạn đã có", "existing chunk set", "复用已有文本块")]),
    ])
    c.legend([("focal", t("Bản đang phục vụ", "Version being served", "正在提供的版本")),
              ("link", t("Yêu cầu của người dùng", "User request", "用户请求")),
              ("flow-dash", t("Quay lại chỉnh sửa", "Back to editing", "返回编辑"))])
    return c, t("Vòng đời một lần công bố", "Life of one publish", "一次发布的生命周期"), t(
        "Nháp thành job queued, indexing, validating rồi published. Từ validating, job có thể kết thúc ở conflict, cancelled hoặc failed; conflict mở lại nháp.",
        "A draft becomes a job that goes through queued, indexing, validating and published. From validating it may end in conflict, cancelled or failed; a conflict reopens the draft.",
        "草稿成为任务，依次经过 queued、indexing、validating、published。validating 之后也可能以 conflict、cancelled 或 failed 结束；conflict 会重新打开草稿。")


def retrieval():
    c = Canvas(960, 528)
    w, h = 192, 88
    x1, x2, x3, x4 = 24, 264, 504, 744
    r1, r2, r3 = 32, 184, 344
    c.node(x1, r1, w, h, t("Yêu cầu tìm", "Search request", "检索请求"),
           (t("Web, REST hoặc MCP", "Web, REST or MCP", "Web、REST 或 MCP"), t("k mặc định 3", "k defaults to 3", "k 默认为 3")), "input")
    c.node(x2, r1, w, h, t("1 · Phạm vi được đọc", "1 · What you may read", "1 · 可读范围"),
           (t("Thành viên, grant, kênh,", "Membership, grant, channel,", "成员、授权、渠道、"), t("snapshot đang hiệu lực", "active snapshot", "当前快照")), "focal")
    c.node(x3, r1, w, h, t("2 · Quy định hiệu lực", "2 · Rules in force", "2 · 生效规则"),
           (t("Theo giờ, bản thay thế,", "Dates, replacements,", "生效时间、替代关系、"), t("ngoại lệ bắt buộc", "required exceptions", "必需的例外")))
    c.node(x4, r1, w, h, "3 · BM25",
           (t("Đề mục, nội dung, mã", "Headings, body, codes", "标题、正文、代码"), t("chỉ trong phạm vi trên", "within that scope only", "仅在上述范围内")))
    c.node(x3, r2, w, h, t("3 · Vector", "3 · Vectors", "3 · 向量"),
           (t("Cosine, cùng phạm vi", "Cosine, same scope", "余弦相似度，同一范围"), t("tối đa 30 ứng viên", "up to 30 candidates", "最多 30 个候选")))
    c.node(x4, r2, w, h, t("4 · Xếp hạng", "4 · Ranking", "4 · 排名"),
           (t("RRF gộp hai nhánh,", "RRF merges both lists,", "RRF 融合两路结果，"), t("reranker chấm 10 đoạn", "reranker scores the top 10", "重排序模型评前 10 条")))
    c.node(x4, r3, w, h, t("5 · Gom nhóm", "5 · Grouping", "5 · 成组"),
           (t("Quy tắc đi cùng ngoại lệ,", "A rule with its exceptions,", "规则与例外一起返回，"), t("cả nhóm hoặc không gì cả", "whole group or nothing", "整组或不返回")))
    c.node(x3, r3, w, h, t("6 · Kiểm lại quyền", "6 · Check again", "6 · 再次检查权限"),
           (t("Ngay trước khi gửi:", "Just before sending:", "发送之前："), t("quyền, snapshot, bản", "access, snapshot, revision", "权限、快照、版本")), "focal")
    c.node(x2, r3, w, h, t("Phản hồi", "Reply", "响应"),
           (t("≤ 520 ký tự mỗi đoạn", "≤ 520 characters each", "每条 ≤ 520 字符"),
            t("partial: đoạn còn tiếp", "partial: the chunk goes on", "partial：该块还有后文"), t("kèm bản, dòng, link nguồn", "revision, line, source link", "附版本、行号、来源链接")), "input")
    c.arrow([(x1 + w, 76), (x2, 76)])
    c.arrow([(x2 + w, 76), (x3, 76)])
    c.arrow([(x3 + w, 76), (x4, 76)])
    c.arrow([(x3 + 96, r1 + h), (x3 + 96, r2)])
    c.arrow([(x4 + 96, r1 + h), (x4 + 96, r2)])
    c.arrow([(x3 + w, 228), (x4, 228)])
    c.arrow([(x4 + 96, r2 + h), (x4 + 96, r3)])
    c.arrow([(x4, 388), (x3 + w, 388)])
    c.arrow([(x3, 388), (x2 + w, 388)], "focal")
    c.arrow([(x3 + 48, r3), (x3 + 48, 308), (x2 + 96, 308), (x2 + 96, r1 + h)], dash=True)
    c.label(x2 + 96, 212, t("đã đổi: chạy lại,", "changed: run again,", "已变化：重新执行，"), side="left")
    c.label(x2 + 96, 230, t("tối đa 3 lượt", "3 attempts at most", "最多 3 次"), side="left")
    c.columns(24, 320, 216, 136, [(t("Trạng thái trả về", "Reply status", "返回状态"), [
        t("ok · đủ nguồn", "ok · sources found", "ok · 已找到来源"),
        t("no_match · không có nguồn", "no_match · nothing found", "no_match · 没有来源"),
        t("conflict · hai bản trái nhau", "conflict · two rules in force", "conflict · 两条规则同时生效"),
        "insufficient_evidence ·",
        t("nhóm không vừa k", "group does not fit k", "整组超出 k"),
    ])])
    c.legend([("focal", t("Nơi quyết định quyền, hai lần", "Access decided here, twice", "两次权限判定")),
              ("flow-dash", t("Chạy lại khi dữ liệu đã đổi", "Retry when the data changed", "数据变化时重试"))])
    return c, t("Luồng truy xuất", "Retrieval flow", "检索流程"), t(
        "Hub xác định phạm vi được đọc và quy định hiệu lực trước, rồi mới tìm bằng BM25 và vector, gộp và xếp hạng lại, gom ngoại lệ và kiểm lại quyền trước khi trả.",
        "The Hub decides what the caller may read and which rules are in force first, then searches with BM25 and vectors, merges and reranks, adds exceptions and checks access again before replying.",
        "Hub 先确定可读范围与生效规则，再用 BM25 与向量检索、融合并重排序、补充例外，并在返回前再次检查权限。")


def pairing():
    c = Canvas(960, 664)
    p, h, g, m = 116, 356, 604, 844
    c.lifelines([
        (p, t("Người dùng", "Person", "用户"), t("Trang Kết nối AI", "AI connections page", "AI 连接页面"), "input"),
        (h, "Hub", t("Máy H", "Machine H", "机器 H"), "focal"),
        (g, "rag-bridge", t("Máy B · lệnh hoặc ứng dụng", "Machine B · command or app", "机器 B · 命令或应用"), "solid"),
        (m, "Claude Code", t("Máy B · qua rag-mcp", "Machine B · via rag-mcp", "机器 B · 经 rag-mcp"), "solid"),
    ], 24, 612)
    y = 120
    for a, b, s, style, dash, mono in (
        (p, h, t("Xin mã: project, kênh", "Ask for a code: project, channel", "申请配对码：项目、渠道"), "link", False, False),
        (h, p, t("Mã dùng một lần, 5 phút", "One-time code, 5 minutes", "一次性配对码，5 分钟"), "flow", True, False),
        (p, g, t("Nhập mã trên máy B", "Type the code on machine B", "在机器 B 上输入配对码"), "flow", False, False),
        (g, h, t("claim: mã + challenge", "claim: code + challenge", "claim：配对码 + challenge"), "link", False, False),
        (p, h, t("Xác nhận đúng thiết bị", "Confirm the right device", "确认设备无误"), "link", False, False),
        (g, h, t("redeem: bí mật của máy B", "redeem: machine B's secret", "redeem：机器 B 的密钥"), "link", False, False),
        (h, g, t("Token chỉ đọc, giữ bằng DPAPI", "Read-only token, kept by DPAPI", "只读令牌，由 DPAPI 保存"), "focal", True, False),
        (g, m, t("connect: đăng ký MCP", "connect: register MCP", "connect：注册 MCP"), "flow", False, False),
        (m, h, t("search_knowledge + Bearer", "search_knowledge + Bearer", "search_knowledge + Bearer"), "link", False, True),
        (h, m, t("Trích đoạn của đúng project và kênh", "Excerpts of that project and channel only", "仅限该项目与渠道的摘录"), "flow", True, False),
        (p, h, t("Thu hồi thiết bị", "Revoke the device", "撤销设备"), "link", False, False),
        (h, m, t("Lượt gọi kế tiếp: 401 credential_revoked", "Next call: 401 credential_revoked", "下一次调用：401 credential_revoked"), "focal", True, False),
    ):
        c.message(y, a, b, s, style, dash, mono)
        y += 42
    c.legend([("link", t("Gọi Hub qua HTTPS", "Call to the Hub over HTTPS", "经 HTTPS 调用 Hub")),
              ("flow", t("Thao tác trên máy B", "Step on machine B", "机器 B 上的操作")),
              ("flow-dash", t("Phản hồi", "Reply", "响应")),
              ("focal-dash", t("Cấp và thu hồi quyền", "Access granted and revoked", "授予与撤销权限"))])
    return c, t("Ghép thiết bị và thu hồi", "Pairing and revoking a device", "设备配对与撤销"), t(
        "Người dùng xin mã, máy B nhận mã, người dùng xác nhận, máy B đổi lấy token chỉ đọc. Sau khi thu hồi, lượt gọi kế tiếp bị từ chối.",
        "A person asks for a code, machine B claims it, the person confirms, and machine B redeems a read-only token. After a revoke the next call is refused.",
        "用户申请配对码，机器 B 领取，用户确认，机器 B 换取只读令牌。撤销后，下一次调用即被拒绝。")


def crates():
    c = Canvas(960, 720)
    c.zone(24, 24, 616, 628, t("Tiến trình Hub trên máy H", "Hub process on machine H", "机器 H 上的 Hub 进程"))
    c.zone(680, 24, 256, 440, t("Client trên máy B", "Client on machine B", "机器 B 上的客户端"))
    c.zone(680, 484, 256, 168, t("Dùng chung cho Hub và client", "Shared by Hub and client", "Hub 与客户端共用"))
    n = lambda x, y, name, *subs, kind="solid", w=232, h=72: c.node(x, y, w, h, name, subs, kind)
    n(216, 100, "rag-hub", t("REST, TLS, trang React,", "REST, TLS, React pages,", "REST、TLS、React 页面、"), t("worker, Windows Service", "worker, Windows Service", "worker、Windows 服务"), kind="focal")
    n(40, 100, "rag-models", t("Embedding, reranker", "Embeddings, reranker", "嵌入、重排序"), "ONNX Runtime CPU", w=152)
    n(472, 100, "rag-mcp-http", t("MCP qua HTTPS,", "MCP over HTTPS,", "基于 HTTPS 的 MCP、"), t("kiểm token OAuth", "OAuth token checks", "OAuth 令牌校验"), w=152)
    n(56, 240, "rag-documents", t("Nháp, công bố, rút lại,", "Drafts, publish, withdraw,", "草稿、发布、撤回、"), t("đồng bộ, quan hệ quy định", "sync, rule relations", "同步、规则关系"))
    n(376, 240, "rag-search", t("Phạm vi, BM25, vector, RRF,", "Scope, BM25, vectors, RRF,", "范围、BM25、向量、RRF、"), t("nhóm, trích đoạn, cursor", "groups, excerpts, cursor", "成组、摘录、游标"))
    n(56, 392, "rag-auth", t("Tài khoản, vai trò, phiên,", "Accounts, roles, sessions,", "账户、角色、会话、"), t("thiết bị, client OAuth, audit", "devices, OAuth clients, audit", "设备、OAuth 客户端、审计"))
    n(376, 392, "rag-index", t("Chia đoạn, bỏ dấu, khóa tìm,", "Chunks, folding, search keys,", "切分、去除声调、检索键、"), t("đợt lập chỉ mục, dọn dữ liệu", "index runs, clean-up", "索引批次、清理"))
    n(56, 532, "rag-store", "SQLite WAL, FTS5,", t("migration, một writer", "migrations, one writer", "迁移、单写入者"), kind="store")
    n(376, 532, "rag-core", t("Data root, đường API,", "Data root, API paths,", "数据根目录、API 路径、"), t("mã lỗi, phiên bản", "error codes, version", "错误码、版本"))
    n(696, 60, "rag-desktop", t("Cửa sổ, khay · tùy chọn", "Window, tray · optional", "窗口、托盘 · 可选"), w=208, h=56)
    n(696, 148, "rag-desktop-core", t("Hub tin cậy, nối thư mục", "Trusted Hubs, folders", "受信任的 Hub、文件夹"), w=208, h=56)
    n(696, 344, "rag-mcp", t("MCP stdio cho", "MCP stdio for", "MCP stdio，供"), "Claude Code", w=208)
    n(696, 240, "rag-bridge", t("Ghép máy, DPAPI,", "Pairing, DPAPI,", "配对、DPAPI、"), t("client HTTPS", "HTTPS client", "HTTPS 客户端"), w=208)
    n(696, 524, "rag-mcp-tools", t("Máy chủ của 3 công cụ,", "Server of the 3 tools,", "3 个工具的服务端、"), t("schema, giới hạn 64 KiB", "schema, 64 KiB limit", "schema、64 KiB 上限"), w=208)
    c.arrow([(216, 136), (192, 136)])
    c.arrow([(448, 136), (472, 136)])
    c.arrow([(292, 172), (292, 206), (172, 206), (172, 240)])
    c.arrow([(372, 172), (372, 206), (492, 206), (492, 240)])
    c.arrow([(136, 312), (136, 392)])
    c.arrow([(528, 312), (528, 392)])
    c.arrow([(236, 312), (236, 340), (444, 340), (444, 392)])
    c.arrow([(412, 312), (412, 362), (200, 362), (200, 392)], hop=340)
    c.arrow([(136, 464), (136, 532)])
    c.arrow([(492, 464), (492, 498), (212, 498), (212, 532)])
    c.arrow([(288, 568), (376, 568)])
    c.arrow([(800, 116), (800, 148)])
    c.arrow([(800, 204), (800, 240)])
    c.arrow([(904, 88), (920, 88), (920, 276), (904, 276)])
    c.arrow([(800, 344), (800, 312)])
    c.arrow([(904, 380), (920, 380), (920, 560), (904, 560)])
    c.arrow([(624, 136), (652, 136), (652, 560), (696, 560)])
    c.arrow([(696, 276), (668, 276), (668, 72), (400, 72), (400, 100)], "link")
    c.label(544, 72, "HTTPS · REST", True, ground=ZONE)
    for y, s in ((624, t("rag-models gọi rag-index, rag-store. rag-documents, rag-search còn gọi thẳng rag-store.",
                         "rag-models calls rag-index, rag-store. rag-documents, rag-search also call rag-store.",
                         "rag-models 调用 rag-index、rag-store。rag-documents、rag-search 也直接调用 rag-store。")),
                 (640, t("rag-hub còn gọi thẳng rag-index, rag-store, rag-auth, rag-core, rag-mcp-tools.",
                         "rag-hub also calls rag-index, rag-store, rag-auth, rag-core, rag-mcp-tools.",
                         "rag-hub 还直接调用 rag-index、rag-store、rag-auth、rag-core、rag-mcp-tools。"))):
        c.nodes.append(c.text(56, y, s, 10, anchor="start"))
    for y, s in ((434, t("Không DB, không model.", "No database, no model.", "无数据库、无模型。")),
                 (452, t("Không link tới code Hub.", "No link to Hub code.", "不链接 Hub 代码。")),
                 (616, t("Cùng công cụ, cùng câu trả lời", "Same tools, same replies", "工具相同，回复相同，")),
                 (634, t("qua stdio và qua HTTPS.", "over stdio and over HTTPS.", "无论经 stdio 还是 HTTPS。"))):
        c.nodes.append(c.text(696, y, s, anchor="start"))
    c.legend([("flow", t("Phụ thuộc khi biên dịch", "Compile-time dependency", "编译期依赖")),
              ("link", t("Gọi qua mạng", "Network call", "网络调用")), ("store", t("Nơi mở cơ sở dữ liệu", "Opens the database", "打开数据库之处"))])
    return c, t("Các crate Rust", "Rust crates", "Rust crate 结构"), t(
        "Hub gồm rag-hub, mcp-http, models, documents, search, auth, index, store và core. Client gồm rag-mcp, rag-bridge và ứng dụng tùy chọn (rag-desktop, rag-desktop-core), chỉ nối với Hub qua HTTPS. rag-mcp-tools là máy chủ của ba công cụ, dùng chung cho cả hai bên.",
        "The Hub is made of rag-hub, mcp-http, models, documents, search, auth, index, store and core. The client is rag-mcp, rag-bridge and the optional app (rag-desktop, rag-desktop-core), joined to the Hub only by HTTPS. Both sides share rag-mcp-tools, the server of the three tools.",
        "Hub 由 rag-hub、mcp-http、models、documents、search、auth、index、store 和 core 组成。客户端为 rag-mcp、rag-bridge 和可选应用（rag-desktop、rag-desktop-core），仅通过 HTTPS 连接 Hub。双方共用 rag-mcp-tools，即三个工具的服务端。")


def data():
    c = Canvas(960, 580)
    xs, w, h = (24, 264, 504, 744), 192, 120
    top, low = 32, 232

    def table(x, y, name, note, fields, kind="solid"):
        fill, stroke, _ = KINDS[kind]
        c.nodes.append(
            f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="6" fill="{fill}" stroke="{stroke}"/>'
            f'<line x1="{x}" y1="{y + 46}" x2="{x + w}" y2="{y + 46}" stroke="{stroke}" stroke-opacity="0.3"/>'
            + c.text(x + 12, y + 20, name, 13, INK, 600, "start") + c.text(x + 12, y + 37, note, anchor="start")
            + "".join(c.text(x + 12, y + 64 + 17 * i, f, anchor="start", mono=True) for i, f in enumerate(fields)))
        c.fit(note, 11, w - 16)
        for f in fields:
            c.fit(f, 11, w - 16, True)

    table(xs[0], top, "projects", t("Ranh giới quyền", "Access boundary", "权限边界"), ("active_snapshot_id", "cloud_channels", "policy_rev"))
    table(xs[1], top, "documents", t("Đường dẫn, bản đang dùng", "Path, current head", "路径与当前版本"), ("head_revision_id", "allowed_channels", "etag · restricted"))
    table(xs[2], top, "revisions", t("Bất biến", "Immutable", "不可变"), ("parent_revision_id", "author_id", "blob_hash"))
    table(xs[3], top, "blobs", t("Nguyên văn từng byte", "The exact bytes saved", "逐字节原文"), ("hash (SHA-256)", "content", "size"), "store")
    table(xs[0], low, "snapshots", t("Ảnh chụp cả project", "Whole-project picture", "整个项目的快照"), ("parent_snapshot_id", "state", "activated_at"))
    table(xs[1], low, "snapshot_entries", t("Bản nào đang phục vụ", "Which version is served", "正在提供的版本"), ("document_id", "revision_id", "chunk_set_id"), "focal")
    table(xs[2], low, "chunk_sets", t("Dùng lại khi trùng khóa", "Reused on the same key", "键相同则复用"), ("blob_hash", "path", "chunker"))
    table(xs[3], low, "chunks + chunks_fts", t("Câu trích và khóa tìm", "Quotes and search keys", "引文与检索键"), ("source_text", "line_start, line_end", "heading, body, codes"), "store")
    for y, i, s in ((92, 0, "1 : N"), (92, 1, "1 : N"), (92, 2, "N : 1"), (292, 0, "1 : N"), (292, 1, "N : 1"), (292, 2, "1 : N")):
        c.arrow([(xs[i] + w, y), (xs[i + 1], y)])
        c.label(xs[i] + w + 24, y, s, True)
    c.arrow([(xs[0] + 96, top + h), (xs[0] + 96, low)])
    c.label(xs[0] + 96, 192, "1 : N", True, side="right")
    c.arrow([(xs[1] + 60, top + h), (xs[1] + 60, low)])
    c.label(xs[1] + 60, 192, "1 : N", True, side="left")
    c.arrow([(xs[2] + 60, top + h), (xs[2] + 60, 192), (xs[1] + 132, 192), (xs[1] + 132, low)])
    c.label(480, 192, "1 : N", True)
    c.arrow([(xs[3] + 60, top + h), (xs[3] + 60, 192), (xs[2] + 132, 192), (xs[2] + 132, low)])
    c.label(720, 192, "1 : N", True)
    c.columns(24, 392, 912, 116, [
        (t("Người và quyền", "People and access", "人员与权限"),
         ["users · groups", "group_members", "memberships · grants", "sessions · audit"]),
        (t("Kết nối AI", "AI connections", "AI 连接"),
         ["pairings · bindings", "oauth_identities", "tokens", t("chỉ lưu hash của token", "only token hashes are kept", "仅保存令牌哈希")]),
        (t("Quy trình và quy định", "Process and rules", "流程与规则"),
         ["drafts", "jobs · outbox · index_runs", "rule_versions", "rule_requires"]),
        (t("Vector và model", "Vectors and models", "向量与模型"),
         ["embedding_models · rerankers", "embeddings", "chunk_embeddings", t("dùng lại khi đầu vào không đổi", "reused when input is unchanged", "输入不变则复用")]),
    ])
    c.legend([("focal", t("Mọi lượt tìm đi qua bảng này", "Every search goes through this table", "每次检索都经过此表")),
              ("store", t("Giữ nội dung", "Holds content", "保存内容")),
              ("flow", t("Quan hệ khóa ngoại", "Foreign-key relation", "外键关系"))])
    return c, t("Mô hình dữ liệu", "Data model", "数据模型"), t(
        "Project có tài liệu và snapshot. Mỗi mục snapshot nối một tài liệu với một phiên bản và một bộ đoạn; bộ đoạn chứa các đoạn và chỉ mục FTS5.",
        "A project has documents and snapshots. Each snapshot entry joins a document to one revision and one chunk set; a chunk set holds chunks and their FTS5 index.",
        "项目包含文档与快照。每个快照条目将文档关联到一个版本和一个文本块集；文本块集包含文本块及其 FTS5 索引。")


DIAGRAMS = {"system": system, "ask": ask, "publish": publish, "retrieval": retrieval,
            "pairing": pairing, "crates": crates, "data": data}

PAGE = """<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{title}</title>
<link href="{fonts}" rel="stylesheet">
<style>
*, *::before, *::after {{ box-sizing: border-box; margin: 0; padding: 0; }}
body {{ font-family: {sans}; background: {paper}; color: {ink}; padding: 3rem 2rem; }}
.frame {{ max-width: 1200px; margin: 0 auto; }}
.diagram-container {{ width: 100%; overflow-x: auto; }}
.eyebrow {{ font-family: {mono}; font-size: 0.7rem; color: {muted}; margin-bottom: 0.5rem; }}
h1 {{ font-family: {serif}; font-size: 2rem; font-weight: 400; line-height: 1.2; margin-bottom: 1.5rem; }}
svg {{ width: 100%; min-width: {w}px; display: block; }}
@media print {{ .diagram-container {{ overflow-x: visible; }} svg {{ min-width: 0; }} }}
</style>
</head>
<body>
<div class="frame">
<p class="eyebrow">RAG Studio LAN</p>
<h1>{title}</h1>
<div class="diagram-container">
{svg}
</div>
</div>
</body>
</html>
"""


def render(source, browser):
    """One PNG at twice the viewBox size: the diagram only, without the page around it."""
    svg = re.search(r"<svg.*</svg>", source.read_text("utf-8"), re.S).group(0)
    w, h = re.search(r'viewBox="0 0 (\d+) (\d+)"', svg).groups()
    out = PNG_DIR / (source.stem + ".png")
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        page, shot = Path(tmp) / "page.html", Path(tmp) / "shot.png"
        page.write_text(
            f'<!DOCTYPE html><meta charset="UTF-8"><link href="{html.escape(FONTS)}" rel="stylesheet">'
            f"<style>body{{margin:0}}svg{{display:block;width:{w}px;height:{h}px}}</style>{svg}", "utf-8")
        subprocess.run(
            [browser, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
             f"--user-data-dir={tmp}\\profile", f"--window-size={w},{h}", "--force-device-scale-factor=2",
             "--virtual-time-budget=10000", f"--screenshot={shot}", page.as_uri()],
            check=True, timeout=90, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        out.write_bytes(shot.read_bytes())
    return out.name


def main():
    global lang
    changed = []
    for lang, code in enumerate(LANGS):
        for name, draw in DIAGRAMS.items():
            canvas, title, desc = draw()
            serif = ("'Noto Serif', serif", "'Instrument Serif', serif", "'Noto Serif SC', serif")[lang]
            source = HERE / f"{name}.{code}.html"
            page = PAGE.format(lang=code, title=html.escape(title), fonts=html.escape(FONTS), sans=SANS, mono=MONO,
                               serif=serif, paper=PAPER, ink=INK, muted=MUTED, w=canvas.w,
                               svg=canvas.svg(f"{name}-{code.lower()}", title, desc))
            png = PNG_DIR / f"{source.stem}.png"
            if not (source.exists() and png.exists() and source.read_text("utf-8") == page):
                png.unlink(missing_ok=True)
                source.write_text(page, "utf-8", newline="\n")
                changed.append(source)
    print(f"{len(changed)} diagrams to render")
    if "--png" in sys.argv[1:]:
        browser = next((b for b in BROWSERS if Path(b).exists()), None)
        if browser is None:
            sys.exit("Edge or Chrome not found")
        PNG_DIR.mkdir(parents=True, exist_ok=True)
        with ThreadPoolExecutor(4) as pool:
            print(f"{len(list(pool.map(lambda s: render(s, browser), changed)))} PNG files")


if __name__ == "__main__":
    main()
