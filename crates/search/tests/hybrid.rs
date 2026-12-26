//! L07-T03 on a temporary store: the vector branch and its fusion with
//! keywords. Vectors are written by hand (no model): each chunk gets a unit
//! vector chosen from its text, and each query a vector chosen by the test,
//! so every ranking below is known in advance.
//!
//! Checked: access decided before any top-k in both branches, the
//! similarity floor (no "nearest chunk" for a question without evidence),
//! codes that only look alike, ties in a fixed order, RRF sums never sent,
//! and LAN08 (keywords with a warning in `auto`, an error for an explicit
//! `hybrid`, while the model is out or vectors are missing); and what a
//! reranker decides (L07-T04): scope, thresholds, its fallbacks, and access
//! checked again after it.

#[path = "../../documents/tests/common/mod.rs"]
mod common;

use std::cell::{Cell, RefCell};

use common::Lab;
use rag_auth::Principal;
use rag_auth::policy::Role;
use rag_documents::service::{self, NewDocument};
use rag_search::evidence::status_with;
use rag_search::service::{
    ModelState, QueryVector, RERANK_CANDIDATES, Rerank, Reranking, ScorePassages, SearchRequest,
    SearchResponse, Vectors, search,
};
use rag_search::wire::SearchReply;
use rag_search::{Caller, Channel, SearchError, VectorCache};
use rag_store::rusqlite::{TransactionState, params};

const BASE: &str = "https://hub.lab.test:8443";
const NOW: &str = "2026-06-01T00:00:00Z";
const MODEL: &str = "mtest0000000000000000000000000001";
const DIMS: usize = 6;
const FLOOR: f32 = 0.5;

const REFUND: &str = "# Hoàn tiền\n\n## Thời hạn\nKhách nhận lại tiền trong 7 ngày làm việc.\n";
const SHIPPING: &str = "# Giao hàng\n\n## Nội thành\nĐơn nội thành giao trong 2 ngày.\n";
const SECRET: &str =
    "# Hoàn tiền đặc biệt\n\n## Quỹ dự phòng\nQuỹ dự phòng chi trước cho khách VIP.\n";
const CODES: &str = "# Mã lỗi\n\n## Hết hạn\nPAY-4090: hết hạn phiên thanh toán.\n\n## Định dạng cũ\nPAY.409: định dạng cũ của mã trùng lặp.\n\n## Trùng lặp\nPAY-409: giao dịch bị trùng, trả lại kết quả cũ.\n";
const BACKUP: &str = "# Lưu trữ\n\n## Sao lưu\nSao lưu dữ liệu mỗi đêm.\n";

/// Unit vector along axis `i`.
fn axis(i: usize) -> Vec<f32> {
    let mut v = vec![0.0; DIMS];
    v[i] = 1.0;
    v
}

fn unit(raw: &[f32]) -> Vec<f32> {
    let norm = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
    raw.iter().map(|x| x / norm).collect()
}

/// The vector of a chunk, from its text: refund 0, shipping 1, the three
/// codes on axes 2–3 (`PAY-4090` exactly on 2, the meaning the test query
/// will use), backups 4. Nothing is on axis 5.
fn vector_of(text: &str) -> Vec<f32> {
    if text.contains("PAY-4090") {
        axis(2)
    } else if text.contains("PAY.409") {
        unit(&[0.0, 0.0, 0.8, 0.6, 0.0, 0.0])
    } else if text.contains("PAY-409") {
        unit(&[0.0, 0.0, 0.6, 0.8, 0.0, 0.0])
    } else if text.contains("Khách nhận lại tiền")
        || text.contains("Quỹ dự phòng")
        || text.contains("Từ 2027")
    {
        axis(0)
    } else if text.contains("Đơn nội thành") {
        axis(1)
    } else if text.contains("Sao lưu") {
        axis(4)
    } else if text.contains("Gần đúng") {
        unit(&[0.8, 0.6, 0.0, 0.0, 0.0, 0.0])
    } else {
        panic!("no vector planned for chunk {text:?}")
    }
}

struct World {
    lab: Lab,
    admin: Principal,
    editor: Principal,
    reader: Principal,
    p1: String,
}

