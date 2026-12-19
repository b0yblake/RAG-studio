//! L03-T05 / K04 at the service level: `get_chunk` and status over the
//! caller's scope, cursors, `stale_snapshot` only after access, and the
//! final check just before an answer leaves. Illustrative data only.

#[path = "../../documents/tests/common/mod.rs"]
mod common;

use common::Lab;
use rag_auth::policy::Role;
use rag_auth::{AuthError, Principal};
use rag_documents::IfMatch;
use rag_documents::publish;
use rag_documents::service::{self, NewDocument};
use rag_search::evidence::{
    ChunkRequest, ChunkWindow, IndexStatus, MAX_WINDOW_BYTES, get_chunk, get_chunk_with, status,
};
use rag_search::service::{Hit, SearchRequest, SearchResponse, search_paused};
use rag_search::{Caller, Channel, CursorKey, SearchError};

const BASE: &str = "https://hub.lab.test:8443";
const NOW: &str = "2026-06-01T00:00:00Z";
const V1: &str = "# Thanh toán\n\n## Lưu kết quả\nHệ thống ALPHA731 giữ kết quả trong 24 giờ.\nDòng thứ hai của đoạn.\n";
const V2: &str = "# Thanh toán\n\n## Lưu kết quả\nHệ thống ALPHA731 giữ kết quả trong 48 giờ.\nDòng thứ hai của đoạn.\n";
const P2_TEXT: &str =
    "# Thanh toán\n\n## Lưu kết quả\nHệ thống BRAVO942 giữ kết quả trong 10 phút.\n";
const SECRET: &str = "# Mật\n\n## Kế hoạch\nSIGMA555 là kế hoạch riêng của nhóm đặc biệt.\n";

fn not_found() -> SearchError {
    SearchError::Auth(AuthError::NotFound)
}

struct Kb {
    lab: Lab,
    admin: Principal,
    editor: Principal,
    reader: Principal,
    reader2: Principal,
    outsider: Principal,
    p1: String,
    p2: String,
    key: CursorKey,
}

impl Kb {
    fn new() -> Self {
        let lab = Lab::new();
        let op = lab.operator();
        let admin = lab.user(&op, "admin1");
        let admin2 = lab.user(&op, "admin2");
        let editor = lab.user(&op, "editor-a");
        let reader = lab.user(&op, "reader-b");
        let reader2 = lab.user(&op, "reader-d");
        let outsider = lab.user(&op, "reader-c");
        let p1 = lab.project(&op, "Payments", &admin);
        let p2 = lab.project(&op, "Payments", &admin2);
        lab.add(&admin, &p1, &editor, Role::Editor);
        lab.add(&admin, &p1, &reader, Role::Reader);
        lab.add(&admin, &p1, &reader2, Role::Reader);
        lab.add(&admin2, &p2, &outsider, Role::Reader);
        let kb = Self {
            lab,
            admin,
            editor,
            reader,
            reader2,
            outsider,
            p1,
            p2,
            key: CursorKey::from_bytes([3; 32]),
        };
        kb.publish_new(
            &admin2,
            &kb.p2.clone(),
            "business/payment.md",
            P2_TEXT,
            false,
        );
        kb
    }

    fn publish_new(
        &self,
        who: &Principal,
        project: &str,
        path: &str,
        text: &str,
        restricted: bool,
    ) -> String {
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
        self.lab.publish(&draft.id);
        doc.id
    }

    fn publish_v2(&self, doc: &str, text: &str) {
        let (editor, p1, doc, text) = (
            self.editor.clone(),
            self.p1.clone(),
            doc.to_owned(),
            text.to_owned(),
        );
        let draft = self
            .lab
            .write(move |tx| service::create_draft(tx, &editor, &p1, &doc, Some(&text), None, None))
            .expect("draft");
        self.lab.publish(&draft.id);
    }

    fn withdraw(&self, doc: &str) {
        let etag: String = self.lab.read(|conn| {
            conn.query_row("SELECT etag FROM documents WHERE id = ?1", [doc], |row| {
                row.get(0)
            })
        });
        let (admin, p1, doc) = (self.admin.clone(), self.p1.clone(), doc.to_owned());
        self.lab
            .write(move |tx| {
                publish::withdraw(
                    tx,
                    &admin,
                    &p1,
                    &doc,
                    &IfMatch::Tags(vec![etag]),
                    "lab withdrawal",
                    None,
                )
            })
            .expect("withdraw");
        self.lab.run_worker();
    }

