# Trail design

Written 2026-12-09. Covers version 0.2 (0.1 was the read-only core; 0.2 added the rest of the language).

## Intent

A query language for property graphs that is easier than Cypher for a person
to read and write, and that a language model can produce correctly, with a
compiler that helps the model fix what it gets wrong.

## Goals

- A grammar small enough to fit, whole, in a model's prompt.
- One obvious way to write each thing.
- Catch the mistakes models actually make (flipped relationship direction,
  invented labels and properties, aggregates in filters) before the query
  reaches a database.
- Errors a model can act on without a human: stable code, exact position,
  concrete hint, all problems in one pass.
- Run on existing graph databases without changing them.

## Non-goals

- Covering all of Cypher. The gaps are listed under "Not covered" in
  `docs/language.md`.
- Executing queries or talking to a database.
- Type-checking property values.

## Anti-goals

- Accepting a query whose direction was guessed. A hop that points the wrong
  way usually returns an empty result, not an error, which is the worst
  failure for an automated caller. Trail refuses instead.
- Clever syntax. Anything that needs a diagram to explain is out.

## Decisions

These were made by the implementer after the request "dive in, Rust is the
tech". Only the choice of Rust came from the project owner. Each is open to
revision.

### Compile to Cypher, do not build an engine

Considered: (a) a transpiler to Cypher, (b) a new query engine, (c) a
natural-language-to-Cypher layer.

Chose (a). It works today on Neo4j, Memgraph and other openCypher databases,
and the whole project stays small. (b) is years of work that does not
address the stated problem, which is the language. (c) is what Trail is
meant to make reliable, not a substitute for it: a model still needs a
target language that can be validated.

### Line-oriented clauses instead of patterns

Each clause starts with a keyword and does one thing. A query reads top to
bottom as a pipeline. One Trail clause becomes one line of Cypher, so the
output is easy to audit against the input.

Cypher's `(a)-[:R]->(b)` patterns were dropped entirely. They are compact,
but arrows are where both people and models slip, and long patterns are
hard to scan.

### Direction from the schema

`hop a REL b` carries no arrow. Where the schema allows only one direction
between the two ends, the compiler uses it, so nobody has to remember which
way `DIRECTED` points. Where both fit, or there is no schema, the hop means
what it says read left to right: `hop a FOLLOWS b` is `a` follows `b`.
`out`, `in` and `any` override in words.

An earlier version refused the both-ways case and made the writer choose.
In the model evaluation that was the most common first-attempt error, and
every repair chose `out`, which is also how a person reads the line. The
rule was guarding against a mistake nobody made.

### Inline filters, and hops that open a query

`find p: Person {name: $n}` and the same on either end of a hop were left
out at first to keep one way of filtering. People and models write them
anyway, they are unambiguous, and inside an `optional hop` they say
something a following `where` only says by convention. A hop may also bind
its own start (`hop d: Person DIRECTED m`, or as the first clause when the
start is labelled). An unknown, unlabelled start stays an error, because
that is what a misspelt variable looks like.

### Schema is optional but is the point

Without a schema Trail is a nicer syntax. With one it validates labels,
relationship types, properties and directions, and suggests the nearest
valid name. The same schema file feeds `trail prompt`, so the model is told
exactly what the checker will enforce.

The schema is a hand-written JSON file. Introspecting a live database was
left out to keep the tool free of drivers and network access.

### `keep` instead of `WITH`, and one scoping rule

`keep` lists what survives; everything else is gone. Filtering on an
aggregate is always `keep ... as n` then `where n ...`. The compiler rejects
an aggregate inside `where` and says so.

### Read-only unless asked

A plain Trail query cannot change data. The write clauses (`create`, `link`,
`merge`, `set`, `remove`, `delete`) parse, but are rejected unless the caller
passes `--allow-write`. `call` has its own switch, `--allow-call`, because a
procedure can do anything and Trail cannot see inside it. `trail prompt`
describes only what the given switches permit, so a read-only deployment
never teaches the model the write clauses.

