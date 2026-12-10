#!/usr/bin/env python3
"""Validates corp.schema.json, the loaded fixture and corp.questions.json against Neo4j.

Talks to Neo4j's HTTP API from inside the container (no published ports needed):
    python3 eval/validate.py [--container trail-eval-neo4j] [--load] [--dump]
--load  loads corp.fixture.cypher first;  --dump  prints every reference result.
"""
import collections
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ARGS = sys.argv[1:]
CONTAINER = ARGS[ARGS.index("--container") + 1] if "--container" in ARGS else "trail-eval-neo4j"
PYTYPE = {"string": str, "int": int, "float": float, "bool": bool, "list<string>": list}
CATEGORIES = ["direction", "property", "relprop", "multihop", "aggregate", "negation_optional"]
failures = []


def check(ok, message):
    if not ok:
        failures.append(message)
        print("FAIL", message)


def run(statement):
    """Returns (columns, rows, notifications, errors, contains_updates)."""
    payload = json.dumps({"statements": [{"statement": statement, "includeStats": True}]})
    out = subprocess.run(
        ["docker", "exec", CONTAINER, "wget", "-qO-", "--header=Content-Type: application/json",
         "--post-data=" + payload, "http://localhost:7474/db/neo4j/tx/commit"],
        capture_output=True, text=True, check=True).stdout
    body = json.loads(out)
    if body["errors"]:
        return [], [], body.get("notifications", []), body["errors"], False
    result = body["results"][0]
    stats = result.get("stats", {})
    return (result["columns"], [d["row"] for d in result["data"]],
            body.get("notifications", []), [], stats.get("contains_updates", False))


def type_ok(value, typ):
    if typ == "list<string>":
        return isinstance(value, list) and all(isinstance(v, str) for v in value)
    if typ in ("int", "float"):
        return type(value) is PYTYPE[typ]
    return isinstance(value, PYTYPE[typ])


# ---- schema shape
schema = json.load(open(os.path.join(HERE, "corp.schema.json")))
check(set(schema) == {"nodes", "edges"}, "schema has keys other than nodes/edges")
nodes, edges = schema["nodes"], schema["edges"]
check(50 <= len(nodes) <= 60, f"{len(nodes)} labels")
check(80 <= len(edges) <= 100, f"{len(edges)} edges")
edge_props = {}
for e in edges:
    check(set(e) <= {"type", "from", "to", "props", "roles"}, f"edge keys {e}")
    check(e["from"] in nodes and e["to"] in nodes, f"edge end not a label: {e}")
    key = (e["from"], e["type"], e["to"])
    check(key not in edge_props, f"duplicate edge {key}")
    edge_props[key] = e.get("props", {})
self_edges = [k for k in edge_props if k[0] == k[2]]
by_type = collections.Counter(k[1] for k in edge_props)
check(len(self_edges) >= 10, "fewer than 10 self-edges")
check(sum(1 for p in edge_props.values() if p) >= 12, "fewer than 12 edges with properties")

# ---- fixture
if "--load" in ARGS:
    with open(os.path.join(HERE, "corp.fixture.cypher")) as f:
        subprocess.run(["docker", "exec", "-i", CONTAINER, "cypher-shell", "--format", "plain"],
                       stdin=f, check=True)

_, node_rows, _, errors, _ = run("MATCH (n) RETURN labels(n), properties(n)")
check(not errors, f"node scan: {errors}")
label_count = collections.Counter()
for labels, props in node_rows:
    check(len(labels) == 1 and labels[0] in nodes, f"node labels not in schema: {labels}")
    if len(labels) != 1 or labels[0] not in nodes:
        continue
    label = labels[0]
    label_count[label] += 1
    check(set(props) == set(nodes[label]), f"{label} properties {sorted(props)} differ from schema")
    for k, v in props.items():
        if k in nodes[label]:
            check(type_ok(v, nodes[label][k]), f"{label}.{k} = {v!r} is not {nodes[label][k]}")
check(250 <= len(node_rows) <= 450, f"{len(node_rows)} nodes")
for label in nodes:
    check(label_count[label] >= 3, f"label {label} has {label_count[label]} nodes")