    fn caller<'a>(&'a self, who: &'a Principal, channel: Channel) -> Caller<'a> {
        Caller {
            principal: who,
            project_id: &self.p1,
            channel,
            base_url: BASE,
            now: NOW,
        }
    }

    fn find(&self, who: &Principal, query: &str) -> SearchResponse {
        self.find_paused(who, query, &mut || {}).expect("search")
    }

    fn find_paused(
        &self,
        who: &Principal,
        query: &str,
        pause: &mut dyn FnMut(),
    ) -> Result<SearchResponse, SearchError> {
        self.lab.read(|conn| {
            search_paused(
                conn,
                &self.caller(who, Channel::Internal),
                &SearchRequest {
                    query,
                    ..SearchRequest::default()
                },
                pause,
            )
        })
    }

    fn get_as(
        &self,
        who: &Principal,
        channel: Channel,
        chunk: &str,
        snapshot: &str,
        cursor: Option<&str>,
    ) -> Result<ChunkWindow, SearchError> {
        self.lab.read(|conn| {
            get_chunk(
                conn,
                &self.caller(who, channel),
                &ChunkRequest {
                    chunk_id: chunk,
                    snapshot,
                    cursor,
                },
                &self.key,
            )
        })
    }

    fn get(&self, who: &Principal, hit: &Hit, snapshot: &str) -> Result<ChunkWindow, SearchError> {
        self.get_as(who, Channel::Internal, &hit.chunk_id, snapshot, None)
    }

    fn status_as(&self, who: &Principal, channel: Channel) -> Result<IndexStatus, SearchError> {
        self.lab
            .read(|conn| status(conn, &self.caller(who, channel)))
    }
}

#[test]
fn get_chunk_opens_the_cited_lines_of_the_searched_revision() {
    let kb = Kb::new();
    let doc = kb.publish_new(&kb.editor, &kb.p1.clone(), "business/payment.md", V1, false);
    let found = kb.find(&kb.reader, "ALPHA731");
    let snapshot = found.snapshot.clone().expect("snapshot");
    let hit = &found.hits[0];
    assert_eq!((hit.doc_id.as_str(), hit.line_start), (doc.as_str(), 4));

    let window = kb.get(&kb.reader, hit, &snapshot).expect("get");
    assert_eq!(window.revision, hit.revision);
    assert_eq!(window.path, "business/payment.md");
    assert_eq!(window.section_path, "Thanh toán > Lưu kết quả");
    assert_eq!((window.line_start, window.line_end), (4, 5));
    assert_eq!(
        window.text,
        "Hệ thống ALPHA731 giữ kết quả trong 24 giờ.\nDòng thứ hai của đoạn."
    );
    assert!(window.text.contains(&hit.excerpt));
    assert_eq!(window.next_cursor, None, "a whole chunk fits one window");
    assert_eq!(window.chunk_bytes, window.text.len());
    assert!(
        window.source_url.starts_with(&format!(
            "{BASE}/api/v1/projects/{}/documents/{doc}/revisions/{}/source#L4-L5",
            kb.p1, hit.revision
        )),
        "{}",
        window.source_url
    );
    // The window is verbatim: the heading is reported apart, never glued in.
    assert!(!window.text.contains("Lưu kết quả\n"));
}

/// Reads a whole chunk window by window with `max` bytes and returns the
/// windows.
fn read_on(kb: &Kb, who: &Principal, chunk: &str, snapshot: &str, max: usize) -> Vec<ChunkWindow> {
    let mut windows: Vec<ChunkWindow> = Vec::new();
    loop {
        let cursor = windows.last().and_then(|w| w.next_cursor.clone());
        if !windows.is_empty() && cursor.is_none() {
            return windows;
        }
        let window = kb
            .lab
            .read(|conn| {
                get_chunk_with(
                    conn,
                    &kb.caller(who, Channel::Internal),
                    &ChunkRequest {
                        chunk_id: chunk,
                        snapshot,
                        cursor: cursor.as_deref(),
                    },
                    &kb.key,
                    max,
                    &mut || {},
                )
            })
            .expect("window");
        assert!(window.text.len() <= max, "{} > {max}", window.text.len());
        assert!(windows.len() < 1000, "no end");
        windows.push(window);
    }
}

