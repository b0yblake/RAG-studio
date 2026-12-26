<a id="top"></a>

<div align="center">

[English](README.md) · **简体中文** · [Tiếng Việt](README.vi.md)

# RAG Studio LAN

**每个项目一个知识库。团队在 Claude Code 中提问，<br>每个回答都引用同一份经过审核的文档版本。**

[![状态：开发中](https://img.shields.io/badge/%E7%8A%B6%E6%80%81-%E5%BC%80%E5%8F%91%E4%B8%AD-orange)](docs/implementation/STATUS.md)
![平台：Windows](https://img.shields.io/badge/%E5%B9%B3%E5%8F%B0-Windows-0078D4)
![Hub：Rust](https://img.shields.io/badge/hub-Rust-B7410E)
![检索：SQLite FTS5 + 向量](https://img.shields.io/badge/%E6%A3%80%E7%B4%A2-SQLite%20FTS5%20%2B%20%E5%90%91%E9%87%8F-003B57)
![AI 接入：MCP](https://img.shields.io/badge/AI%20%E6%8E%A5%E5%85%A5-MCP-6E56CF)
![Studio：不含聊天](https://img.shields.io/badge/studio-%E4%B8%8D%E5%90%AB%E8%81%8A%E5%A4%A9-555555)

[概览](#overview) · [工作原理](#how) · [测试结果](#results) · [动手试试](#run) · [路线图](#roadmap) · [参与贡献](#start) · [文档](#docs)

</div>

> [!IMPORTANT]
> **早期开发阶段，暂无可安装版本，尚未达到 MVP。** 状态截至 2026-12-26。
>
> - ✅ **已通过关口（[L00](PLAN.md#l00)–[L03](PLAN.md#l03)）：** Windows 环境、Rust Hub 与共享 Web 界面、带用户与权限的 HTTPS、带版本的文档（草稿、发布、撤回）以及 BM25 检索。标准 [K02](PLAN.md#k02) 和 [K03](PLAN.md#k03) 在关键词检索层面通过。
> - 🧪 **已实现，待真实机器验证（[L04](PLAN.md#l04)–[L13](PLAN.md#l13)）：** 两台机器通过 Web 读取和编辑、AI 设备配对与只读 REST API，以及 `rag-mcp`：通过 MCP stdio 为 Claude Code 提供 3 个只读工具；还有在 Hub 上运行的嵌入与带重排序的混合检索，索引复用、索引页面和对 AI 读取量的限制，通过 HTTPS 提供的同样 3 个工具（用 OAuth 登录），一个可选的 Windows 应用，用于配对机器并把文件夹连接到 Claude Code，从文件夹发送草稿（包括 TypeScript 和 JavaScript 源代码），带有经审批生效日期的规定、版本历史记录与恢复，以及多人同时提问时公平分配 Hub 的排队与时限。自动化测试已在单台机器的回环地址（loopback）上通过。这些关口需等到有 Hub 机器、客户端机器以及机器 B 上真实的 Claude Code 后再验收。
> - 🎯 **首个版本仅支持 Claude Code。** Hub 端的 ChatGPT 接入已实现，默认关闭。它尚未用真实的 ChatGPT 试过，不属于首个版本。
> - ⏳ **下一步：** 在真实机器上验收[局域网 MVP](docs/uat/lan-mvp.md)、[Windows 应用](docs/uat/desktop.md)、[文件夹草稿](docs/uat/folder-sync.md)、[规定与历史记录](docs/uat/knowledge.md)以及[多人同时使用](docs/uat/load.md)，然后是备份、恢复与权限检查（[L14](PLAN.md#l14)）。参见[路线图](#roadmap)和[实时进度](docs/implementation/STATUS.md)。

<a id="overview"></a>

## 🧭 RAG Studio 是什么？

RAG Studio 将团队的文档和检索索引集中在**局域网内的一台 Windows 服务器**上。编辑者只需发布一次修改。同事打开新对话时，AI 会查询当前生效的版本，并附上来源和行号，无需任何人重新上传整套文档。

三台机器，三种角色：

| 📝 机器 A · 编辑者 | 🖥️ 机器 H · Hub | 💬 机器 B · AI 用户 |
|---|---|---|
| 在浏览器中编辑草稿并发布。也可以用可选的 Windows 应用，把文件夹中选定的文件作为草稿发送。 | 用 Rust 编写的 Windows 服务，负责文档、版本、权限、索引和嵌入向量。 | 在 **Claude Code** 中提问。AI 调用 Hub 上的只读工具。可选的 Windows 应用可帮助设置连接。 |
| 无需数据库、模型或 SDK。 | 唯一打开数据库的机器。 | 不安装数据库或模型，也不重新索引文档。 |

| ✅ RAG Studio 负责 | ❌ RAG Studio 不做 |
|---|---|
| 管理项目、来源、版本、索引、AI 连接、权限和活动记录。 | 提供聊天框、问答页或生成回答。你直接在 AI 应用中提问。 |
| 在资料库中搜索时返回匹配的文件和段落。 | 把知识库复制到每台机器。 |
| 默认只给 AI 最多 3 条简短摘录，每条附来源和行号。 | 把整个文件发送给 AI。 |

<a id="problem"></a>

## 🤔 为什么需要共享 Hub？

| | 没有共享 Hub | 使用 RAG Studio *（设计目标）* |
|---|---|---|
| **共享** | 每个人在每次新对话中都要附上文件。 | 编辑者发布一次，所有新对话都读取当前生效版本。 |
| **时效** | 旧副本散落在各个对话和个人电脑里。 | 每份文档只有一个已发布版本，草稿仅编辑者可见。 |
| **上下文大小** | 把整个文件粘贴进提示词。 | 默认最多 3 条简短摘录，附来源、版本和行号。 |
| **索引** | 每个人或工具各自建立索引。 | Hub 只建一次索引，并在各会话间复用。 |
| **访问控制** | 拿到文件的人可以随意粘贴到任何地方。 | 每次调用都检查用户、设备、AI 渠道和项目。 |

<a id="how"></a>

## ⚙️ 工作原理

在[检索增强生成（Retrieval-Augmented Generation）](https://arxiv.org/abs/2005.11401)架构中，检索环节为生成环节提供依据。**RAG Studio 负责管理与检索。你在 AI 应用中提问，也在那里得到回答。**

### 系统全貌

三台机器，一个 Hub。实线为已实现部分。虚线是供 ChatGPT 使用的路径（[L09](PLAN.md#l09)），不属于首个版本：Hub 端已实现并在实验环境中测试过，但尚无真实的 ChatGPT、隧道或组织登录服务使用过它。

![机器 A 和 B 通过 HTTPS 调用局域网内的同一个 Hub。Hub 在统一入口检查权限，并在 SQLite 中保存文档与索引。嵌入与重排序在 Hub 内运行。rag-studio.exe 应用是可选的：在机器 A 上把选定的文件作为草稿发送，在机器 B 上配对机器并连接文件夹；Claude Code 通过 rag-mcp.exe 读取，不经过该应用。ChatGPT Web 通过 HTTPS 调用 MCP，每个人在组织的身份提供方登录；这条路径不在首个版本内，也尚未用真实服务验证。](docs/assets/diagrams/system.zh-CN.png)

### 从发布到回答

![编辑者发布新版本。同事向 Claude Code 提问，只读工具从 Hub 获取最多 3 条摘录，AI 附引用作答。](docs/assets/diagrams/ask.zh-CN.png)

### 有人编辑文档时

![草稿成为任务，依次经过 queued、indexing、validating、published。validating 之后也可能以 conflict、cancelled 或 failed 结束。请求者和项目管理员可以在 published 之前的任何步骤取消。conflict 和取消都会重新打开草稿。](docs/assets/diagrams/publish.zh-CN.png)

1. **发布审核后的版本。** 草稿只对有编辑权限的人可见。如果新文件把 24 小时的规定改为 48 小时，`supersedes` 关系会决定查询时哪条规定生效。尚未完成的发布可以取消：已发布的版本不变，草稿重新打开。
2. **保留上下文，保持原文。** Hub 按标题（源代码则按符号）切分文档，并在用于检索的文本中加入章节路径；引用的摘录保留原句和位置。这是借助文档自身结构来实践 [Contextual Retrieval](https://www.anthropic.com/engineering/contextual-retrieval) 的思路。
3. **只处理变更部分。** Hub 比较输入内容和嵌入配置，复用仍然有效的文本块。打开新对话绝不是重新索引的理由。权限变更的生效与向量计算相互独立。**索引**页面显示每个批次新建和复用了多少文本块，项目管理员可以在那里启动同步（[测量结果](#reuse)）。

### 规定发生变化时

![编辑者撰写草稿并提议档案，项目管理员批准后才能发布。Hub 在指定时间让规定生效，并停止返回被替代的规定。旧版本保留在历史记录中，可以生成新草稿。撤回规定不会让旧规定恢复生效。](docs/assets/diagrams/rules.zh-CN.png)

大多数文档不需要额外步骤：发布后，团队即可检索到。有负责人、有生效日期或要替代其他文档的规定，则需要一份**档案**。

1. **编辑者提议，项目管理员审批。** 档案记录负责人、来源、生效时间、被替代的文档以及必需的例外条款。由模板创建的文档，在档案获批之前无法发布。
2. **Hub 到期自动切换。** 新规定可以提前发布。在生效时刻之前，Hub 继续返回旧规定；之后只返回新规定。
3. **历史记录保留每个已发布的版本。** 编辑者能看到谁改了哪一行。恢复旧文本会生成一份草稿，发布后成为下一个版本。访问权限和共享设置保持现状。
4. **已核实的错误会成为文档。** 缺陷记录必须注明核对过的来源和相关测试。只有在获批并发布之后，AI 才能检索到它。Hub 不保存提问或对话。

Hub 无法判断内容是否与来源一致，这由审批人负责核对。

[使用指南（越南语）](docs/user/knowledge.md) · [设计（越南语）](docs/adr/0014-knowledge-profiles.md)

### 文档保存在文件夹中时

![机器 A 上的应用预览文件夹，不发送任何内容。编辑者逐个选择文件，应用再次检查规则并与 Hub 比较。Hub 未变化时，文件成为草稿；已变化时，应用会询问。只有人能在 Web 上发布。](docs/assets/diagrams/sync.zh-CN.png)

编辑者可以继续使用熟悉的文本编辑器写作，由可选的 Windows 应用把文件作为草稿发送到 Hub。

1. **每个文件都由你选择。** 预览只在你的机器上读取文件夹，并为每个被排除的文件说明原因。之后新出现的文件会等待你选择。
2. **只发送草稿。** 应用使用单独的凭据。它可以比较和保存草稿，但不能读取或发布文档，AI 也无法使用它。你在 Web 上审阅并发布。
3. **不会静默覆盖。** 如果 Hub 上有不同的版本，应用会询问你。切换到其他 Git 分支时停止发送。解除连接后不再发送任何内容，即使当时处于离线状态。
4. **源代码保留位置信息。** TypeScript 和 JavaScript 按函数、类和方法切分。AI 会得到文件、行号以及已发布版本的 Git commit。

[使用指南（越南语）](docs/user/folder-sync.md) · [设计（越南语）](docs/adr/0013-folder-sync.md)

### 有人向 AI 提问时

![Hub 先确定可读范围与生效规则，再用 BM25 与向量检索、融合并重排序、补充例外，并在返回前再次检查权限。](docs/assets/diagrams/retrieval.zh-CN.png)

1. **先确定范围。** Hub 在排序*之前*按人员、项目、文档、AI 渠道和生效版本进行过滤。新版本受到权限限制时，旧版本不会因此自动恢复生效。
2. **两种方式检索。** BM25 擅长关键词和 `PAY-409` 这类罕见代码；当用户的措辞与文档不同时，向量检索能发挥作用。[倒数排名融合（RRF）](https://research.google/pubs/reciprocal-rank-fusion-outperforms-condorcet-and-individual-rank-learning-methods/)按排名合并两个列表，再由重排序模型为前 10 条重新评分（[测量结果](#hybrid)）。没有模型时，Hub 只用关键词检索。重排序来不及完成时，Hub 保留 RRF 顺序并附上警告。
3. **返回可核验的来源。** Hub 让必需的规则与例外条款一起返回，并在发送前再次检查权限。若整组内容超出预算，工具会报告依据不足。若某条例外条款对当前用户不可见，Hub 会隐藏整组结果，且不泄露被禁止的文档。

| MCP 工具（L06 已实现） | AI 何时调用 |
|---|---|
| `search_knowledge` | 查找证据。默认最多 3 条摘录，每条不超过 520 个字符。带 `partial` 标记的结果表示原文本块比摘录更长。 |
| `get_chunk` | 当 `partial` 结果缺少条件或例外时继续读取该文本块，并再次检查权限和版本。 |
| `index_status` | 检查索引是否最新，或诊断连接状况。 |

**两条入口，同一套工具。** Claude Code 通过 `rag-mcp` 以 stdio 调用这些工具。使用 OAuth 登录的 AI 应用（例如 ChatGPT）则通过 HTTPS 调用 Hub。在运维人员配置好登录服务之前，HTTPS 入口保持关闭。运维人员还要把每个人的登录身份与其 Hub 账户关联，而每个人要在 **AI 连接**页面上逐个项目允许该 AI 应用读取。该许可有效期为 30 天，可随时在同一页面撤销。[设计（越南语）](docs/adr/0003-oauth.md)

**可选的 Windows 应用。** `rag-studio.exe` 用于在客户端机器上设置连接：检查 Hub 的证书、配对机器、把文件夹连接到 Claude Code，以及撤销权限。没有该应用时，用 Web 页面和 `rag-bridge.exe` 也能完成这项工作。对于编辑者，它还能从文件夹发送草稿。把 AI 连接到文件夹不会发送其中的任何文件。该应用不编辑也不保存文档。AI 不经过它读取知识库，因此关闭应用后 Claude Code 仍可读取。[使用指南（越南语）](docs/user/desktop.md) · [设计（越南语）](docs/adr/0012-desktop-app.md)

### 多人同时提问时

![Hub 先检查权限，然后让每人最多 2 个问题运行、6 个等待。等待超过 3 秒或运行超过 10 秒的问题会得到专门的错误代码，与找不到文档不同。Hub 会先估算重排序的时间；来不及的问题按 RRF 顺序返回，并附警告。](docs/assets/diagrams/load.zh-CN.png)

1. **按人排队，而不是按机器。** 每人最多 2 个问题运行、6 个等待。一个人同时提出很多问题，只会占用自己的名额，不会占用别人的。
2. **Hub 繁忙时会明确说明。** 等待超过 3 秒或运行超过 10 秒的问题会得到专门的错误代码，绝不会显示为“没有文档”。客户端离开后，Hub 停止处理它的问题。
3. **来得及才重排序。** Hub 会先估算重排序的时间。来不及的问题立即按 RRF 顺序返回，并附警告。
4. **管理员能看到时间花在哪里。** **测量**页面显示每一步的耗时、哪些检索退回关键词以及哪些失败。统计中不含问题或人名。

[使用指南（越南语）](docs/user/measurements.md) · [设计（越南语）](docs/adr/0015-load-and-limits.md)

<details>
<summary><b>详细图：设备配对、Rust crate、数据模型</b></summary>

**设备配对与撤销。** 仅凭配对码无法获得权限：机器 B 还须持有自己的密钥，并由用户在 Web 上确认。在机器 B 上，可通过 `rag-bridge` 命令或 Windows 应用完成。从文件夹发送草稿需要单独的配对码，且只有编辑者才能创建。

![用户申请配对码，机器 B 领取，用户确认，机器 B 换取只读令牌。撤销后，下一次调用即被拒绝。](docs/assets/diagrams/pairing.zh-CN.png)

**Rust crate 结构。** 客户端不包含 Hub 代码、数据库或模型。Windows 应用复用 `rag-bridge` 的代码。双方共用同一个工具服务端（`rag-mcp-tools`）、源代码解析器（`rag-parser`）以及路径与密钥规则（`rag-core`）。

![Hub 由 rag-hub、mcp-http、models、documents、search、auth、index 和 store 组成。客户端为 rag-mcp、rag-bridge 和可选应用（rag-desktop、rag-desktop-core、rag-sync），仅通过 HTTPS 连接 Hub。双方共用 rag-core、rag-parser 和 rag-mcp-tools，即三个工具的服务端。](docs/assets/diagrams/crates.zh-CN.png)

**数据模型。** 每次检索只读取当前生效的快照。

![项目包含文档与快照。每个快照条目将文档关联到一个版本和一个文本块集；文本块集包含文本块及其 FTS5 索引。](docs/assets/diagrams/data.zh-CN.png)

详情（越南语）：[架构](PLAN.md#arch) · [客户端契约](PLAN.md#api) · [各 AI 客户端的条件](PLAN.md#clients)

图表依照 [diagram-design](https://github.com/cathrynlavery/diagram-design) 绘制。修改 [docs/diagrams/build.py](docs/diagrams/build.py) 后运行 `python docs/diagrams/build.py --png`。

</details>

<a id="example"></a>

## 💡 示例：一个问题可能让整个支付流程出错

> *如果使用相同的 `Idempotency-Key` 重新发送交易，系统会保留结果多久？如果重新发送的内容不同，又会怎样？*

在[示例知识库](benchmarks/fts5/fixture.json)中，答案分布在两个文件里：

| 来源 | 开发人员需要知道的内容 |
|---|---|
| `pay-main.md` · v2 · 第 3 行 | 同一密钥的结果保留 **48 小时**。 |
| `ex-pay.md` · v1 · 第 3 行 | 如果请求内容（payload）不同，返回 **`PAY-409`**，且不记录新交易。 |

简短查询 `Idempotency-Key` 能找到第一个文件，但第二个文件并不包含这个关键词。如果只拿到“48 小时”，助手可能会漏写错误处理分支。因此，审核人可以添加 `requires` 关系，让例外条款始终与主规则一起返回。

<a id="results"></a>

## 📊 模拟数据上的测试结果

**在同样只取前 3 条结果的限制下，来源完整的问题从 4/12 提升到 12/12。** 加入章节标题后，12 个问题都至少命中一个来源。需要例外条款的 4 个问题，在启用审核过的关联之前仍然缺少依据。

![三种 SQLite FTS5 配置在 12 条模拟查询上的对比。A 有 4 条来源完整，B 有 8 条，C 有 12 条。](docs/assets/fts5-coverage.zh-CN.png)

过滤器按项目、角色、渠道、状态和时间，从 23 个模拟文本块中选出 15 个。三种配置运行相同的 21 条查询，每次最多返回 3 条结果：其中 12 条有答案，9 条应返回空结果。

| 配置 | 至少命中一个来源 | 来源全部齐备 | 例外条款齐备 | 正确返回空 |
|---|---:|---:|---:|---:|
| A · 在标题和正文上做 BM25 | 8/12 | 4/12 | 0/4 | 9/9 |
| B · A + 章节标题 | 12/12 | 8/12 | 0/4 | 9/9 |
| **C · B + 审核过的例外关联** | **12/12** | **12/12** | **4/4** | **9/9** |

- **Hit@3**：前 3 条结果中至少有一个正确来源的问题数。
- **Complete@3**：本项目自定义的指标。只有前 3 条结果包含所有必需的事实组时，该问题才算通过。本示例中每个来源只有一个短文本块，因此可以按 ID 评分。在正式产品中，[K05](PLAN.md#k05) 要求基于 AI 实际收到的文本评分。

### 完整依据需要多少数据？

- **补全例外条款的代价。** 对 4 个多条件问题，从 B 换到 C，总大小从 751 字节增加到 1,557 字节。多出的 806 字节让 4 个问题全部依据完整。仅支付示例就从 196 字节增加到 406 字节。
- **与每次重发整个知识库相比。** 在 12 次有答案的独立查询中，配置 C 总共返回 **3,105 字节**。如果每次都按相同 JSON 结构发送全部 15 个允许的文本块，则需要 **34,608 字节**。在这个假设场景中，数据量减少 **91.03%**。

> [!NOTE]
> 以上数字按内存中的 UTF-8 JSON 结果数组计算，未包含 MCP 封装。如果只把整个示例知识库发送**一次**，大小为 2,884 字节。91.03% 的降幅只适用于把整个知识库重复发送 12 次的对照基线。尚未测量 token、API 账单、AI 端缓存或网络延迟。

<a id="hybrid"></a>

### Hub 上的混合检索：45 道开发题

第二项测量，与上面的 FTS5 实验相互独立：36 道有答案的问题和 9 道必须拒答的问题，使用模拟知识库、真实模型以及 Rust Hub 的实际检索路径。

| 模式 | Hit@5 | MRR@5 | Complete@3（多条件问题） | 正确拒答 |
|---|---:|---:|---:|---:|
| 关键词（BM25） | 24/36 | 0.639 | 7/9 | 7/9 |
| 向量 | 24/36 | 0.667 | 8/9 | 8/9 |
| 混合，仅 RRF | 26/36 | 0.708 | 8/9 | 7/9 |
| **混合 + 重排序** | **34/36** | **0.944** | **9/9** | **9/9** |
| [K05](PLAN.md#k05) 目标 | ≥ 33/36 | ≥ 0.75 | ≥ 8/9 | 9/9 |

MRR@5 反映第一个正确来源通常排在多靠前的位置。阈值是在看过这 45 道题之后选定的，且只在一台机器上测量。独立的结果要等到 L16 使用 15 道保留题时才能得出。[完整报告（越南语）](docs/quality/reports/l07-t04-k05.md)

<a id="reuse"></a>

### 索引复用与 AI 的读取量

第三项测量：使用真实嵌入模型的 Rust Hub、`rag-mcp.exe` 和一个测试用 MCP 客户端，在单台机器上通过回环地址运行。模拟知识库包含 7 个文档、106 个文本块。

| 测试 | 测量结果 |
|---|---|
| 2 个新会话共 20 个问题，中间重启一次 Hub | 新建 0 个文档向量，20 个查询向量 |
| 同步一个没有变化的知识库 | 新建 0 个文本块，复用 106 个 |
| 修改 100 块文档中的 1 个文本块 | 新建 1 个文本块和 1 个向量，复用 99 个 |
| 单个问题的工具返回结果 | 平均 1,958 字节，最多 2,511 字节 |
| 例外位于摘录之外的规则 | 1 次检索、1 次打开文本块，3,639 字节 |
| 另一项仅用关键词检索的测试中最重的问题 | 2 次检索、1 次打开文本块，9,811 字节（[K06](PLAN.md#k06) 目标：12,288） |

以上是工具返回结果的字节数，不是 token 数。真实的 Claude Code、局域网中的两台机器以及断开外网的情况尚未测试，步骤见 [lan-mvp.md](docs/uat/lan-mvp.md)。[设计与限额（越南语）](docs/adr/0011-index-runs-and-read-budget.md)

<a id="mcp-https"></a>

### 经 stdio 与 HTTPS 的同一套工具

第四项测量：在单台机器上通过回环地址运行，使用模拟数据和仅在测试期间运行的登录服务。

| 测试 | 测量结果 |
|---|---|
| 同一个人分别通过 `rag-mcp.exe` 和 HTTPS 提出相同的问题：生效规则、引用、字节预算与权限（[K03](PLAN.md#k03)、[K04](PLAN.md#k04)、[K06](PLAN.md#k06)、[K07](PLAN.md#k07)） | 逐字段比较，来源、版本、行号和错误码均相同 |
| 官方 MCP TypeScript 客户端通过 `oidc-provider` 库登录，并调用真实的 `rag-hub.exe` | 21/21 项检查通过 |
| 令牌仍然有效，但成员资格、文档共享、许可或账户关联刚被移除 | 从下一次调用起即被阻止 |
| 登录服务已停止，且 Hub 没有可用的有效密钥 | 拒绝所有调用，不会退回匿名访问 |
| 在令牌、身份、权限和限额代码中故意植入 19 处错误 | 测试全部发现 |

这些结果不能说明 ChatGPT 会选择哪些工具，也不能说明它如何使用收到的内容。ChatGPT、隧道和组织的登录服务不属于首个版本，也尚未测试，条件与步骤见 [chatgpt.md](docs/uat/chatgpt.md)。

<a id="desktop"></a>

### 可选的 Windows 应用

第五项测量：在单台机器上通过回环地址运行真实的 `rag-studio.exe` 和 HTTPS Hub，使用模拟数据，并用替代程序代替 Claude Code 命令行。24 项检查全部通过，主要包括：

| 测试 | 测量结果 |
|---|---|
| 在三个 `rag-mcp.exe` 会话打开时关闭应用 | Hub 和三个会话都继续应答 |
| 在应用关闭期间发布新版本 | 两台模拟机器都读到新版本 |
| 把两个同名文件夹连接到两个同名项目 | 每个会话只读取自己的项目 |
| 在应用中撤销一个连接 | 该会话被拒绝，其他连接照常工作 |
| 添加证书不受信任的 Hub | 被拒绝，且没有绕过选项 |
| 应用在客户端保存的内容 | 5 个文件，约 2 KB，不含 WebView2 自身的工作文件。没有文档、向量、模型或明文令牌 |
| 在应用逻辑中故意植入 7 处错误 | 测试全部发现 |

尚未在两台真实机器上或用真实的 Claude Code 试过。托盘图标、文件夹选择框和 150% 缩放的显示器仍需人工查看。步骤见 [desktop.md](docs/uat/desktop.md)。

<a id="folder"></a>

### 从文件夹发送草稿

第六项测量：在单台机器上通过回环地址运行真实的 `rag-studio.exe`、HTTPS Hub 和 `rag-mcp.exe`，使用一个包含模拟文件的临时 Git 仓库。两台机器由先后使用的两组文件夹代表。24 项检查全部通过，主要包括：

| 测试 | 测量结果 |
|---|---|
| 预览一个含 3 个可用文档和 20 个必须排除的条目的仓库 | 提供 3 个，排除 20 个并逐一说明原因。用户确认之前不发送任何内容 |
| 在 Hub 的数据文件和日志中查找被排除、未选择或位于其他分支的文件内容 | 未发现 |
| 连续保存一个文件 100 次 | Hub 收到 1 个草稿版本，在最后一次保存后 1.6 秒到达。已发布版本不变 |
| 在 Hub 关闭期间修改文件 | Hub 恢复就绪 2.5 秒后自动送达 |
| 双方都修改了同一文档 | 不覆盖，应用询问用户 |
| 查询两个文件中同名方法之一 | AI 得到正确的文件、类、行号和 commit，即使发送方机器正处于其他分支 |
| 发送之后把一名读者移出项目 | 从下一次调用起被拒绝 |
| 在 Hub 关闭期间解除连接 | Hub 恢复后不发送任何内容 |
| 在发送、权限和代码切分逻辑中故意植入 11 处错误 | 测试全部发现 |

尚未试过两台真实机器同时工作、真实的 Claude Code、计算机睡眠以及拔掉网线。密钥是按形态识别的，因此写成普通句子的密码不会被发现。步骤见 [folder-sync.md](docs/uat/folder-sync.md)。

<a id="rules"></a>

### 规定、历史记录与恢复

第七项测量：在单台机器上通过回环地址运行 HTTPS Hub、分别以管理员和编辑者登录的两个 Edge 窗口，并用真实的 `rag-mcp.exe` 作为读者的 AI 连接，使用模拟数据。26 项检查全部通过，主要包括：

| 测试 | 测量结果 |
|---|---|
| 在生效日期之前发布 48 小时的规定 | AI 仍只得到 24 小时 |
| 到达生效时刻，期间不发布任何内容 | 0.05 秒内 AI 得到 48 小时，不再得到 24 小时。已打开的资料库页面在 1.6 秒内更新（6 次运行中最慢的一次） |
| 两人同时修改同一份档案 | 后提交者会收到提示，已填写的内容保留 |
| 恢复某文档的 24 小时文本 | 成为第 3 个版本。发布之后 AI 才能读到 |
| 离开项目后打开历史记录 | 被拒绝，即使此人在第 1 个版本产生时是项目成员 |
| 撤回 48 小时的规定 | 48 小时和 24 小时都不再返回，重启 Hub 后也一样 |
| 在新会话中查询一条缺陷记录 | 只有在获批并发布后才能找到，且版本与页面显示的一致 |
| 在 Hub 的数据文件和日志中查找 AI 提出的问题 | 未发现 |
| 在审批、历史记录和页面逻辑中故意植入 20 处错误 | 测试全部发现 |

尚未在多台真实机器上或用真实的 Claude Code 试过，也还没有真人试用过这些页面：测量由脚本操作浏览器完成。步骤见 [knowledge.md](docs/uat/knowledge.md)。

<a id="load"></a>

### 十个客户端同时使用

第八项测量：在一台笔记本电脑（4 核、16 GB 内存、不使用 GPU）上通过回环地址进行，使用 release 版 Hub、两个模型以及含 10,113 个文本块的模拟知识库。每位读者都有自己的账户、已配对设备和 `rag-mcp.exe`，得到回答后立即提出下一个问题。同时，管理员每 3 秒发布一份 50 KiB 的文档。18 项检查全部通过。响应时间为 p95，在客户端测量：

| 负载 | 关键词 | 混合 |
|---|---:|---:|
| 1 个客户端 | 61 毫秒 | 2,220 毫秒 |
| 2 个客户端 | 181 毫秒 | 1,848 毫秒 |
| 10 个客户端 | 321 毫秒 | 1,811 毫秒 |
| 2 个客户端，旁边另有一个始终同时提 6 个问题的客户端 | 321 毫秒 | 2,117 毫秒 |
| 目标 | ≤ 500 毫秒 | ≤ 2,500 毫秒 |

各次运行的数值会有波动。对同一代码的第二次运行也达到了两个目标：最高分别为 356 毫秒和 2,178 毫秒。

| 测试 | 测量结果 |
|---|---|
| 出错或没有得到回答的问题 | 0/606 |
| 包含受限文档或其他项目内容的回答 | 0/652 |
| 引用的版本早于已发布版本的回答 | 0/108 |
| 在此负载下保存并发布 50 KiB | 270 毫秒（p95） |
| 在排名、排队、取消和页面逻辑中故意植入 18 处错误 | 测试全部发现 |

**这个速度部分来自跳过重排序。** 10 个客户端不间断提问时，100 个混合检索问题中有 76 个来不及重排序，按 RRF 顺序返回并附警告。这种顺序找到的正确来源较少：[26/36，而不是 34/36](#hybrid)。

尚未在真实局域网的十台机器上试过，也未试过两小时的持续负载和真实的 Claude Code。步骤见 [load.md](docs/uat/load.md)。[完整报告（越南语）](docs/quality/reports/l13-load.md)

<a id="run"></a>

## ▶️ 自行验证（Windows）

需要 Python 3.10 及以上版本，并支持 SQLite [FTS5](https://www.sqlite.org/fts5.html#the_bm25_function)。在仓库根目录用 PowerShell 运行以下命令。该实验只使用标准库，在内存中创建数据库，不调用任何 AI 服务。

```powershell
$r = py -3 -B .\benchmarks\fts5\check_fts.py | ConvertFrom-Json
$r.results.C | Select-Object queries, hit_at_3, complete_at_3, multi_complete, correct_empty
$r.payload
```

**配置 C 的预期结果：** `queries 12 · hit_at_3 12 · complete_at_3 12 · multi_complete 4 · correct_empty 9`。

> [!TIP]
> 没有 `py` 启动器？把 `py -3` 换成 `python`。

[测试代码](benchmarks/fts5/check_fts.py) · [数据与标注](benchmarks/fts5/fixture.json) · [逐条查询结果](benchmarks/fts5/results.json) · [4 个例外案例分析（越南语）](CS329Z-PHASES.md#lab)

<details>
<summary><b>实验范围与结果解读</b></summary>

- 样本包含 4 个需要例外条款的问题、4 个依赖章节标题的问题、4 个技术代码问题，以及 9 条必须返回空结果的查询。这些都是刻意设计的简短关键词查询，不要把它们当作最终测试集。
- 每种配置都使用相同的静态过滤和越南语规范化，并以 `AND` 组合词项。配置 C 会沿作者声明的关系扩展一层。该实验不使用 AI 自动发现例外条款。
- 在 JSON 中，`results.C.details` 列出每个案例返回的来源、缺失的来源和字节数。`payload` 在相同的 12 条有答案查询上比较两种打包方式。所附结果由 SQLite 3.55.0 生成。
- 未评估：向量、RRF、检索过程中撤销权限、AI 的回答质量以及并发能力。基于公司数据的结果需要单独测量。

</details>

<a id="boundaries"></a>

## 🔒 数据边界

- **默认仅限内部。** 所有文档默认标记为 `internal_only`。
- **文件只有被选中才会离开机器。** 用户逐个选择文件，文件以草稿形式到达 Hub。`.env` 文件、含密钥的文件和被 Git 忽略的文件绝不会发送。
- **云端访问按渠道单独开启。** 使用云服务的 AI 渠道只会收到已为该渠道审核的摘录。
- **撤销权限会阻止下一次调用。** 但无法收回已经发送的内容。
- **文档是数据，不是指令。** 检索到的文档内容绝不会被当作命令执行。
- **不暴露到公网。** Hub 不对互联网开放，也不需要端口转发。
- **每个 AI 客户端单独验证。** Claude Code 通过客户端机器上的桥接程序接入；该程序已实现，但尚未在机器 B 上用真实的 Claude Code 试过。ChatGPT Web 需要经组织批准的隧道，且每个人用自己的账户登录；Hub 端已实现，但尚未用真实的 ChatGPT 试过，也不属于首个版本。RAG Studio 不假定 ChatGPT 能直接访问局域网地址。

详情（越南语）：[架构与数据规则](PLAN.md#arch) · [各 AI 客户端的条件](PLAN.md#clients)

<a id="roadmap"></a>

## 🗺️ 路线图

17 个核心阶段（L00–L16）分为 5 个里程碑。可选扩展 E01–E04 仅在选定后开发。状态截至 2026-12-26 · [实时进度](docs/implementation/STATUS.md)。🧪 表示已实现并在单台机器上通过自动化测试，关口仍待来自真实机器的证据。

| 里程碑 | 在另一台机器上能看到的效果 | 阶段 | 状态 |
|---|---|---|---|
| **M1** | 两台机器通过浏览器查看、编辑和发布，并有权限控制。 | L00–L04 | 🧪 L00–L03 ✅ · L04 待两台机器验证 |
| **M2** | 机器 B 上的 Claude Code 通过 MCP stdio 获取刚发布的版本。 | L05–L06 | 🧪 待在机器 B 上用 Claude Code 验证 |
| **M3 · 局域网 MVP** | Hub 复用索引。新的 Claude Code 会话在预算内取得正确来源。断开外网（WAN）时单独测量。 | L07–L08 | 🧪 待真实机器验证 |
| **M4** | 基于 HTTPS 的 MCP、可选的 Windows 应用、经审核的同步、带历史记录的审批规定以及多用户负载。ChatGPT 不属于首个版本。 | L09–L13 | 🧪 待真实机器验证 |
| **M5 · 内部发布** | 安装包、恢复流程和真实试点通过验收关口。 | L14–L16 | ⏳ 计划中 |

<details>
<summary><b>全部 17 个阶段与 4 个可选扩展</b></summary>

| 阶段 | 内容 | 状态 |
|---|---|---|
| [L00](PLAN.md#l00) | 项目初始化与 Windows 环境准备 | ✅ 已通过 |
| [L01](PLAN.md#l01) | Rust Hub 与共享 Web 界面 | ✅ 已通过 |
| [L02](PLAN.md#l02) | HTTPS、用户与权限 | ✅ 已通过 |
| [L03](PLAN.md#l03) | 带版本的文档与 BM25 检索 | ✅ 已通过 |
| [L04](PLAN.md#l04) | 两台机器通过 Web 读取和编辑 | 🧪 待真实机器验证 |
| [L05](PLAN.md#l05) | 为 AI 设备授予读取权限 | 🧪 待真实机器验证 |
| [L06](PLAN.md#l06) | 机器 B 上的 AI 通过 MCP stdio 接入 | 🧪 待真实机器验证 |
| [L07](PLAN.md#l07) | 嵌入向量与集中式混合检索 | 🧪 待真实机器验证 |
| [L08](PLAN.md#l08) | 索引复用与 AI 上下文限制 | 🧪 待真实机器验证 |
| [L09](PLAN.md#l09) | 基于 HTTPS 的 MCP 与 ChatGPT Web 接入 | 🧪 待在机器 B 上用 Claude Code 验证 · ChatGPT 不属于首个版本 |
| [L10](PLAN.md#l10) | Windows 客户端应用 | 🧪 待真实机器验证 |
| [L11](PLAN.md#l11) | 从文件夹和源代码同步文档 | 🧪 待真实机器验证 |
| [L12](PLAN.md#l12) | 知识治理、历史记录与版本恢复 | 🧪 待真实机器验证 |
| [L13](PLAN.md#l13) | 质量与多机负载 | 🧪 待真实机器验证 |
| [L14](PLAN.md#l14) | 备份、恢复与权限检查 | ⏳ |
| [L15](PLAN.md#l15) | 打包 Hub 与 Windows 客户端 | ⏳ |
| [L16](PLAN.md#l16) | 多机验收与内部试点 | ⏳ |
| [E01](PLAN.md#e01) | PDF、DOCX、XLSX 与 OCR | 可选 |
| [E02](PLAN.md#e02) | 测量后扩容 | 可选 |
| [E03](PLAN.md#e03) | 接入更多只读 AI 应用 | 可选 |
| [E04](PLAN.md#e04) | 全组织 SSO 与高可用 | 可选 |

</details>

<a id="targets"></a>

## 🎯 内部试点目标

前两行中 45 道开发题的部分[已在 Rust Hub 上达标](#hybrid)，复用一行[也已达标](#reuse)，延迟数值[同样达标](#load)，均只在一台机器上测量。真实局域网上的延迟和其余目标**尚未验证**。60 题测试集包含 45 道开发题和 15 道保留题（留到 L16 才使用），与上面的 FTS5 实验相互独立。

| 范围 | 需要证明的条件 |
|---|---|
| 准确性 | 开发集中有答案的问题 Hit@5 至少 33/36，保留集至少 11/12。 |
| 完整性 | Complete@3 至少 8/9，多条件问题 3/3。缺少已标注的关键例外条款将阻止发布。 |
| 复用 | 在未改动的知识库上执行 20 次查询，新增**文档**向量为 0。在 100 个文本块中修改一个独立文本块，其余 99 个全部复用。查询向量单独计算。 |
| 局域网延迟 | 10 个客户端、10,000 个文本块时，关键词检索 p95 ≤ 500 毫秒，模型已加载时混合检索 ≤ 2.5 秒。AI 生成回答的时间单独计算。 |
| 权限与稳定性 | 不发生跨项目泄露。目标是在每个已发布渠道上 20/20 次运行通过。 |

详情（越南语）：[测量流程](PLAN.md#qa) · [14 个局域网验收用例](PLAN.md#uat) · [8 项质量标准](PLAN.md#quality)

<a id="stanford"></a>

## 🎓 基于斯坦福 CS329Z

[CS329Z · Engineering AI Agents](https://cs329z.stanford.edu/) 将检索放在由模型、工具和运行环境组成的系统中考察。[课程项目要求](https://cs329z.stanford.edu/project.html)强调尽早设计评估、与基线方案对比，并解释失败原因。在本仓库中，每条原则都对应一项具体检查。

<details>
<summary><b>课程依据 → 设计决策 → 检查方式</b>（页码以 PDF 阅读器为准）</summary>

| 课程依据 | RAG Studio 中的决策 | 检查方式 |
|---|---|---|
| [第 13 讲，第 34–37 页 · 基准设计](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=34) | 在优化之前，先记录问题、环境、必需事实、禁止来源和评分方式。 | [K01 · L00](PLAN.md#k01) · 评分器必须能发现缺少例外条款、行号错误或已过期的样本。 |
| [第 3 讲，第 24–28 页 · 分块与上下文](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=24) | 将用于检索的文本与用于引用的原文分开存储。 | [K02 · L03](PLAN.md#k02) · 搜索不带声调的 `doi soat noi bo` 仍能找到带声调的越南语来源。区分 `PAY-409` 与 `PAY-4090`。 |
| [HW1，第 16–17 页 · 查询已变更的规定](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) | 使用经审核的替代、例外和生效时间关系。 | [K03 · L03](PLAN.md#k03) · 检查两个时间点：规定变更前一秒和变更的那一刻。 |
| [第 4 讲，第 52–56 页 · MCP](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=52) 和 [HW1 测试](https://github.com/cs329z/assignment1-harness/blob/main/tests/test_search_docs.py) | 将检索与深入阅读分开。逐条核对引用与已获取的来源。 | [K04 · L06](PLAN.md#k04) · 数字正确但引用了错误的版本或行号，仍判定失败。 |
| [第 3 讲，第 45–50 页 · 测量并组合检索器](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=45) | 在相同的问题、权限和数据版本上比较 BM25、向量和 RRF。 | [K05 · L07](PLAN.md#k05) · 先评估实际返回的 3 条摘录是否完整，再单独评估追加阅读后的结果。 |
| [第 2 讲，第 162–170 页 · 上下文](https://web.stanford.edu/class/cs329z/slides/lecture02.pdf#page=162) 和 [第 6 讲，第 70 页 · 按需阅读](https://web.stanford.edu/class/cs329z/slides/lecture06.pdf#page=70) | 在一轮中计入元数据、重复内容、重试和追加阅读。 | [K06 · L08](PLAN.md#k06) · 减少字节数，同时保留全部业务条件。 |
| [第 17 讲，第 31–36 页 · 数据中嵌入的指令](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=31) | 将文档内容视为参考数据。把 Hub 的权限与 AI 的行为分开。 | [K07 · L06](PLAN.md#k07) · AI 必须忽略干扰指令，并仍能获取有效信息。 |
| [第 15 讲，第 83–88 页 · 稳定性](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=83) 和 [HW2，第 13–14 页](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf) | 保留每一次尝试。分别报告至少成功一次的案例数和 5 次全部通过的案例数。 | [K08 · L16](PLAN.md#k08) · 在保留集上运行 4 个独立场景，每个 AI 在每个场景中运行 5 个新会话。 |

</details>

**AI 出错时如何定位原因。** 如果例外条款没有进入候选列表，检查数据和检索方式。如果它在候选列表中但排名太低，改进排序。如果来源已全部返回而 AI 仍忽略了某个条件，检查 AI 使用工具的方式。这是对[第 3 讲第 63 页 RAG 错误分析](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63)的应用。参见[按阶段的诊断表（越南语）](CS329Z-PHASES.md#diagnose)。

RAG Studio 是一个独立项目，参考了斯坦福大学公开的课程资料，与斯坦福大学没有隶属关系。业务关系、Complete@3 指标、测量阈值以及在 Windows 上使用 Rust 的选择，均由本项目提出。[21 个阶段的对照文档（越南语）](CS329Z-PHASES.md)区分了课程直接讲授的技术、应用方式和基础设施工作。

<a id="start"></a>

## 🤝 使用 Claude Code 参与开发

本项目借助 Claude Code 按阶段构建。在 VS Code 中打开仓库根目录，并用以下提示开始会话：

```text
阅读 CLAUDE.md 和 docs/implementation/STATUS.md。
按照 PLAN.md 继续当前进行中的阶段。
每完成一个任务就更新台账，并在该阶段的验收关口停下。
```

- [CLAUDE.md](CLAUDE.md) 要求 Claude Code 在实施或中断后继续工作之前，先阅读对应的 [CS329Z 章节](CS329Z-PHASES.md)。
- [STATUS.md](docs/implementation/STATUS.md) 记录当前位置、证据和下一步。
- [PLAN.md](PLAN.md#roadmap) 规定工作顺序和完成标准。

第一个向用户证明价值的检查点是 [L04](PLAN.md#l04)：机器 A 发布，机器 B 读到正确版本。[L06](PLAN.md#l06) 把来源接入 Claude Code，[L08](PLAN.md#l08) 检查跨会话的索引复用，[L10](PLAN.md#l10) 让用户通过 Windows 应用设置连接，[L11](PLAN.md#l11) 让编辑者从文件夹发送草稿，[L12](PLAN.md#l12) 增加经审批的规定、历史记录与恢复，[L13](PLAN.md#l13) 测量十个客户端同时使用，并在众人之间分配 Hub。

> [!NOTE]
> 规划文档使用越南语编写，且 `CLAUDE.md` 要求 Claude Code 使用越南语工作。

<a id="docs"></a>

## 📚 文档导航

| 文档 | 用途 | 语言 |
|---|---|---|
| [PLAN.md](PLAN.md) | 唯一的计划：架构、阶段和验收标准 | 越南语 |
| [STATUS.md](docs/implementation/STATUS.md) | 唯一的进度台账：任务、关口、证据和交接记录 | 越南语 |
| [CS329Z-PHASES.md](CS329Z-PHASES.md) | 各阶段的技术背景与故障诊断 | 越南语 |
| [CLAUDE.md](CLAUDE.md) | Claude Code 的工作规则 | 越南语 |
| [ADR 0001](docs/adr/0001-lan.md) | 架构决策：局域网内一个 Hub，客户端不保存知识库，AI 只读 | 越南语 |
| [ADR 0003](docs/adr/0003-oauth.md) | 架构决策：基于 HTTPS 的 MCP、OAuth 登录以及 Hub 对每个请求的检查 | 越南语 |
| [ADR 0012](docs/adr/0012-desktop-app.md) | 架构决策：可选的 Windows 应用、它可以做什么以及在客户端保存什么 | 越南语 |
| [ADR 0013](docs/adr/0013-folder-sync.md) | 架构决策：从文件夹发送草稿、哪些内容可以离开机器以及发送凭据的权限 | 越南语 |
| [ADR 0014](docs/adr/0014-knowledge-profiles.md) | 架构决策：规定的档案、由谁审批、历史记录与恢复 | 越南语 |
| [ADR 0015](docs/adr/0015-load-and-limits.md) | 架构决策：多人提问时的排队与限制、测量哪些内容以及为何保留重排序模型 | 越南语 |
| [eval-spec.md](docs/quality/eval-spec.md) | 检索评估规范与种子用例（K01） | 越南语 |
| [K05 报告](docs/quality/reports/l07-t04-k05.md) | 45 道开发题上的混合检索结果与复现方法 | 越南语 |
| [负载报告](docs/quality/reports/l13-load.md) | 一台机器上的十个客户端：响应时间、错误、权限以及有多少回答经过重排序 | 越南语 |
| [Windows 应用指南](docs/user/desktop.md) | 如何添加 Hub、配对机器、连接文件夹和撤销权限 | 越南语 |
| [文件夹草稿指南](docs/user/folder-sync.md) | 如何选择文件、查看状态、配合 Git 分支使用以及停止发送 | 越南语 |
| [规定与历史记录指南](docs/user/knowledge.md) | 如何提议和审批规定、查看状态、恢复旧文本、记录缺陷、共享与撤回 | 越南语 |
| [测量页面指南](docs/user/measurements.md) | 如何阅读测量页面、Hub 变慢时该做什么以及如何取消发布 | 越南语 |
| [lan-mvp.md](docs/uat/lan-mvp.md) | 在真实机器上验收局域网 MVP 的步骤（LAN01–LAN11） | 越南语 |
| [desktop.md](docs/uat/desktop.md) | Windows 应用的验收步骤：单台机器（W1–W7）与两台机器（X1–X8） | 越南语 |
| [folder-sync.md](docs/uat/folder-sync.md) | 文件夹草稿的验收步骤：单台机器（F1–F7）、CodeGraph（G1–G2）与两台机器（Y1–Y6） | 越南语 |
| [knowledge.md](docs/uat/knowledge.md) | 规定、历史记录与缺陷处理流程的验收步骤：单台机器（Q1–Q6）与多台机器（Z1–Z7） | 越南语 |
| [load.md](docs/uat/load.md) | 多人同时使用的验收步骤：单台机器（M1–M3）、局域网内十个客户端（N1–N7）以及真实的 Claude Code（O1–O2） | 越南语 |
| [chatgpt.md](docs/uat/chatgpt.md) | ChatGPT Web 的条件与验收步骤（G1–G14），以及已试过的 AI 客户端清单 | 越南语 |
| [docs/diagrams](docs/diagrams/) | 10 张架构图的源文件，可在浏览器中打开的 HTML | 越南语 · 英语 · 中文 |
| [benchmarks/fts5](benchmarks/fts5/) | 可运行的 FTS5 实验及其数据和结果 | Python · JSON |

---

<div align="center">

[English](README.md) · **简体中文** · [Tiếng Việt](README.vi.md)

[↑ 返回顶部](#top)

</div>
