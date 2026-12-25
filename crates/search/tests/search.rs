//! L03-T03 / K02 on a temporary store: exact codes, Vietnamese with and
//! without accents (NFC and NFD), CRLF and LF line locators, context from
//! parent headings, BM25 order, and nothing at all from documents the
//! caller may not read. Documents are published through the real pipeline.

#[path = "../../documents/tests/common/mod.rs"]
mod common;

use common::Lab;
use rag_auth::Principal;
use rag_auth::policy::Role;
use rag_documents::service::{self, NewDocument};
use rag_index::lf_form;
use rag_search::service::{SearchRequest, SearchResponse, search};
use rag_search::{Channel, SearchError};
use unicode_normalization::UnicodeNormalization;

const BASE: &str = "https://hub.lab.test:8443";
/// Fixed clock: no rule relations here, so any instant gives the same result.
const NOW: &str = "2026-06-01T00:00:00Z";

/// CRLF on purpose; line 4 is the internal reconciliation rule.
const PAYMENT: &str = "# Thanh toán\r\n\r\n## Đối soát nội bộ\r\nBắt đầu lúc 22 giờ, lỗi trùng giao dịch trả PAY-409.\r\n\r\n## Đối soát liên ngân hàng\r\nBắt đầu lúc 23 giờ, quá hạn trả PAY-4090.\r\n";
/// Same sentence, different parent heading (two files).
const INTERNAL: &str = "# Vận hành\n\n## Đối soát nội bộ\nBắt đầu lúc 22 giờ.\n";
const INTERBANK: &str = "# Vận hành\n\n## Đối soát liên ngân hàng\nBắt đầu lúc 22 giờ.\n";
const IDEMPOTENCY: &str = "# API\n\n## Khóa chống lặp\nGửi header Idempotency-Key cho mọi lần thanh toán.\nGiữ kết quả của cùng Idempotency-Key trong 48 giờ.\n";
const CODES: &str = "# Mã lỗi\n\n## Hết hạn\nPAY-4090: hết hạn phiên thanh toán.\n\n## Định dạng cũ\nPAY.409: định dạng cũ của mã trùng lặp.\n\n## Trùng lặp\nPAY-409: giao dịch bị trùng, trả lại kết quả cũ.\n";
const NOTES: &str = "# Ghi chú\n\n## Quy trình nội bộ\nKiểm tra số dư cuối ngày.\n";

struct World {
    lab: Lab,
    admin: Principal,
    editor: Principal,
    reader: Principal,
    outsider: Principal,
    p1: String,
    p2: String,
}

impl World {
    fn new() -> Self {
        let lab = Lab::new();
        let op = lab.operator();
        let admin = lab.user(&op, "admin1");
        let admin2 = lab.user(&op, "admin2");
        let editor = lab.user(&op, "editor-a");
        let reader = lab.user(&op, "reader-b");
        let outsider = lab.user(&op, "reader-c");
        let p1 = lab.project(&op, "Payments", &admin);
        let p2 = lab.project(&op, "Payments", &admin2);
        lab.add(&admin, &p1, &editor, Role::Editor);
        lab.add(&admin, &p1, &reader, Role::Reader);
        lab.add(&admin2, &p2, &outsider, Role::Reader);
        let world = Self {
            lab,
            admin,
            editor,
            reader,
            outsider,
            p1,
            p2,
        };
        // P2 has the same words and codes; P1 readers must never see it.
        world.publish_new(
            &admin2,
            &world.p2.clone(),
            "business/payment.md",
            PAYMENT,
            false,
        );
        world
    }

    /// Creates and publishes a document; returns (document, revision).
    fn publish_new(
        &self,
        who: &Principal,
        project: &str,
        path: &str,
        text: &str,
        restricted: bool,
    ) -> (String, String) {
        let (doc, draft) = self.create(who, project, path, text, restricted);
        let revision = self.lab.publish(&draft);
        (doc, revision)
    }