_, rel_rows, _, errors, _ = run("MATCH (a)-[r]->(b) RETURN labels(a)[0], type(r), labels(b)[0], properties(r)")
check(not errors, f"relationship scan: {errors}")
edge_count = collections.Counter()
for a, t, b, props in rel_rows:
    key = (a, t, b)
    check(key in edge_props, f"relationship {key} not in schema")
    if key not in edge_props:
        continue
    edge_count[key] += 1
    check(set(props) == set(edge_props[key]), f"{key} properties {sorted(props)} differ from schema")
    for k, v in props.items():
        if k in edge_props[key]:
            check(type_ok(v, edge_props[key][k]), f"{key}.{k} = {v!r} is not {edge_props[key][k]}")
for key in edge_props:
    check(edge_count[key] >= 2, f"edge {key} has {edge_count[key]} instances")
print(f"schema: {len(nodes)} labels, {len(edges)} edges ({len(self_edges)} self-edges, "
      f"{sum(1 for n in by_type.values() if n > 1)} reused types, "
      f"{sum(1 for p in edge_props.values() if p)} with properties)")
print(f"data:   {len(node_rows)} nodes, {len(rel_rows)} relationships")

# ---- questions
questions = json.load(open(os.path.join(HERE, "corp.questions.json")))
check(len(questions) == 48, f"{len(questions)} questions")
check(len({q["id"] for q in questions}) == len(questions), "duplicate question ids")
per_category = collections.Counter(q["category"] for q in questions)
for c in CATEGORIES:
    check(per_category[c] == 8, f"category {c} has {per_category[c]} questions")
check(set(per_category) == set(CATEGORIES), f"unknown categories {set(per_category) - set(CATEGORIES)}")
# code-form identifiers: CamelCase labels, relationship types, snake_case properties
identifiers = {l for l in nodes if re.search(r"[a-z][A-Z]", l)} | {e["type"] for e in edges}
identifiers |= {p for props in list(nodes.values()) + list(edge_props.values()) for p in props if "_" in p}
variable_length = 0
for q in questions:
    qid = q["id"]
    check(set(q) == {"id", "category", "question", "cypher", "ordered"}, f"{qid}: keys")
    check(isinstance(q["ordered"], bool), f"{qid}: ordered is not a bool")
    prose = re.sub(r"'[^']*'", "''", q["question"])  # literals may contain anything
    leaked = [i for i in identifiers if re.search(r"(?<![\w-])" + re.escape(i) + r"(?![\w-])", prose)]
    check(not leaked, f"{qid}: question names schema identifiers {leaked}")
    check(not re.search(r"\b(CREATE|MERGE|DELETE|SET|REMOVE|CALL|apoc)\b", q["cypher"]), f"{qid}: not plain read-only")
    check(("ORDER BY" in q["cypher"].rsplit("RETURN", 1)[-1]) == q["ordered"], f"{qid}: ordered flag and ORDER BY disagree")
    if re.search(r"\[[^\]]*\*", q["cypher"]) or "shortestPath" in q["cypher"]:
        variable_length += 1
    columns, rows, notes, errors, updates = run(q["cypher"])
    check(not errors, f"{qid}: {errors}")
    check(not notes, f"{qid}: notifications on run: {[n['code'] for n in notes]}")
    check(not updates, f"{qid}: query writes")
    check(1 <= len(rows) <= 25, f"{qid}: {len(rows)} rows")
    check(all(v is not None for r in rows for v in r), f"{qid}: null in reference result")
    check(all(not isinstance(v, float) or round(v, 2) == v for r in rows for v in r), f"{qid}: long decimals")
    _, _, notes, errors, _ = run("EXPLAIN " + q["cypher"])
    check(not errors, f"{qid}: EXPLAIN {errors}")
    check(not notes, f"{qid}: EXPLAIN notifications: {[n['code'] + ' ' + n['description'] for n in notes]}")
    if "--dump" in ARGS:
        print(f"\n{qid} [{q['category']}{', ordered' if q['ordered'] else ''}] {q['question']}\n  {columns}")
        for r in rows:
            print("  ", r)
check(variable_length <= 4, f"{variable_length} variable-length questions")
print(f"questions: {len(questions)} ({dict(per_category)}), {variable_length} variable-length")
print("FAILED: %d problem(s)" % len(failures) if failures else "OK")
sys.exit(1 if failures else 0)
