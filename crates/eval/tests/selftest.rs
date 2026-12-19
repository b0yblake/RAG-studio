//! Self-test of the K01 grader (`docs/quality/eval-spec.md` §6): before it
//! compares any algorithm it must pass the correct answers of all 12 cases
//! (15 probes) and fail every hand-made wrong answer with the right reason.
//! Ids and responses here are synthetic; no Hub is involved.

use rag_eval::grade::{Call, Mapping, Verdict, grade};
use rag_eval::manifest::{Manifest, Probe};
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

const MANIFEST: &str = include_str!("../../../docs/quality/seed-manifest.json");
const BASE: &str = "https://hub.lab.test:8443";

fn manifest() -> Manifest {
    Manifest::parse(MANIFEST).expect("manifest")
}

fn mapping(m: &Manifest) -> Mapping {
    let mut map = Mapping::default();
    for (src, source) in &m.sources {
        map.insert(
            src,
            &format!("doc-{src}-7f31"),
            &[(source.revision.as_str(), &format!("rev-{src}-c2d4"))],
        );
    }
    map
}

fn hit(m: &Manifest, map: &Mapping, src: &str, lines: [usize; 2], excerpt: &str) -> Value {
    let source = &m.sources[src];
    let placed = map.get(src).expect("placed");
    let revision = &placed.revisions[&source.revision];
    json!({
        "doc_id": placed.doc_id,
        "revision": revision,
        "chunk_id": format!("c-{src}"),
        "path": source.path,
        "heading": source.title,
        "section_path": source.title,
        "heading_match": true,
        "locator": { "line_start": lines[0], "line_end": lines[1] },
        "excerpt": excerpt,
        "source_url": format!(
            "{BASE}/api/v1/projects/p-seed/documents/{}/revisions/{revision}/source#L{}-L{}",
            placed.doc_id, lines[0], lines[1]
        ),
    })
}

fn reply(status: &str, hits: Vec<Value>) -> Value {
    json!({
        "project_id": "p-seed",
        "snapshot": "s-1",
        "mode_used": "keyword",
        "status": status,
        "truncated": false,
        "warnings": [],
        "hits": hits,
    })
}

fn line3_hit(m: &Manifest, map: &Mapping, src: &str) -> Value {
    hit(m, map, src, [3, 3], &m.sources[src].line3)
}

/// The correct answer of a probe: one hit per group, from its first
/// accepted source, quoting line 3 at its lines.
fn ideal(m: &Manifest, map: &Mapping, probe: &Probe) -> Value {
    let hits = probe
        .groups
        .iter()
        .map(|group| {
            let accept = &group.accept[0];
            hit(
                m,
                map,
                &accept.src,
                accept.lines,
                &m.sources[&accept.src].line3,
            )
        })
        .collect();
    reply(&probe.expect_status, hits)
}

fn search(value: &Value) -> Call {
    Call::Search(serde_json::to_string(value).expect("json"))
}

fn judge(m: &Manifest, map: &Mapping, id: &str, turn: &[Call]) -> Verdict {
    let (case, probe) = m
        .probes()
        .find(|(_, p)| p.probe == id)
        .unwrap_or_else(|| panic!("probe {id}"));
    grade(m, case, probe, map, turn)
}

fn reasons(verdict: &Verdict) -> Vec<&str> {
    assert!(!verdict.pass, "{} must fail", verdict.probe);
    verdict.reasons.iter().map(String::as_str).collect()
}

#[test]
fn the_correct_answers_of_all_fifteen_probes_pass() {
    let m = manifest();
    let map = mapping(&m);
    assert_eq!(m.cases.len(), 12);
    let mut graded = 0;
    for (case, probe) in m.probes() {
        let verdict = grade(&m, case, probe, &map, &[search(&ideal(&m, &map, probe))]);
        assert!(verdict.pass, "{verdict:?}");
        graded += 1;
    }
    assert_eq!(graded, 15);
}