    fn create(
        &self,
        who: &Principal,
        project: &str,
        path: &str,
        text: &str,
        restricted: bool,
    ) -> (String, String) {
        let (who, project, path, text) = (
            who.clone(),
            project.to_owned(),
            path.to_owned(),
            text.to_owned(),
        );
        let (doc, draft) = self
            .lab
            .write(move |tx| {
                service::create_document(
                    tx,
                    &who,
                    &project,
                    &NewDocument {
                        path: &path,
                        media_type: None,
                        content: &text,
                        sha256: None,
                        restricted,
                    },
                    None,
                )
            })
            .expect("create");
        (doc.id, draft.id)
    }

    fn standard(&self) {
        for (path, text) in [
            ("business/payment.md", PAYMENT),
            ("ops/internal.md", INTERNAL),
            ("ops/interbank.md", INTERBANK),
            ("api/idempotency.md", IDEMPOTENCY),
            ("errors/codes.md", CODES),
        ] {
            self.publish_new(&self.editor, &self.p1.clone(), path, text, false);
        }
        let nfd: String = NOTES.nfd().collect();
        self.publish_new(&self.editor, &self.p1.clone(), "notes/nfd.md", &nfd, false);
    }

    fn find_as(
        &self,
        who: &Principal,
        channel: Channel,
        query: &str,
        k: Option<usize>,
    ) -> Result<SearchResponse, SearchError> {
        self.lab.read(|conn| {
            search(
                conn,
                who,
                &self.p1,
                channel,
                &SearchRequest {
                    query,
                    k,
                    ..SearchRequest::default()
                },
                BASE,
                NOW,
            )
        })
    }

    fn find(&self, query: &str) -> SearchResponse {
        self.find_as(&self.reader, Channel::Internal, query, None)
            .expect("search")
    }

    /// The excerpt is verbatim text of its lines in the published source.
    fn assert_quote(&self, response: &SearchResponse) {
        for hit in &response.hits {
            let source = self
                .lab
                .read(|conn| service::get_source(conn, &self.admin, &self.p1, &hit.doc_id))
                .expect("source");
            assert_eq!(source.revision_id, hit.revision);
            let text = lf_form(std::str::from_utf8(&source.bytes).expect("utf-8"));
            let lines: Vec<&str> = text.lines().collect();
            let quoted = lines[hit.line_start - 1..hit.line_end].join("\n");
            assert!(
                quoted.contains(&hit.excerpt),
                "{}:{}-{} {quoted:?} does not contain {:?}",
                hit.path,
                hit.line_start,
                hit.line_end,
                hit.excerpt
            );
            // Exactly those lines: neither end is outside the excerpt.
            assert_eq!(
                hit.excerpt.lines().count(),
                hit.line_end - hit.line_start + 1
            );
            assert!(!hit.excerpt.contains('#'), "headings are not quoted");
            assert!(hit.source_url.starts_with(BASE));
            assert!(
                hit.source_url
                    .ends_with(&format!("#L{}-L{}", hit.line_start, hit.line_end))
            );
        }
    }
}

fn paths(response: &SearchResponse) -> Vec<&str> {
    response.hits.iter().map(|hit| hit.path.as_str()).collect()
}