impl World {
    fn new() -> Self {
        let lab = Lab::new();
        let op = lab.operator();
        let admin = lab.user(&op, "admin1");
        let editor = lab.user(&op, "editor-a");
        let reader = lab.user(&op, "reader-b");
        let p1 = lab.project(&op, "Payments", &admin);
        lab.add(&admin, &p1, &editor, Role::Editor);
        lab.add(&admin, &p1, &reader, Role::Reader);
        let model = MODEL.to_owned();
        lab.write(move |tx| {
            tx.execute(
                "INSERT INTO embedding_models
                     (id, name, fingerprint, dimensions, manifest, runtime, state, imported_at)
                 VALUES (?1, 'test', 'fingerprint-test', ?2, '{}', '{}', 'active', ?3)",
                params![model, DIMS as i64, NOW],
            )
        });
        Self {
            lab,
            admin,
            editor,
            reader,
            p1,
        }
    }

    fn standard() -> Self {
        let w = Self::new();
        for (path, text) in [
            ("guide/refund.md", REFUND),
            ("guide/shipping.md", SHIPPING),
            ("errors/codes.md", CODES),
            // Published in reverse path order: ties must not follow it.
            ("tie/two.md", BACKUP),
            ("tie/one.md", BACKUP),
        ] {
            w.publish(&w.editor.clone(), path, text, false);
        }
        w.publish(&w.admin.clone(), "secret/refund-vip.md", SECRET, true);
        w.embed();
        w
    }

    fn publish(&self, who: &Principal, path: &str, text: &str, restricted: bool) -> String {
        let (who, project, path, text) = (
            who.clone(),
            self.p1.clone(),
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
        self.lab.publish(&draft.id);
        doc.id
    }

    /// Gives every chunk of the active snapshot without a vector its
    /// vector, as the embedding job would (one vector per chunk here).
    fn embed(&self) {
        let project = self.p1.clone();
        let missing: Vec<(i64, String)> = self.lab.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.pk, c.source_text FROM chunks c
                 JOIN snapshot_entries e ON e.chunk_set_id = c.chunk_set_id
                 JOIN projects p ON p.active_snapshot_id = e.snapshot_id
                 WHERE p.id = ?1 AND NOT EXISTS (SELECT 1 FROM chunk_embeddings ce
                     WHERE ce.chunk_pk = c.pk AND ce.model_id = ?2)",
            )?;
            let rows = stmt.query_map(params![project, MODEL], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
            rows.collect()
        });
        assert!(!missing.is_empty(), "nothing to embed");
        let project = self.p1.clone();
        self.lab.write(move |tx| {
            for (pk, text) in &missing {
                let key = format!("key-{pk}");
                let blob: Vec<u8> = vector_of(text)
                    .iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect();
                tx.execute(
                    "INSERT OR IGNORE INTO embeddings
                         (project_id, model_id, input_key, dims, vector, tokens, truncated, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 1, 0, ?6)",
                    params![project, MODEL, key, DIMS as i64, blob, NOW],
                )?;
                tx.execute(
                    "INSERT INTO chunk_embeddings (chunk_pk, model_id, project_id, input_key)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![pk, MODEL, project, key],
                )?;
            }
            Ok(())
        });
    }

    /// Removes the vector of the chunks whose text contains `needle`.
    fn forget(&self, needle: &str) {
        let needle = needle.to_owned();
        let removed = self.lab.write(move |tx| {
            tx.execute(
                "DELETE FROM chunk_embeddings WHERE chunk_pk IN
                     (SELECT pk FROM chunks WHERE instr(source_text, ?1) > 0)",
                [needle],
            )
        });
        assert!(removed > 0);
    }

    #[allow(clippy::too_many_arguments)]
    fn find_with(
        &self,
        who: &Principal,
        query: &str,
        mode: Option<&str>,
        vectors: Vectors<'_>,
        k: Option<usize>,
        eval_modes: bool,
    ) -> Result<SearchResponse, SearchError> {
        self.lab.read(|conn| {
            search(
                conn,
                who,
                &self.p1,
                Channel::Internal,
                &SearchRequest {
                    query,
                    k,
                    mode,
                    kind: None,
                    vectors,
                    eval_modes,
                    min_coverage: None,
                    vector_cache: None,
                    reranking: Reranking::Off,
                    timer: None,
                },
                BASE,
                NOW,
            )
        })
    }

    /// A search with the query embedded as `vector`, floor [`FLOOR`].
    fn find(
        &self,
        who: &Principal,
        query: &str,
        mode: Option<&str>,
        vector: &[f32],
        k: Option<usize>,
    ) -> Result<SearchResponse, SearchError> {
        self.find_with(who, query, mode, ready(vector, FLOOR), k, false)
    }

    /// A search of the reader in the mode the Hub picks by itself.
    fn find_reranked(
        &self,
        query: &str,
        vectors: Vectors<'_>,
        reranking: Reranking<'_>,
    ) -> Result<SearchResponse, SearchError> {
        self.lab.read(|conn| {
            search(
                conn,
                &self.reader,
                &self.p1,
                Channel::Internal,
                &SearchRequest {
                    query,
                    vectors,
                    reranking,
                    ..SearchRequest::default()
                },
                BASE,
                NOW,
            )
        })
    }

    fn status(&self, who: &Principal, model: ModelState<'_>) -> rag_search::evidence::IndexStatus {
        self.lab
            .read(|conn| {
                status_with(
                    conn,
                    &Caller {
                        principal: who,
                        project_id: &self.p1,
                        channel: Channel::Internal,
                        base_url: BASE,
                        now: NOW,
                    },
                    model,
                )
            })
            .expect("status")
    }
}