#[test]
fn a_cursor_reads_on_without_losing_or_repeating_a_character() {
    let kb = Kb::new();
    // One chunk: a short line, then a long line of 1-, 2-, 3- and 4-byte
    // characters (the chunker keeps chunks under 1200 bytes).
    let long: String = "ađ€😀".repeat(100);
    let text = format!("# Dài\n\nOMEGA100 dòng ngắn.\n{long}\nDòng cuối.\n");
    kb.publish_new(&kb.editor, &kb.p1.clone(), "notes/long.md", &text, false);
    let found = kb.find(&kb.reader, "OMEGA100");
    let snapshot = found.snapshot.clone().expect("snapshot");
    let chunk = found.hits[0].chunk_id.clone();
    let whole = kb
        .get(&kb.reader, &found.hits[0], &snapshot)
        .expect("whole");
    assert_eq!(
        whole.text,
        format!("OMEGA100 dòng ngắn.\n{long}\nDòng cuối.")
    );

    for max in [4, 7, 64, 333] {
        let windows = read_on(&kb, &kb.reader, &chunk, &snapshot, max);
        let joined: String = windows.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined, whole.text, "max {max}");
        let mut offset = 0;
        for window in &windows {
            assert_eq!(window.offset, offset, "windows are contiguous");
            offset += window.text.len();
            // Lines follow the text: line 3 is the first chunk line.
            let first = 3 + whole.text[..window.offset].matches('\n').count();
            assert_eq!(window.line_start, first, "max {max} at {}", window.offset);
            assert_eq!(window.revision, whole.revision);
        }
        assert!(windows.len() > 1);
    }
    assert_eq!(MAX_WINDOW_BYTES, 16 * 1024);
}

#[test]
fn a_cursor_is_bound_to_its_reader_channel_snapshot_chunk_and_time() {
    let kb = Kb::new();
    let long: String = "ađ€😀".repeat(100);
    let doc = kb.publish_new(
        &kb.editor,
        &kb.p1.clone(),
        "notes/long.md",
        &format!("# Dài\n\nOMEGA100 dòng ngắn.\n{long}\n\n## Khác\nOMEGA200 đoạn khác.\n"),
        false,
    );
    let found = kb.find(&kb.reader, "OMEGA100");
    let snapshot = found.snapshot.clone().expect("snapshot");
    let chunk = found.hits[0].chunk_id.clone();
    let other_chunk = kb.find(&kb.reader, "OMEGA200").hits[0].chunk_id.clone();
    assert_ne!(chunk, other_chunk);
    let first = read_on(&kb, &kb.reader, &chunk, &snapshot, 64);
    let cursor = first[0].next_cursor.clone().expect("cursor");
    // The cursor works for its reader.
    assert!(
        kb.get_as(
            &kb.reader,
            Channel::Internal,
            &chunk,
            &snapshot,
            Some(&cursor)
        )
        .is_ok()
    );

    let invalid = SearchError::Invalid("invalid_cursor");
    let (offset, rest) = cursor.split_once('.').expect("offset");
    let mut edited_tag = cursor.clone();
    let last = edited_tag.pop().expect("char");
    edited_tag.push(if last == '0' { '1' } else { '0' });
    for bad in [
        format!("{}.{rest}", offset.parse::<usize>().expect("n") + 1),
        format!("0.{rest}"),
        edited_tag,
        "garbage".to_owned(),
    ] {
        assert_eq!(
            kb.get_as(&kb.reader, Channel::Internal, &chunk, &snapshot, Some(&bad)),
            Err(invalid.clone()),
            "{bad}"
        );
    }
    // Another reader with the same access, another chunk, another key.
    assert_eq!(
        kb.get_as(
            &kb.reader2,
            Channel::Internal,
            &chunk,
            &snapshot,
            Some(&cursor)
        ),
        Err(invalid.clone())
    );
    assert_eq!(
        kb.get_as(
            &kb.reader,
            Channel::Internal,
            &other_chunk,
            &snapshot,
            Some(&cursor)
        ),
        Err(invalid.clone())
    );
    let restarted = Kb {
        key: CursorKey::from_bytes([4; 32]),
        ..kb
    };
    assert_eq!(
        restarted.get_as(
            &restarted.reader,
            Channel::Internal,
            &chunk,
            &snapshot,
            Some(&cursor)
        ),
        Err(invalid.clone())
    );
    let kb = Kb {
        key: CursorKey::from_bytes([3; 32]),
        ..restarted
    };
    // Another channel that may read the document.
    kb.lab.write({
        let doc = doc.clone();
        move |tx| {
            tx.execute(
                "UPDATE documents SET classification = 'cloud_allowed',
                        allowed_channels = '[\"claude_cloud\"]' WHERE id = ?1",
                [&doc],
            )
        }
    });
    // Shared, but the project has not opened the channel: not readable.
    assert!(
        kb.get_as(&kb.reader, Channel::ClaudeCloud, &chunk, &snapshot, None)
            .is_err()
    );
    kb.lab.write(|tx| {
        tx.execute(
            "UPDATE projects SET cloud_channels = '[\"claude_cloud\"]'",
            [],
        )
    });
    assert!(
        kb.get_as(&kb.reader, Channel::ClaudeCloud, &chunk, &snapshot, None)
            .is_ok()
    );
    assert_eq!(
        kb.get_as(
            &kb.reader,
            Channel::ClaudeCloud,
            &chunk,
            &snapshot,
            Some(&cursor)
        ),
        Err(invalid.clone())
    );
    // Ten minutes later it has expired.
    let later = kb.lab.read(|conn| {
        get_chunk(
            conn,
            &Caller {
                now: "2026-06-01T00:10:00Z",
                ..kb.caller(&kb.reader, Channel::Internal)
            },
            &ChunkRequest {
                chunk_id: &chunk,
                snapshot: &snapshot,
                cursor: Some(&cursor),
            },
            &kb.key,
        )
    });
    assert_eq!(later, Err(SearchError::Invalid("cursor_expired")));
    // A new snapshot makes the reader search again before any cursor check.
    kb.publish_new(
        &kb.editor,
        &kb.p1.clone(),
        "notes/other.md",
        "# Khác\n\nZETA1.\n",
        false,
    );
    let current = kb.find(&kb.reader, "ZETA1").snapshot.expect("snapshot");
    assert_eq!(
        kb.get_as(
            &kb.reader,
            Channel::Internal,
            &chunk,
            &snapshot,
            Some(&cursor)
        ),
        Err(SearchError::StaleSnapshot {
            snapshot: Some(current.clone())
        })
    );
    // And the cursor of the old snapshot does not open the new one.
    assert_eq!(
        kb.get_as(
            &kb.reader,
            Channel::Internal,
            &chunk,
            &current,
            Some(&cursor)
        ),
        Err(invalid)
    );
}

