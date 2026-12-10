# Trail

A graph query language that reads like SQL and compiles to Cypher. It checks
every query against your schema before a database sees it, which is what
makes it safe to hand to a language model.

```trail
from p: Person {name: $actor}
join p ACTED_IN m: Movie
join d: Person DIRECTED m
select d.name, count(m) as films
having films >= 2
order by films desc
limit 5
```

compiles to

```cypher
MATCH (p:Person {name: $actor})
MATCH (p)-[:ACTED_IN]->(m:Movie)
MATCH (d:Person)-[:DIRECTED]->(m)
WITH d.name AS `d.name`, count(m) AS films
WHERE films >= 2
RETURN `d.name`, films
ORDER BY films DESC
LIMIT 5
```

`from`, `where`, `select`, `having`, `order by`, `limit` mean what they do in
SQL. The one new idea is the `join`: it follows a named relationship instead
of matching keys, and when you leave the direction out Trail reads it from
the schema. SQL's clause order (`select ... from ... join ... where ...
group by ...`) is accepted too.

## Why

| Cypher problem | Trail answer |
|---|---|
| ASCII-art patterns `(a)-[:R]->(b)` with easy-to-flip arrows | `join a R b`; direction comes from the schema, or from a plain word (`out`, `in`, `any`) |
| Misspelled or invented labels, types and properties are only warnings, and the query returns nothing | Errors at compile time, with "did you mean" and the list of what exists |
| A relationship's property asked of a node (`p.quantity`) silently gives `null` | Error, with the line that names the relationship |
| `"1950"` compared with a number is silently false | Type error, from the schema's property types |
| `WITH` / `WHERE` / aggregation rules are subtle | `select` in the middle is a step; `where` after it filters the step; `having` filters the result |
| SQL habits (`group by p` while selecting `p.name`) change the answer without notice | `group by` is optional, and checked against what `select` really groups by |
| Models paste user values into query text, or write when they should only read | `$params` are first class; write clauses and procedure calls are rejected unless switched on |

## Install

Download a binary for Linux, macOS or Windows from the
[releases page](https://github.com/plutonium-guy/trailql/releases), unpack
it and put `trail` on your path. Each archive has a `.sha256` beside it.

Or build it, with a Rust toolchain (1.88 or later):

```sh
cargo install --git https://github.com/plutonium-guy/trailql   # the latest
cargo install --path .                                         # from a checkout
```

## Use

```sh
trail compile query.trail --schema schema.json   # print Cypher
trail compile -e 'from p: Person select p.name' -s schema.json
cat query.trail | trail compile -s schema.json   # standard input
trail check query.trail -s schema.json           # validate only
trail prompt -s schema.json                      # text to give a model
trail from-cypher query.cypher                   # Cypher back to Trail
trail fmt query.trail                            # rewrite in the one standard spelling
trail schema --url http://localhost:7474 > schema.json   # build the schema file from a running Neo4j
trail compile query.trail -s schema.json --dialect memgraph   # Cypher as Memgraph takes it
```

`trail schema` reads the password from the environment (`NEO4J_PASSWORD`,
or the variable named by `--password-env`), never from the command line.

Queries are read-only by default. These switches widen that, on `compile`,
`check` and `prompt` alike:

```sh
trail compile q.trail -s schema.json --allow-write    # create, link, merge, set, remove, delete, foreach
trail compile q.trail -s schema.json --allow-call     # call procedures
trail compile q.trail -s schema.json --allow-load     # load csv
trail compile q.trail -s schema.json --allow-schema   # indexes and constraints
trail compile q.trail -s schema.json --allow-all
```

Add `--json` to any command but `prompt` for machine-readable output:

```json
{
  "ok": false,
  "errors": [
    {
      "code": "E205",
      "message": "`Movie` has no property `titel`",
      "line": 3,
      "column": 10,
      "hint": "did you mean `title`?"
    }
  ]
}
```

Exit status: `0` the query is valid, `1` the query has errors, `2` the tool
could not run (unreadable file, invalid schema).

The schema is optional. Without it Trail still compiles, but checks only
syntax and variable use, and every join reads left to right.

## Cypher to Trail

```sh
$ trail from-cypher -e 'MATCH (a:Person {name: $n})-[:ACTED_IN]->(m)<-[:ACTED_IN]-(co) RETURN co.name'
join a: Person out ACTED_IN m in ACTED_IN co
where a.name = $n
select co.name
```

Directions are always written out, so the result compiles without a schema.
A multi-step pattern stays one chained `join`, which keeps Cypher's rule
that a pattern never uses one relationship twice; where two separate
patterns of a `MATCH` could, the converter adds `r1 <> r2`. Cypher that
Trail cannot say exactly (`SHORTEST 3`, a quantified pattern inside a
longer one) is refused with error `E301` and a hint, never converted
loosely.

## In the browser

Try it at <https://plutonium-guy.github.io/trailql/>. `web/` is a static page
that converts both ways as you type, using the same compiler built for
WebAssembly. Nothing leaves the page.

```sh
python3 -m http.server -d web 8000    # then open http://localhost:8000
scripts/build-web.sh                  # rebuild web/pkg after changing the compiler (needs wasm-pack)
```

## Using it with a language model

1. `trail prompt -s schema.json` prints the whole language plus your schema.
   Put it in the system prompt. It leaves out the write clauses unless you
   pass `--allow-write`.
2. Ask the model for a Trail query.
3. Run `trail compile --json -s schema.json`.
4. If `ok` is false, send the `errors` array back to the model and ask again.
   The hints are written to be acted on directly.
5. Run the resulting Cypher with the parameters you supply.

## As a library

```rust
use trailql::{compile, compile_with, Options, Schema};