#[test]
fn unaccented_queries_find_the_accented_section_on_the_right_line() {
    let w = World::new();
    w.standard();
    for query in [
        "noi bo",
        "doi soat noi bo",
        "Đối soát nội bộ",
        "ĐỐI SOÁT NỘI BỘ",
    ] {
        let found = w.find(query);
        assert_eq!(found.status, "ok", "{query}");
        let top = &found.hits[0];
        assert!(top.section_path.ends_with("nội bộ"), "{query}: {top:?}");
        assert!(top.heading_match, "{query}");
        w.assert_quote(&found);
    }
    // `đ` has no Unicode decomposition: only the đ→d mapping lets a query
    // made of đ-words alone find them.
    for query in ["doi", "DOI", "đối", "Đối"] {
        let found = w.find(query);
        assert_eq!(found.status, "ok", "{query}");
        assert!(
            found
                .hits
                .iter()
                .all(|hit| hit.section_path.contains("Đối soát")),
            "{query}"
        );
    }
    // CRLF and LF files: the sentence is on line 4 in both.
    let found = w.find("doi soat noi bo 22 gio");
    let lines: Vec<(&str, usize)> = found
        .hits
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line_start))
        .collect();
    assert!(lines.contains(&("business/payment.md", 4)), "{lines:?}");
    assert!(lines.contains(&("ops/internal.md", 4)), "{lines:?}");
    w.assert_quote(&found);

    // NFD text is found by NFC, NFD and unaccented queries, and quoted as
    // stored (NFD), on line 4.
    let nfc = "kiểm tra số dư";
    let nfd: String = nfc.nfd().collect();
    for query in [nfc, nfd.as_str(), "kiem tra so du"] {
        let found = w.find(query);
        let top = &found.hits[0];
        assert_eq!(
            (top.path.as_str(), top.line_start),
            ("notes/nfd.md", 4),
            "{query}"
        );
        assert_eq!(
            top.excerpt,
            "Kiểm tra số dư cuối ngày.".nfd().collect::<String>()
        );
        w.assert_quote(&found);
    }
}

#[test]
fn the_same_sentence_keeps_the_context_of_its_parent_heading() {
    let w = World::new();
    w.standard();
    let internal = w.find("đối soát nội bộ bắt đầu lúc 22 giờ");
    let interbank = w.find("đối soát liên ngân hàng bắt đầu lúc 22 giờ");
    let first = |r: &SearchResponse| (r.hits[0].path.clone(), r.hits[0].section_path.clone());
    assert!(
        first(&internal).1.ends_with("Đối soát nội bộ"),
        "{:?}",
        first(&internal)
    );
    assert!(
        first(&interbank).1.ends_with("Đối soát liên ngân hàng"),
        "{:?}",
        first(&interbank)
    );
    // The quote is the sentence only; the heading is reported apart.
    for response in [&internal, &interbank] {
        for hit in &response.hits {
            assert!(!hit.excerpt.contains("Đối soát"), "{hit:?}");
        }
        w.assert_quote(response);
    }
}

#[test]
fn codes_match_exactly_and_rank_first() {
    let w = World::new();
    w.standard();
    for (query, line) in [
        (
            "PAY-409",
            "PAY-409: giao dịch bị trùng, trả lại kết quả cũ.",
        ),
        ("PAY.409", "PAY.409: định dạng cũ của mã trùng lặp."),
        ("PAY-4090", "PAY-4090: hết hạn phiên thanh toán."),
        (
            "mã PAY-409 là gì",
            "PAY-409: giao dịch bị trùng, trả lại kết quả cũ.",
        ),
    ] {
        let found = w.find(query);
        let codes_hit = found
            .hits
            .iter()
            .find(|hit| hit.path == "errors/codes.md")
            .expect("codes file");
        assert_eq!(found.hits[0].path, "errors/codes.md", "{query}");
        assert_eq!(codes_hit.excerpt, line, "{query}");
        w.assert_quote(&found);
    }
    // PAY-409 in the payment file is also found, never PAY-4090 instead.
    let found = w
        .find_as(&w.reader, Channel::Internal, "PAY-409", Some(10))
        .expect("search");
    let excerpts: Vec<&str> = found.hits.iter().map(|hit| hit.excerpt.as_str()).collect();
    let pos = |text: &str| excerpts.iter().position(|e| e.contains(text));
    assert!(
        pos("trả PAY-409.").expect("payment PAY-409") < pos("trả PAY-4090.").unwrap_or(usize::MAX)
    );

    let found = w.find("Idempotency-Key");
    assert_eq!(found.hits[0].path, "api/idempotency.md");
    assert!(found.hits[0].excerpt.contains("Idempotency-Key"));
    // A heading-only match shows the verified heading apart from the quote.
    let found = w.find("khoa chong lap");
    let top = &found.hits[0];
    assert_eq!(
        (top.path.as_str(), top.heading.as_str()),
        ("api/idempotency.md", "Khóa chống lặp")
    );
    assert!(top.heading_match);
    assert!(!top.excerpt.contains("Khóa"));
    w.assert_quote(&found);
}