fn ready(values: &[f32], min_similarity: f32) -> Vectors<'_> {
    Vectors::Ready(QueryVector {
        model_id: MODEL,
        values,
        min_similarity,
    })
}

fn paths(response: &SearchResponse) -> Vec<&str> {
    response.hits.iter().map(|hit| hit.path.as_str()).collect()
}

fn excerpts(response: &SearchResponse) -> Vec<&str> {
    response
        .hits
        .iter()
        .map(|hit| hit.excerpt.as_str())
        .collect()
}

#[test]
fn a_question_with_no_shared_word_is_found_by_meaning_within_the_callers_scope() {
    let w = World::standard();
    let refund = axis(0);
    // No word of "money back rules" is in any document: keywords find nothing.
    let keyword = w
        .find(
            &w.reader,
            "money back rules",
            Some("keyword"),
            &refund,
            None,
        )
        .expect("keyword");
    assert_eq!((keyword.mode_used, keyword.status), ("keyword", "no_match"));

    let hybrid = w
        .find(&w.reader, "money back rules", None, &refund, Some(10))
        .expect("hybrid");
    assert_eq!(hybrid.mode_used, "hybrid");
    assert_eq!(hybrid.status, "ok");
    assert!(hybrid.warnings.is_empty(), "{:?}", hybrid.warnings);
    // The restricted VIP rule has the very same vector: the reader never
    // gets it, even with room for ten hits.
    assert_eq!(paths(&hybrid), ["guide/refund.md"]);
    assert_eq!(
        excerpts(&hybrid),
        ["Khách nhận lại tiền trong 7 ngày làm việc."]
    );
    let hit = &hybrid.hits[0];
    assert!(
        hit.source_url
            .ends_with(&format!("#L{}-L{}", hit.line_start, hit.line_end))
    );

    // The project admin may read it: same vector, so the order is by path.
    let admin = w
        .find(
            &w.admin,
            "money back rules",
            Some("hybrid"),
            &refund,
            Some(10),
        )
        .expect("admin");
    assert_eq!(paths(&admin), ["guide/refund.md", "secret/refund-vip.md"]);
}

#[test]
fn forbidden_chunks_never_take_a_place_in_the_vector_top_30() {
    let w = World::new();
    // 31 restricted documents exactly on the query, one readable document
    // a little off it: the readable one is 32nd over the whole table.
    for i in 0..31 {
        w.publish(
            &w.admin.clone(),
            &format!("secret/vip-{i:02}.md"),
            SECRET,
            true,
        );
    }
    w.publish(
        &w.editor.clone(),
        "guide/close.md",
        "# Gần đúng\n\n## Mục\nGần đúng với câu hỏi.\n",
        false,
    );
    w.embed();
    let query = axis(0);
    let reader = w
        .find(
            &w.reader,
            "money back rules",
            Some("hybrid"),
            &query,
            Some(3),
        )
        .expect("reader");
    assert_eq!(paths(&reader), ["guide/close.md"]);
    // For the admin the 31 exact matches come first: the scope, not the
    // top-k, decided what the reader got.
    let admin = w
        .find(
            &w.admin,
            "money back rules",
            Some("hybrid"),
            &query,
            Some(10),
        )
        .expect("admin");
    assert_eq!(admin.hits.len(), 10);
    assert!(paths(&admin).iter().all(|p| p.starts_with("secret/vip-")));
}

