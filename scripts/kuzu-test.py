#!/usr/bin/env python3
"""Run the live cases against Kuzu, to see how far the generated Cypher
travels beyond Neo4j. Like memgraph-test.sh, a case passes when it runs and
returns as many rows as Neo4j did (the .expected file). This is a
compatibility report, not part of the test suite: it always exits 0 unless
Kuzu cannot be set up.

Kuzu wants typed tables before data, so each suite gets a fresh database in
a temp dir with tables generated from the schema JSON:
  - every node table gets a extra `kuzu_pk SERIAL PRIMARY KEY` (the schemas
    declare no keys, and no property is unique across all fixtures);
  - a Kuzu node has exactly one label, so a fixture node `(x:A:B {...})` is
    stored as `A` only: label `B` and any property `A` does not declare are
    dropped (the script prints what it dropped).

    scripts/kuzu-test.py            run and report
    scripts/kuzu-test.py -v         also print the Cypher of non-passing cases
"""
import glob, json, os, re, shutil, subprocess, sys, tempfile  # noqa: E401

try:
    import kuzu
except ImportError:
    sys.exit("kuzu is not installed: run `pip install kuzu` (in a venv) and try again")

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TRAIL = os.environ.get("TRAIL", os.path.join(ROOT, "target", "debug", "trail"))
VERBOSE = "-v" in sys.argv[1:]
SCALARS = {"string": "STRING", "int": "INT64", "float": "DOUBLE", "bool": "BOOL"}


def kuzu_type(t):
    t = t.strip().lower()
    if t.startswith("list of "):
        return kuzu_type(t[len("list of "):]) + "[]"
    return SCALARS.get(t, "STRING")


def ddl(schema):
    """CREATE NODE/REL TABLE statements for a Trail schema."""
    out = []
    for label, props in schema["nodes"].items():
        cols = [f"`{p}` {kuzu_type(t)}" for p, t in props.items()]
        cols.append("`kuzu_pk` SERIAL PRIMARY KEY")
        out.append(f"CREATE NODE TABLE `{label}`({', '.join(cols)})")
    # One rel table per type; a type used between several label pairs
    # becomes one table with several FROM/TO pairs.
    rels = {}
    for e in schema["edges"]:
        pairs, props = rels.setdefault(e["type"], ([], {}))
        pairs.append(f"FROM `{e['from']}` TO `{e['to']}`")
        props.update(e.get("props") or {})
    for name, (pairs, props) in rels.items():
        cols = pairs + [f"`{p}` {kuzu_type(t)}" for p, t in props.items()]
        out.append(f"CREATE REL TABLE `{name}`({', '.join(cols)})")
    return out


def adapt_fixture(text, schema, lost):
    """Neo4j fixture -> statements Kuzu can load. Records what is dropped."""
    def node(m):
        var, labels, props = m.group(1), m.group(2).split(":")[1:], m.group(3) or ""
        first, known = labels[0], schema["nodes"].get(labels[0], {})
        kept = []
        for key, value in re.findall(r'(\w+):\s*("[^"]*"|\[[^\]]*\]|[^,}]+)', props):
            if key in known:
                kept.append(f"{key}: {value.strip()}")
            else:
                lost.append(f"{var}: property {key} (not declared on {first})")
        if len(labels) > 1:
            lost.append(f"{var}: label(s) {':'.join(labels[1:])} (stored as {first} only)")
        body = " {" + ", ".join(kept) + "}" if kept else ""
        return f"(`{var}`:`{first}`{body})"

    statements = []
    for stmt in text.split(";"):
        stmt = stmt.strip()
        # The database is new, so the fixture's leading wipe is not needed.
        if not stmt or stmt.upper().startswith("MATCH (N) DETACH DELETE"):
            continue
        stmt = re.sub(r"\((\w+)((?::\w+)+)\s*(\{[^}]*\})?\)", node, stmt)
        # Variables are quoted because Kuzu reserves some (`cast`), and so
        # are rel types (`CONTAINS`).
        stmt = re.sub(r"\((\w+)\)", r"(`\1`)", stmt)
        statements.append(re.sub(r"\[:(\w+)", r"[:`\1`", stmt))
    return statements