#[test]
fn raw_query_syntax_is_inert_and_k_is_bounded() {
    let w = World::new();
    w.standard();
    for query in [
        "\"PAY-409\" OR *",
        "PAY-409) NEAR(",
        "codes:PAY-409",
        "-PAY-409 AND",
    ] {
        let found = w.find(query);
        assert_eq!(found.hits[0].path, "errors/codes.md", "{query}");
    }
    assert_eq!(
        w.find_as(&w.reader, Channel::Internal, ")( * :", None)
            .unwrap_err(),
        SearchError::Invalid("query_has_no_terms")
    );
    for k in [0, 11] {
        assert_eq!(
            w.find_as(&w.reader, Channel::Internal, "PAY", Some(k))
                .unwrap_err(),
            SearchError::Invalid("invalid_k")
        );
    }
    assert_eq!(w.find("giờ").hits.len(), 3, "k defaults to 3");
    assert_eq!(w.find("ZZZ999").status, "no_match");
    assert!(w.find("ZZZ999").hits.is_empty());
}

/// L07-T04: a question is not answered with chunks that only share its
/// everyday words, nor with an item of a neighbouring code; amounts and
/// times are no codes in that sense.
#[test]
fn a_question_without_evidence_is_no_match_for_keywords() {
    let w = World::new();
    for (path, body) in [
        (
            "kb/a.md",
            "# Bảo hành tai nghe\n\nTai nghe được bảo hành 12 tháng, giữ hóa đơn.\n",
        ),
        (
            "kb/b.md",
            "# Voucher VC-17\n\nVC-17: voucher không áp dụng cho đơn dưới 100.000 đồng.\n",
        ),
        (
            "kb/c.md",
            "# Miễn phí vận chuyển\n\nĐơn hàng từ 300.000 đồng được miễn phí vận chuyển.\n",
        ),
        (
            "kb/d.md",
            "# Giờ mở cửa\n\nCửa hàng mở cửa đến 21:30 mỗi ngày.\n",
        ),
    ] {
        w.publish_new(&w.editor, &w.p1.clone(), path, body, false);
    }
    let first = |query: &str| w.find(query).hits.first().map(|h| h.path.clone());

    for query in [
        "Loa bluetooth màu đỏ mua hôm qua được đổi trong bao lâu?",
        "Voucher VC-99 còn dùng được không?",
        "Voucher VC-170 còn dùng được không?",
    ] {
        let found = w.find(query);
        assert_eq!((found.status, found.hits.len()), ("no_match", 0), "{query}");
    }
    assert_eq!(
        first("Tai nghe bảo hành mấy tháng?").as_deref(),
        Some("kb/a.md")
    );
    assert_eq!(first("VC-17 là gì vậy bạn ơi?").as_deref(), Some("kb/b.md"));
    assert_eq!(first("lỗi:VC-17").as_deref(), Some("kb/b.md"));
    // The floor decides on the question, not on each chunk: the second
    // source shares only "đồng" and "đơn hàng" with it and still comes.
    let found = w.find("Voucher không áp dụng cho đơn dưới bao nhiêu đồng?");
    let paths: Vec<&str> = found.hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(paths.first(), Some(&"kb/b.md"));
    assert!(paths.contains(&"kb/c.md"), "{paths:?}");
    // Another amount or hour in the question does not rule the rule out.
    assert_eq!(
        first("Đơn hàng 250.000 đồng được miễn phí vận chuyển không?").as_deref(),
        Some("kb/c.md")
    );
    assert_eq!(
        first("Cửa hàng mở cửa lúc 22:00 không?").as_deref(),
        Some("kb/d.md")
    );
}