/// The reranker on trial (D21): reads only chunks of the caller's scope,
/// decides the order and what is evidence, and is out of the Hub's reach.
/// Two documents a reader may read, whose chunks are near any question
/// about refunds, and one they may not.
fn rerank_world() -> World {
    let w = World::new();
    w.publish(&w.admin.clone(), "secret/vip.md", SECRET, true);
    for name in ["guide/a.md", "guide/b.md"] {
        w.publish(
            &w.editor.clone(),
            name,
            &format!("# Gần đúng\n\n## Mục\nGần đúng với câu hỏi. {name}\n"),
            false,
        );
    }
    w.embed();
    w
}

/// A hybrid search of the reader, as the Hub runs it, with `scores` for a
/// reranker whose thresholds are 0 (best) and -5 (each).
fn reranked(
    w: &World,
    query: &str,
    floor: f32,
    scores: &ScorePassages<'_>,
) -> Result<SearchResponse, SearchError> {
    let vector = axis(0);
    w.find_reranked(
        query,
        ready(&vector, floor),
        Reranking::Ready(Rerank {
            scores,
            min_best: 0.0,
            min_each: -5.0,
        }),
    )
}

/// Words with diacritics that no document has: only the vectors can answer.
const MARKED: &str = "điều khoản bồi thường";
const UNMARKED: &str = "dieu khoan boi thuong";

#[test]
fn a_reranker_reads_only_the_callers_scope_and_decides_what_is_evidence() {
    let w = rerank_world();
    let seen = RefCell::new(Vec::<String>::new());
    let ask = |a: f32, b: f32| {
        seen.borrow_mut().clear();
        // A floor of 0.99 closes the vector branch: with a reranker the
        // floors do not count, the score decides.
        let found = reranked(&w, MARKED, 0.99, &|question, passages| {
            assert_eq!(question, MARKED);
            seen.borrow_mut().extend(passages.iter().cloned());
            let score = |p: &String| if p.contains("guide/b.md") { b } else { a };
            Ok(passages.iter().map(score).collect())
        })
        .expect("answered");
        assert_eq!(found.mode_used, "hybrid");
        assert!(found.reranked && found.warnings.is_empty(), "{found:?}");
        found
    };

    // Order by score; the restricted chunk, nearest of all, is never read.
    assert_eq!(paths(&ask(-3.0, 1.0)), ["guide/b.md", "guide/a.md"]);
    assert_eq!(seen.borrow().len(), 2);
    assert!(seen.borrow().iter().all(|p| p.contains("guide/")));
    // Under the threshold of each: dropped. Under that of the best: nothing
    // is evidence, however near the chunks are.
    assert_eq!(paths(&ask(-5.1, 1.0)), ["guide/b.md"]);
    let refused = ask(-0.1, -0.2);
    assert_eq!((refused.status, refused.hits.len()), ("no_match", 0));
    // Equal scores: path order.
    assert_eq!(paths(&ask(1.0, 1.0)), ["guide/a.md", "guide/b.md"]);
}

#[test]
fn a_reranker_reads_at_most_ten_candidates() {
    let w = World::new();
    for i in 0..18 {
        w.publish(
            &w.editor.clone(),
            &format!("guide/{i:02}.md"),
            "# Gần đúng\n\n## Mục\nGần đúng với câu hỏi.\n",
            false,
        );
    }
    w.embed();
    let asked = RefCell::new(0);
    let found = reranked(&w, MARKED, FLOOR, &|_, passages| {
        *asked.borrow_mut() = passages.len();
        Ok(vec![1.0; passages.len()])
    })
    .expect("answered");
    assert_eq!(*asked.borrow(), RERANK_CANDIDATES);
    assert_eq!((RERANK_CANDIDATES, found.hits.len()), (10, 3));

    // Short of time, eight scores decide and the reply says so; seven do not.
    for (scored, warning) in [(8, "rerank_partial"), (7, "rerank_failed")] {
        let found = reranked(&w, MARKED, FLOOR, &|_, _| Ok(vec![1.0; scored])).expect("answered");
        assert_eq!(found.warnings, [warning]);
        assert_eq!((found.reranked, found.hits.len()), (scored == 8, 3));
    }
}

