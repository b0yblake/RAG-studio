"""Offline illustration of three lexical retrieval variants. Python 3.10+, stdlib, SQLite FTS5.
No network or credentials. Run directly to print aggregate and per-case results as JSON.
This is not the RAG Studio runtime or a product acceptance test.
"""
from __future__ import annotations

import hashlib
import json
import sqlite3
import unicodedata
from pathlib import Path

FIXTURE = Path(__file__).with_name("fixture.json")
K = 3


def check(condition, msg):
    if not condition:
        raise ValueError(msg)


def fold(text):
    normalized = unicodedata.normalize("NFD", text.casefold().replace("đ", "d"))
    return "".join(c for c in normalized if unicodedata.category(c) != "Mn")


def visible(row, ctx):
    return (
        row["project"] == ctx["project"]
        and row["role"] in ctx["roles"]
        and ctx["channel"] in row["channels"]
        and row["state"] == "published"
        and row.get("from", "0001-01-01") <= ctx["as_of"] < row.get("until", "9999-12-31")
    )


def make_index(rows, include_path):
    db = sqlite3.connect(":memory:")
    db.execute("""CREATE VIRTUAL TABLE ft USING fts5(
        ident UNINDEXED, title, section, body, tokenize='unicode61 remove_diacritics 2'
    )""")
    for r in rows.values():
        section = r["section"] if include_path else ""
        db.execute("INSERT INTO ft VALUES(?,?,?,?)",
                   (r["id"], fold(r["title"]), fold(section), fold(r["body"])))
    return db


def search(db, query):
    # Fixed lexical probe: every term required. Quote literal phrases, no raw FTS syntax.
    terms = [t for t in fold(query).split() if any(c.isalnum() for c in t)]
    if not terms:
        return []
    expr = " AND ".join('"' + t.replace('"', '""') + '"' for t in terms)
    cur = db.execute("""SELECT ident FROM ft WHERE ft MATCH ?
                        ORDER BY bm25(ft,0,2,1,1), ident LIMIT ?""", (expr, K))
    return [x[0] for x in cur]


def attach_required(ranked, allowed):
    # Only reviewed dependencies. Never infer a hidden dependency from a failed search.
    # Do not release an incomplete primary when its mandatory dependency is unavailable.
    output = []
    for rid in ranked:
        links = allowed[rid]["requires"]
        if any(x not in allowed or allowed[x]["requires"] for x in links):
            continue
        bundle = list(dict.fromkeys([rid, *links]))
        add = [x for x in bundle if x not in output]
        if len(output) + len(add) <= K:
            output.extend(add)
    return output