For model-written queries this is a safety property: with the defaults, no
Trail query can modify the graph, whatever the model writes.

### `link` for relationships, and no inferred direction on writes

Creating a relationship is its own clause, `link a REL b`, always from the
first node to the second. Reads infer direction because a wrong guess is
refused; a write that guessed wrong would store bad data. So `link` checks
the direction against the schema and, if it only fits the other way,
refuses with the corrected line in the hint.

Whole-pattern `CREATE` was left out: one node per `create`, one relationship
per `link`, keeps each line checkable on its own.

### The compiler inserts `WITH *` where Cypher needs it

Cypher accepts `WHERE` only after `MATCH` or `WITH`, and wants a `WITH`
between a write and a following read. These are rules about Cypher's
grammar, not about what the query means, so Trail does not have them: the
emitter adds a bare `WITH *` in those places. This is the one place the
output is not one line per clause.

### Patterns inside expressions reuse the clauses

`exists(hop p ACTED_IN m where ...)` and `count(hop ...)` take the same
`find`/`hop`/`where` clauses as the top level, with the same direction
inference and name checks. No second pattern syntax.

### Contextual words

`all`, `none`, `single`, `on`, `match` and `path` are meaningful in one
position each and are ordinary names everywhere else. Every reserved word is
a name a real schema can no longer use without backticks, so words were
reserved only where the grammar would otherwise be ambiguous.

### Lowercase keywords only

Graph schemas commonly use uppercase relationship types such as `CONTAINS`
and `IN`. Making keywords case-sensitive keeps those usable without quoting.
An uppercase keyword gets a hint to lowercase it.

### Forgiving in small ways, strict in large ones

`==`, `<>`, `!=`, single or double quotes and `not in` are all accepted,
because they are harmless habits. Cypher patterns, property maps and write
clauses are rejected with a hint that names the Trail form.

### Function names and simple types are checked

Trail knows Neo4j's built-in functions and rejects others (`E221`) with a
"did you mean"; the schema can list more. Literal and schema property types
are followed through operators so `"a" + 1` fails at compile time (`E220`).
Anything of unknown type passes: the check is there to catch plain mistakes,
not to be a type system.

### Converting from Cypher is exact or refused

`trail from-cypher` exists so existing queries and Cypher habits have a way
in. Cypher's patterns carry two meanings that separate hops do not: a
relationship is never used twice within one `MATCH`, and an `OPTIONAL MATCH`
matches whole or not at all. The converter writes the first into the result
(`where r1 != r2`) and refuses queries that depend on the second across
several steps. A loose conversion that returns different rows would be worse
than none. The live suite checks this: every case is compiled, converted
back, compiled again and must still produce the expected rows.

## Code layout

| File | Role |
|---|---|
| `src/lexer.rs` | Source text to tokens. |
| `src/parser.rs` | Tokens to syntax tree; stops at the first syntax error. |
| `src/ast.rs` | The syntax tree. |
| `src/schema.rs` | Schema file loading and lookups. |
| `src/check.rs` | Scope, clause order, schema checks, direction inference; collects every error. |
| `src/emit.rs` | Checked tree to Cypher text. |
| `src/diag.rs` | Error type, source excerpts, "did you mean". |
| `src/prompt.rs` | The language guide given to models. |
| `src/cypher.rs` | Cypher text to the Trail syntax tree. |
| `src/print.rs` | Syntax tree to Trail text (formatter, converter output). |
| `wasm/` | WebAssembly bindings (separate crate). |
| `web/` | The browser converter: static page plus the built module. |
| `tests/convert.rs` | Cypher to Trail tests. |
| `src/main.rs` | The `trail` command. |
| `tests/compile.rs` | End-to-end tests: Trail in, Cypher or error codes out. |
| `tests/neo4j/` | Live cases: fixture graph, Trail queries, expected rows. |
| `scripts/neo4j-test.sh` | Runs the live cases in Neo4j via Docker. |