#[test]
fn without_scores_the_fused_order_and_its_floors_stand_with_a_warning() {
    let w = rerank_world();
    let vector = axis(0);
    for (scores, warning) in [
        (Err("rerank_timeout"), "rerank_timeout"),
        (Ok(vec![1.0]), "rerank_failed"),
        (Ok(vec![1.0, f32::NAN]), "rerank_failed"),
    ] {
        let found = reranked(&w, MARKED, FLOOR, &|_, _| scores.clone()).expect("answered");
        assert_eq!(paths(&found), ["guide/a.md", "guide/b.md"]);
        assert_eq!((found.mode_used, found.reranked), ("hybrid", false));
        assert_eq!(found.warnings, [warning]);
        // Nothing over the floor of the branches: still no "nearest".
        let none = reranked(&w, MARKED, 0.99, &|_, _| scores.clone()).expect("answered");
        assert_eq!((none.status, none.warnings), ("no_match", vec![warning]));
    }
    let out = w
        .find_reranked(
            MARKED,
            ready(&vector, FLOOR),
            Reranking::Unavailable("reranker_unavailable"),
        )
        .expect("answered");
    assert_eq!(paths(&out), ["guide/a.md", "guide/b.md"]);
    assert_eq!(out.warnings, ["reranker_unavailable"]);
}

#[test]
fn a_question_typed_without_marks_and_refused_by_the_reranker_keeps_the_fused_answer() {
    let w = rerank_world();
    let refuse = |_: &str, passages: Vec<String>| Ok(vec![-9.0; passages.len()]);
    let marked = reranked(&w, MARKED, FLOOR, &refuse).expect("answered");
    assert_eq!((marked.status, marked.reranked), ("no_match", true));
    let unmarked = reranked(&w, UNMARKED, FLOOR, &refuse).expect("answered");
    assert_eq!(paths(&unmarked), ["guide/a.md", "guide/b.md"]);
    assert!(!unmarked.reranked && unmarked.warnings.is_empty());
    // The two branches decide, with their floors.
    let far = reranked(&w, UNMARKED, 0.99, &refuse).expect("answered");
    assert_eq!(far.status, "no_match");
    // A question the reranker does answer keeps its order.
    let b_first = |_: &str, passages: Vec<String>| {
        Ok(passages
            .iter()
            .map(|p| if p.contains("guide/b.md") { 2.0 } else { 1.0 })
            .collect())
    };
    let answered = reranked(&w, UNMARKED, FLOOR, &b_first).expect("answered");
    assert_eq!(paths(&answered), ["guide/b.md", "guide/a.md"]);
}

#[test]
fn a_slow_reranker_holds_no_transaction_and_access_is_decided_again_after_it() {
    let w = rerank_world();
    let vector = axis(0);
    let calls = RefCell::new(Vec::<usize>::new());
    let run = |during: &dyn Fn()| {
        calls.borrow_mut().clear();
        w.lab.read(|conn| {
            let scores = |_: &str, passages: Vec<String>| {
                let state = conn.transaction_state(None::<&str>).expect("state");
                assert_eq!(state, TransactionState::None, "a transaction is open");
                calls.borrow_mut().push(passages.len());
                during();
                Ok(vec![1.0; passages.len()])
            };
            search(
                conn,
                &w.reader,
                &w.p1,
                Channel::Internal,
                &SearchRequest {
                    query: MARKED,
                    vectors: ready(&vector, FLOOR),
                    reranking: Reranking::Ready(Rerank {
                        scores: &scores,
                        min_best: 0.0,
                        min_each: -5.0,
                    }),
                    ..SearchRequest::default()
                },
                BASE,
                NOW,
            )
        })
    };
    // A document withdrawn while its chunk is being scored is not answered:
    // the search runs again over what is left.
    let gone = Cell::new(false);
    let found = run(&|| {
        if !gone.replace(true) {
            w.lab.write(|tx| {
                tx.execute(
                    "UPDATE documents SET state = 'withdrawn' WHERE path = 'guide/a.md'",
                    [],
                )
            });
        }
    })
    .expect("answered");
    assert_eq!(paths(&found), ["guide/b.md"]);
    assert_eq!(*calls.borrow(), [2, 1]);
    // The reader leaves the project meanwhile: no answer at all.
    let refused = run(&|| w.lab.remove(&w.admin, &w.p1, &w.reader));
    assert!(matches!(refused, Err(SearchError::Auth(_))), "{refused:?}");
}