#[test]
fn drafts_are_not_searchable_until_published() {
    let w = World::new();
    w.standard();
    // A new document that was never published.
    let (_, _) = w.create(
        &w.editor,
        &w.p1.clone(),
        "draft/only.md",
        "# Nháp\n\nZETA777 chỉ là nháp.\n",
        false,
    );
    // A new draft of a published document.
    let (doc, _) = w.publish_new(
        &w.editor,
        &w.p1.clone(),
        "ops/plan.md",
        "# Kế hoạch\n\nALPHA111 bản đầu.\n",
        false,
    );
    let (editor, p1, d) = (w.editor.clone(), w.p1.clone(), doc.clone());
    let draft = w
        .lab
        .write(move |tx| {
            service::create_draft(
                tx,
                &editor,
                &p1,
                &d,
                Some("# Kế hoạch\n\nOMEGA888 bản sửa.\n"),
                None,
                None,
            )
        })
        .expect("draft");
    for who in [&w.reader, &w.editor, &w.admin] {
        for query in ["ZETA777", "OMEGA888"] {
            let found = w
                .find_as(who, Channel::Internal, query, None)
                .expect("search");
            assert_eq!(found.status, "no_match", "{query}");
        }
    }
    assert_eq!(w.find("ALPHA111").hits[0].path, "ops/plan.md");
    // Once published, the new text replaces the old one in search.
    w.lab.publish(&draft.id);
    assert_eq!(w.find("OMEGA888").hits[0].path, "ops/plan.md");
    assert_eq!(
        w.find("ALPHA111").status,
        "no_match",
        "the old head is gone"
    );
}

#[test]
fn forbidden_documents_leave_no_hit_excerpt_or_statistic() {
    let w = World::new();
    w.standard();
    let query = "đối soát nội bộ 22 giờ";
    let before = w.find(query);
    let before_k10 = w
        .find_as(&w.reader, Channel::Internal, query, Some(10))
        .expect("search");

    // 30 restricted sections that match far more strongly.
    let strong: String = (1..=30)
        .map(|i| format!("## Đối soát nội bộ {i}\nSIGMA555 đối soát nội bộ 22 giờ, đối soát nội bộ 22 giờ.\n\n"))
        .collect();
    let (secret, _) = w.publish_new(
        &w.admin,
        &w.p1.clone(),
        "secret/plan.md",
        &format!("# Mật\n\n{strong}"),
        true,
    );
    // The admin sees it, first.
    let admin_view = w
        .find_as(&w.admin, Channel::Internal, query, None)
        .expect("admin");
    assert_eq!(admin_view.hits[0].doc_id, secret);

    // The reader's results, order and excerpts are exactly as before.
    let after = w.find(query);
    let after_k10 = w
        .find_as(&w.reader, Channel::Internal, query, Some(10))
        .expect("search");
    assert_eq!(after.hits, before.hits);
    assert_eq!(after_k10.hits, before_k10.hits);
    assert_eq!(after.hits.len(), 3, "allowed hits still fill k");
    for response in [&after, &after_k10] {
        assert!(
            response
                .hits
                .iter()
                .all(|hit| hit.doc_id != secret && !hit.excerpt.contains("SIGMA555"))
        );
    }
    let probe = w.find("SIGMA555");
    assert_eq!((probe.status, probe.hits.len()), ("no_match", 0));
    // Same for an editor without a grant, a member of another project, and
    // a person outside P1.
    assert_eq!(
        w.find_as(&w.editor, Channel::Internal, "SIGMA555", None)
            .expect("editor")
            .status,
        "no_match"
    );
    assert_eq!(
        w.find_as(&w.outsider, Channel::Internal, "PAY-409", None)
            .unwrap_err(),
        SearchError::Auth(rag_auth::AuthError::NotFound)
    );
    // P2's copy of the payment file never appears in P1.
    let p1_hits = w
        .find_as(&w.reader, Channel::Internal, "PAY-409", Some(10))
        .expect("search");
    assert!(!p1_hits.hits.is_empty());
    for hit in &p1_hits.hits {
        let project: String = w.lab.read(|conn| {
            conn.query_row(
                "SELECT project_id FROM documents WHERE id = ?1",
                [&hit.doc_id],
                |row| row.get(0),
            )
        });
        assert_eq!(project, w.p1, "{hit:?}");
    }
}