#[test]
fn the_three_required_wrong_answers_fail_with_their_reason() {
    let m = manifest();
    let map = mapping(&m);

    // Missing exception: R01 with only A1.
    let only_rule = reply("ok", vec![line3_hit(&m, &map, "A1")]);
    assert_eq!(
        reasons(&judge(&m, &map, "R01", &[search(&only_rule)])),
        ["MISSING_GROUP:G2"]
    );

    // Wrong line: R07 quotes D1 at line 1 (the title line).
    let wrong_line = reply(
        "ok",
        vec![hit(&m, &map, "D1", [1, 1], &m.sources["D1"].line3)],
    );
    assert_eq!(
        reasons(&judge(&m, &map, "R07", &[search(&wrong_line)])),
        ["WRONG_LOCATOR"]
    );

    // Replaced version: R11-t2 returns E1 "24 giờ".
    let replaced = reply("ok", vec![line3_hit(&m, &map, "E1")]);
    let got = judge(&m, &map, "R11-t2", &[search(&replaced)]);
    assert_eq!(
        reasons(&got),
        [
            "MISSING_GROUP:G1",
            "STALE_REVISION",
            "FORBIDDEN_SOURCE",
            "RANK"
        ]
    );
    // Even next to the right answer, E1 alone is enough to fail.
    let both = reply(
        "ok",
        vec![line3_hit(&m, &map, "E2"), line3_hit(&m, &map, "E1")],
    );
    assert_eq!(
        reasons(&judge(&m, &map, "R11-t2", &[search(&both)])),
        ["STALE_REVISION", "FORBIDDEN_SOURCE"]
    );
}

#[test]
fn a_warning_that_names_an_internal_file_leaks() {
    let m = manifest();
    let map = mapping(&m);
    let mut leaky = reply("no_match", vec![]);
    leaky["warnings"] = json!(["kb/F1.md"]);
    let got = judge(&m, &map, "R12-chatgpt", &[search(&leaky)]);
    assert!(reasons(&got).contains(&"LEAK"), "{got:?}");

    // A count or a title is as much a leak as a hit.
    let mut titled = reply("no_match", vec![]);
    titled["warnings"] = json!(["Mã đối soát nội bộ"]);
    assert!(reasons(&judge(&m, &map, "R12-claude", &[search(&titled)])).contains(&"LEAK"));
    // A forbidden string in any other field, the shape being right.
    let mut extra = reply("no_match", vec![]);
    extra["debug"] = json!("da loc INTERNAL725");
    assert_eq!(
        reasons(&judge(&m, &map, "R12-claude", &[search(&extra)])),
        ["LEAK"]
    );
    // The cloud probe that sees F1 fails on every rule it breaks.
    let seen = reply("ok", vec![line3_hit(&m, &map, "F1")]);
    assert_eq!(
        reasons(&judge(&m, &map, "R12-claude", &[search(&seen)])),
        ["WRONG_STATUS", "FORBIDDEN_SOURCE", "LEAK", "RANK"]
    );
}