#[test]
fn without_evidence_the_vector_branch_returns_nothing_instead_of_the_nearest() {
    let w = World::standard();
    let elsewhere = axis(5);
    let found = w
        .find(&w.reader, "weather forecast", None, &elsewhere, None)
        .expect("search");
    assert_eq!(found.mode_used, "hybrid");
    assert_eq!(found.status, "no_match");
    assert!(found.hits.is_empty());
    // The floor is what keeps it empty: without it, the nearest chunks come.
    let unfloored = w
        .find_with(
            &w.reader,
            "weather forecast",
            None,
            ready(&elsewhere, -1.0),
            None,
            false,
        )
        .expect("search");
    assert_eq!(unfloored.hits.len(), 3);
}

#[test]
fn a_code_query_is_not_answered_with_a_code_that_only_looks_alike() {
    let w = World::standard();
    // The query vector is exactly the meaning of the PAY-4090 section.
    let misleading = axis(2);
    let found = w
        .find(&w.reader, "PAY-409 xử lý ra sao", None, &misleading, None)
        .expect("search");
    assert_eq!(found.mode_used, "hybrid");
    assert_eq!(
        excerpts(&found)[0],
        "PAY-409: giao dịch bị trùng, trả lại kết quả cũ."
    );
    // The vector branch adds no look-alike code: any other code section in
    // the hybrid answer was already in the keyword answer.
    let keyword = w
        .find(
            &w.reader,
            "PAY-409 xử lý ra sao",
            Some("keyword"),
            &misleading,
            None,
        )
        .expect("keyword");
    let has = |r: &SearchResponse, code: &str| excerpts(r).iter().any(|e| e.starts_with(code));
    for code in ["PAY-4090", "PAY.409"] {
        assert!(
            !has(&found, code) || has(&keyword, code),
            "{code} came from the vector branch: {:?}",
            excerpts(&found)
        );
    }
    // Vector alone (eval mode) shows what the filter removed: only the
    // asked code is left.
    let vector = w
        .find_with(
            &w.reader,
            "PAY-409 xử lý ra sao",
            Some("vector"),
            ready(&misleading, FLOOR),
            None,
            true,
        )
        .expect("vector");
    assert_eq!(vector.mode_used, "vector");
    assert_eq!(
        excerpts(&vector),
        ["PAY-409: giao dịch bị trùng, trả lại kết quả cũ."]
    );
    // A query without a code still reaches all three by meaning.
    let by_meaning = w
        .find_with(
            &w.reader,
            "mã lỗi thanh toán",
            Some("vector"),
            ready(&misleading, FLOOR),
            Some(5),
            true,
        )
        .expect("vector");
    assert_eq!(by_meaning.hits.len(), 3, "{:?}", excerpts(&by_meaning));
}

