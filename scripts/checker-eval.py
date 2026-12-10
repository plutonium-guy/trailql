#!/usr/bin/env python3
"""Does checking a query before it runs make a model's answers more often right?

Two arms answer the same questions over the big schema in eval/:

  trail   the model writes Trail; the compiler checks it against the schema
          and its errors go back to the model
  cypher  the model writes Cypher; Neo4j plans it (EXPLAIN) and its errors
          and warnings (unknown label, type or property) go back to the model

Either arm may repair a rejected query up to REPAIRS times. The first query
that passes its check is run, and its rows are compared with the reference
query's. Nothing about the rows is ever fed back: a query that passes the
check and returns the wrong rows is a wrong answer nobody was told about.

    docker run -d --name trail-eval-neo4j -e NEO4J_AUTH=none neo4j:5-community
    python3 eval/validate.py --load
    scripts/checker-eval.py --models haiku,sonnet --trials 3

Needs the `claude` command. Results go to eval/results/<model>.json.
"""
import argparse
import collections
import json
import re
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TRAIL = ROOT / "target/debug/trail"
SCHEMA = ROOT / "eval/corp.schema.json"
CONTAINER = "trail-eval-neo4j"
REPAIRS = 2
ARMS = ("trail", "cypher")

ONLY = ("\n\nWrite names and numbers from the question into the query as literals, not parameters."
        "\nReply with the query only: no explanation, no code fence.")


def sh(args, stdin=None):
    return subprocess.run(args, input=stdin, capture_output=True, text=True)


def ask(model, system, prompt):
    for _ in range(3):
        done = sh(["claude", "-p", "--model", model, "--system-prompt", system, "--tools", "",
                   "--disable-slash-commands", "--strict-mcp-config", "--setting-sources", ""],
                  stdin=prompt)
        lines = [l for l in done.stdout.strip().splitlines() if not l.startswith("```")]
        text = "\n".join(lines).strip()
        if done.returncode == 0 and text:
            return text
    return ""


def neo4j(statement):
    """Returns (rows, notifications, error message or None)."""
    payload = json.dumps({"statements": [{"statement": statement}]})
    done = sh(["docker", "exec", CONTAINER, "wget", "-qO-",
               "--header=Content-Type: application/json", "--post-data=" + payload,
               "http://localhost:7474/db/neo4j/tx/commit"])
    if done.returncode != 0:
        return None, [], f"could not reach the database: {done.stderr.strip()}"
    body = json.loads(done.stdout)
    notes = body.get("notifications", [])
    if body["errors"]:
        return None, notes, "; ".join(e["message"] for e in body["errors"])
    return [d["row"] for d in body["results"][0]["data"]], notes, None


def norm(value):
    """Numbers compare by value (3 and 3.0 are one answer); order inside a row matters."""
    if isinstance(value, bool) or value is None or isinstance(value, str):
        return value
    if isinstance(value, (int, float)):
        return round(float(value), 6)
    if isinstance(value, list):
        return [norm(v) for v in value]
    if isinstance(value, dict):
        return {k: norm(v) for k, v in sorted(value.items())}
    return value


def table(rows, ordered):
    rows = [json.dumps([norm(v) for v in row], sort_keys=True) for row in rows]
    return rows if ordered else sorted(rows)


WRITES = re.compile(r"\b(CREATE|MERGE|DELETE|SET|REMOVE|DROP|LOAD|CALL)\b", re.I)


def check_trail(query):
    """Returns (cypher or None, feedback, kinds of error)."""
    done = sh([str(TRAIL), "compile", "--json", "-s", str(SCHEMA)], stdin=query)
    report = json.loads(done.stdout)
    if report["ok"]:
        return report["cypher"], None, []
    errors = [{k: e[k] for k in ("code", "message", "hint", "line", "column") if e.get(k)}
              for e in report["errors"]]
    return (None, "The compiler rejected it:\n" + json.dumps(errors, indent=1),
            [e["code"] for e in errors])


def check_cypher(query):
    if WRITES.search(re.sub(r"'[^']*'|\"[^\"]*\"", "", query)):
        return None, "The database is read-only: write a query that only reads.", ["write"]
    _, notes, error = neo4j("EXPLAIN " + query)
    if error:
        return None, f"The database rejected it: {error}", ["error"]
    warnings = [n for n in notes if n.get("severity") == "WARNING"]
    if warnings:
        text = "\n".join(f"- {n['title']} {n['description']}" for n in warnings)
        return (None, f"The database planned it with warnings:\n{text}",
                [n["code"].rsplit(".", 1)[-1] for n in warnings])
    return query, None, []


