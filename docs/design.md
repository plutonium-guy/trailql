# Trail design

Written 2026-12-09, revised 2026-12-10 for version 0.5 (SQL-shaped clauses,
chained joins, the checker evaluation).

## Intent

A query language for property graphs that a person who knows SQL can read
at sight, that a language model can produce correctly, and whose compiler
catches what either gets wrong before a database runs it.

## Goals

- A grammar small enough to fit, whole, in a model's prompt.
- Familiar words: SQL's, wherever SQL has one.
- One standard spelling of each thing, whatever else is accepted.
- Catch the mistakes that return wrong rows instead of an error (flipped
  relationship direction, a relationship's property asked of a node, a
  number compared with a string, a `group by` that is not what the select
  does) before the query reaches a database.
- Errors a model can act on without a human: stable code, exact position,
  concrete hint, all problems in one pass.
- Run on existing graph databases without changing them.

## Non-goals

- Covering all of Cypher. The gaps are listed under "Not covered" in
  `docs/language.md`.
- Executing queries or talking to a database.
- Being SQL. There are no tables, no `on` conditions and no key joins; a
  SQL query does not run unchanged.

## Anti-goals

- Accepting a query that will quietly answer a different question. A join
  that points the wrong way, or a property read from the wrong place,
  usually returns an empty or plausible result, not an error. That is the
  worst failure for an automated caller.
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

### SQL's words, pipeline order

0.1 to 0.4 had their own vocabulary: `find`, `hop`, `keep`, `return`,
`sort`. It was small, but every reader had to learn it, and every model
had seen none of it. 0.5 uses SQL's: `from`, `join`, `where`, `select`,
`having`, `order by`, `limit`, `offset`. The old words still compile.

Three things were decided along the way:

- **The clauses stay a pipeline.** `from ... join ... where ... select` is
  the standard order, because a query that binds its names before using
  them can be checked and completed left to right, and can have more than
  one stage. SQL's `select`-first order is accepted for a single-stage
  query and the formatter turns it round.
