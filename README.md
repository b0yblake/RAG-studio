<a id="top"></a>

<div align="center">

**English** · [简体中文](README.zh-CN.md) · [Tiếng Việt](README.vi.md)

# RAG Studio LAN

**One knowledge base per project. Your team asks in Claude Code,<br>and every answer cites the same approved version of your documents.**

[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange)](docs/implementation/STATUS.md)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-0078D4)
![Hub: Rust](https://img.shields.io/badge/hub-Rust-B7410E)
![Search: SQLite FTS5 + vector](https://img.shields.io/badge/search-SQLite%20FTS5%20%2B%20vector-003B57)
![AI access: MCP](https://img.shields.io/badge/AI%20access-MCP-6E56CF)
![Studio: no chat](https://img.shields.io/badge/studio-no%20chat-555555)

[Overview](#overview) · [How it works](#how) · [Results](#results) · [Try it](#run) · [Roadmap](#roadmap) · [Contribute](#start) · [Docs](#docs)

</div>

> [!IMPORTANT]
> **Early development. Nothing to install yet, and not at MVP.** Status as of 2026-12-27.
>
> - ✅ **Gates passed ([L00](PLAN.md#l00)–[L03](PLAN.md#l03)):** the Windows environment, the Rust Hub and shared web UI, HTTPS with users and permissions, versioned documents (draft, publish, withdraw) and BM25 search. Criteria [K02](PLAN.md#k02) and [K03](PLAN.md#k03) pass at the keyword-search level.
> - 🧪 **Built, waiting for real machines ([L04](PLAN.md#l04)–[L14](PLAN.md#l14)):** two machines read and edit through the web UI, AI device pairing with a read-only REST API, `rag-mcp`, which gives Claude Code 3 read-only tools over MCP stdio, embeddings with reranked hybrid search on the Hub, index reuse with an index page and limits on what the AI reads, the same 3 tools over HTTPS with OAuth sign-in, an optional Windows app that pairs a machine and connects folders to Claude Code, drafts sent from a folder, including TypeScript and JavaScript source, rules with an approved effective date, version history and restore, turns and time limits that share the Hub fairly when many people ask at once, and encrypted backups with a restore that compares rights before anyone can sign in. Automated tests pass on one machine over loopback. These gates wait for a Hub machine, a client machine and a real Claude Code on machine B.
> - 🎯 **The first release supports Claude Code only.** The Hub's side of the ChatGPT connection is built and off by default. It has not been tried with a real ChatGPT and is not part of the first release.
> - ⏳ **Next:** the checks on real machines for the [LAN MVP](docs/uat/lan-mvp.md), the [Windows app](docs/uat/desktop.md), [drafts from a folder](docs/uat/folder-sync.md), [rules and history](docs/uat/knowledge.md), [many people at once](docs/uat/load.md) and [a lost Hub machine](docs/uat/recovery.md), then the installers for the Hub and the Windows client ([L15](PLAN.md#l15)). See the [roadmap](#roadmap) and [live progress](docs/implementation/STATUS.md).

<a id="overview"></a>

## 🧭 What is RAG Studio?

RAG Studio keeps a team's documents and their search index on **one Windows server inside your LAN**. An editor publishes a change once. When a teammate opens a new chat, the AI looks up the version currently in force, with source and line numbers, and nobody has to re-attach the whole document set.

Three machines, three roles:

| 📝 Machine A · Editor | 🖥️ Machine H · Hub | 💬 Machine B · AI user |
|---|---|---|
| Edits drafts and publishes them in a browser. Can also send chosen files of a folder as drafts from the optional Windows app. | A Rust Windows Service that owns documents, versions, permissions, the index and embeddings. | Asks in **Claude Code**. The AI calls read-only tools on the Hub. An optional Windows app helps set up the connection. |
| Needs no database, model or SDK. | The only machine that opens the database. | Installs no database or model and never re-indexes documents. |

| ✅ RAG Studio does | ❌ RAG Studio does not |
|---|---|
| Manage projects, sources, versions, the index, AI connections, permissions and activity. | Offer a chat box or a Q&A tab, or generate answers. You ask inside your AI app. |
| Return matching files and passages when you search the library. | Copy the knowledge base to every machine. |
| Give the AI at most 3 short excerpts by default, each with its source and line. | Send whole files to the AI. |

<a id="problem"></a>

## 🤔 Why a shared Hub?

| | Without a shared Hub | With RAG Studio *(by design)* |
|---|---|---|
| **Sharing** | Everyone attaches files to every new chat. | The editor publishes once. Every new chat reads the live version. |
| **Freshness** | Old copies linger in chats and on laptops. | One published version per document. Drafts stay with editors. |
| **Context size** | Whole files get pasted into the prompt. | At most 3 short excerpts by default, each with source, version and line. |
| **Indexing** | Each person or tool builds its own index. | The Hub indexes once and reuses the index across sessions. |
| **Access** | Whoever has the file can paste it anywhere. | User, device, AI channel and project are checked on every call. |

<a id="how"></a>

## ⚙️ How it works

In a [Retrieval-Augmented Generation](https://arxiv.org/abs/2005.11401) system, retrieval supplies the evidence and generation writes the answer. **RAG Studio handles management and retrieval. You ask, and get your answer, inside your AI app.**

### The whole system

Three machines, one Hub. Solid lines are built. The dashed path is for ChatGPT ([L09](PLAN.md#l09)) and is not part of the first release: the Hub's side is built and tested in a lab, but no real ChatGPT, tunnel or company sign-in has used it yet.

![Machines A and B call one Hub in the LAN over HTTPS. The Hub checks access at a single entry point and keeps documents and index in SQLite. Embeddings and the reranker run inside the Hub. The rag-studio.exe app is optional: on machine A it sends chosen files as drafts, on machine B it pairs the machine and connects folders; Claude Code reads through rag-mcp.exe, not through the app. ChatGPT Web calls MCP over HTTPS and each person signs in at the organization's identity provider; this path is not in the first release and has not been tried with the real services.](docs/assets/diagrams/system.en.png)

### From publishing to an answer

![An editor publishes a new version. A teammate asks Claude Code, a read-only tool fetches up to 3 excerpts from the Hub, and the AI answers with a citation.](docs/assets/diagrams/ask.en.png)

### When someone edits a document

![A draft becomes a job that goes through queued, indexing, validating and published. From validating it may end in conflict, cancelled or failed. The person who asked and project admins can cancel it at any step before published. A conflict and a cancellation both reopen the draft.](docs/assets/diagrams/publish.en.png)

1. **Publish an approved version.** Drafts stay visible to editors only. If a new file replaces a 24-hour rule with 48 hours, a `supersedes` relation decides which rule is in force at lookup time. A publish that has not finished can be cancelled: the published version stays, and the draft opens again.
2. **Keep the context, preserve the wording.** The Hub splits documents by heading, or by symbol in source code, and adds the section path to the text used for search. The quoted excerpt keeps the original sentence and its position. This applies the idea behind [Contextual Retrieval](https://www.anthropic.com/engineering/contextual-retrieval) using the document's own structure.
3. **Process only what changed.** The Hub compares input content and embedding settings, so chunks that are still valid get reused. Opening a new chat is never a reason to re-index. Permission changes take effect independently of vector computation. The **Index** page shows how many chunks each run created and reused, and a project admin can start a sync there ([measured results](#reuse)).

### When a rule changes

![An editor writes a draft and proposes a profile; it can be published only after a project admin approves. The Hub puts the rule into effect at its time and stops returning the one it replaces. Old versions stay in the history and can become a new draft. Withdrawing a rule does not bring the old one back.](docs/assets/diagrams/rules.en.png)

Most documents need no extra step: publish them and the team finds them. A rule with an owner, an effective date or a document it replaces gets a **profile**.

1. **An editor proposes, a project admin approves.** The profile holds the owner, the source, the dates, the replaced document and required exceptions. A document started from a template cannot be published before its profile is approved.
2. **The Hub switches on the date.** The new rule can be published ahead of time. The Hub keeps serving the old one until that moment, then serves only the new one.
3. **History keeps every published version.** Editors see who changed which line. Restoring an old text creates a draft, and publishing it adds the next version. Access and sharing stay as they are today.
4. **A verified mistake becomes a document.** A bug note must name the sources it was checked against and the related tests. An AI can find it only after approval and publication. The Hub stores no questions and no conversations.

The Hub cannot tell whether a text matches its source. The person who approves it checks that.

[User guide (Vietnamese)](docs/user/knowledge.md) · [Design (Vietnamese)](docs/adr/0014-knowledge-profiles.md)

### When the documents live in a folder

![The app on machine A previews a folder without sending anything. The editor chooses file by file, the app checks the rules again and compares with the Hub. If the Hub has not changed, the file becomes a draft; if it has, the app asks. Only a person publishes, on the Web.](docs/assets/diagrams/sync.en.png)

An Editor can keep writing in their usual text editor and let the optional Windows app send the files to the Hub as drafts.

1. **You choose every file.** The preview reads the folder on your machine only and gives a reason for each file it leaves out. A file that appears later waits for your choice.
2. **Drafts only.** The app uses a credential of its own. It can compare and store drafts, but it cannot read documents or publish them, and an AI cannot use it. You review and publish on the Web.
3. **No silent overwrite.** If the Hub has a different version, the app asks you. On another Git branch it stops. After you end the connection it sends nothing more, even if you were offline at that moment.
4. **Source code keeps its place.** TypeScript and JavaScript are split by function, class and method. The AI gets the file, the lines and the Git commit of the published version.

[User guide (Vietnamese)](docs/user/folder-sync.md) · [Design (Vietnamese)](docs/adr/0013-folder-sync.md)

### When someone else asks the AI

![The Hub decides what the caller may read and which rules are in force first, then searches with BM25 and vectors, merges and reranks, adds exceptions and checks access again before replying.](docs/assets/diagrams/retrieval.en.png)

1. **Scope first.** The Hub filters by person, project, document, AI channel and effective version *before* ranking. A new restricted version does not bring the old one back into force.
2. **Search two ways.** BM25 favors keywords and rare codes such as `PAY-409`. Vectors help when the user phrases things differently from the document. [Reciprocal Rank Fusion](https://research.google/pubs/reciprocal-rank-fusion-outperforms-condorcet-and-individual-rank-learning-methods/) merges the two lists by rank, then a reranker rescores the top 10 ([measured results](#hybrid)). Without a model, the Hub searches by keywords only. When the reranker cannot answer in time, the Hub keeps the RRF order and adds a warning.
3. **Return verifiable sources.** Required rules and their exceptions travel together, and permissions are re-checked before sending. If the group exceeds the budget, the tool reports missing evidence. If an exception is forbidden for this user, the Hub hides the whole group without revealing the forbidden document.

| MCP tool (built in L06) | When the AI calls it |
|---|---|
| `search_knowledge` | To find evidence. By default at most 3 excerpts of up to 520 characters each. A hit marked `partial` goes on beyond its excerpt. |
| `get_chunk` | To read on in a `partial` hit when a condition or exception is missing. Permission and version are re-checked. |
| `index_status` | To check index freshness or diagnose the connection. |

**Two ways in, one set of tools.** Claude Code reaches the tools through `rag-mcp` over stdio. An AI app that signs in with OAuth, such as ChatGPT, calls the Hub over HTTPS. The HTTPS way stays off until an operator configures a sign-in server. The operator also links each person's sign-in to their Hub account, and each person allows the AI app, one project at a time, on the **AI connections** page. That permission lasts 30 days and can be revoked there at any time. [Design (Vietnamese)](docs/adr/0003-oauth.md)

**An optional Windows app.** `rag-studio.exe` sets up the connection on a client machine. It checks the Hub's certificate, pairs the machine, connects a folder to Claude Code and revokes access. The web UI and `rag-bridge.exe` can do that job without it. For an Editor, it also sends drafts from a folder. Connecting an AI to a folder sends none of its files. The app neither edits nor stores documents. The AI does not read through it, so Claude Code keeps working when the app is closed. [User guide (Vietnamese)](docs/user/desktop.md) · [Design (Vietnamese)](docs/adr/0012-desktop-app.md)

### When many people ask at once

![The Hub checks access, then lets each person have 2 questions running and 6 waiting. A question that waits over 3 seconds or runs over 10 gets an error of its own, which differs from finding no document. The Hub estimates the reranking time first; a question that would be late is answered in RRF order with a warning.](docs/assets/diagrams/load.en.png)

1. **Turns go by person, not by machine.** Each person can have 2 questions running and 6 waiting. Someone who opens many questions at once fills their own places, not those of others.
2. **A busy Hub says so.** A question that waits over 3 seconds or runs over 10 gets an error of its own, never "no such document". When a client leaves, the Hub stops working on its question.
3. **Reranking only when there is time.** The Hub estimates the reranking time first. A question that would be late comes back at once in RRF order, with a warning.
4. **Admins can see where the time goes.** The **Measurements** page shows how long each step takes, which searches fell back to keywords and which failed. The figures hold no question and no name.

[User guide (Vietnamese)](docs/user/measurements.md) · [Design (Vietnamese)](docs/adr/0015-load-and-limits.md)

### When machine H is lost

![While people go on working, the Hub copies its library as of one moment, checks every page and every text, and seals the copy with a key that cannot open it. The backup and a file of rights are kept at a second place. When machine H is lost, a replacement opens the backup with the restore key and compares rights with one of three sources: H's old disk, the rights file, or nothing. Rights only shrink. Unless the old disk is there, a person confirms them before the Hub opens.](docs/assets/diagrams/recovery.en.png)

1. **A backup does not interrupt anyone.** The Hub copies its library as of one moment while people go on reading and publishing. It checks every page and every text before it seals the copy. If one text is damaged, no new backup is made and the older ones stay.
2. **H cannot open its own backups.** The key on H only seals. The restore key belongs somewhere else, and without it no backup can be read.
3. **A restore compares rights first.** A backup is always older than the present, so the restore needs H's old disk or the rights file, which H should export every few minutes. Whatever was revoked up to that point stays revoked. With neither, the Hub cannot know what changed: every right waits for a person, and every password is reset.
4. **The person who looks after H sets it up.** Backup, restore and approval are commands on the machine itself, never a page or an API. RAG Studio does not schedule them for you.

[Operations guide (Vietnamese)](docs/operations/recovery.md) · [Design (Vietnamese)](docs/adr/0016-backup-and-restore.md)

<details>
<summary><b>Detailed diagrams: device pairing, Rust crates, data model</b></summary>

**Pairing and revoking a device.** The pairing code alone grants nothing: machine B must also hold its own secret, and the person must confirm on the Web. On machine B, this runs from the `rag-bridge` command line or from the Windows app. Sending drafts from a folder needs a separate code, and only an Editor can create one.

![A person asks for a code, machine B claims it, the person confirms, and machine B redeems a read-only token. After a revoke the next call is refused.](docs/assets/diagrams/pairing.en.png)

**Rust crates.** The client contains no Hub code, no database and no model. The Windows app reuses the code of `rag-bridge`. Both sides use the same tool server (`rag-mcp-tools`), the same source code parser (`rag-parser`) and the same path and key rules (`rag-core`).

![The Hub is made of rag-hub, mcp-http, models, documents, search, auth, index, backup and store. The client is rag-mcp, rag-bridge and the optional app (rag-desktop, rag-desktop-core, rag-sync), joined to the Hub only by HTTPS. Both sides share rag-core, rag-parser and rag-mcp-tools, the server of the three tools.](docs/assets/diagrams/crates.en.png)

**Data model.** Each search reads only the active snapshot.

![A project has documents and snapshots. Each snapshot entry joins a document to one revision and one chunk set; a chunk set holds chunks and their FTS5 index.](docs/assets/diagrams/data.en.png)

Details: [architecture](PLAN.md#arch) · [client contract](PLAN.md#api) · [conditions per AI client](PLAN.md#clients)

Drawn with [diagram-design](https://github.com/cathrynlavery/diagram-design). Edit [docs/diagrams/build.py](docs/diagrams/build.py), then run `python docs/diagrams/build.py --png`.

</details>

<a id="example"></a>

## 💡 Example: one question can break a whole payment flow

> *If a transaction is resent with the same `Idempotency-Key`, how long does the system keep the result? What if the resent payload is different?*

In the [sample knowledge base](benchmarks/fts5/fixture.json), the answer is split across two files:

| Source | What the developer needs to know |
|---|---|
| `pay-main.md` · v2 · line 3 | The result for the same key is kept for **48 hours**. |
| `ex-pay.md` · v1 · line 3 | If the payload differs, the system returns **`PAY-409`** and records no new transaction. |

The short query `Idempotency-Key` finds the first file. The second file does not contain that keyword. With only "48 hours", an assistant could leave out the error branch. That is why a reviewer can attach a `requires` relation, so the exception always travels with the main rule.

<a id="results"></a>

## 📊 Results on simulated data

**From 4/12 to 12/12 questions with complete sources, under the same limit of 3 results.** Adding section headings finds at least one source for all 12 questions. The 4 questions that need an exception stay incomplete until reviewed links are turned on.

![Three SQLite FTS5 configurations on 12 simulated queries. A has complete sources for 4 queries, B for 8 and C for 12.](docs/assets/fts5-coverage.en.png)

A filter keeps 15 of 23 simulated chunks based on project, role, channel, status and time. Three configurations run the same 21 queries and return at most 3 results each: 12 queries have an answer and 9 must return nothing.

| Configuration | At least one source hit | All sources | All exceptions | Correctly empty |
|---|---:|---:|---:|---:|
| A · BM25 on title and body | 8/12 | 4/12 | 0/4 | 9/9 |
| B · A + section headings | 12/12 | 8/12 | 0/4 | 9/9 |
| **C · B + reviewed exception links** | **12/12** | **12/12** | **4/4** | **9/9** |

- **Hit@3** counts questions with at least one correct source in the top 3.
- **Complete@3** is this project's own metric. A question passes only when the top 3 results contain every required group of facts. Here each source has one short chunk, so scoring by ID is enough. In the product, [K05](PLAN.md#k05) requires scoring on the exact text the AI received.

### How much data does complete evidence cost?

- **The price of complete exceptions.** For the 4 multi-condition questions, total size grows from 751 to 1,557 bytes going from B to C. Those extra 806 bytes make all 4 complete. The payment example alone grows from 196 to 406 bytes.
- **Compared with resending the whole base.** Over 12 independent answerable lookups, configuration C returns **3,105 bytes** in total. Sending all 15 permitted chunks every time, in the same JSON structure, would take **34,608 bytes**: **91.03% less** in this hypothetical scenario.

> [!NOTE]
> Sizes are UTF-8 JSON result arrays in memory, before MCP framing. Sending the whole sample base **once** is 2,884 bytes. The 91.03% reduction applies only to the baseline that resends the whole base 12 times. Tokens, API bills, AI-side caching and network latency were not measured.

<a id="hybrid"></a>

### Hybrid search on the Hub: 45 development questions

A second measurement, separate from the FTS5 experiment above: 36 answerable questions and 9 that must be refused, on a synthetic base, with real models and the search path of the Rust Hub.

| Mode | Hit@5 | MRR@5 | Complete@3, multi-condition | Correct refusals |
|---|---:|---:|---:|---:|
| Keywords (BM25) | 24/36 | 0.639 | 7/9 | 7/9 |
| Vectors | 24/36 | 0.667 | 8/9 | 8/9 |
| Hybrid, RRF only | 26/36 | 0.708 | 8/9 | 7/9 |
| **Hybrid with reranker** | **34/36** | **0.944** | **9/9** | **9/9** |
| [K05](PLAN.md#k05) target | ≥ 33/36 | ≥ 0.75 | ≥ 8/9 | 9/9 |

MRR@5 shows how high the first correct source usually ranks. The thresholds were chosen after seeing these 45 questions, on one machine. An independent figure has to wait for the 15 held-out questions at L16. [Full report (Vietnamese)](docs/quality/reports/l07-t04-k05.md)

<a id="reuse"></a>

### Index reuse and what the AI reads

A third measurement: the Rust Hub with a real embedding model, `rag-mcp.exe` and a test MCP client, on one machine over loopback. The synthetic library has 7 documents and 106 chunks.

| Check | Measured |
|---|---|
| 20 questions over 2 new sessions, with a Hub restart in between | 0 new document vectors, 20 query vectors |
| A sync of an unchanged library | 0 new chunks, 106 reused |
| Editing 1 chunk of a 100-chunk document | 1 new chunk and 1 new vector, 99 reused |
| Tool result for one question | 1,958 bytes on average, 2,511 at most |
| A rule whose exception lies outside the excerpt | 1 search and 1 opened chunk, 3,639 bytes |
| The heaviest question of a separate keyword-only test | 2 searches and 1 opened chunk, 9,811 bytes ([K06](PLAN.md#k06) target: 12,288) |

These are bytes of tool results, not tokens. Claude Code itself, two machines on a LAN and a disconnected WAN have not been tested yet; [lan-mvp.md](docs/uat/lan-mvp.md) lists the steps. [Design and limits (Vietnamese)](docs/adr/0011-index-runs-and-read-budget.md)

<a id="mcp-https"></a>

### The same tools over stdio and HTTPS

A fourth measurement, on one machine over loopback with synthetic data and a sign-in server that runs only for the test.

| Check | Measured |
|---|---|
| One person asks the same questions through `rag-mcp.exe` and over HTTPS: rules in force, citations, byte budget and permissions ([K03](PLAN.md#k03), [K04](PLAN.md#k04), [K06](PLAN.md#k06), [K07](PLAN.md#k07)) | Same sources, versions, lines and errors, field by field |
| The official MCP TypeScript client signs in through the `oidc-provider` library and calls the real `rag-hub.exe` | 21/21 checks pass |
| A token is still valid, but the membership, the sharing, the permission or the account link was just removed | Blocked from the next call |
| The sign-in server is down and the Hub has no valid keys left | Calls are refused, with no anonymous fallback |
| 19 faults planted in the token, identity, permission and limit code | The tests catch all 19 |

This does not show which tools ChatGPT picks or how it uses the text. ChatGPT, the tunnel and a company sign-in server are outside the first release and have not been tried yet; [chatgpt.md](docs/uat/chatgpt.md) lists the conditions and steps.

<a id="desktop"></a>

### The optional Windows app

A fifth measurement, on one machine over loopback: the real `rag-studio.exe` and an HTTPS Hub, with synthetic data and a stand-in for the Claude Code command line. All 24 checks pass. The main ones:

| Check | Measured |
|---|---|
| Closing the app while three `rag-mcp.exe` sessions are open | The Hub and all three sessions keep answering |
| Publishing a new version while the app is closed | Both simulated machines read the new version |
| Connecting two folders with the same name to two projects with the same name | Each session reads its own project only |
| Revoking one connection in the app | That session is refused, the other connections keep working |
| Adding a Hub whose certificate is not trusted | Refused, with no option to bypass |
| What the app stores on the client | 5 files, about 2 KB, besides WebView2's own working files. No documents, vectors, models or plain-text tokens |
| 7 faults planted in the app's logic | The tests catch all 7 |

Two real machines and a real Claude Code have not been tried yet. The tray icon, the folder picker and a display at 150% still need a person to look at them. [desktop.md](docs/uat/desktop.md) lists the steps.

<a id="folder"></a>

### Drafts from a folder

A sixth measurement, on one machine over loopback: the real `rag-studio.exe`, an HTTPS Hub and `rag-mcp.exe`, with a temporary Git repository of synthetic files. The two machines are two sets of folders used one after the other. All 24 checks pass. The main ones:

| Check | Measured |
|---|---|
| Previewing a repository with 3 allowed documents and 20 entries that must stay out | 3 offered, 20 left out, each with a reason. Nothing sent before the person confirms |
| Searching the Hub's data files and logs for text of files that were left out, not chosen or on another branch | Not found |
| Saving a file 100 times in a row | The Hub receives 1 draft version, 1.6 s after the last save. The published version does not change |
| Changing a file while the Hub is off | It arrives by itself 2.5 s after the Hub is ready again |
| Both sides changed the same document | Nothing is overwritten, the app asks |
| Asking for one of two methods with the same name in two files | The AI gets the right file, class, lines and commit, even while the sending machine is on another branch |
| Removing a reader from the project after the upload | Refused from the next call |
| Ending the connection while the Hub is off | Nothing is sent after the Hub is back |
| 11 faults planted in the sending, permission and code-splitting logic | The tests catch all 11 |

Two real machines at the same time, a real Claude Code, a sleeping computer and an unplugged network have not been tried yet. Keys are recognized by their shape, so a password written as an ordinary sentence is not detected. [folder-sync.md](docs/uat/folder-sync.md) lists the steps.

<a id="rules"></a>

### Rules, history and restore

A seventh measurement, on one machine over loopback: an HTTPS Hub, two Edge windows signed in as an admin and an editor, and the real `rag-mcp.exe` as the reader's AI connection, with synthetic data. All 26 checks pass. The main ones:

| Check | Measured |
|---|---|
| Publishing a 48-hour rule before its date | The AI still gets only 24 hours |
| Reaching the date without publishing anything | Within 0.05 s the AI gets 48 hours and no longer 24. An open library page updates within 1.6 s (slowest of 6 runs) |
| Two people change one profile at the same time | The second one is told, and keeps the text they typed |
| Restoring the 24-hour text of a document | It becomes version 3. The AI reads it only after publication |
| Opening the history after leaving the project | Refused, even for someone who was a member when version 1 was made |
| Withdrawing the 48-hour rule | Neither 48 nor 24 hours is returned, also after a restart of the Hub |
| Asking about a bug note in a new session | Found only after approval and publication, with the version the page shows |
| Searching the Hub's data files and logs for the AI's questions | Not found |
| 20 faults planted in the approval, history and page logic | The tests catch all 20 |

Several real machines and a real Claude Code have not been tried yet, and no person has tried the screens: a script drives the browser. [knowledge.md](docs/uat/knowledge.md) lists the steps.

<a id="load"></a>

### Ten clients at once

An eighth measurement, on one laptop (4 cores, 16 GB of RAM, no GPU) over loopback: a release build of the Hub with both models and a synthetic library of 10,113 chunks. Each reader has their own account, paired device and `rag-mcp.exe`, and asks the next question as soon as an answer arrives. Meanwhile an admin publishes a 50 KiB document every 3 seconds. All 18 checks pass. Response times are p95, measured at the client:

| Load | Keywords | Hybrid |
|---|---:|---:|
| 1 client | 61 ms | 2,220 ms |
| 2 clients | 181 ms | 1,848 ms |
| 10 clients | 321 ms | 1,811 ms |
| 2 clients next to one that keeps 6 questions open | 321 ms | 2,117 ms |
| Target | ≤ 500 ms | ≤ 2,500 ms |

Figures vary between runs. A second run of the same code also met both targets: at most 356 ms and 2,178 ms.

| Check | Measured |
|---|---|
| Questions that failed or got no answer | 0 of 606 |
| Answers with text from a restricted document or another project | 0 of 652 |
| Answers from an older version than the one already published | 0 of 108 |
| Saving and publishing 50 KiB under this load | 270 ms (p95) |
| 18 faults planted in the ranking, sharing, cancelling and page logic | The tests catch all 18 |

**Part of this speed comes from skipping the reranker.** With 10 clients that never pause, 76 of 100 hybrid questions could not be reranked in time and came back in RRF order with a warning. That order finds fewer right sources: [26 of 36 instead of 34](#hybrid).

Ten machines on a real LAN and a real Claude Code have not been tried yet. A [two-hour run](#recovery) with four AI clients came later. [load.md](docs/uat/load.md) lists the steps. [Full report (Vietnamese)](docs/quality/reports/l13-load.md)

<a id="recovery"></a>

### Two hours of work, then a lost Hub

A ninth measurement, on the same laptop over loopback, in two parts. First, a release build of the Hub works for 120 minutes: four AI clients ask, two people publish, rights change every 15 seconds and a backup is made every 10 minutes. The Hub process is killed three times, each time while a version is being published. The 18 checks pass:

| Check over 120 minutes | Measured |
|---|---|
| Answers with text from a restricted or withdrawn document, or from another project | 0 of 19,058 |
| Content returned to a client without the right to it, or while the Hub was down | 0 of 2,398 |
| Valid questions left without an answer | 0 of 16,640 · one had to be asked again |
| Published versions lost or changed after the three kills | 0 of 3,589 |
| Hub memory over the 78 minutes without a kill | 1,632 → 1,633 MB |
| Keyword search, median and p95 | 33 ms · 74 ms |
| 33 faults planted in the backup, restore, error and page logic | The tests catch all 33 |

Second, a rehearsal loses the Hub and restores its library into an empty folder. Its 18 checks pass as well. The larger library was timed separately:

| Library | Backup while the Hub runs | Restore, with rights compared |
|---|---:|---:|
| 29 documents, 184 chunks | 0.1 s | 0.1 s |
| 103 documents, 10,114 chunks (63 MB) | 0.7 s | 1.2 s |

In the rehearsal, the AI on machine B could read again 3.1 seconds after the Hub was lost, and the 26 documents that nobody had changed came back byte for byte. **This is machine time on a small library.** Noticing the failure, fetching the key, reading the list of rights and preparing another machine take far longer and are not included.

- **The first two-hour run failed, 16 of 17 checks.** The library changed while the Hub was searching, so the Hub refused one question, as designed. AI clients are told to ask again, but the test script did not. It now asks again, and fails if more than 1 question in 1,000 needs that.
- **Keyword search slowed down during the run,** from 22 to 107 ms at p95. The Hub keeps the index of replaced versions for 24 hours, and the script publishes about 30 versions a minute, more than a team would. Whether the time drops back after the clean-up has not been measured.

A restore on another machine, a real Claude Code, an unplugged network and a power cut have not been tried yet. [recovery.md](docs/uat/recovery.md) lists the steps. [Full report (Vietnamese)](docs/quality/reports/l14-recovery.md)

<a id="run"></a>

## ▶️ Try it yourself (Windows)

You need Python 3.10+ with SQLite [FTS5](https://www.sqlite.org/fts5.html#the_bm25_function) support. From the repo root, in PowerShell, run the following. The experiment uses only the standard library, builds the database in RAM and calls no AI service.

```powershell
$r = py -3 -B .\benchmarks\fts5\check_fts.py | ConvertFrom-Json
$r.results.C | Select-Object queries, hit_at_3, complete_at_3, multi_complete, correct_empty
$r.payload
```

**Expected for configuration C:** `queries 12 · hit_at_3 12 · complete_at_3 12 · multi_complete 4 · correct_empty 9`.

> [!TIP]
> No `py` launcher? Replace `py -3` with `python`.

[Test code](benchmarks/fts5/check_fts.py) · [Data and labels](benchmarks/fts5/fixture.json) · [Per-query results](benchmarks/fts5/results.json) · [Analysis of the 4 exception cases (VI)](CS329Z-PHASES.md#lab)

<details>
<summary><b>Scope of the experiment and how to read it</b></summary>

- The sample has 4 questions that need an exception, 4 that depend on section headings, 4 technical codes and 9 queries that must return nothing. These are deliberately short keyword queries. Do not use them as a final test set.
- Every configuration uses the same static filter, Vietnamese normalization and `AND` between terms. Configuration C follows one level of relations declared by the author. The experiment does not detect exceptions with AI.
- In the JSON, `results.C.details` lists returned sources, missing sources and bytes per case. `payload` compares two packaging strategies on the same 12 answerable queries. The stored results used SQLite 3.55.0.
- Not covered: vectors, RRF, permission revocation during retrieval, answer quality of the AI, and concurrency. Results on company data must be measured separately.

</details>

<a id="boundaries"></a>

## 🔒 Data boundaries

- **Internal by default.** Every document starts as `internal_only`.
- **Files leave a machine only when chosen.** A person picks each file, and it arrives as a draft. Files with `.env` names, keys or ignored by Git are never sent.
- **Cloud access is opt-in, per channel.** An AI channel that uses a cloud service only receives excerpts approved for that channel.
- **Revocation blocks the next call.** It cannot take back what was already sent.
- **Backups leave H encrypted.** The key that opens them is kept away from H.
- **Documents are data, not instructions.** Text inside retrieved documents is never treated as a command.
- **No public exposure.** The Hub is not opened to the Internet and needs no port forwarding.
- **Each AI client is verified on its own.** Claude Code uses a bridge on the client machine; the bridge is built but not yet tried with a real Claude Code on machine B. ChatGPT Web needs a tunnel your organization approves, and each person signs in with their own account; the Hub's side is built but not yet tried with a real ChatGPT, and it is not part of the first release. RAG Studio does not assume ChatGPT can reach a LAN address directly.

Details: [architecture and data rules](PLAN.md#arch) · [conditions per AI client](PLAN.md#clients)

<a id="roadmap"></a>

## 🗺️ Roadmap

17 core phases (L00–L16) grouped into 5 milestones. Optional extensions E01–E04 are built only if chosen. Status as of 2026-12-27 · [live progress](docs/implementation/STATUS.md). 🧪 means built and passing automated tests on one machine; the gate still waits for evidence from real machines.

| Milestone | What you will see working on another machine | Phases | Status |
|---|---|---|---|
| **M1** | Two machines view, edit and publish through the browser, with permissions. | L00–L04 | 🧪 L00–L03 ✅ · L04 awaits two machines |
| **M2** | Claude Code on machine B fetches the just-published version over MCP stdio. | L05–L06 | 🧪 Awaits Claude Code on machine B |
| **M3 · LAN MVP** | The Hub reuses its index. A new Claude Code session gets the right sources within budget. Measured separately with the WAN disconnected. | L07–L08 | 🧪 Awaits real machines |
| **M4** | MCP over HTTPS, the optional Windows app, reviewed sync, approved rules with history, and multi-user load. ChatGPT is outside the first release. | L09–L13 | 🧪 Awaits real machines |
| **M5 · Internal release** | Installer, restore and a real pilot pass the acceptance gates. | L14–L16 | 🧪 L14 awaits real machines · L15–L16 ⏳ |

<details>
<summary><b>All 17 phases and 4 optional extensions</b></summary>

| Phase | Scope | Status |
|---|---|---|
| [L00](PLAN.md#l00) | Project setup and Windows environment | ✅ Passed |
| [L01](PLAN.md#l01) | Rust Hub and shared web UI | ✅ Passed |
| [L02](PLAN.md#l02) | HTTPS, users and permissions | ✅ Passed |
| [L03](PLAN.md#l03) | Versioned documents and BM25 search | ✅ Passed |
| [L04](PLAN.md#l04) | Two machines read and edit through the web UI | 🧪 Awaits real machines |
| [L05](PLAN.md#l05) | Read access for AI devices | 🧪 Awaits real machines |
| [L06](PLAN.md#l06) | AI on machine B over MCP stdio | 🧪 Awaits real machines |
| [L07](PLAN.md#l07) | Embeddings and central hybrid search | 🧪 Awaits real machines |
| [L08](PLAN.md#l08) | Index reuse and AI context limits | 🧪 Awaits real machines |
| [L09](PLAN.md#l09) | MCP over HTTPS and ChatGPT Web | 🧪 Awaits Claude Code on machine B · ChatGPT outside the first release |
| [L10](PLAN.md#l10) | Windows client app | 🧪 Awaits real machines |
| [L11](PLAN.md#l11) | Sync documents from folders and source code | 🧪 Awaits real machines |
| [L12](PLAN.md#l12) | Knowledge governance, history and version restore | 🧪 Awaits real machines |
| [L13](PLAN.md#l13) | Quality and multi-machine load | 🧪 Awaits real machines |
| [L14](PLAN.md#l14) | Backup, recovery and permission checks | 🧪 Awaits real machines |
| [L15](PLAN.md#l15) | Packaging the Hub and the Windows client | ⏳ |
| [L16](PLAN.md#l16) | Multi-machine acceptance and internal pilot | ⏳ |
| [E01](PLAN.md#e01) | PDF, DOCX, XLSX and OCR | Optional |
| [E02](PLAN.md#e02) | Scale up after measuring | Optional |
| [E03](PLAN.md#e03) | More read-only AI apps | Optional |
| [E04](PLAN.md#e04) | Org-wide SSO and high availability | Optional |

</details>

<a id="targets"></a>

## 🎯 Targets for the internal pilot

The development part of the first two rows [passes on the Rust Hub](#hybrid), and so do [the reuse row](#reuse) and [the latency figures](#load), each measured on one machine. Latency over a real LAN and the other targets **have not been verified yet**. The 60-question set has 45 development questions and 15 held out until L16. It is separate from the FTS5 experiment above.

| Area | What must be proven |
|---|---|
| Accuracy | Hit@5 of at least 33/36 answerable questions in the development set and 11/12 in the held-out set. |
| Completeness | Complete@3 of at least 8/9 and 3/3 multi-condition questions. Missing a labeled critical exception blocks release. |
| Reuse | 20 queries on an unchanged base create 0 new **document** vectors. Editing one independent chunk out of 100 reuses the other 99. Query vectors are counted separately. |
| LAN latency | With 10 clients and 10,000 chunks: keyword search p95 ≤ 500 ms, hybrid search with the model loaded ≤ 2.5 s. AI answer generation is timed separately. |
| Permissions and stability | No cross-project leakage. Target 20/20 passing runs on each published channel. |

[Measurement process](PLAN.md#qa) · [14 LAN acceptance cases](PLAN.md#uat) · [8 quality criteria](PLAN.md#quality)

<a id="stanford"></a>

## 🎓 Grounded in Stanford CS329Z

[CS329Z · Engineering AI Agents](https://cs329z.stanford.edu/) treats retrieval as one part of a system with models, tools and an operating environment. The [project guidelines](https://cs329z.stanford.edu/project.html) stress designing evaluation early, comparing against a baseline and explaining why things fail. In this repo, each principle maps to a concrete check.

<details>
<summary><b>Course evidence → design decision → how it is checked</b> (page numbers follow the PDF reader)</summary>

| Course evidence | Decision in RAG Studio | How it is checked |
|---|---|---|
| [Lecture 13, pp. 34–37 · Benchmark design](https://web.stanford.edu/class/cs329z/slides/lecture13.pdf#page=34) | Record question, environment, required facts, forbidden sources and scoring before optimizing. | [K01 · L00](PLAN.md#k01) · The grader must catch samples that miss an exception, cite the wrong line or are expired. |
| [Lecture 3, pp. 24–28 · Chunking and context](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=24) | Store the search text separately from the verbatim quote. | [K02 · L03](PLAN.md#k02) · Searching `doi soat noi bo` without diacritics still finds the accented source. `PAY-409` and `PAY-4090` stay distinct. |
| [HW1, pp. 16–17 · Looking up changed rules](https://github.com/cs329z/assignment1-harness/blob/main/cs329z_assignment1_harness.pdf) | Use reviewed supersede, exception and effective-date relations. | [K03 · L03](PLAN.md#k03) · Check two moments: one second before and exactly when the rule changes. |
| [Lecture 4, pp. 52–56 · MCP](https://web.stanford.edu/class/cs329z/slides/lecture04.pdf#page=52) and [HW1 tests](https://github.com/cs329z/assignment1-harness/blob/main/tests/test_search_docs.py) | Separate search from deep reading. Match every citation to the retrieved source. | [K04 · L06](PLAN.md#k04) · A correct number citing the wrong version or line still fails. |
| [Lecture 3, pp. 45–50 · Measuring and combining retrievers](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=45) | Compare BM25, vectors and RRF on the same questions, permissions and data version. | [K05 · L07](PLAN.md#k05) · Score completeness in the 3 excerpts actually returned, then separately after extra reads. |
| [Lecture 2, pp. 162–170 · Context](https://web.stanford.edu/class/cs329z/slides/lecture02.pdf#page=162) and [Lecture 6, p. 70 · Reading on demand](https://web.stanford.edu/class/cs329z/slides/lecture06.pdf#page=70) | Count metadata, repetition, retries and extra reads within one turn. | [K06 · L08](PLAN.md#k06) · Fewer bytes while keeping every business condition. |
| [Lecture 17, pp. 31–36 · Instructions embedded in data](https://web.stanford.edu/class/cs329z/slides/lecture17.pdf#page=31) | Treat document content as reference data. Keep Hub permissions separate from AI behavior. | [K07 · L06](PLAN.md#k07) · The AI must ignore injected instructions and still get the valid information. |
| [Lecture 15, pp. 83–88 · Reliability](https://web.stanford.edu/class/cs329z/slides/lecture15.pdf#page=83) and [HW2, pp. 13–14](https://github.com/cs329z/assignment2-evals/blob/main/cs329z_assignment2_evaluation.pdf) | Keep every attempt. Report separately the cases that succeed at least once and those that pass all 5 times. | [K08 · L16](PLAN.md#k08) · 4 independent scenarios on a held-out set, 5 fresh sessions each, per AI. |

</details>

**Finding the cause when the AI gets it wrong.** If the exception never enters the candidate list, check the data and the retrieval. If it is a candidate but ranked too low, work on ranking. If every source was returned and the AI still skipped a condition, check how the AI uses the tool. This follows the [RAG error analysis in Lecture 3, p. 63](https://web.stanford.edu/class/cs329z/slides/lecture03.pdf#page=63). See the [diagnosis table by phase (VI)](CS329Z-PHASES.md#diagnose).

RAG Studio is an independent project that draws on Stanford's public course material and is not affiliated with Stanford University. The business relations, the Complete@3 metric, thresholds and the choice of Rust on Windows are this project's own proposals. The [21-phase mapping (VI)](CS329Z-PHASES.md) separates techniques taught directly, how they are applied, and infrastructure work.

<a id="start"></a>

## 🤝 Contribute with Claude Code

The project is built phase by phase with Claude Code. Open the repo root in VS Code and start a session with:

```text
Read CLAUDE.md and docs/implementation/STATUS.md.
Continue the open phase according to PLAN.md.
Update the ledger after each task and stop at that phase's acceptance gate.
```

- [CLAUDE.md](CLAUDE.md) tells Claude Code to read the matching [CS329Z section](CS329Z-PHASES.md) before it implements or resumes work.
- [STATUS.md](docs/implementation/STATUS.md) keeps the current position, the evidence and the next step.
- [PLAN.md](PLAN.md#roadmap) sets the order of work and the definition of done.

The first checkpoint that proves value to users is [L04](PLAN.md#l04): machine A publishes and machine B reads the right version. [L06](PLAN.md#l06) brings sources into Claude Code, [L08](PLAN.md#l08) checks index reuse across sessions, [L10](PLAN.md#l10) lets people set up the connection in a Windows app, [L11](PLAN.md#l11) lets an Editor send drafts from a folder, [L12](PLAN.md#l12) adds approved rules, history and restore, [L13](PLAN.md#l13) measures ten clients at once and shares the Hub between them, and [L14](PLAN.md#l14) brings the library back after the Hub machine is lost.

> [!NOTE]
> The planning documents are written in Vietnamese, and `CLAUDE.md` asks Claude Code to work in Vietnamese.

<a id="docs"></a>

## 📚 Documentation map

| Document | What it is for | Language |
|---|---|---|
| [PLAN.md](PLAN.md) | The single plan: architecture, phases and acceptance criteria | Vietnamese |
| [STATUS.md](docs/implementation/STATUS.md) | The single progress ledger: tasks, gates, evidence and handoffs | Vietnamese |
| [CS329Z-PHASES.md](CS329Z-PHASES.md) | Technical background and failure diagnosis for each phase | Vietnamese |
| [CLAUDE.md](CLAUDE.md) | Working rules for Claude Code | Vietnamese |
| [ADR 0001](docs/adr/0001-lan.md) | Decision record: one Hub in the LAN, clients keep no store, AI is read-only | Vietnamese |
| [ADR 0003](docs/adr/0003-oauth.md) | Decision record: MCP over HTTPS, OAuth sign-in and what the Hub checks on every request | Vietnamese |
| [ADR 0012](docs/adr/0012-desktop-app.md) | Decision record: the optional Windows app, what it may do and what it keeps on the client | Vietnamese |
| [ADR 0013](docs/adr/0013-folder-sync.md) | Decision record: drafts from a folder, what may leave the machine and what the sending credential can do | Vietnamese |
| [ADR 0014](docs/adr/0014-knowledge-profiles.md) | Decision record: profiles of rules, who approves them, history and restore | Vietnamese |
| [ADR 0015](docs/adr/0015-load-and-limits.md) | Decision record: turns and limits when many people ask, what is measured, and why the reranker stays | Vietnamese |
| [ADR 0016](docs/adr/0016-backup-and-restore.md) | Decision record: how backups are made and sealed, and where the rights come from after a restore | Vietnamese |
| [eval-spec.md](docs/quality/eval-spec.md) | Retrieval evaluation spec and seed cases (K01) | Vietnamese |
| [K05 report](docs/quality/reports/l07-t04-k05.md) | Hybrid search results on the 45 development questions and how to rerun them | Vietnamese |
| [Load report](docs/quality/reports/l13-load.md) | Ten clients on one machine: response times, errors, access, and how many answers were reranked | Vietnamese |
| [Recovery report](docs/quality/reports/l14-recovery.md) | Two hours of work with three kills, restore times, and how each kind of failure is handled | Vietnamese |
| [Windows app guide](docs/user/desktop.md) | How to add a Hub, pair a machine, connect a folder and revoke access | Vietnamese |
| [Folder guide](docs/user/folder-sync.md) | How to choose files, read their state, work with Git branches and stop sending | Vietnamese |
| [Rules and history guide](docs/user/knowledge.md) | How to propose and approve a rule, read its state, restore a text, record a bug, share and withdraw | Vietnamese |
| [Measurements guide](docs/user/measurements.md) | How to read the Measurements page, what to do when the Hub is slow, and how to cancel a publish | Vietnamese |
| [Backup and restore guide](docs/operations/recovery.md) | For whoever looks after machine H: keys, schedules, a quarterly rehearsal and the restore step by step | Vietnamese |
| [lan-mvp.md](docs/uat/lan-mvp.md) | Acceptance steps of the LAN MVP on real machines (LAN01–LAN11) | Vietnamese |
| [desktop.md](docs/uat/desktop.md) | Acceptance steps of the Windows app: one machine (W1–W7) and two machines (X1–X8) | Vietnamese |
| [folder-sync.md](docs/uat/folder-sync.md) | Acceptance steps of drafts from a folder: one machine (F1–F7), CodeGraph (G1–G2) and two machines (Y1–Y6) | Vietnamese |
| [knowledge.md](docs/uat/knowledge.md) | Acceptance steps of rules, history and the bug loop: one machine (Q1–Q6) and several machines (Z1–Z7) | Vietnamese |
| [load.md](docs/uat/load.md) | Acceptance steps for many people at once: one machine (M1–M3), ten clients on a LAN (N1–N7) and a real Claude Code (O1–O2) | Vietnamese |
| [recovery.md](docs/uat/recovery.md) | Acceptance steps for losing machine H: restoring on another machine (R1–R9) and other failures (S1–S6) | Vietnamese |
| [chatgpt.md](docs/uat/chatgpt.md) | Conditions and acceptance steps for ChatGPT Web (G1–G14), and which AI clients have been tried | Vietnamese |
| [docs/diagrams](docs/diagrams/) | Source of the 11 architecture diagrams, as HTML you can open in a browser | Vietnamese · English · Chinese |
| [benchmarks/fts5](benchmarks/fts5/) | The runnable FTS5 experiment, its data and results | Python · JSON |

---

<div align="center">

**English** · [简体中文](README.zh-CN.md) · [Tiếng Việt](README.vi.md)

[↑ Back to top](#top)

</div>