let schema = Schema::from_json(&std::fs::read_to_string("schema.json")?)?;

// Writes need to be switched on explicitly.
let options = Options { allow_write: true, ..Options::default() };
let cypher = compile_with("create p: Person {name: $n}", Some(&schema), options);

// The other direction, and the formatter.
let trail = trailql::to_trail("MATCH (p:Person) RETURN p.name");
let tidy = trailql::format("select p.name from p:Person");

match compile("from p: Person select p.name", Some(&schema)) {
    Ok(cypher) => println!("{cypher}"),
    Err(errors) => {
        for e in errors {
            eprintln!("{} {}", e.code, e.message);
        }
    }
}
```

## Documentation

- [docs/language.md](docs/language.md): the full language, the schema file
  format and every error code.
- [docs/design.md](docs/design.md): what Trail is for, the decisions behind
  it, what it leaves out, and how the code is laid out.
- [examples/](examples/): two sample schemas and a query.

## Status

Version 0.7. Reads (joins, chains, optional chains and groups, variable-length and
shortest paths, quantified path patterns, aggregation with `having`, `case`,
lists, maps, map projections, `reduce`, pattern subqueries, `sub`
subqueries, `union`), writes, `foreach`, `load csv`, procedure calls, index
and constraint commands, type and function-name checks, and conversion from
Cypher. What is still missing from Cypher is listed in
[docs/language.md](docs/language.md#not-covered).

0.6 added, among other things: names for the two ends of a relationship
that joins a label to itself (`join PARENT_OF(parent=a, child=b)`), so its
direction can be checked; `left join ( ... )` for several patterns that
match as one; chains in `link` and `merge link`; checks on procedure calls;
`trail schema`; `--dialect memgraph`; and Python's expression forms
(`[x * 2 for x in xs if x > 1]`, `any(x > 1 for x in xs)`,
`a if c else b`, `1 < x <= 5`), of which the comprehension and the
quantifier are now the standard spelling.

0.5 changed the standard spelling to SQL's words. Everything written for
0.4 (`find`, `hop`, `keep`, `return`, `sort`, `skip`) still compiles;
`trail fmt` rewrites it.

## Does the checker help a model?

`scripts/checker-eval.py` asks a model 48 questions over a 55-label graph,
three times each, once in Trail with the compiler's errors as feedback and
once in Cypher with Neo4j's `EXPLAIN` errors and warnings as feedback, two
repairs allowed. Answers are compared with a reference query's rows.

| Model | Arm | Right first try | Right in the end | Wrong, not flagged |
|---|---|---|---|---|
| Haiku | Trail + checker | 140 | 144 | 0 |
| Haiku | Cypher + EXPLAIN | 139 | 141 | 3 |
| Sonnet | Trail + checker | 144 | 144 | 0 |
| Sonnet | Cypher + EXPLAIN | 144 | 144 | 0 |

Out of 144 per row. This is the second run; the guide and compiler were
changed after the first, on the same questions, so it is not a held-out
result. In the first run Sonnet did worse in Trail (141 right, 3 wrong
unflagged) than in Cypher (144). Haiku's three Cypher misses were the same
in both runs: a relationship's property read from a node, which `EXPLAIN`
cannot see and Trail rejects with the fix in the hint. Both runs, and what
they do not show, are in [docs/design.md](docs/design.md#evaluation).

## Tests

```sh
cargo test                # compiler, converter, and the docs and guide checked against both
scripts/neo4j-test.sh     # live: 86 cases over two graphs in Neo4j 5 (needs Docker)
scripts/neo4j-test.sh --roundtrip   # same, after Trail -> Cypher -> Trail -> Cypher
scripts/neo4j-test.sh --explain     # only ask Neo4j to plan each query
scripts/explain-sweep.sh            # Neo4j plans every query the compiler tests produce
scripts/memgraph-test.sh            # the same cases on Memgraph, compiled with --dialect memgraph
scripts/kuzu-test.py                # compatibility report against Kuzu (needs `pip install kuzu`)
scripts/dataset-test.sh             # two public datasets, loaded through Trail; 33 answers checked against plain Python
scripts/llm-eval.py haiku           # a model answers 34 questions in Trail and in Cypher (needs `claude`)
scripts/checker-eval.py --models haiku,sonnet --trials 3   # the 55-label evaluation, see below
scripts/neo4j-test.sh --down    # remove the test container
```

The live test starts a `neo4j:5-community` container with no published
ports, loads each suite's `fixture.cypher` (`tests/neo4j`, `tests/shop`),
compiles each case, runs it with
`cypher-shell` and compares the rows with the case's `.expected` file. Use
`--bless` to rewrite the expected files after checking a change by hand.