class Suite:
    def __init__(self, cases, schema_path):
        self.cases, self.schema_path = cases, schema_path
        with open(schema_path) as f:
            self.schema = json.load(f)
        self.lost = []
        with open(os.path.join(cases, "fixture.cypher")) as f:
            self.fixture = adapt_fixture(f.read(), self.schema, self.lost)
        self.dir = self.db = self.conn = None

    def fresh(self):
        """A new database holding just the fixture."""
        self.close()
        self.dir = tempfile.mkdtemp(prefix="trail-kuzu-")
        self.db = kuzu.Database(os.path.join(self.dir, "db"))
        self.conn = kuzu.Connection(self.db)
        for stmt in ddl(self.schema) + self.fixture:
            self.conn.execute(stmt)

    def close(self):
        self.conn = self.db = None
        if self.dir:
            shutil.rmtree(self.dir, ignore_errors=True)


def row_count(result):
    if isinstance(result, list):  # several statements: the last one counts
        result = result[-1]
    n = 0
    while result.has_next():
        result.get_next()
        n += 1
    return n


def compile_case(case, schema_path):
    base = case[: -len(".trail")]
    flags = []
    if os.path.exists(base + ".flags"):
        with open(base + ".flags") as f:
            flags = f.readline().split()
    done = subprocess.run([TRAIL, "compile", case, "-s", schema_path] + flags,
                          capture_output=True, text=True)
    if done.returncode != 0:
        return None, flags, done.stderr
    cypher = done.stdout.strip()
    # Same as the Memgraph script: write the parameters into the query.
    if os.path.exists(base + ".params"):
        with open(base + ".params") as f:
            for line in f:
                if " =>" in line:
                    key, value = line.rstrip("\n").split(" =>", 1)
                    cypher = cypher.replace("$" + key, value.strip())
    return cypher, flags, ""


def one_line(text):
    return " ".join(str(text).split())[:150]


def main():
    if not os.path.exists(TRAIL):
        sys.exit(f"{TRAIL} not found: run `cargo build` first (or set TRAIL=/path/to/trail)")
    ran = same = differ = rejected = 0
    for cases, schema_path in [("tests/neo4j", "examples/movies.schema.json"),
                               ("tests/shop", "examples/shop.schema.json")]:
        suite = Suite(os.path.join(ROOT, cases), os.path.join(ROOT, schema_path))
        try:
            suite.fresh()
        except Exception as e:  # noqa: BLE001 - any failure here means no report
            print(f"Kuzu could not load {cases}: {one_line(e)}", file=sys.stderr)
            sys.exit(2)
        before = (ran, same, differ, rejected)
        loaded = [suite.conn.execute(f"MATCH {p} RETURN count(*)").get_next()[0] for p in ("(n)", "()-[r]->()")]
        print(f"{cases}: loaded {loaded[0]} nodes, {loaded[1]} relationships")
        for item in suite.lost:
            print(f"LOST     {cases}/fixture: {item}")
        for case in sorted(glob.glob(os.path.join(suite.cases, "*.trail"))):
            base = case[: -len(".trail")]
            label = f"{os.path.basename(cases)}/{os.path.basename(base)}"
            cypher, flags, error = compile_case(case, suite.schema_path)
            if cypher is None:
                print(f"SKIPPED  {label}: trail compile failed: {one_line(error)}")
                continue
            ran += 1
            status = None
            try:
                got = row_count(suite.conn.execute(cypher))
            except Exception as e:  # noqa: BLE001 - Kuzu raises plain RuntimeError
                rejected += 1
                status = f"REJECTED {label}: {one_line(e)}"
            else:
                want = 0
                if os.path.exists(base + ".expected"):
                    with open(base + ".expected") as f:
                        want = max(len(f.read().splitlines()) - 1, 0)  # minus the header
                if os.path.exists(base + ".accept") or not os.path.exists(base + ".expected") or got == want:
                    same += 1
                else:
                    differ += 1
                    status = f"DIFFERS  {label}: {got} rows, Neo4j gave {want}"
            if status:
                print(status)
                if VERBOSE:
                    print("    " + cypher.replace("\n", "\n    "))
            if any(flag.startswith("--allow-") for flag in flags):
                suite.fresh()  # the case may have written: start over
        suite.close()
        n = [now - was for now, was in zip((ran, same, differ, rejected), before)]
        print(f"{cases}: {n[0]} cases, {n[1]} same row count, {n[2]} differed, {n[3]} rejected")
    print(f"Kuzu {kuzu.__version__}: {ran} cases, {same} ran with the same row count, "
          f"{differ} differed, {rejected} rejected")


if __name__ == "__main__":
    main()