/// The forbidden document is built so that, were its chunks counted, the
/// reader's order would flip: its long sections raise the average body
/// length (favouring the longer `two.md` over the short `one.md`) and its
/// 30 `beta` sections make `beta` common (demoting `six.md`). The admin,
/// who may read it, shows that flip; the reader must not.
#[test]
fn ranking_statistics_come_only_from_the_callers_scope() {
    let w = World::new();
    w.standard();
    let kappa = ["kappa"; 10].join(" ");
    for (path, text) in [
        ("stat/one.md", "# Một\n\nalpha gamma.\n".to_owned()),
        ("stat/two.md", format!("# Hai\n\nalpha alpha {kappa}.\n")),
        ("stat/six.md", "# Ba\n\nbeta gamma.\n".to_owned()),
    ] {
        w.publish_new(&w.editor, &w.p1.clone(), path, &text, false);
    }
    let order = |who: &Principal, query: &str| -> Vec<String> {
        w.find_as(who, Channel::Internal, query, Some(10))
            .expect("search")
            .hits
            .into_iter()
            .map(|hit| hit.path)
            .collect()
    };
    let alpha = order(&w.reader, "alpha");
    let alpha_beta = order(&w.reader, "alpha beta");
    assert_eq!(alpha, ["stat/one.md", "stat/two.md"]);
    assert_eq!(alpha_beta, ["stat/six.md", "stat/one.md", "stat/two.md"]);

    let omicron = ["omicron"; 99].join(" ");
    let long: String = (1..=30)
        .map(|i| format!("## Mục {i}\nbeta {omicron}.\n\n"))
        .collect();
    w.publish_new(
        &w.admin,
        &w.p1.clone(),
        "secret/long.md",
        &format!("# Mật\n\n{long}"),
        true,
    );
    assert_eq!(order(&w.admin, "alpha")[0], "stat/two.md", "flip control");
    assert_eq!(
        order(&w.admin, "alpha beta")[0],
        "stat/two.md",
        "flip control"
    );
    assert_eq!(order(&w.reader, "alpha"), alpha);
    assert_eq!(order(&w.reader, "alpha beta"), alpha_beta);
}

#[test]
fn cloud_channels_only_see_documents_shared_with_them() {
    let w = World::new();
    w.standard();
    // Default internal_only: nothing reaches a cloud channel.
    for channel in [Channel::ClaudeCloud, Channel::Chatgpt] {
        let found = w
            .find_as(&w.reader, channel, "PAY-409", Some(10))
            .expect("search");
        assert_eq!(found.status, "no_match");
    }
    // A fixture administrator shares one document with Claude cloud only.
    w.lab.write(|tx| {
        tx.execute(
            "UPDATE documents SET classification = 'cloud_allowed', allowed_channels = '[\"claude_cloud\"]'
             WHERE path = 'errors/codes.md'",
            [],
        )
    });
    // The project has not opened the channel yet: still nothing (L05).
    let closed = w
        .find_as(&w.reader, Channel::ClaudeCloud, "PAY-409", Some(10))
        .expect("search");
    assert_eq!((closed.status, closed.hits.len()), ("no_match", 0));
    w.lab.write(|tx| {
        tx.execute(
            "UPDATE projects SET cloud_channels = '[\"claude_cloud\"]'",
            [],
        )
    });
    let claude = w
        .find_as(&w.reader, Channel::ClaudeCloud, "PAY-409", Some(10))
        .expect("search");
    assert!(!claude.hits.is_empty());
    assert!(paths(&claude).iter().all(|path| *path == "errors/codes.md"));
    let chatgpt = w
        .find_as(&w.reader, Channel::Chatgpt, "PAY-409", Some(10))
        .expect("search");
    assert_eq!(chatgpt.status, "no_match");
}