def encode(ids, allowed, include_path):
    # Actual escaped UTF-8 payload of the small lab hits array, not an MCP envelope.
    hits = []
    for key in ids:
        r = allowed[key]
        hit = {k: r[k] for k in ("id", "file", "revision", "line", "title")}
        if include_path:
            hit["section"] = r["section"]
        hit["excerpt"] = r["body"]
        check(len(hit["excerpt"]) <= 520, "Fixture too long")
        hits.append(hit)
    return json.dumps(hits, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def algo(mode, allowed, probes):
    db = make_index(allowed, mode != "A")
    try:
        observed = []
        for key, query in probes:
            ids = search(db, query)
            check(ids == search(db, query), "Unstable ordering")
            if mode == "C":
                ids = attach_required(ids, allowed)
            check(len(ids) <= K and len(ids) == len(set(ids)), "Invalid top-k")
            observed.append((key, ids, len(encode(ids, allowed, mode != "A"))))
        return observed
    finally:
        db.close()


def grade(observed, expected):
    report = []
    for key, ids, size in observed:
        need = set(expected[key]["required"])
        report.append(dict(case=key, returned=ids, missing=sorted(need - set(ids)),
                           hit=bool(need.intersection(ids)) if need else None,
                           complete=need.issubset(ids) if need else None,
                           correct_empty=not ids if not need else None, bytes=size))
    positive = [x for x in report if x["hit"] is not None]
    multi = [x for x in positive if len(expected[x["case"]]["required"]) > 1]
    empty = [x for x in report if x["hit"] is None]
    return dict(queries=len(positive), hit_at_3=sum(x["hit"] for x in positive),
                complete_at_3=sum(x["complete"] for x in positive),
                multi=len(multi), multi_hit=sum(x["hit"] for x in multi),
                multi_complete=sum(x["complete"] for x in multi),
                multi_bytes=sum(x["bytes"] for x in multi),
                negatives=len(empty), correct_empty=sum(x["correct_empty"] for x in empty),
                positive_bytes=sum(x["bytes"] for x in positive), details=report)


def unicode_probe():
    db = sqlite3.connect(":memory:")
    out = {}
    try:
        for name, tok, fn in [("default", "unicode61", str),
                              ("diacritics_2", "unicode61 remove_diacritics 2", str),
                              ("folded", "unicode61 remove_diacritics 2", fold)]:
            db.execute(f"CREATE VIRTUAL TABLE probe USING fts5(body, tokenize='{tok}')")
            db.execute("INSERT INTO probe VALUES (?)", (fn("đối soát nội bộ"),))
            out[name] = {q: bool(db.execute(
                "SELECT 1 FROM probe WHERE probe MATCH ?", (fn(q),)).fetchone())
                for q in ("noi bo", "doi soat noi bo")}
            db.execute("DROP TABLE probe")
    finally:
        db.close()
    return out


def main():
    data = FIXTURE.read_bytes()
    src = json.loads(data)
    allowed = {r["id"]: r for r in src["corpus"] if visible(r, src["context"])}
    expected = {r["id"]: r for r in src["cases"]}
    check(len({r["id"] for r in src["corpus"]}) == len(src["corpus"]), "Duplicate source ID")
    check(len(expected) == len(src["cases"]) and expected, "Missing or duplicate cases")
    for case in expected.values():
        check(set(case["required"]).issubset(allowed), "Invalid label")
    probes = [(r["id"], r["query"]) for r in src["cases"]]
    results = {m: grade(algo(m, allowed, probes), expected) for m in ("A", "B", "C")}
    for result in results.values():
        check(result["correct_empty"] == result["negatives"], "Negative fixture failed")
    # Negative control for grader: a correct main rule still fails completeness.
    mock = grade([("Z01", ["PAY-MAIN"], 0)], expected)
    check(mock["hit_at_3"] == 1 and mock["complete_at_3"] == 0, "Broken grader")
    # Dependency removed between two attempts: the bundle must not fall back to a partial rule.
    reduced = {k: v for k, v in allowed.items() if k != "EX-PAY"}
    check(attach_required(["PAY-MAIN"], reduced) == [], "Invalid dependency accepted")
    check(attach_required(["PAY-MAIN", "EX-PAY"], allowed) == ["PAY-MAIN", "EX-PAY"],
          "Duplicate evidence")
    check(results["C"]["complete_at_3"] == results["C"]["queries"], "Review fixture or ranking")
    # A counterfactual for independent lookups, not a claim about tokens, prompt caches
    # or billing. Use the same UTF-8 JSON fields and same visible sources in both arms.
    # The full array is only measured in memory. No document is sent to any model.
    one_full_array = len(encode(list(allowed), allowed, include_path=True))
    positive_queries = results["C"]["queries"]
    all_bytes = one_full_array * positive_queries
    retrieved_bytes = results["C"]["positive_bytes"]
    check(all_bytes > 0, "Missing payload comparison baseline")
    payload = dict(
        positive_queries=positive_queries,
        eligible_per_query=len(allowed),
        all_eligible_once_bytes=one_full_array,
        all_eligible_repeated_bytes=all_bytes,
        retrieved_c_bytes=retrieved_bytes,
        difference_bytes=all_bytes - retrieved_bytes,
        reduction_pct=round(100 * (all_bytes - retrieved_bytes) / all_bytes, 2),
    )
    print(json.dumps(dict(fixture_sha256=hashlib.sha256(data).hexdigest(),
                          sqlite=sqlite3.sqlite_version, scope="synthetic_lexical_only",
                          rows=len(src["corpus"]), eligible=len(allowed),
                          unicode_probe=unicode_probe(), payload=payload, results=results),
                     ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
