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
    c = Canvas(960, 860)
    c.zone(24, 24, 264, 212, t("Máy A · Người biên tập", "Machine A · Editor", "机器 A · 编辑者"))
    c.zone(24, 256, 264, 316, t("Máy B · Người dùng AI", "Machine B · AI user", "机器 B · AI 用户"))
    c.zone(24, 592, 264, 200, t("Ngoài LAN · không thuộc bản đầu", "Outside the LAN · not in the first release", "局域网之外 · 不在首个版本内"))
    c.zone(400, 24, 536, 768, t("Máy H · rag-hub.exe · Windows Service", "Machine H · rag-hub.exe · Windows Service", "机器 H · rag-hub.exe · Windows 服务"))
    c.node(40, 56, 232, 76, t("Trình duyệt Web", "Web browser", "Web 浏览器"),
           (t("React do Hub phục vụ", "React app served by the Hub", "由 Hub 提供的 React 页面"),
            t("Sửa nháp, công bố, cấp quyền", "Drafts, publishing, access", "草稿、发布、授权")), "input")
    c.node(40, 148, 232, 68, "rag-studio.exe", (t("Tùy chọn · gửi nháp từ thư mục", "Optional · drafts from a folder", "可选 · 从文件夹发送草稿"),))
    c.node(40, 288, 232, 68, "Claude Code", (t("Nơi hỏi và nhận câu trả lời", "Where people ask and get answers", "提问并获得回答的地方"),), "input")
    c.node(40, 400, 232, 68, "rag-mcp.exe", (t("3 công cụ chỉ đọc · không DB", "3 read-only tools · no DB", "3 个只读工具 · 无数据库"),))
    c.node(40, 488, 232, 68, "rag-studio.exe", (t("Tùy chọn · ghép máy, nối thư mục", "Optional · pairing and folders", "可选 · 配对、连接文件夹"),))
    c.node(40, 620, 232, 64, "ChatGPT Web", (t("Qua tunnel được tổ chức duyệt", "Through an approved tunnel", "经组织批准的隧道"),), "plan", "L09")
    c.node(40, 720, 232, 60, t("Máy chủ đăng nhập", "Identity provider", "身份提供方"),
           (t("OAuth, do tổ chức vận hành", "OAuth, run by your organization", "OAuth，由组织运营"),), "plan")
    c.node(424, 396, 168, 180, t("Cổng vào chung", "Single entry point", "统一入口"),
           ("Axum · TLS · REST · MCP", t("Danh tính, quyền,", "Identity, access,", "身份、权限、"), t("kênh, hạn mức, audit", "channel, limits, audit", "渠道、限额、审计")), "focal")
    c.node(656, 56, 256, 76, t("Tài liệu và worker", "Documents and worker", "文档与 worker"),
           (t("Nháp, phiên bản, công bố,", "Drafts, revisions, publishing,", "草稿、版本、发布、"), t("lập chỉ mục, đồng bộ, dọn dẹp", "indexing, sync, clean-up", "建索引、同步、清理")))
    c.node(656, 282, 256, 76, "SQLite · FTS5", (t("Một file, chỉ Hub mở", "One file, opened only by the Hub", "单个文件，仅 Hub 打开"), r"db\hub.sqlite3"), "store", mono=(1,))
    c.node(656, 508, 256, 76, t("Truy xuất", "Retrieval", "检索"),
           (t("Lọc quyền trước, BM25 và vector,", "Access first, BM25 and vectors,", "先过滤权限，再用 BM25 与向量，"), t("mặc định 3 trích đoạn", "3 excerpts by default", "默认最多 3 条摘录")))
    c.node(656, 688, 256, 76, t("Embedding và reranker", "Embeddings and reranker", "嵌入与重排序"),
           (t("ONNX Runtime CPU, trong Hub", "ONNX Runtime CPU, inside the Hub", "ONNX Runtime CPU，在 Hub 内"), t("Chưa có model: chỉ dùng BM25", "Without a model: BM25 only", "没有模型时：仅用 BM25")))
    c.arrow([(272, 94), (540, 94), (540, 396)], "link")
    c.label(344, 94, "HTTPS", True)
    c.arrow([(272, 182), (476, 182), (476, 396)], "link")
    c.label(344, 182, "HTTPS", True)
    c.arrow([(156, 356), (156, 400)])
    c.label(156, 378, "MCP stdio", True, side="right", ground=ZONE)
    c.arrow([(272, 434), (424, 434)], "link")
    c.label(344, 434, "HTTPS Bearer", True)
    c.arrow([(272, 522), (424, 522)], "link")
    c.label(344, 522, "HTTPS", True)
    c.arrow([(272, 652), (476, 652), (476, 576)], "link", True)
    c.label(344, 652, "MCP HTTPS", True)
    c.arrow([(156, 684), (156, 720)], "link", True)
    c.label(156, 702, t("đăng nhập", "sign-in", "登录"), side="right", ground=ZONE)
    c.arrow([(540, 576), (540, 750), (272, 750)], "link", True)
    c.label(344, 750, t("khóa công khai", "public keys", "签名公钥"))
    c.arrow([(592, 434), (624, 434), (624, 94), (656, 94)])
    c.arrow([(592, 546), (656, 546)])
    c.arrow([(784, 132), (784, 282)])
    c.label(784, 207, t("ghi", "writes", "写入"), side="right", ground=ZONE)
    c.arrow([(784, 508), (784, 358)])
    c.label(784, 433, t("đọc", "reads", "读取"), side="right", ground=ZONE)
    c.arrow([(784, 584), (784, 688)])
    c.label(784, 636, t("câu hỏi, đoạn", "query, passages", "问题、文本块"), side="right", ground=ZONE)
    c.legend([("solid", t("Đã có code", "Built", "已实现")), ("plan", untried()),
              ("focal", t("Mọi yêu cầu đều qua đây", "Every request passes here", "所有请求必经之处")),
              ("link", t("Đi qua mạng", "Crosses the network", "经过网络"))])
    return c, t("Kiến trúc tổng thể", "System overview", "总体架构"), t(
        "Máy A và máy B gọi một Hub trong LAN qua HTTPS. Hub kiểm quyền ở một cổng chung, giữ tài liệu và chỉ mục trong SQLite. Embedding và reranker chạy trong Hub. Ứng dụng rag-studio.exe là tùy chọn: trên máy A nó gửi file được chọn thành nháp, trên máy B nó ghép máy và nối thư mục; Claude Code đọc kho qua rag-mcp.exe, không qua ứng dụng. ChatGPT Web gọi MCP qua HTTPS và mỗi người đăng nhập ở máy chủ của tổ chức; đường này nằm ngoài bản đầu và chưa thử với dịch vụ thật.",
        "Machines A and B call one Hub in the LAN over HTTPS. The Hub checks access at a single entry point and keeps documents and index in SQLite. Embeddings and the reranker run inside the Hub. The rag-studio.exe app is optional: on machine A it sends chosen files as drafts, on machine B it pairs the machine and connects folders; Claude Code reads through rag-mcp.exe, not through the app. ChatGPT Web calls MCP over HTTPS and each person signs in at the organization's identity provider; this path is not in the first release and has not been tried with the real services.",
        "机器 A 和 B 通过 HTTPS 调用局域网内的同一个 Hub。Hub 在统一入口检查权限，并在 SQLite 中保存文档与索引。嵌入与重排序在 Hub 内运行。rag-studio.exe 应用是可选的：在机器 A 上把选定的文件作为草稿发送，在机器 B 上配对机器并连接文件夹；Claude Code 通过 rag-mcp.exe 读取，不经过该应用。ChatGPT Web 通过 HTTPS 调用 MCP，每个人在组织的身份提供方登录；这条路径不在首个版本内，也尚未用真实服务验证。")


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
    c = Canvas(960, 608)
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
    c.node(600, 320, 152, 76, "cancelled", (t("Có người hủy, hoặc", "By a person, or the", "用户取消，"), t("tài liệu đã bị rút", "document is withdrawn", "或文档已撤回")))
    c.node(776, 320, 152, 76, "failed", (t("Kèm mã lỗi", "With an error code", "附错误代码"),))
    c.arrow([(644, 184), (644, 256), (500, 256), (500, 320)])
    c.arrow([(676, 184), (676, 320)])
    c.arrow([(708, 184), (708, 256), (852, 256), (852, 320)])
    c.label(568, 256, t("bản gốc đã đổi", "base moved on", "基准版本已变"))
    c.label(676, 288, t("hủy hoặc rút", "cancel or withdraw", "取消或撤回"), side="right")
    c.label(784, 256, t("lỗi xử lý", "error", "处理出错"))
    c.arrow([(424, 358), (92, 358), (92, 184)], dash=True)
    c.label(250, 358, t("nháp mở lại để làm trên bản mới", "draft reopens on the new head", "草稿重新打开，基于新版本修改"))
    c.columns(24, 424, 912, 120, [
        (t("Khi nhận yêu cầu", "When a request arrives", "收到请求时"),
         [t("If-Match: chặn ghi đè im lặng", "If-Match: no silent overwrite", "If-Match：防止静默覆盖"),
          t("Idempotency-Key: gửi lại nhận", "Idempotency-Key: a retry gets", "Idempotency-Key：重试得到"),
          t("đúng job cũ", "the same job back", "同一个任务"),
          t("Hủy được cho tới khi published", "Cancelling works until published", "published 之前都可以取消")]),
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
        "Nháp thành job queued, indexing, validating rồi published. Từ validating, job có thể kết thúc ở conflict, cancelled hoặc failed. Người yêu cầu và quản trị project hủy được job ở mọi bước trước published. Conflict và hủy đều mở lại nháp.",
        "A draft becomes a job that goes through queued, indexing, validating and published. From validating it may end in conflict, cancelled or failed. The person who asked and project admins can cancel it at any step before published. A conflict and a cancellation both reopen the draft.",
        "草稿成为任务，依次经过 queued、indexing、validating、published。validating 之后也可能以 conflict、cancelled 或 failed 结束。请求者和项目管理员可以在 published 之前的任何步骤取消。conflict 和取消都会重新打开草稿。")


def rules():
    c = Canvas(960, 704)
    c.zone(24, 24, 912, 176, t("Trang Web · tài liệu thường bỏ qua bước 2 và 3", "On the Web · ordinary documents skip steps 2 and 3", "Web 页面 · 普通文档跳过第 2、3 步"))
    c.zone(24, 240, 912, 268, t("Trong Hub · theo đồng hồ của Hub", "Inside the Hub · by the Hub's clock", "Hub 内 · 以 Hub 时钟为准"))
    n = lambda x, y, name, *subs, kind="solid": c.node(x, y, 148, 88, name, subs, kind)
    n(40, 60, t("Mẫu", "Template", "模板"), t("Quy định, API, ADR,", "Rule, API, ADR,", "规定、API、ADR、"), t("lỗi, UAT", "bug, UAT", "缺陷、UAT"), kind="input")
    n(223, 60, t("1 · Nháp", "1 · Draft", "1 · 草稿"), t("Người sửa viết", "An editor writes", "编辑者撰写"), t("nội dung", "the text", "正文"))
    n(406, 60, t("2 · Hồ sơ", "2 · Profile", "2 · 档案"), t("Ngày, nguồn, bản bị", "Dates, source,", "日期、来源、"), t("thay, ngoại lệ", "replaces, exceptions", "替代关系、例外"))
    n(589, 60, t("3 · Duyệt", "3 · Approval", "3 · 审批"), t("Quản trị project", "A project admin", "项目管理员"), t("duyệt hoặc từ chối", "approves or rejects", "批准或拒绝"))
    n(772, 60, t("4 · Công bố", "4 · Publish", "4 · 发布"), t("Bị chặn khi hồ sơ", "Refused until the", "档案获批之前"), t("chưa được duyệt", "profile is approved", "无法发布"))
    n(772, 276, t("Chờ tới ngày", "Scheduled", "等待生效"), t("Đã công bố nhưng", "Published, but not", "已发布，"), t("chưa được trả", "returned yet", "但暂不返回"), kind="store")
    n(589, 276, t("Có hiệu lực", "In effect", "生效中"), t("Người và AI được phép", "Read by people and", "获准的人员与 AI"), t("đều đọc bản này", "AI with access", "读取此版本"), kind="focal")
    n(406, 276, t("Đã được thay", "Replaced", "已被替代"), t("hoặc hết hạn: không", "or expired: no longer", "或已到期："), t("được trả nữa", "returned", "不再返回"), kind="store")
    n(223, 276, t("Lịch sử", "History", "历史记录"), t("Ai viết, ai công bố,", "Who wrote, published", "谁撰写、谁发布、"), t("đổi dòng nào", "and changed what", "改了哪些行"))
    n(589, 404, t("Đã thu hồi", "Withdrawn", "已撤回"), t("Không mở lại được;", "Cannot be undone;", "不可恢复；"), t("bản cũ không quay lại", "old rule stays out", "旧规定不会重新生效"), kind="store")
    for x in (188, 371, 554, 737):
        c.arrow([(x, 104), (x + 35, 104)])
    c.arrow([(640, 148), (640, 182), (480, 182), (480, 148)], dash=True)
    c.label(560, 182, t("từ chối, kèm lý do", "rejected with reason", "拒绝并说明理由"), ground=ZONE)
    c.arrow([(808, 148), (808, 228), (663, 228), (663, 276)], "focal")
    c.label(735, 228, t("đã tới ngày", "date reached", "已到日期"))
    c.arrow([(872, 148), (872, 276)])
    c.label(872, 254, t("chưa tới ngày", "not yet", "未到日期"), side="left", ground=ZONE)
    c.arrow([(772, 320), (737, 320)], "focal")
    c.arrow([(589, 320), (554, 320)])
    c.arrow([(406, 320), (371, 320)])
    c.arrow([(297, 276), (297, 148)], dash=True)
    c.label(297, 220, t("tạo nháp từ bản cũ", "draft from an old text", "由旧版本生成草稿"), side="right")
    c.arrow([(663, 364), (663, 404)])
    c.label(663, 384, t("quản trị thu hồi", "withdrawn by an admin", "管理员撤回"), side="right", ground=ZONE)
    for y, s in ((294, t("Hub tự chuyển theo", "The Hub switches by", "Hub 按 UTC 时间")), (311, t("giờ UTC, đúng giây.", "UTC, to the second.", "自动切换，精确到秒。")),
                 (340, t("Tới ngày, không ai", "On the date nobody", "到了生效日期，")), (357, t("phải công bố lại.", "has to publish again.", "无需再次发布。")),
                 (424, t("Mỗi lần công bố thêm một bản vào lịch sử, không ghi đè bản cũ.", "Every publication adds a version to the history and overwrites none.", "每次发布都会在历史记录中新增一个版本，不会覆盖旧版本。")),
                 (441, t("Người sửa xem được lịch sử, người đọc chỉ có bản hiện hành.", "Editors can open the history, readers have the current version only.", "编辑者可以查看历史记录，读者只能看到当前版本。")),
                 (470, t("Duyệt một hồ sơ mới có thể làm bản cũ có hiệu lực lại:", "Approving a new profile can put an older rule back in effect:", "批准新档案可能使旧规定重新生效：")),
                 (487, t("màn hình duyệt báo trước và nêu tên bản đó.", "the approval screen says so first and names that rule.", "审批页面会事先提示并列出该规定。"))):
        c.fit(s, 11, 164 if y < 400 else 530)
        c.nodes.append(c.text(48, y, s, anchor="start"))
    c.columns(24, 528, 912, 104, [
        (t("Khi duyệt, Hub kiểm lại", "At approval the Hub checks again", "审批时 Hub 再次检查"),
         [t("Mã trùng, ngày sai, vòng lặp,", "Code clashes, wrong dates, loops,", "编号冲突、日期错误、循环引用、"),
          t("người phụ trách đã rời project,", "an owner who left the project,", "负责人已离开项目、"),
          t("ghi chú lỗi thiếu nguồn hoặc test", "a bug note without source or tests", "缺陷记录缺少来源或测试")]),
        (t("Khi khôi phục", "When a text is restored", "恢复旧文本时"),
         [t("Chỉ lấy lại văn bản, thành bản kế tiếp.", "Only the text returns, as the next", "只取回正文，并成为下一个版本。"),
          t("Quyền xem, chia sẻ và hồ sơ", "version. Access, sharing and the", "访问权限、共享和档案"),
          t("giữ như hiện nay", "profile stay those of today", "保持现状")]),
        (t("Không lộ tài liệu bị ẩn", "Hidden documents stay hidden", "隐藏的文档不会泄露"),
         [t("Người đọc không biết có đề xuất chờ.", "Readers are not told of a proposal.", "读者不会得知有待审批的提议。"),
          t("Tài liệu họ không được xem", "Documents they may not see are", "其无权查看的文档"),
          t("không hiện trong hồ sơ", "left out of the profile they read", "不会出现在档案中")]),
    ])
    c.legend([("focal", t("Bản đang được đọc", "The version being read", "正在被读取的版本")),
              ("store", t("Không được trả khi tìm", "Not returned by a search", "检索时不返回")),
              ("flow-dash", t("Quay lại chỉnh sửa", "Back to editing", "返回编辑"))])
    return c, t("Từ nháp đến quy định có hiệu lực", "From a draft to a rule in effect", "从草稿到生效的规定"), t(
        "Người sửa viết nháp và đề xuất hồ sơ; quản trị project duyệt xong mới công bố được. Hub tự đưa quy định vào hiệu lực đúng thời điểm và ngừng trả bản bị thay. Bản cũ nằm trong lịch sử và có thể thành nháp mới. Thu hồi một quy định không làm bản cũ quay lại.",
        "An editor writes a draft and proposes a profile; it can be published only after a project admin approves. The Hub puts the rule into effect at its time and stops returning the one it replaces. Old versions stay in the history and can become a new draft. Withdrawing a rule does not bring the old one back.",
        "编辑者撰写草稿并提议档案，项目管理员批准后才能发布。Hub 在指定时间让规定生效，并停止返回被替代的规定。旧版本保留在历史记录中，可以生成新草稿。撤回规定不会让旧规定恢复生效。")


def sync():
    c = Canvas(960, 640)
    c.zone(24, 24, 584, 428, t("Máy A · rag-studio.exe", "Machine A · rag-studio.exe", "机器 A · rag-studio.exe"))
    c.zone(656, 24, 280, 428, t("Máy H · Hub", "Machine H · Hub", "机器 H · Hub"))
    n = lambda x, y, name, *subs, kind="solid", w=160: c.node(x, y, w, 88, name, subs, kind)
    n(40, 60, t("Thư mục", "Folder", "文件夹"), t("Markdown ở docs/rag,", "Markdown in docs/rag,", "docs/rag 内的 Markdown，"), t("hoặc mã TS, JS", "or TS and JS source", "或 TS、JS 源码"), kind="input")
    n(236, 60, t("1 · Xem trước", "1 · Preview", "1 · 预览"), t("Chỉ đọc trên máy,", "Reads locally,", "仅在本机读取，"), t("chưa gửi gì", "sends nothing", "不发送任何内容"))
    n(432, 60, t("2 · Bạn chọn", "2 · You choose", "2 · 由你选择"), t("Từng file, rồi ghép", "File by file, then", "逐个选择文件，"), t("máy bằng mã gửi nháp", "pair for sending", "再为发送配对"), kind="focal")
    n(236, 204, t("Không gửi", "Left out", "不发送"), t(".env, khóa, file ẩn,", ".env, keys, hidden,", ".env、密钥、隐藏文件、"), t(".gitignore, liên kết,", ".gitignore, links,", ".gitignore、链接、"), t("file quá lớn", "files too large", "过大的文件"), kind="store")
    n(432, 204, t("3 · Kiểm lại", "3 · Check again", "3 · 再次检查"), t("Quét khi có thay đổi,", "Rescan on a change,", "有变化时重新扫描，"), t("mọi quy tắc như trên", "all rules once more", "重新应用全部规则"))
    n(236, 348, t("Dừng gửi", "Sending stops", "停止发送"), t("Sang nhánh Git khác,", "On another branch, or", "切换到其他 Git 分支，"), t("hoặc đã gỡ kết nối", "connection ended", "或连接已解除"), kind="store")
    n(432, 348, t("Hỏi bạn", "Asks you", "询问你"), t("Hub đã có bản khác:", "The Hub has another", "Hub 上已有其他版本："), t("không ghi đè", "text: no overwrite", "不会覆盖"), kind="focal")
    n(672, 60, t("Bản công bố", "Published", "已发布版本"), t("Người và AI được phép", "Read by the people", "获准的人员与 AI"), t("đều đọc bản này", "and AI allowed to", "读取此版本"), w=212)
    n(672, 204, t("4 · So với Hub", "4 · Compare", "4 · 与 Hub 比较"), t("Nháp hoặc bản công bố có", "Has the draft or published", "草稿或已发布版本"), t("đổi từ lần gửi trước?", "text changed since?", "自上次发送后变了吗？"), w=212)
    n(672, 348, t("Nháp", "Draft", "草稿"), t("Chỉ tác giả và admin thấy,", "Author and admins only,", "仅作者与管理员可见，"), t("kèm mã commit", "with its commit", "附 commit"), w=212)
    c.arrow([(200, 104), (236, 104)])
    c.arrow([(396, 104), (432, 104)])
    c.arrow([(316, 148), (316, 204)])
    c.label(316, 176, t("nêu lý do", "says why", "说明原因"), side="right", ground=ZONE)
    c.arrow([(512, 148), (512, 204)])
    c.arrow([(432, 248), (414, 248), (414, 392), (396, 392)])
    c.arrow([(592, 236), (672, 236)], "link")
    c.label(632, 236, "HTTPS", True)
    c.arrow([(672, 268), (632, 268), (632, 392), (592, 392)])
    c.label(632, 332, t("có", "yes", "是"))
    c.arrow([(512, 348), (512, 292)], dash=True)
    c.label(512, 320, t("bạn quyết", "you decide", "由你决定"), side="right", ground=ZONE)
    c.arrow([(778, 292), (778, 348)])
    c.label(778, 320, t("không", "no", "否"), side="right", ground=ZONE)
    c.arrow([(884, 392), (910, 392), (910, 104), (884, 104)], "focal")
    c.label(910, 176, t("công bố trên Web", "publish on the Web", "在 Web 上发布"), side="left", ground=ZONE)
    for y, s in ((216, t("Không ghi gì vào", "Nothing is written", "不向文件夹")), (233, t("thư mục của bạn.", "into your folder.", "写入任何内容。")),
                 (262, t("File mới chờ bạn", "New files wait for", "新文件等待你")), (279, t("chọn thêm.", "your choice.", "选择。")),
                 (308, t("Xóa, đổi tên: chỉ", "Deleted or renamed:", "删除或重命名：")), (325, t("nhắc, Hub không đổi.", "a hint, Hub unchanged.", "仅提示，Hub 不变。")),
                 (354, t("Kết nối AI không", "Connecting an AI", "连接 AI 不会")), (371, t("gửi file nào.", "sends no file.", "发送任何文件。"))):
        c.fit(s, 11, 164)
        c.nodes.append(c.text(48, y, s, anchor="start"))
    c.columns(24, 472, 912, 104, [
        (t("Những gì rời máy", "What leaves the machine", "离开本机的内容"),
         [t("File đã chọn và đường dẫn trong", "Chosen files, their paths in the", "选定的文件、其在文件夹内的"),
          t("thư mục, mã commit. Không có tên", "folder, the commit. No branch", "路径与 commit。不含分支名，"),
          t("nhánh hay đường dẫn trên máy", "name, no path of the machine", "也不含本机路径")]),
        (t("Quyền gửi nháp", "The sending credential", "发送草稿的凭据"),
         [t("Chỉ so sánh và lưu nháp.", "Compares and stores drafts only.", "只能比较和保存草稿。"),
          t("Không đọc kho, không công bố.", "Reads no text, never publishes.", "不能读取知识库，也不能发布。"),
          t("AI không dùng được quyền này", "An AI cannot use it", "AI 无法使用该凭据")]),
        (t("Mã nguồn", "Source code", "源代码"),
         [t("Chia theo hàm, lớp, phương thức.", "Cut by function, class, method.", "按函数、类和方法切分。"),
          t("AI nhận đường dẫn, số dòng", "The AI gets path, lines and the", "AI 会得到路径、行号"),
          t("và commit của bản công bố", "commit of the published text", "以及已发布版本的 commit")]),
    ])
    c.legend([("focal", t("Con người quyết định", "A person decides", "由人决定")),
              ("link", t("Đi qua mạng", "Crosses the network", "经过网络")),
              ("flow", t("Tự chạy", "Runs by itself", "自动执行")),
              ("store", t("Không gửi gì", "Nothing is sent", "不发送"))])
    return c, t("Từ thư mục đến nháp", "From a folder to a draft", "从文件夹到草稿"), t(
        "Ứng dụng trên máy A xem trước thư mục mà không gửi gì. Người biên tập chọn từng file, ứng dụng kiểm lại quy tắc rồi so với Hub. Nếu Hub không đổi thì file thành nháp, nếu đã đổi thì ứng dụng hỏi. Chỉ con người công bố, trên trang Web.",
        "The app on machine A previews a folder without sending anything. The editor chooses file by file, the app checks the rules again and compares with the Hub. If the Hub has not changed, the file becomes a draft; if it has, the app asks. Only a person publishes, on the Web.",
        "机器 A 上的应用预览文件夹，不发送任何内容。编辑者逐个选择文件，应用再次检查规则并与 Hub 比较。Hub 未变化时，文件成为草稿；已变化时，应用会询问。只有人能在 Web 上发布。")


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


def load():
    c = Canvas(960, 560)
    c.zone(205, 24, 731, 176, t("Trong Hub · đường đi của một câu hỏi", "Inside the Hub · the way of one question", "Hub 内 · 一个问题的处理过程"))
    n = lambda x, y, name, *subs, kind="solid": c.node(x, y, 148, 88, name, subs, kind)
    n(40, 60, t("Câu hỏi", "Question", "问题"), t("Claude Code, API", "Claude Code, the API", "Claude Code、API"), t("hoặc trang Thư viện", "or the Library page", "或资料库页面"), kind="input")
    n(223, 60, t("1 · Kiểm quyền", "1 · Access", "1 · 权限"), t("Người, project, kênh,", "Person, project and", "人员、项目、渠道、"), t("hạn mức mỗi phút", "channel, rate limits", "每分钟限额"))
    n(406, 60, t("2 · Chờ tới lượt", "2 · Take a turn", "2 · 排队"), t("Mỗi người 2 câu chạy", "2 running, 6 waiting", "每人 2 个运行、"), t("và 6 câu chờ", "for each person", "6 个等待"), kind="focal")
    n(589, 60, t("3 · Tìm", "3 · Search", "3 · 检索"), t("BM25 và vector,", "BM25 and vectors,", "BM25 与向量，"), t("vector giữ trong RAM", "vectors kept in RAM", "向量保存在内存中"))
    n(772, 60, t("4 · Xếp hạng lại", "4 · Rerank", "4 · 重排序"), t("Ước tính thời gian,", "Time is estimated,", "先估算时间，"), t("chỉ chấm nếu kịp", "run only if it fits", "来得及才评分"))
    n(406, 268, "search_busy", t("503 · chờ quá 3 giây", "503 · waited over 3 s", "503 · 等待超过 3 秒"), t("hoặc hàng đợi đã đầy", "or the line is full", "或队列已满"), kind="store")
    n(589, 268, "search_timeout", t("504 · quá 10 giây", "504 · over 10 s", "504 · 超过 10 秒"), t("Hub dừng câu đó", "the work is stopped", "Hub 停止该任务"), kind="store")
    n(772, 268, t("Trả lời", "Reply", "响应"), t("Mặc định 3 trích đoạn", "3 excerpts by default", "默认 3 条摘录"), t("đã kiểm lại quyền", "access checked again", "已再次检查权限"), kind="input")
    c.arrow([(188, 104), (223, 104)], "link")
    for x in (371, 554, 737):
        c.arrow([(x, 104), (x + 35, 104)])
    c.arrow([(480, 148), (480, 268)])
    c.label(480, 232, t("hết chỗ", "no turn", "未轮到"), side="right")
    c.arrow([(663, 148), (663, 268)])
    c.label(663, 232, t("quá lâu", "too long", "超时"), side="right")
    c.arrow([(800, 148), (800, 268)], "focal")
    c.label(800, 232, t("kịp", "in time", "来得及"), side="left")
    c.arrow([(862, 148), (862, 268)], dash=True)
    c.label(862, 232, t("không kịp", "too late", "来不及"), side="right")
    c.columns(24, 264, 350, 96, [
        (t("Hub bận khác với không có tài liệu", "Busy is not the same as no document", "繁忙不等于没有文档"),
         [t("Quá tải có mã lỗi riêng. Trang Web và công", "Overload has error codes of its own. The Web", "过载有专门的错误代码。Web 页面和 AI 工具"),
          t("cụ của AI nói rõ là Hub đang bận, không bao", "and the AI's tools say that the Hub is busy,", "会明确说明 Hub 正忙，"),
          t("giờ trả về một danh sách rỗng.", "and never return an empty list instead.", "绝不会以空列表代替。")]),
    ])
    c.columns(24, 388, 912, 104, [
        (t("Chia lượt theo người", "Shared by person", "按人分配"),
         [t("Thêm máy không được thêm lượt.", "A second machine adds no turns.", "增加机器不会增加名额。"),
          t("Cả Hub giữ tối đa 32 câu chờ.", "At most 32 questions wait in all.", "整个 Hub 最多 32 个问题等待。"),
          t("Client rời đi thì câu đó dừng lại.", "If the client leaves, the work stops.", "客户端离开后，该问题即停止处理。")]),
        (t("Công bố vẫn chạy cùng lúc", "Publishing goes on meanwhile", "发布同时进行"),
         [t("Việc tạo vector nhường người đang tìm,", "Embedding gives way to searches, for", "生成向量时会让路给检索，"),
          t("mỗi lần tối đa 0,25 giây. Trong lúc đó", "0.25 s at most each time. Until it is", "每次最多 0.25 秒。完成之前，"),
          t("project tạm tìm bằng từ khóa.", "done, the project uses keywords only.", "该项目暂时只用关键词检索。")]),
        (t("Đo từng bước", "Every step is timed", "每一步都计时"),
         [t("Quản trị project thấy thời gian từng bước,", "Project admins see the time of each step,", "项目管理员可以看到每一步的耗时、"),
          t("lượt lùi về từ khóa và lượt lỗi. Số liệu", "fallbacks and failures. The figures hold", "退回关键词检索的次数和失败次数。"),
          t("không chứa câu hỏi hay tên người.", "no question and no name.", "统计中不含问题或人名。")]),
    ])
    c.legend([("focal", t("Nơi chia lượt", "Where turns are shared", "分配名额之处")),
              ("focal-", t("Thứ tự của reranker", "Order of the reranker", "重排序后的顺序")),
              ("flow-dash", t("Thứ tự RRF, kèm cảnh báo", "RRF order, with a warning", "RRF 顺序，附警告")),
              ("store", t("Mã lỗi riêng", "Error of its own", "专门的错误代码"))])
    return c, t("Khi nhiều người hỏi cùng lúc", "When many people ask at once", "多人同时提问时"), t(
        "Hub kiểm quyền, rồi cho mỗi người 2 câu chạy và 6 câu chờ. Câu chờ quá 3 giây hoặc chạy quá 10 giây nhận mã lỗi riêng, khác với không có tài liệu. Hub ước tính trước thời gian xếp hạng lại; câu không kịp được trả theo thứ tự RRF kèm cảnh báo.",
        "The Hub checks access, then lets each person have 2 questions running and 6 waiting. A question that waits over 3 seconds or runs over 10 gets an error of its own, which differs from finding no document. The Hub estimates the reranking time first; a question that would be late is answered in RRF order with a warning.",
        "Hub 先检查权限，然后让每人最多 2 个问题运行、6 个等待。等待超过 3 秒或运行超过 10 秒的问题会得到专门的错误代码，与找不到文档不同。Hub 会先估算重排序的时间；来不及的问题按 RRF 顺序返回，并附警告。")


def recovery():
    c = Canvas(960, 720)
    c.zone(24, 24, 731, 140, t("Máy H · mọi người vẫn làm việc", "Machine H · people go on working", "机器 H · 大家照常工作"))
    c.zone(268, 232, 668, 140, t("Máy thay thế · chưa ai đăng nhập được", "Replacement machine · nobody can sign in yet", "替换机器 · 此时还没有人能登录"))
    n = lambda x, y, name, *subs, kind="solid", h=88: c.node(x, y, 148, h, name, subs, kind)
    n(40, 60, t("Kho trên máy H", "Library on H", "H 上的知识库"), t("Tài liệu, phiên bản,", "Documents, versions,", "文档、版本、"), t("nháp và quyền", "drafts and rights", "草稿与权限"), kind="input")
    n(223, 60, t("1 · Chép", "1 · Copy", "1 · 复制"), t("Một thời điểm, trong", "One moment, while", "同一时刻的内容，"), t("lúc Hub vẫn chạy", "the Hub keeps working", "Hub 照常运行"))
    n(406, 60, t("2 · Kiểm", "2 · Check", "2 · 检查"), t("Từng trang, băm lại", "Every page, and the", "逐页检查，"), t("từng nội dung", "hash of every text", "逐项重新计算哈希"))
    n(589, 60, t("3 · Niêm phong", "3 · Seal", "3 · 封装"), t("Khóa trên H chỉ đóng,", "The key on H closes,", "H 上的密钥只能封，"), t("không mở lại được", "but cannot open", "不能打开"))
    n(772, 60, t("Nơi thứ hai", "A second place", "第二存放处"), t("Bản sao lưu mỗi ngày,", "Backup every day,", "每日一次备份，"), t("quyền vài phút/lần", "rights every few min", "每隔几分钟导出权限"), kind="store")
    n(772, 268, t("4 · Mở và kiểm", "4 · Open, check", "4 · 打开并检查"), t("Bằng khóa khôi phục,", "With the other key,", "使用恢复密钥，"), t("kiểm lại tất cả", "everything once more", "全部重新检查"))
    n(528, 268, t("5 · So quyền", "5 · Compare", "5 · 对照权限"), t("Quyền chỉ hẹp đi,", "Rights only shrink,", "权限只会变少，"), t("không rộng thêm", "never grow", "不会变多"), kind="focal")
    n(284, 268, t("6 · Người duyệt", "6 · Confirm", "6 · 人工确认"), t("Trừ khi ổ đĩa cũ", "A person, unless the", "由人确认，"), t("còn để làm chứng", "old disk vouches", "除非有旧磁盘作证"))
    n(40, 268, t("Hub mở lại", "The Hub opens", "Hub 重新开放"), t("Snapshot có mã mới,", "New snapshot ids,", "快照使用新编号，"), t("ai cũng đăng nhập lại", "everyone signs in", "所有人重新登录"), kind="input")
    n(284, 436, t("Ổ đĩa của H cũ", "H's old disk", "H 的旧磁盘"), t("Quyền cả hai cùng có", "Rights in both hold", "两边都有的权限"), t("dùng được ngay", "at once", "立即有效"), kind="input", h=72)
    n(528, 436, t("File quyền", "Rights file", "权限文件"), t("Quyền cả hai cùng có", "Rights in both wait", "两边都有的权限"), t("phải chờ duyệt", "for a person", "须经人工确认"), kind="store", h=72)
    n(772, 436, t("Không còn gì", "Nothing left", "什么都没有"), t("Mọi quyền chờ duyệt,", "All rights wait, and", "所有权限待确认，"), t("đặt lại mật khẩu", "passwords are reset", "密码须重设"), kind="input", h=72)
    for x in (188, 371, 554, 737):
        c.arrow([(x, 104), (x + 35, 104)])
    c.arrow([(846, 148), (846, 268)])
    c.label(846, 212, t("khi mất máy H", "when H is lost", "H 丢失时"), side="left")
    for x in (772, 528, 284):
        c.arrow([(x, 312), (x - 96, 312)])
    c.label(480, 312, t("chờ duyệt", "held", "待确认"), ground=ZONE)
    c.arrow([(358, 436), (358, 404), (570, 404), (570, 356)], "link")
    c.arrow([(602, 436), (602, 356)], "link")
    c.arrow([(846, 436), (846, 404), (634, 404), (634, 356)], "link")
    c.columns(24, 424, 228, 96, [
        (t("Thu hồi sau bản sao lưu", "Revoked after the backup", "备份之后的撤销"),
         [t("Còn ổ đĩa cũ: vẫn bị chặn hết.", "Old disk: all stay revoked.", "有旧磁盘：全部仍然有效。"),
          t("File quyền: tới lần xuất cuối.", "Rights file: to the last export.", "有权限文件：截至最后一次导出。"),
          t("Không còn gì: Hub không biết.", "Nothing: the Hub cannot know.", "什么都没有：Hub 无从得知。")]),
    ])
    c.columns(24, 548, 912, 104, [
        (t("Hai khóa, hai nơi", "Two keys, two places", "两把密钥，两个地方"),
         [t("Khóa trên H chỉ niêm phong. Khóa mở cất ở", "The key on H can only seal. The one that", "H 上的密钥只能封装。打开用的密钥"),
          t("nơi khác, nên ai lấy được H cũng không", "opens is kept elsewhere, so whoever takes", "存放在别处，因此拿到 H 的人"),
          t("đọc được các bản sao lưu cũ.", "H cannot read the old backups.", "也读不了旧备份。")]),
        (t("Mọi thứ đang mở đều kết thúc", "Everything that was open ends", "所有未结束的都会失效"),
         [t("Phiên, thiết bị, token và job dở hết hiệu", "Sessions, devices, tokens and jobs end.", "会话、设备、令牌和未完成的任务失效。"),
          t("lực. Mọi người đăng nhập lại và ghép lại", "People sign in and pair their machines", "大家重新登录并重新配对机器，"),
          t("máy. Client không dùng lại được bản cũ.", "again. No client can reuse old results.", "客户端无法再使用旧的结果。")]),
        (t("Không làm được qua mạng", "Never over the network", "不能通过网络操作"),
         [t("Chỉ chạy bằng lệnh trên chính máy đó.", "Only commands on the machine itself.", "只能在机器本身上执行命令。"),
          t("Không trang Web hay API nào sao lưu,", "No page and no API can back up, restore", "没有任何网页或 API"),
          t("khôi phục hoặc duyệt quyền.", "or confirm rights.", "可以备份、恢复或确认权限。")]),
    ])
    c.legend([("focal", t("Nơi quyết định quyền", "Decides the rights", "决定权限之处")),
              ("store", t("Cất ngoài máy H", "Kept away from H", "存放在 H 之外")),
              ("link", t("Nguồn đối chiếu quyền, chọn một", "Source of later rights, one of three", "后续权限的来源，三选一"))])
    return c, t("Khi mất máy H", "When machine H is lost", "机器 H 丢失时"), t(
        "Trong lúc mọi người vẫn làm việc, Hub chép kho của một thời điểm, kiểm từng trang và từng nội dung, rồi niêm phong bằng một khóa không mở lại được. Bản sao lưu và file quyền được cất ở nơi thứ hai. Khi mất máy H, máy thay thế mở bản sao lưu bằng khóa khôi phục và so quyền với một trong ba nguồn: ổ đĩa của H cũ, file quyền hoặc không còn gì. Quyền chỉ hẹp đi. Trừ khi còn ổ đĩa cũ, một người phải duyệt trước khi Hub mở lại.",
        "While people go on working, the Hub copies its library as of one moment, checks every page and every text, and seals the copy with a key that cannot open it. The backup and a file of rights are kept at a second place. When machine H is lost, a replacement opens the backup with the restore key and compares rights with one of three sources: H's old disk, the rights file, or nothing. Rights only shrink. Unless the old disk is there, a person confirms them before the Hub opens.",
        "大家照常工作时，Hub 复制同一时刻的知识库，检查每一页和每份内容，并用一把无法打开它的密钥封装。备份和权限文件存放在第二处。机器 H 丢失后，替换机器用恢复密钥打开备份，并与三种来源之一对照权限：H 的旧磁盘、权限文件，或什么都没有。权限只会变少。除非旧磁盘还在，否则须先由人确认，Hub 才重新开放。")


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
    c = Canvas(960, 984)
    c.zone(24, 24, 616, 728, t("Tiến trình Hub trên máy H", "Hub process on machine H", "机器 H 上的 Hub 进程"))
    c.zone(680, 24, 256, 728, t("Client trên máy A và B", "Client on machines A and B", "机器 A 和 B 上的客户端"))
    c.zone(24, 772, 912, 140, t("Dùng chung cho Hub và client", "Shared by Hub and client", "Hub 与客户端共用"))
    n = lambda x, y, name, *subs, kind="solid", w=232, h=72: c.node(x, y, w, h, name, subs, kind)
    n(216, 100, "rag-hub", t("REST, TLS, trang React,", "REST, TLS, React pages,", "REST、TLS、React 页面、"), t("worker, Windows Service", "worker, Windows Service", "worker、Windows 服务"), kind="focal")
    n(40, 100, "rag-models", t("Embedding, reranker", "Embeddings, reranker", "嵌入、重排序"), "ONNX Runtime CPU", w=152)
    n(472, 100, "rag-mcp-http", t("MCP qua HTTPS,", "MCP over HTTPS,", "基于 HTTPS 的 MCP、"), t("kiểm token OAuth", "OAuth token checks", "OAuth 令牌校验"), w=152)
    n(56, 240, "rag-documents", t("Nháp, công bố, lịch sử,", "Drafts, publish, history,", "草稿、发布、历史记录、"), t("hồ sơ, quan hệ, thu hồi", "profiles, rules, withdrawal", "档案、规则关系、撤回"))
    n(376, 240, "rag-search", t("Phạm vi, BM25, vector, RRF,", "Scope, BM25, vectors, RRF,", "范围、BM25、向量、RRF、"), t("nhóm, trích đoạn, cursor", "groups, excerpts, cursor", "成组、摘录、游标"))
    n(56, 392, "rag-auth", t("Tài khoản, vai trò, phiên,", "Accounts, roles, sessions,", "账户、角色、会话、"), t("thiết bị, client OAuth, audit", "devices, OAuth clients, audit", "设备、OAuth 客户端、审计"))
    n(376, 392, "rag-index", t("Chia đoạn, bỏ dấu, khóa tìm,", "Chunks, folding, search keys,", "切分、去除声调、检索键、"), t("đợt lập chỉ mục, dọn dữ liệu", "index runs, clean-up", "索引批次、清理"))
    n(56, 532, "rag-store", "SQLite WAL, FTS5,", t("migration, một writer", "migrations, one writer", "迁移、单写入者"), kind="store")
    n(316, 532, "rag-backup", t("Sao lưu niêm phong, khôi phục", "Sealed backups, and a restore", "封装备份、恢复，"), t("và đối chiếu quyền", "that compares the rights", "并对照权限"), w=240)
    n(696, 60, "rag-desktop", t("Cửa sổ, khay · tùy chọn", "Window, tray · optional", "窗口、托盘 · 可选"), w=196, h=56)
    n(696, 148, "rag-desktop-core", t("Hub tin cậy, nối thư mục", "Trusted Hubs, folders", "受信任的 Hub、文件夹"), w=196, h=56)
    n(696, 236, "rag-sync", t("Xem trước, theo dõi,", "Preview, watch and", "预览、监视并"), t("gửi nháp từ thư mục", "send drafts of a folder", "从文件夹发送草稿"), w=196)
    n(696, 340, "rag-bridge", t("Ghép máy, DPAPI,", "Pairing, DPAPI,", "配对、DPAPI、"), t("client HTTPS", "HTTPS client", "HTTPS 客户端"), w=196)
    n(696, 444, "rag-mcp", t("MCP stdio cho", "MCP stdio for", "MCP stdio，供"), "Claude Code", w=196)
    n(56, 808, "rag-core", t("Đường API, mã lỗi, quy tắc", "API paths, error codes, rules", "API 路径、错误码、规则："), t("về đường dẫn file và khóa", "for file paths and keys", "文件路径与密钥"))
    n(376, 808, "rag-parser", t("Symbol trong TypeScript,", "Symbols of TypeScript and", "TypeScript 与 JavaScript"), t("JavaScript · tree-sitter", "JavaScript · tree-sitter", "符号 · tree-sitter"))
    n(696, 808, "rag-mcp-tools", t("Máy chủ của 3 công cụ,", "Server of the 3 tools,", "3 个工具的服务端、"), t("schema, giới hạn 64 KiB", "schema, 64 KiB limit", "schema、64 KiB 上限"), w=196)
    c.arrow([(216, 136), (192, 136)])
    c.arrow([(448, 136), (472, 136)])
    c.arrow([(292, 172), (292, 206), (172, 206), (172, 240)])
    c.arrow([(372, 172), (372, 206), (492, 206), (492, 240)])
    c.arrow([(136, 312), (136, 392)])
    c.arrow([(528, 312), (528, 392)])
    c.arrow([(236, 312), (236, 340), (444, 340), (444, 392)])
    c.arrow([(412, 312), (412, 362), (200, 362), (200, 392)], hop=340)
    c.arrow([(136, 464), (136, 532)])
    c.arrow([(444, 464), (444, 498), (212, 498), (212, 532)])
    c.arrow([(264, 604), (264, 808)])
    c.arrow([(588, 464), (588, 808)], hop=568)
    c.arrow([(432, 172), (432, 188), (628, 188), (628, 568), (556, 568)])
    c.arrow([(316, 568), (288, 568)])
    c.arrow([(794, 116), (794, 148)])
    c.arrow([(794, 204), (794, 236)])
    c.arrow([(794, 308), (794, 340)])
    c.arrow([(794, 444), (794, 412)])
    c.arrow([(892, 480), (908, 480), (908, 844), (892, 844)])
    c.arrow([(892, 272), (924, 272), (924, 896), (172, 896), (172, 880)])
    c.arrow([(492, 896), (492, 880)])
    c.arrow([(624, 136), (652, 136), (652, 844), (696, 844)])
    c.arrow([(696, 376), (668, 376), (668, 72), (400, 72), (400, 100)], "link")
    c.label(544, 72, "HTTPS · REST", True, ground=ZONE)
    for y, s in ((628, t("Còn gọi thẳng, không vẽ:", "Also direct, not drawn:", "另有直接依赖（未画出）：")),
                 (643, "rag-hub → rag-auth, rag-index, rag-store,"), (658, "rag-core, rag-mcp-tools"),
                 (674, "rag-backup → rag-auth, rag-documents,"), (689, "rag-core"),
                 (705, "rag-documents → rag-store, rag-core"), (720, "rag-search → rag-store"),
                 (736, "rag-models → rag-index, rag-store")):
        c.nodes.append(c.text(316, y, s, 10, anchor="start"))
    for y, s in ((540, t("Còn gọi thẳng, không vẽ:", "Also direct, not drawn:", "另有直接依赖（未画出）：")),
                 (556, "rag-desktop → rag-sync, rag-bridge"), (572, "rag-desktop-core → rag-bridge")):
        c.nodes.append(c.text(696, y, s, 10, anchor="start"))
    for y, s in ((604, t("Không DB, không model.", "No database, no model.", "无数据库、无模型。")),
                 (622, t("Không link tới code Hub.", "No link to Hub code.", "不链接 Hub 代码。"))):
        c.nodes.append(c.text(696, y, s, anchor="start"))
    c.legend([("flow", t("Phụ thuộc khi biên dịch", "Compile-time dependency", "编译期依赖")),
              ("link", t("Gọi qua mạng", "Network call", "网络调用")), ("store", t("Nơi mở cơ sở dữ liệu", "Opens the database", "打开数据库之处"))])
    return c, t("Các crate Rust", "Rust crates", "Rust crate 结构"), t(
        "Hub gồm rag-hub, mcp-http, models, documents, search, auth, index, backup và store. Client gồm rag-mcp, rag-bridge và ứng dụng tùy chọn (rag-desktop, rag-desktop-core, rag-sync), chỉ nối với Hub qua HTTPS. Hai bên dùng chung rag-core, rag-parser và rag-mcp-tools, máy chủ của ba công cụ.",
        "The Hub is made of rag-hub, mcp-http, models, documents, search, auth, index, backup and store. The client is rag-mcp, rag-bridge and the optional app (rag-desktop, rag-desktop-core, rag-sync), joined to the Hub only by HTTPS. Both sides share rag-core, rag-parser and rag-mcp-tools, the server of the three tools.",
        "Hub 由 rag-hub、mcp-http、models、documents、search、auth、index、backup 和 store 组成。客户端为 rag-mcp、rag-bridge 和可选应用（rag-desktop、rag-desktop-core、rag-sync），仅通过 HTTPS 连接 Hub。双方共用 rag-core、rag-parser 和 rag-mcp-tools，即三个工具的服务端。")


def data():
    c = Canvas(960, 597)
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
    c.columns(24, 392, 912, 133, [
        (t("Người và quyền", "People and access", "人员与权限"),
         ["users · groups", "group_members", "memberships · grants", "sessions · audit", "held_accounts · held_memberships"]),
        (t("Kết nối AI", "AI connections", "AI 连接"),
         ["pairings · bindings", "oauth_identities", "tokens", t("chỉ lưu hash của token", "only token hashes are kept", "仅保存令牌哈希")]),
        (t("Quy trình và quy định", "Process and rules", "流程与规则"),
         ["drafts", "jobs · outbox · index_runs", "profiles · profile_links", "rule_versions · rule_requires", "library · restores"]),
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


DIAGRAMS = {"system": system, "ask": ask, "publish": publish, "rules": rules, "sync": sync, "retrieval": retrieval,
            "load": load, "recovery": recovery,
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