#[test]
fn a_repeated_passage_is_one_hit_and_what_differs_stays() {
    let w = World::new();
    let p1 = w.p1.clone();
    // The same note three times in one section path, and once under
    // another heading; the same sentence in a second document.
    let note = "Gửi yêu cầu hoàn tiền qua cổng nội bộ trước 17 giờ.";
    let text = format!(
        "# Hoàn tiền\n\n## Ghi chú\n{note}\n\n## Ghi chú\n{note}\n\n## Ghi chú\n{note}\n\n## Ví điện tử\n{note}\n"
    );
    let (doc, _) = w.publish_new(&w.editor, &p1, "policy/refunds.md", &text, false);
    let other = format!("# Hỗ trợ\n\n## Hoàn tiền\n{note}\n");
    let (second, _) = w.publish_new(&w.editor, &p1, "support/faq.md", &other, false);

    let found = w
        .find_as(
            &w.reader,
            Channel::Internal,
            "hoàn tiền qua cổng nội bộ trước mấy giờ",
            Some(10),
        )
        .expect("search");
    w.assert_quote(&found);
    let mut seen: Vec<(&str, &str)> = found
        .hits
        .iter()
        .map(|hit| (hit.doc_id.as_str(), hit.section_path.as_str()))
        .collect();
    seen.sort_unstable();
    let mut expected = vec![
        (doc.as_str(), "Hoàn tiền > Ghi chú"),
        (doc.as_str(), "Hoàn tiền > Ví điện tử"),
        (second.as_str(), "Hỗ trợ > Hoàn tiền"),
    ];
    expected.sort_unstable();
    assert_eq!(seen, expected);
    assert!(
        found
            .hits
            .iter()
            .all(|hit| hit.excerpt == note && !hit.partial)
    );
}

#[test]
fn an_excerpt_brings_the_lines_around_and_tells_when_the_chunk_goes_on() {
    let w = World::new();
    let p1 = w.p1.clone();
    let filler = "Nhân viên ghi nhận yêu cầu, kiểm tra chứng từ và báo lại cho khách.\n".repeat(8);
    let text = format!(
        "# Bảo hành\n\n## Đổi máy\nĐổi máy mới trong 30 ngày đầu.\nKhông áp dụng cho máy rơi vỡ.\n\n## Sửa máy\nSửa máy miễn phí trong 12 tháng.\n{filler}Ngoại lệ: pin chỉ được sửa trong 6 tháng.\n"
    );
    w.publish_new(&w.editor, &p1, "policy/warranty.md", &text, false);

    // Rule and exception on neighbouring lines: one hit answers.
    let found = w.find("đổi máy mới trong bao nhiêu ngày");
    w.assert_quote(&found);
    let top = &found.hits[0];
    assert_eq!(
        top.excerpt,
        "Đổi máy mới trong 30 ngày đầu.\nKhông áp dụng cho máy rơi vỡ."
    );
    assert_eq!((top.line_start, top.line_end, top.partial), (4, 5, false));

    // The exception is too far down: the hit says there is more.
    let found = w.find("sửa máy miễn phí mấy tháng");
    w.assert_quote(&found);
    let top = &found.hits[0];
    assert!(top.excerpt.starts_with("Sửa máy miễn phí trong 12 tháng."));
    assert!(top.partial && !top.excerpt.contains("Ngoại lệ"));
    assert!(top.excerpt.chars().count() <= 520);
}