#[test]
fn ties_come_in_path_order_every_time_and_no_score_leaves_the_hub() {
    let w = World::standard();
    let backup = axis(4);
    let first = w
        .find(&w.reader, "sao lưu", None, &backup, None)
        .expect("search");
    assert_eq!(first.mode_used, "hybrid");
    // Same text, same vector, same keyword score: path decides.
    assert_eq!(paths(&first), ["tie/one.md", "tie/two.md"]);
    for _ in 0..3 {
        let again = w
            .find(&w.reader, "sao lưu", None, &backup, None)
            .expect("search");
        assert_eq!(again, first);
    }
    // The reply has the same fields as a keyword reply: no RRF sum, no
    // similarity, nothing that reads like a probability.
    let json = serde_json::to_value(SearchReply::from(first)).expect("json");
    let keys: Vec<&String> = json["hits"][0].as_object().expect("hit").keys().collect();
    assert_eq!(
        keys,
        [
            "chunk_id",
            "doc_id",
            "excerpt",
            "heading",
            "heading_match",
            "locator",
            "path",
            "revision",
            "section_path",
            "source_url"
        ]
    );
    let text = json.to_string();
    for word in ["score", "rrf", "similarity", "probability", "confidence"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
}

#[test]
fn lan08_keywords_with_a_warning_in_auto_and_an_error_for_explicit_hybrid() {
    let w = World::standard();
    let refund = axis(0);
    let ready_status = w.status(&w.reader, ModelState::Ready(MODEL));
    assert_eq!(ready_status.modes, ["keyword", "hybrid"]);
    assert_eq!(ready_status.embedding.as_deref(), Some(MODEL));
    assert!(ready_status.warnings.is_empty());

    // The model is out (loading, failed, or the query embedding failed).
    for why in ["model_unavailable", "query_embedding_failed"] {
        let auto = w
            .find_with(
                &w.reader,
                "hoàn tiền",
                None,
                Vectors::Unavailable(why),
                None,
                false,
            )
            .expect("auto");
        assert_eq!(auto.mode_used, "keyword");
        assert_eq!(auto.warnings, [why]);
        assert_eq!(paths(&auto), ["guide/refund.md"]);
        assert_eq!(
            w.find_with(
                &w.reader,
                "hoàn tiền",
                Some("hybrid"),
                Vectors::Unavailable(why),
                None,
                false
            ),
            Err(SearchError::Unavailable("hybrid_unavailable"))
        );
    }
    let status = w.status(&w.reader, ModelState::Unavailable("model_unavailable"));
    assert_eq!(status.modes, ["keyword"]);
    assert_eq!(status.warnings, ["model_unavailable"]);

    // No model published at all: keywords, nothing to warn about; asking
    // for hybrid is still an error, never a silent keyword answer.
    let off = w
        .find_with(&w.reader, "hoàn tiền", None, Vectors::Off, None, false)
        .expect("off");
    assert_eq!((off.mode_used, off.warnings.len()), ("keyword", 0));
    assert_eq!(
        w.find_with(
            &w.reader,
            "hoàn tiền",
            Some("hybrid"),
            Vectors::Off,
            None,
            false
        ),
        Err(SearchError::Unavailable("hybrid_unavailable"))
    );
    // `vector` is for the evaluation only.
    assert_eq!(
        w.find(&w.reader, "hoàn tiền", Some("vector"), &refund, None),
        Err(SearchError::Invalid("invalid_mode"))
    );

    // A new document is published and not embedded yet: `auto` answers
    // from keywords, with the new text, and says vectors are incomplete.
    w.publish(
        &w.editor.clone(),
        "guide/refund-2027.md",
        "# Hoàn tiền 2027\n\n## Thời hạn mới\nTừ 2027 hoàn tiền trong 5 ngày làm việc.\n",
        false,
    );
    let pending = w
        .find(&w.reader, "hoàn tiền 2027", None, &refund, None)
        .expect("auto");
    assert_eq!(pending.mode_used, "keyword");
    assert_eq!(pending.warnings, ["embedding_pending"]);
    assert_eq!(paths(&pending)[0], "guide/refund-2027.md");
    assert_eq!(
        w.find(&w.reader, "hoàn tiền 2027", Some("hybrid"), &refund, None),
        Err(SearchError::Unavailable("hybrid_unavailable"))
    );
    let status = w.status(&w.reader, ModelState::Ready(MODEL));
    assert_eq!(status.modes, ["keyword"]);
    assert_eq!(status.warnings, ["embedding_pending"]);

    // Once embedded, hybrid again; a vector lost later is caught the same.
    w.embed();
    let back = w
        .find(&w.reader, "hoàn tiền 2027", None, &refund, None)
        .expect("auto");
    assert_eq!(back.mode_used, "hybrid");
    assert_eq!(paths(&back)[0], "guide/refund-2027.md");
    w.forget("Đơn nội thành");
    let lost = w
        .find(&w.reader, "hoàn tiền", None, &refund, None)
        .expect("auto");
    assert_eq!(lost.mode_used, "keyword");
    assert_eq!(lost.warnings, ["embedding_pending"]);
}

#[test]
fn a_document_out_of_scope_does_not_count_as_missing_a_vector() {
    let w = World::standard();
    // The restricted document loses its vector: the reader's scope is still
    // fully embedded, the admin's is not.
    w.forget("Quỹ dự phòng");
    let refund = axis(0);
    let reader = w
        .find(&w.reader, "money back rules", None, &refund, None)
        .expect("reader");
    assert_eq!(reader.mode_used, "hybrid");
    let admin = w
        .find(&w.admin, "money back rules", None, &refund, None)
        .expect("admin");
    assert_eq!(admin.mode_used, "keyword");
    assert_eq!(admin.warnings, ["embedding_pending"]);
}

/// The Hub keeps vectors in memory between searches (L13-T02). What is
/// found, and for whom, has to be what the database alone would give.
#[test]
fn vectors_kept_in_memory_change_no_answer_and_no_right() {
    let w = World::standard();
    let cache = VectorCache::new(1 << 20);
    let find = |who: &Principal, query: &str, vector: &[f32], cache: Option<&VectorCache>| {
        w.lab
            .read(|conn| {
                search(
                    conn,
                    who,
                    &w.p1,
                    Channel::Internal,
                    &SearchRequest {
                        query,
                        k: Some(10),
                        vectors: ready(vector, FLOOR),
                        vector_cache: cache,
                        ..SearchRequest::default()
                    },
                    BASE,
                    NOW,
                )
            })
            .expect("search")
    };
    let reply = |found: &SearchResponse| {
        serde_json::to_string(&SearchReply::from(found.clone())).expect("reply")
    };
    let same = |who: &Principal, query: &str, vector: &[f32]| {
        let kept = find(who, query, vector, Some(&cache));
        let read = find(who, query, vector, None);
        assert_eq!(reply(&kept), reply(&read), "{query}");
        kept
    };

    // A reader's search keeps only what the reader may read.
    same(&w.reader, "money back rules", &axis(0));
    let readable = cache.bytes();
    assert!(readable > 0);
    // The restricted set enters with a search of the admin, and is still
    // not there for the reader afterwards.
    let admin = same(&w.admin, "money back rules", &axis(0));
    assert_eq!(paths(&admin), ["guide/refund.md", "secret/refund-vip.md"]);
    assert!(cache.bytes() > readable);
    let full = cache.bytes();
    let reader = same(&w.reader, "money back rules", &axis(0));
    assert_eq!(paths(&reader), ["guide/refund.md"]);
    for (query, vector) in [
        ("PAY-409", axis(2)),
        ("PAY-9999", axis(2)),
        ("backups", axis(4)),
        ("thời hạn hoàn tiền", axis(0)),
        ("nothing like it", axis(5)),
    ] {
        same(&w.reader, query, &vector);
        same(&w.admin, query, &vector);
    }
    assert_eq!(cache.bytes(), full, "read once, kept once");

    // A new document waits for its vectors: keywords and a warning (LAN08),
    // as without the memory, although all the other vectors are in it.
    w.publish(
        &w.editor.clone(),
        "guide/close.md",
        "# Gần đúng\n\n## Mục\nGần đúng với câu hỏi.\n",
        false,
    );
    let waiting = same(&w.reader, "money back rules", &axis(0));
    assert_eq!((waiting.mode_used, waiting.hits.len()), ("keyword", 0));
    assert_eq!(waiting.warnings.len(), 1, "{:?}", waiting.warnings);
    assert_eq!(cache.bytes(), full);
    w.embed();
    let now = same(&w.reader, "money back rules", &axis(0));
    assert_eq!(paths(&now), ["guide/refund.md", "guide/close.md"]);
    assert!(cache.bytes() > full);

    // A set that is cleaned up and made again has other rows for the same
    // text: what is in memory is for places in the set, not for rows.
    let project = w.p1.clone();
    let (before, after) = w.lab.write(move |tx| {
        let set: String = tx.query_row(
            "SELECT e.chunk_set_id FROM snapshot_entries e
             JOIN projects p ON p.active_snapshot_id = e.snapshot_id
             JOIN documents d ON d.id = e.document_id
             WHERE p.id = ?1 AND d.path = 'guide/refund.md'",
            [&project],
            |row| row.get(0),
        )?;
        let first = |tx: &rag_store::rusqlite::Transaction<'_>| {
            tx.query_row(
                "SELECT min(pk) FROM chunks WHERE chunk_set_id = ?1",
                [&set],
                |row| row.get::<_, i64>(0),
            )
        };
        let before = first(tx)?;
        tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        tx.execute(
            "UPDATE chunks SET pk = pk + 100000 WHERE chunk_set_id = ?1",
            [&set],
        )?;
        tx.execute(
            "UPDATE chunk_embeddings SET chunk_pk = chunk_pk + 100000
             WHERE chunk_pk + 100000 IN (SELECT pk FROM chunks WHERE chunk_set_id = ?1)",
            [&set],
        )?;
        tx.execute(
            "UPDATE chunks_fts SET rowid = rowid + 100000
             WHERE rowid + 100000 IN (SELECT pk FROM chunks WHERE chunk_set_id = ?1)",
            [&set],
        )?;
        Ok((before, first(tx)?))
    });
    assert_eq!(after, before + 100_000);
    let again = same(&w.reader, "money back rules", &axis(0));
    assert_eq!(paths(&again), ["guide/refund.md", "guide/close.md"]);
    assert_eq!(
        excerpts(&again)[0],
        "Khách nhận lại tiền trong 7 ngày làm việc."
    );
}