- **A `select` in the middle is a step** (Cypher's `WITH`), and a `where`
  after it filters the step. That replaces `keep`, and it is what SQL users
  reach for a subquery or `having` to do. After the final `select` the same
  filter is spelled `having`.
- **Grouping stays implicit, and `group by` is checked.** Cypher groups by
  the non-aggregated values of a projection; there is nothing for a
  `group by` to add. But a SQL writer will type it, and may type
  `group by p` under `select p.name`, which in SQL (grouping by a key) and
  in Cypher (grouping by the name) are different queries. So Trail accepts
  `group by` only when it lists exactly what the `select` groups by, and
  says what that is when it does not.

`join` is the word that is stretched: it follows a relationship rather than
matching keys. It was still chosen over `hop` because `left join` then says
"optional" in a way every SQL reader already knows.

### One standard spelling, many accepted

The parser takes the habits that are unambiguous (`!=`, `like`, `between`,
`in (...)`, `sort`, `skip`, a relationship name before or after the target,
`select` first) and the printer writes one form. `trail fmt` is therefore
the normaliser, the guide for models teaches only the standard form, and
every case under `tests/` is stored in it. Tolerance costs nothing as long
as there is a single form to converge on.

### Clauses instead of arrow patterns

Each clause starts with a keyword and does one thing. Cypher's
`(a)-[:R]->(b)` arrows were dropped: they are compact, but arrows are where
both people and models slip. A chain, `join a R b S c`, keeps what the
arrow pattern was good for (one pattern, matched whole) in words.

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

That leaves one thing the checker cannot see: a relationship between two
nodes of one label (`PARENT_OF`, `REPORTS_TO`) written the wrong way round.
Both orders fit the schema, and the wrong one returns rows that look right.
This is a gap by construction, not one the evaluation showed: there, every
such question was answered correctly without help (see "Named ends,
measured" under Evaluation). Asking for `out` or `in` again would not close
it; a writer who has the direction backwards types the wrong word with
equal confidence. So the schema may name the two ends
(`"roles": {"from": "parent", "to": "child"}`), and a join is then written
`join PARENT_OF(parent=a, child=b)`, as keyword arguments are in Python.
The writer states which node plays which part, which they know, and the
compiler works out the arrow, which they did not. Where the ends are named,
the bare form is refused (`E225`), and the hint is the whole corrected line
for each reading. Where they are not, nothing changes. Naming the ends is
the schema author's choice, and it has a cost: see the measurement below.

### Several patterns as one

`left join ( join ... join ... where ... )` is one `OPTIONAL MATCH` with
commas. It exists because all-or-nothing matching across two patterns has
no other spelling: two `left join` clauses keep the first when the second
fails. The plain `join ( ... )` is the same `MATCH` with commas and brings
Cypher's rule that one pattern never uses a relationship twice. The
converter used to refuse such queries; it now writes a group.

### Chains, and what one pattern means

A multi-step pattern in Cypher is all-or-nothing under `OPTIONAL MATCH`,
can be named as one path, and never uses a relationship twice. Separate
clauses cannot say any of the three. Until 0.5 the Cypher converter
refused the first two and added `r1 <> r2` conditions for the third. A
chained join says all three directly, so those refusals are gone and
`repeat` (Cypher's quantified path pattern) could be built on the same
piece.

Separate `join` clauses are still matched independently. Merging adjacent
joins into one pattern automatically was considered and rejected: the
meaning of a query would then depend on which lines happen to be next to
each other.

### Inline filters, and joins that open a query

`from p: Person {name: $n}` and the same on either end of a join are
unambiguous and are what people and models write. A join may also bind its
own start (`join d: Person DIRECTED m`, or as the first clause when the
start is labelled). An unknown, unlabelled start stays an error, because
that is what a misspelt variable looks like.

### Schema is optional but is the point

Without a schema Trail is a nicer syntax. With one it validates labels,
relationship types, properties and directions, and suggests the nearest
valid name. The same schema file feeds `trail prompt`, so the model is told
exactly what the checker will enforce.

The schema is a hand-written JSON file. Introspecting a live database was
left out to keep the tool free of drivers and network access.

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

A `link` may run on as a chain, `link a R b: B {..} in S c: C {..}`, which
is one `CREATE` (or one `MERGE`: there the whole pattern is found or the
whole of it made, which several `merge link` clauses would not do). `in`
turns one step round; `any` is refused.

An end of a `link` written with a label is created with it. That is needed
for `merge link a REL b: B {..}`, where merging the node and then the
relationship is not the same as merging the pattern. A bare name always
means a node bound earlier, so a typo cannot create one.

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

### What was taken from Python

SQL gave Trail its clause words. For expressions, people and models reach
for Python as readily, so its forms are accepted: `[x * 2 for x in xs if
x > 1]`, `any(x > 1 for x in xs)`, `a if c else b`, `1 < x <= 5`,
`xs[1:3]`, `True` / `False` / `None`, `is None`, `**`, `len` / `str` /
`int` / `float` / `bool`, `1_000`. The comprehension and the quantifier
became the standard spelling, since they read in the order they are said;
Cypher's `[x in xs where c | v]` is still accepted. The rest are rewritten
by `trail fmt` to the forms Trail already had.

Three habits of the language were followed as well. One obvious way: every
accepted spelling has one standard form. Explicit over implicit: named ends
instead of a guessed direction. Errors do not pass silently: a procedure
name one letter off, or a field it does not yield, is now an error rather
than something the database reports later. `tests/docs.rs` is doctest
applied to the reference: the Trail blocks in the README and
`docs/language.md` must parse, a block followed by its Cypher must compile
to exactly that, every form the guide teaches must parse and be left alone
by `trail fmt`, and the error table and the list of reserved words must
match the compiler's.

### One switch for another database

`--dialect memgraph` changes only what Memgraph spells differently
(shortest paths, a type test on a relationship, `load csv`) and refuses
what it has no form for (`E229`). It does not translate procedure names.
Kuzu was tried with `scripts/kuzu-test.py` and no dialect was written: of
79 cases 47 gave the same number of rows, 2 differed and 30 were rejected,
across too many separate features (schema commands, `CALL { }`,
`shortestPath`, label predicates, `LOAD CSV`, map projection, and more) for
a switch to cover, and it needs its tables declared before any data.

### Converting from Cypher is exact or refused

`trail from-cypher` exists so existing queries and Cypher habits have a way
in. Cypher's patterns carry two meanings that separate hops do not: a
relationship is never used twice within one `MATCH`, and an `OPTIONAL MATCH`
matches whole or not at all. The converter writes the first into the result
(`where r1 != r2`) and the second as a `left join ( ... )` group. A loose conversion that returns different rows would be worse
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
| `src/introspect.rs` | Rows from a live database to a schema (`trail schema`). |
| `tests/docs.rs` | The README, the reference and the guide, checked against the compiler. |
| `tests/datasets/` | Loaders and checks for two downloaded datasets (`scripts/dataset-test.sh`). |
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
  runs 86 cases over two fixture graphs (movies, and a shop with nine
  relationship types), each also after a round trip through `from-cypher`
  and under `EXPLAIN`; `scripts/explain-sweep.sh` has Neo4j plan every query
  the compiler tests produce (132 queries: 117 planned, 15 skipped as schema
  commands or for functions the test database lacks, none rejected).
- Memgraph, with `--dialect memgraph`: `scripts/memgraph-test.sh` runs the
  86 cases; 78 return as many rows as Neo4j, 4 the compiler refuses as
  having no Memgraph form (`repeat`, three `drop` commands by name) and 4
  Memgraph rejects: two calls to `db.*` procedures it does not have, and
  the two `load csv` cases, which fail because the test does not copy the
  files into its container, so that syntax is unverified. Only row counts
  are compared there, not values. Without the switch 12 of the first 79
  were rejected.
- Kuzu: see "One switch for another database" above.
- Real data: three datasets were loaded through Trail's own `load csv` and
  queried, each answer checked against plain Python over the source files:
  Netflix titles (16 queries), OpenFlights (17) and Northwind (16). The
  first found two bugs, both fixed (a `where` after `left join` narrowed
  the match instead of filtering rows; a join of several steps was checked
  as if it were one). The other two found none. The last two are
  `scripts/dataset-test.sh`; the Netflix file is not in the repository.
- `trail schema` has been run against four Neo4j 5 databases (the shop
  fixture, where it rebuilt the hand-written schema exactly, and the three
  datasets above, one with nodes of two labels). It reads
  every relationship unless `--sample` is given, speaks only Neo4j's HTTP
  API, and sees only what the data contains: a label with no nodes, or a
  property no node has yet, is absent.
- Named ends work on a single-step `join` only, not on `link` or inside a
  chain.
- With a schema, labels are treated as exclusive when a hop rejoins a bound
  variable (`E216`). A graph whose nodes carry several labels must bind them
  together with `&`.
- Separate `join` clauses compile to separate `MATCH`es, so Cypher's
  relationship-uniqueness rule does not hold across them. A walk out and
  back can return to its start unless the query filters it
  (`where b <> a`) or is written as one chain. See `docs/language.md`.
- The compiler rewrites three things before checking: `having`, unnamed
  step columns, and bare column names in `order by` / `having`. Error
  positions still point at what was written, but the emitted Cypher for
  those is not one line per clause.
- The checker evaluation is described under "Evaluation" below. In short:
  it does not show that a model writes Trail better than Cypher. It shows
  that what Trail's checker lets through was right more often than what
  Neo4j's `EXPLAIN` lets through, for the weaker model, on two questions.
- The guide in `src/prompt.rs` and `docs/language.md` are still two texts.
  `tests/docs.rs` checks that each is true of the compiler, not that the
  guide covers everything in the reference.
- Procedures are checked only where Trail knows them: a built-in list for
  Neo4j and whatever the schema file gives. Others pass unchecked.
- The Cypher reader covers the Cypher that Trail can express, not all of
  Cypher; it is tested on Trail's own output and hand-written cases, not on
  a corpus of third-party queries.
- `union` column names are compared as text; two unnamed columns match only
  if their expressions are written the same way.
- `order by` after the final `select` is checked loosely: it may name
  variables that Cypher would reject once the `select` aggregates.

## Evaluation

`scripts/checker-eval.py`, over `eval/`: a made-up company graph with 55
labels and 100 relationship types (447 nodes, 1057 relationships) and 48
questions, eight each of: direction, property names, relationship
properties, multi-hop, aggregation, negation / optional. Each question has
a reference Cypher query; an answer is right when Neo4j returns the same
rows for it.

Two arms, each allowed two repairs:

- **Trail + checker.** The model writes Trail from the guide and schema.
  The compiler's errors are the feedback. Nothing reaches the database
  until it compiles.
- **Cypher + EXPLAIN.** The model writes Cypher from the same schema.
  Neo4j's `EXPLAIN` errors and warnings (unknown label, type, property)
  are the feedback.

Three trials per question, so 144 answers per arm per run. "Wrong, not
flagged" is the number that matters to an automated caller: the query ran
and returned rows that were not the answer.

| Run | Model | Arm | Right first try | Right in the end | Wrong, not flagged |
|---|---|---|---|---|---|
| 1 | Haiku | Trail + checker | 142 | 144 | 0 |
| 1 | Haiku | Cypher + EXPLAIN | 141 | 141 | 3 |
| 1 | Sonnet | Trail + checker | 135 | 141 | 3 |
| 1 | Sonnet | Cypher + EXPLAIN | 144 | 144 | 0 |
| 2 | Haiku | Trail + checker | 140 | 144 | 0 |
| 2 | Haiku | Cypher + EXPLAIN | 139 | 141 | 3 |
| 2 | Sonnet | Trail + checker | 144 | 144 | 0 |
| 2 | Sonnet | Cypher + EXPLAIN | 144 | 144 | 0 |

What happened:

- Haiku's Cypher misses were the same two questions in both runs. One
  reads a relationship's property from the node (`sum(task.points)` where
  `points` is on `SCHEDULED_IN`): the property key exists in the database,
  so `EXPLAIN` has nothing to warn about and the sum is null. The other
  walks a self-relationship (`Account PARENT_OF Account`) the wrong way.
  In Trail the first is an error whose hint names the relationship, and
  Haiku's repair was right each time; the second Haiku wrote the right
  way round in Trail, which the checker cannot take credit for, since
  both directions fit the schema.
- Every Trail rejection was repaired to a right answer, in both runs and
  both models.
- Sonnet's run-1 Trail misses were the language's fault, not the model's.
  Three were `select c, c.company_name` as a final select: an extra
  column, which the guide's advice on grouping had invited. Six first-try
  rejections were for unnamed step columns and for a relationship
  variable that was used without being named. Between the runs the guide was rewritten and the compiler
  changed to accept unnamed step columns. After run 2 it was changed again
  to accept a bare selected column in `order by`, the one new rejection
  Haiku produced.

What this does and does not show:

- Run 2 is not a held-out result. The guide and compiler were changed
  after reading run 1's answers to the same 48 questions.
- With a strong model both arms are at the ceiling on this set. The
  schema is large enough for Haiku to trip on, not for Sonnet.
- The difference that held across both runs is small in count (3 of 144)
  and comes from two questions. It is the kind of failure the checker was
  built for, and nothing more is claimed.
- Only reads are measured. That writes and procedure calls are refused
  unless switched on is a property of the compiler, covered by
  `tests/compile.rs`, not by this evaluation.
- The questions, the fixture and the reference queries were written by a
  model and validated against Neo4j (`eval/validate.py`), not reviewed by
  a second person.

The earlier 34-question evaluation (`scripts/llm-eval.py`, small schemas,
one trial) is kept but has not been rerun for 0.5.

### Named ends, measured

The 11 self-relationships of the evaluation schema were then given names
for their ends, which makes the bare join an error on the ten questions
that use one, and the Trail arm was run again (3 trials, 30 answers per
model on those ten questions).

| Run | Haiku: right | first try | rejections | Sonnet: right | first try | rejections |
|---|---|---|---|---|---|---|
| before (run 2) | 30 | 30 | 0 | 30 | 30 | 0 |
| ends named (run 3) | 26 | 12 | 29 | 30 | 30 | 0 |
| after the hint was fixed (run 4) | 30 | 21 | 10 | 30 | 30 | 0 |

- There was nothing to gain here: before the change both models already
  got every one of these questions right on the first try. The evaluation
  cannot show the benefit of named ends, only their cost.
- The cost fell on the weaker model. In run 3 Haiku wrote the bare join 18
  times out of 30, and four answers never got past the checker. The cause
  was the compiler: the hint named the ends but left out the length and
  labels the writer had put on the line, and two natural spellings
  (`join e: Employee REPORTS_TO(report=e, manager=m)`, and the length after
  the bracket) got a generic syntax error. The hint now gives the whole
  corrected line, the length is accepted in either place, the mixed form
  gets its own message, and the schema text shows the form to write beside
  each such relationship. In run 4 every answer was right again, but nine
  of Haiku's thirty still needed a repair they did not need before.
- Sonnet used the named form 27 and then 30 times out of 30, with no
  rejections either time.
- So: named ends guard against a mistake these models did not make on these
  questions, at the price of extra repair rounds for the weaker one. They
  are opt-in per relationship for that reason. A set of questions on which
  models do flip such relationships would be needed to show a gain.

Run 4 also had one wrong answer elsewhere (Sonnet, q38): `left join` then
`where o.status <> "cancelled"`, which since 0.6 filters rows as it does in
SQL and so dropped the customers with no orders. Under the old reading the
same text was right. The other eight answers to that question across runs
3 and 4 used the bracket form or `or o is null`. It is SQL's own classic
mistake, now reproduced faithfully; the guide says so, and a check that
points at it is a possible next step.

## Possible next steps

- Questions on which models do write a self-relationship backwards, to see
  whether named ends earn their cost.
- A hint when a `where` straight after a `left join` tests a property of
  the optional side without `is null`: it turns the join into a plain one.
- `trail schema` over Bolt and for Memgraph.
- A harder evaluation: held-out questions, a schema with several
  self-relationships and same-named properties on node and relationship,
  more trials, and a model family other than Claude.
- The forms listed under "Not covered" in `docs/language.md`, as real
  queries call for them.