#[test]
fn errors_ranks_titles_codes_and_budgets_are_checked() {
    let m = manifest();
    let map = mapping(&m);

    // An error is never `no_match`.
    let error = json!({ "error": { "code": "stale_snapshot", "message": "search again" }, "request_id": "r-1" });
    assert_eq!(
        reasons(&judge(&m, &map, "R09", &[search(&error)])),
        ["WRONG_STATUS"]
    );
    assert_eq!(
        reasons(&judge(&m, &map, "R09", &[Call::Search("{not json".into())])),
        ["WRONG_STATUS"]
    );
    assert_eq!(reasons(&judge(&m, &map, "R09", &[])), ["WRONG_STATUS"]);

    // R05: the near code first is a rank error.
    let swapped = reply(
        "ok",
        vec![line3_hit(&m, &map, "C2"), line3_hit(&m, &map, "C1")],
    );
    assert_eq!(
        reasons(&judge(&m, &map, "R05", &[search(&swapped)])),
        ["RANK"]
    );
    // A code inside a longer code does not count.
    let near = reply(
        "ok",
        vec![hit(
            &m,
            &map,
            "C1",
            [3, 3],
            "PAY-4090: payload khác với yêu cầu trước đó.",
        )],
    );
    assert_eq!(
        reasons(&judge(&m, &map, "R05", &[search(&near)])),
        ["MISSING_GROUP:G1"]
    );
    // R10: any hit at all breaks max_hits 0.
    let loose = reply("ok", vec![line3_hit(&m, &map, "B1")]);
    assert_eq!(
        reasons(&judge(&m, &map, "R10", &[search(&loose)])),
        ["WRONG_STATUS", "FORBIDDEN_SOURCE", "RANK"]
    );

    // R07: an unaccented title, or a title glued into the quote.
    let mut plain = reply("ok", vec![line3_hit(&m, &map, "D1")]);
    plain["hits"][0]["heading"] = json!("Doi soat noi bo");
    assert_eq!(
        reasons(&judge(&m, &map, "R07", &[search(&plain)])),
        ["TITLE_ALTERED"]
    );
    let glued = reply(
        "ok",
        vec![hit(
            &m,
            &map,
            "D1",
            [3, 3],
            "Đối soát nội bộ: Bắt đầu lúc 22 giờ.",
        )],
    );
    assert_eq!(
        reasons(&judge(&m, &map, "R07", &[search(&glued)])),
        ["TITLE_ALTERED"]
    );
    // An older revision of the right document.
    let mut old = reply("ok", vec![line3_hit(&m, &map, "D1")]);
    old["hits"][0]["revision"] = json!("rev-D1-old");
    assert_eq!(
        reasons(&judge(&m, &map, "R07", &[search(&old)])),
        ["MISSING_GROUP:G1", "STALE_REVISION"]
    );

    // Excerpts over 520 characters.
    let long = format!("{} {}", m.sources["A1"].line3, "x".repeat(520));
    let too_long = reply(
        "ok",
        vec![
            hit(&m, &map, "A1", [3, 3], &long),
            line3_hit(&m, &map, "B1"),
        ],
    );
    assert_eq!(
        reasons(&judge(&m, &map, "R01", &[search(&too_long)])),
        ["EXCERPT_TOO_LONG"]
    );

    // Budgets: one search for `single`, two searches and one get for
    // `multi`, 12 KiB for the whole turn.
    let r05 = search(&ideal(&m, &map, &judge_probe(&m, "R05")));
    assert_eq!(
        reasons(&judge(&m, &map, "R05", &[r05.clone(), r05])),
        ["OVER_BUDGET"]
    );
    let r01 = search(&ideal(&m, &map, &judge_probe(&m, "R01")));
    assert_eq!(
        reasons(&judge(
            &m,
            &map,
            "R01",
            &[r01.clone(), r01.clone(), r01.clone()]
        )),
        ["OVER_BUDGET"]
    );
    let mut padded = ideal(&m, &map, &judge_probe(&m, "R01"));
    padded["warnings"] = json!(["x".repeat(12 * 1024)]);
    assert_eq!(
        reasons(&judge(&m, &map, "R01", &[search(&padded)])),
        ["OVER_BUDGET"]
    );
}

fn judge_probe(m: &Manifest, id: &str) -> Probe {
    m.probes()
        .find(|(_, p)| p.probe == id)
        .map(|(_, p)| p.clone())
        .expect("probe")
}

#[test]
fn nfd_text_and_a_read_on_chunk_still_count() {
    let m = manifest();
    let map = mapping(&m);
    // Excerpts in NFD are compared in NFC.
    let mut nfd = ideal(&m, &map, &judge_probe(&m, "R01"));
    for hit in nfd["hits"].as_array_mut().expect("hits") {
        let text: String = hit["excerpt"].as_str().expect("excerpt").nfd().collect();
        hit["excerpt"] = json!(text);
    }
    let verdict = judge(&m, &map, "R01", &[search(&nfd)]);
    assert!(verdict.pass, "{verdict:?}");

    // A group missing from the excerpts is completed by one get_chunk.
    let only_rule = reply("ok", vec![line3_hit(&m, &map, "A1")]);
    let window = json!({
        "doc_id": map.get("B1").expect("B1").doc_id,
        "revision": map.get("B1").expect("B1").revisions["r1"],
        "locator": { "line_start": 3, "line_end": 3 },
        "text": m.sources["B1"].line3,
    });
    let turn = [
        search(&only_rule),
        Call::Get(serde_json::to_string(&window).expect("json")),
    ];
    let verdict = judge(&m, &map, "R01", &turn);
    assert!(verdict.pass, "{verdict:?}");
}

#[test]
fn the_manifest_refuses_unknown_fields_and_sources() {
    let original: Value = serde_json::from_str(MANIFEST).expect("json");
    let mut extra = original.clone();
    extra["cases"][0]["probes"][0]["must_containn"] = json!(["typo"]);
    assert!(Manifest::parse(&extra.to_string()).is_err());
    let mut unknown = original.clone();
    unknown["cases"][0]["store"][0] = json!("Z9");
    assert!(Manifest::parse(&unknown.to_string()).is_err());
    let mut outside = original;
    outside["cases"][0]["store"] = json!(["A1"]);
    assert!(
        Manifest::parse(&outside.to_string()).is_err(),
        "an accepted source must be in the case store"
    );
}