#[test]
fn stale_snapshot_is_only_reported_to_someone_who_may_read() {
    let kb = Kb::new();
    let doc = kb.publish_new(&kb.editor, &kb.p1.clone(), "business/payment.md", V1, false);
    let secret = kb.publish_new(&kb.admin, &kb.p1.clone(), "secret/plan.md", SECRET, true);
    let old = kb.find(&kb.reader, "ALPHA731");
    let old_snapshot = old.snapshot.clone().expect("snapshot");
    let old_hit = old.hits[0].clone();
    let secret_found = kb.find(&kb.admin, "SIGMA555");
    let secret_hit = secret_found.hits[0].clone();
    assert_eq!(secret_hit.doc_id, secret);

    kb.publish_v2(&doc, V2);
    let new = kb.find(&kb.reader, "ALPHA731");
    let new_snapshot = new.snapshot.clone().expect("snapshot");
    assert_ne!(new_snapshot, old_snapshot);
    assert!(new.hits[0].excerpt.contains("48 giờ"));
    assert_eq!(new.hits[0].doc_id, doc, "same source, new revision");

    // The reader may read the document: the old snapshot is stale.
    assert_eq!(
        kb.get(&kb.reader, &old_hit, &old_snapshot),
        Err(SearchError::StaleSnapshot {
            snapshot: Some(new_snapshot.clone())
        })
    );
    // A current snapshot with a chunk it no longer serves is not found.
    assert_eq!(
        kb.get(&kb.reader, &old_hit, &new_snapshot),
        Err(not_found())
    );
    // Search again: the new chunk opens.
    let window = kb
        .get(&kb.reader, &new.hits[0], &new_snapshot)
        .expect("get");
    assert!(window.text.contains("48 giờ"));

    // Everyone else gets the same not found, whatever the snapshot.
    let never = Hit {
        chunk_id: "c0000000000000000000000000000000".to_owned(),
        ..old_hit.clone()
    };
    for (who, hit, snapshot) in [
        (&kb.outsider, &old_hit, &old_snapshot),
        (&kb.outsider, &new.hits[0], &new_snapshot),
        (&kb.reader, &secret_hit, &old_snapshot),
        (&kb.reader, &secret_hit, &new_snapshot),
        (&kb.reader, &never, &new_snapshot),
        (&kb.editor, &secret_hit, &new_snapshot),
    ] {
        assert_eq!(
            kb.get(who, hit, snapshot),
            Err(not_found()),
            "{}",
            who.login
        );
    }
    // A P2 chunk through P1, and a P1 chunk named with P2's snapshot.
    let admin2_view = kb.lab.read(|conn| {
        conn.query_row(
            "SELECT c.id, p.active_snapshot_id FROM chunks c
             JOIN chunk_sets s ON s.id = c.chunk_set_id
             JOIN projects p ON p.id = s.project_id WHERE p.id = ?1",
            [&kb.p2],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
    });
    assert_eq!(
        kb.get_as(
            &kb.reader,
            Channel::Internal,
            &admin2_view.0,
            &new_snapshot,
            None
        ),
        Err(not_found())
    );
    assert_eq!(
        kb.get_as(
            &kb.reader,
            Channel::Internal,
            &new.hits[0].chunk_id,
            &admin2_view.1,
            None
        ),
        Err(SearchError::StaleSnapshot {
            snapshot: Some(new_snapshot.clone())
        }),
        "a readable chunk named with a foreign snapshot only says search again"
    );
    // Malformed ids are refused before anything is looked up.
    assert_eq!(
        kb.get_as(&kb.reader, Channel::Internal, "../etc", &new_snapshot, None),
        Err(SearchError::Invalid("invalid_chunk_id"))
    );
    assert_eq!(
        kb.get_as(
            &kb.reader,
            Channel::Internal,
            &new.hits[0].chunk_id,
            "",
            None
        ),
        Err(SearchError::Invalid("invalid_snapshot"))
    );

    // Withdrawn: the old id no longer opens, for anyone, as never existed.
    kb.withdraw(&doc);
    for who in [&kb.reader, &kb.editor, &kb.admin] {
        let snapshot = kb
            .status_as(who, Channel::Internal)
            .expect("status")
            .snapshot
            .expect("s");
        assert_eq!(kb.get(who, &new.hits[0], &snapshot), Err(not_found()));
        assert_eq!(kb.get(who, &new.hits[0], &new_snapshot), Err(not_found()));
    }
    // Revoked: the next call is refused before anything else.
    kb.lab.remove(&kb.admin, &kb.p1, &kb.reader);
    assert_eq!(
        kb.get(&kb.reader, &new.hits[0], &new_snapshot),
        Err(not_found())
    );
    assert_eq!(
        kb.status_as(&kb.reader, Channel::Internal),
        Err(not_found())
    );
}

#[test]
fn a_revocation_during_a_read_stops_the_answer_before_it_leaves() {
    let kb = Kb::new();
    let doc = kb.publish_new(&kb.editor, &kb.p1.clone(), "business/payment.md", V1, false);
    let other = kb.publish_new(
        &kb.editor,
        &kb.p1.clone(),
        "business/other.md",
        "# Khác\n\nALPHA731 cũng nhắc ở đây.\n",
        false,
    );
    let found = kb.find(&kb.reader, "ALPHA731");
    assert_eq!(found.hits.len(), 2);

    // A withdrawal committed between building the answer and sending it:
    // search runs again and the document is gone.
    let mut once = Some(());
    let after = kb
        .find_paused(&kb.reader, "ALPHA731", &mut || {
            if once.take().is_some() {
                kb.withdraw(&doc);
            }
        })
        .expect("search");
    assert!(after.hits.iter().all(|h| h.doc_id != doc), "{after:?}");
    assert_eq!(after.hits.len(), 1);
    assert_eq!(after.hits[0].doc_id, other);

    // get_chunk: withdrawal of the other document during the read.
    let other_hit = found
        .hits
        .iter()
        .find(|h| h.doc_id == other)
        .expect("other")
        .clone();
    let current = kb.find(&kb.reader, "ALPHA731").snapshot.expect("snapshot");
    let mut withdraw_other = || kb.withdraw(&other);
    let read = kb.lab.read(|conn| {
        get_chunk_with(
            conn,
            &kb.caller(&kb.reader, Channel::Internal),
            &ChunkRequest {
                chunk_id: &other_hit.chunk_id,
                snapshot: &current,
                cursor: None,
            },
            &kb.key,
            MAX_WINDOW_BYTES,
            &mut withdraw_other,
        )
    });
    assert_eq!(read, Err(not_found()));

    // A revocation of the reader during a search ends it with not found.
    kb.publish_new(
        &kb.editor,
        &kb.p1.clone(),
        "business/third.md",
        "# Ba\n\nALPHA731 lần ba.\n",
        false,
    );
    let mut revoke = || kb.lab.remove(&kb.admin, &kb.p1, &kb.reader);
    assert_eq!(
        kb.find_paused(&kb.reader, "ALPHA731", &mut revoke),
        Err(not_found())
    );
}

#[test]
fn status_counts_only_what_the_caller_may_read() {
    let kb = Kb::new();
    let empty = kb.status_as(&kb.reader, Channel::Internal).expect("status");
    assert_eq!(
        (
            empty.snapshot.as_deref(),
            empty.documents,
            empty.chunks,
            empty.fresh
        ),
        (None, 0, 0, true)
    );
    assert_eq!(empty.warnings, ["no_snapshot"]);

    kb.publish_new(&kb.editor, &kb.p1.clone(), "business/payment.md", V1, false);
    let secret = kb.publish_new(&kb.admin, &kb.p1.clone(), "secret/plan.md", SECRET, true);
    let reader = kb.status_as(&kb.reader, Channel::Internal).expect("reader");
    let admin = kb.status_as(&kb.admin, Channel::Internal).expect("admin");
    assert_eq!((reader.documents, admin.documents), (1, 2));
    assert!(reader.chunks < admin.chunks);
    assert_eq!(reader.snapshot, admin.snapshot);
    assert!(reader.activated_at.is_some());
    assert_eq!(reader.modes, ["keyword"]);
    assert_eq!(reader.embedding, None);
    assert_eq!(reader.contract, "rag-studio/retrieval@1");
    assert!(reader.capabilities.contains(&"get_chunk.cursor"));
    assert!(reader.fresh && reader.warnings.is_empty());

    // A cloud channel sees nothing shared with it: zero, not a hint.
    let cloud = kb.status_as(&kb.reader, Channel::Chatgpt).expect("cloud");
    assert_eq!((cloud.documents, cloud.chunks), (0, 0));

    // A publish in progress on a document in scope shows as not fresh; the
    // same on a restricted document is invisible to the reader.
    let (p1, doc) = (kb.p1.clone(), secret.clone());
    let admin_p = kb.admin.clone();
    let draft = kb
        .lab
        .write(move |tx| {
            service::create_draft(
                tx,
                &admin_p,
                &p1,
                &doc,
                Some("# Mật\n\nSIGMA556.\n"),
                None,
                None,
            )
        })
        .expect("draft");
    let etag: String = kb.lab.read(|conn| {
        conn.query_row(
            "SELECT etag FROM documents WHERE id = ?1",
            [&secret],
            |row| row.get(0),
        )
    });
    let (admin_p, p1, doc, draft_id) = (
        kb.admin.clone(),
        kb.p1.clone(),
        secret.clone(),
        draft.id.clone(),
    );
    kb.lab
        .write(move |tx| {
            publish::request_publish(
                tx,
                &admin_p,
                &p1,
                &publish::PublishRequest {
                    document_id: &doc,
                    draft_id: &draft_id,
                    base_revision_id: draft.base_revision_id.as_deref(),
                    if_match: &IfMatch::Tags(vec![etag]),
                    idempotency_key: Some("lab-status-key"),
                },
                None,
            )
        })
        .expect("queued");
    assert!(
        kb.status_as(&kb.reader, Channel::Internal)
            .expect("reader")
            .fresh
    );
    let admin = kb.status_as(&kb.admin, Channel::Internal).expect("admin");
    assert_eq!(
        (admin.fresh, admin.warnings.as_slice()),
        (false, &["publish_pending"][..])
    );
    kb.lab.run_worker();
    assert!(
        kb.status_as(&kb.admin, Channel::Internal)
            .expect("admin")
            .fresh
    );

    // Outside the project: not found, like any other read.
    assert_eq!(
        kb.status_as(&kb.outsider, Channel::Internal),
        Err(not_found())
    );
}