The library interface is `compile` / `compile_with` (Trail to Cypher),
`to_trail` (Cypher to Trail) and `format`.

## Known limits

- Generated Cypher is verified on Neo4j 5 Community: `scripts/neo4j-test.sh`
  runs 72 cases over two fixture graphs (movies, and a shop with nine
  relationship types), each also after a round trip through `from-cypher`
  and under `EXPLAIN`; `scripts/explain-sweep.sh` has Neo4j plan every query
  the compiler tests produce.
- Memgraph accepts most but not all of it. `scripts/memgraph-test.sh`: of
  the 72 cases, 61 run and return as many rows as Neo4j; 11 are rejected.
  Those are `shortest` hops (Memgraph has its own path syntax), a label test
  on a relationship in `where`, `call db.labels()`, `load csv`, and the
  `drop index` / `drop constraint` commands. Only row counts are compared
  there, not values. No other database has been tried.
- With a schema, labels are treated as exclusive when a hop rejoins a bound
  variable (`E216`). A graph whose nodes carry several labels must bind them
  together with `&`.
- Each hop compiles to its own `MATCH`, so Cypher's relationship-uniqueness
  rule does not hold across hops. A walk out and back can return to its
  start unless the query filters it (`where b != a`). See
  `docs/language.md`. Compiling adjacent hops into one pattern would restore
  Cypher's behaviour but make it depend on clause adjacency; not done.
- A model does not write Trail better than Cypher in the evaluation so far;
  at best it writes it as well. `scripts/llm-eval.py` asks 34 questions over
  the two fixture graphs in each language and compares the rows from Neo4j
  with a reference query, allowing one repair round (compiler errors for
  Trail, database errors for Cypher). One trial per question:

  | Model | Trail, first try | Trail, after repair | Cypher, first try |
  |---|---|---|---|
  | Claude Sonnet | 34 | 34 | 34 |
  | Claude Haiku | 29 | 32 | 34 |

  Run to run, Haiku's first-try Trail score moved between 29 and 30 and
  Sonnet's between 32 and 34, so differences of one or two are noise. The
  models have seen a great deal of Cypher and no Trail, and these schemas
  are too small for Cypher's usual failures (a wrong direction, an invented
  property) to appear. So the claim "easier for a model" is not shown; what
  is shown is that a model can pick Trail up from the guide alone and that
  the error hints work as a repair loop.

  The evaluation did shape the language. The first guide scored 7 of 18 on
  Haiku. Each of these came from reading what models wrote and deciding
  they were right: a hop may bind its start, inline `{prop: value}`
  filters, ambiguous hops read left to right, `sort` and `limit` before
  `return`, `order by`, a relationship name after the hop's target, and
  hints for a relationship's property asked of a node. What remains in
  Haiku's misses is mostly `keep distinct x.prop` without a name, prose
  mixed into the answer, and plain wrong queries.
- The guide in `src/prompt.rs` and `docs/language.md` describe the same
  language in two places and must be kept in step by hand.
- A relationship variable on a variable-length or shortest hop is a list;
  its properties are not checked.
- Procedure names and yielded fields are not validated.
- The Cypher reader covers the Cypher that Trail can express, not all of
  Cypher; it is tested on Trail's own output and hand-written cases, not on
  a corpus of third-party queries.
- `union` column names are compared as text; two unnamed columns match only
  if their expressions are written the same way.
- `sort` after `return` is checked loosely: it may name variables that
  Cypher would reject once the `return` aggregates.

## Possible next steps

- A dialect switch for Memgraph (shortest paths, `load csv`, schema
  commands), and a run against Kuzu.
- Measure model accuracy on a real text-to-query set with a schema large
  enough that Cypher's direction and naming mistakes actually occur, with
  repeated trials.
- `trail schema` to build the schema file from a live database.
- The forms listed under "Not covered" in `docs/language.md`, as real
  queries call for them.