def attempt_arm(model, arm, system, question, want, ordered):
    language = "Trail" if arm == "trail" else "Cypher"
    check = check_trail if arm == "trail" else check_cypher
    prompt = f"Write a {language} query for: {question}{ONLY}"
    out = {"attempts": 0, "rejections": [], "right": False, "ran": False,
           "first_right": False, "first_passed": False, "query": ""}
    for attempt in range(1 + REPAIRS):
        query = ask(model, system, prompt)
        out["attempts"] = attempt + 1
        out["query"] = query
        runnable, feedback, kinds = check(query)

        # What the first try would have returned had nothing checked it.
        if attempt == 0:
            out["first_passed"] = runnable is not None
            raw = runnable
            if raw is None and arm == "cypher" and kinds not in (["write"], ["error"]):
                raw = query
            if raw is not None:
                rows, _, error = neo4j(raw)
                out["first_right"] = error is None and table(rows, ordered) == want

        if runnable is not None:
            rows, _, error = neo4j(runnable)
            if error is None:
                out["ran"] = True
                out["right"] = table(rows, ordered) == want
                out["rows"] = len(rows)
                return out
            feedback, kinds = f"The database rejected it when run: {error}", ["runtime"]
        out["rejections"].append({"query": query, "feedback": feedback, "kinds": kinds})
        prompt = (f"Write a {language} query for: {question}\n\nYour last attempt was:\n{query}\n\n"
                  f"{feedback}\n\nSend the corrected query.{ONLY}")
    return out


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--models", default="haiku")
    args.add_argument("--trials", type=int, default=3)
    args.add_argument("--workers", type=int, default=8)
    args.add_argument("--only", default="", help="comma-separated question ids")
    args.add_argument("--arms", default=",".join(ARMS), help="trail, cypher or both")
    args.add_argument("--tag", default="", help="suffix for the results file name")
    args = args.parse_args()

    questions = json.loads((ROOT / "eval/corp.questions.json").read_text())
    if args.only:
        questions = [q for q in questions if q["id"] in args.only.split(",")]
    guide = sh([str(TRAIL), "prompt", "-s", str(SCHEMA)]).stdout
    systems = {
        "trail": guide,
        "cypher": "You write graph queries in Cypher for Neo4j 5.\n"
                  "Use only labels, relationship types and properties from the schema, spelled "
                  "exactly as there.\n" + guide[guide.index("\nSchema\n"):],
    }
    for q in questions:
        rows, _, error = neo4j(q["cypher"])
        assert error is None, (q["id"], error)
        q["want"] = table(rows, q["ordered"])

    out_dir = ROOT / "eval/results"
    out_dir.mkdir(exist_ok=True)
    for model in args.models.split(","):
        arms = args.arms.split(",")
        jobs = [(q, arm, trial) for q in questions for arm in arms for trial in range(args.trials)]

        def work(job):
            q, arm, trial = job
            result = attempt_arm(model, arm, systems[arm], q["question"], q["want"], q["ordered"])
            return {"id": q["id"], "category": q["category"], "arm": arm, "trial": trial, **result}

        with ThreadPoolExecutor(args.workers) as pool:
            results = list(pool.map(work, jobs))
        (out_dir / f"{model}{args.tag}.json").write_text(json.dumps(results, indent=1))
        report(model, results)


def report(model, results):
    print(f"\n## {model}: {len({r['id'] for r in results})} questions, "
          f"{1 + max(r['trial'] for r in results)} trials\n")
    header = ("arm", "n", "right 1st try", "passed check 1st", "right in the end",
              "wrong, unflagged", "no query passed")
    print(" | ".join(header))
    groups = collections.defaultdict(list)
    for r in results:
        groups[("all", r["arm"])].append(r)
        groups[(r["category"], r["arm"])].append(r)
    for (group, arm), rs in sorted(groups.items()):
        n = len(rs)
        print(" | ".join(str(x) for x in (
            f"{group}/{arm}", n,
            sum(r["first_right"] for r in rs),
            sum(r["first_passed"] for r in rs),
            sum(r["right"] for r in rs),
            sum(r["ran"] and not r["right"] for r in rs),
            sum(not r["ran"] for r in rs))))
    kinds = collections.defaultdict(collections.Counter)
    for r in results:
        for rejection in r["rejections"]:
            kinds[r["arm"]].update(rejection["kinds"])
    for arm, counts in kinds.items():
        print(f"\n{arm} rejections by kind: {dict(counts.most_common())}")


if __name__ == "__main__":
    main()
