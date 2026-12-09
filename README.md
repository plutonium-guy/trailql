# Trail

A small graph query language that compiles to Cypher. Built to be easy for
people to read and hard for language models to get wrong.

```
find p: Person {name: $actor}
hop p ACTED_IN m: Movie
hop m DIRECTED d: Person
keep d, count(m) as films
where films >= 2
return d.name, films
sort films desc
limit 5
```

compiles to

```cypher
MATCH (p:Person {name: $actor})
MATCH (p)-[:ACTED_IN]->(m:Movie)
MATCH (m)<-[:DIRECTED]-(d:Person)
WITH d, count(m) AS films
WHERE films >= 2
RETURN d.name, films
ORDER BY films DESC
LIMIT 5
```

Note the second hop: the query never said which way `DIRECTED` points. Trail
read that from the schema.

## Why

Cypher's hard parts are the same for people and models:

| Cypher problem | Trail answer |
|---|---|
| ASCII-art patterns `(a)-[:R]->(b)` with easy-to-flip arrows | `hop a R b`; direction comes from the schema, or from a plain word (`out`, `in`, `any`) |
| Misspelled or invented labels, types, properties fail at the database, or silently return nothing | Checked against a schema at compile time, with "did you mean" |
| `WITH` / `WHERE` / aggregation rules are subtle | One rule: `keep` carries values forward, `where` filters what is in scope |
| Errors are terse and one at a time | Every error has a code, a position and a concrete hint, and all are reported together |
| Models paste user values into query text, or write when they should only read | `$params` are first class; write clauses and procedure calls are rejected unless switched on |

## Install

```sh
cargo install --path .
```

This puts a `trail` binary on your path. Requires a Rust toolchain.

## Use

```sh
trail compile query.trail --schema schema.json   # print Cypher
trail compile -e 'find p: Person return p.name' -s schema.json
cat query.trail | trail compile -s schema.json   # standard input
trail check query.trail -s schema.json           # validate only
trail prompt -s schema.json                      # text to give a model
trail from-cypher query.cypher                   # Cypher back to Trail
trail fmt query.trail                            # reformat, one clause per line
```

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
syntax and variable use, and every hop must state its direction.

## Cypher to Trail

```sh
$ trail from-cypher -e 'MATCH (a:Person {name: $n})-[:ACTED_IN]->(m)<-[:ACTED_IN]-(co) RETURN co.name'
find a: Person
hop a out ACTED_IN as r1 m
hop m in ACTED_IN as r2 co
where r1 != r2 and a.name = $n
return co.name
```

Directions are always written out, so the result compiles without a schema.
The `r1 != r2` is not noise: Cypher never uses one relationship twice in a
`MATCH`, Trail's hops are independent, and the converter keeps the meaning.
Cypher that Trail cannot say exactly (an `OPTIONAL MATCH` longer than one
step, a path variable over several relationships, label alternatives) is
refused with error `E301` and a hint, never converted loosely.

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
let tidy = trailql::format("find p:Person return p.name");

match compile("find p: Person return p.name", Some(&schema)) {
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

Version 0.4. Reads (patterns, paths, shortest paths, aggregation, `case`,
lists, maps, map projections, `reduce`, pattern subqueries, `sub` subqueries,
`union`), writes, `foreach`, `load csv`, procedure calls, index and
constraint commands, type and function-name checks, and conversion from
Cypher. What is still missing from Cypher is listed in
[docs/language.md](docs/language.md#not-covered).

## Tests

```sh
cargo test                # compiler and converter: text in, text or error codes out
scripts/neo4j-test.sh     # live: 72 cases over two graphs in Neo4j 5 (needs Docker)
scripts/neo4j-test.sh --roundtrip   # same, after Trail -> Cypher -> Trail -> Cypher
scripts/neo4j-test.sh --explain     # only ask Neo4j to plan each query
scripts/explain-sweep.sh            # Neo4j plans every query the compiler tests produce
scripts/memgraph-test.sh            # compatibility report against Memgraph
scripts/llm-eval.py haiku           # a model answers 34 questions in Trail and in Cypher (needs `claude`)
scripts/neo4j-test.sh --down    # remove the test container
```

The live test starts a `neo4j:5-community` container with no published
ports, loads each suite's `fixture.cypher` (`tests/neo4j`, `tests/shop`),
compiles each case, runs it with
`cypher-shell` and compares the rows with the case's `.expected` file. Use
`--bless` to rewrite the expected files after checking a change by hand.
