# Trail language reference

A Trail query is a list of clauses, read top to bottom. Each clause starts
with a keyword, so line breaks are optional: a whole query can sit on one
line. Keywords are lowercase. `#` (or `//`) starts a comment.

Contents: [Reading](#reading-clauses) · [Hops](#hops) · [Labels](#labels) ·
[Scope](#scope) · [Values](#values-and-operators) · [Union](#union) ·
[Writing](#writing) · [Procedures](#procedures) · [Names](#names) ·
[Cypher map](#cypher-to-trail) · [Not covered](#not-covered) ·
[Schema file](#schema-file) · [Errors](#errors)

## Reading clauses

| Clause | Meaning | Cypher |
|---|---|---|
| `find x: Label` | Bind a node variable. The label is optional. | `MATCH (x:Label)` |
| `hop a REL b: Label` | Follow a relationship from `a` to `b`. | `MATCH (a)-[:REL]->(b:Label)` |
| `where <condition>` | Filter what is in scope. | `WHERE ...` |
| `each x in <list>` | One row per item of the list. | `UNWIND <list> AS x` |
| `keep <values>` | Carry values forward and drop the rest. Aggregates group by the other values. | `WITH ...` |
| `return <values>` | The result columns. One per query part, after everything except `sort`/`skip`/`limit`. | `RETURN ...` |
| `sort a desc, b` | Order rows. Only directly after `return` or `keep`. | `ORDER BY ...` |
| `skip n` | Drop the first `n` rows. A whole number or a `$param`. | `SKIP n` |
| `limit n` | Keep at most `n` rows. A whole number or a `$param`. | `LIMIT n` |

`optional find` and `optional hop` keep the row even when nothing matches
(`OPTIONAL MATCH`). A `where` directly after one filters the optional match,
not the row.

`keep distinct ...` and `return distinct ...` remove duplicate rows.
`keep *` keeps everything in scope, and `keep *, expr as n` adds to it.
`return *` returns everything in scope.

The tail clauses go in the order `sort`, `skip`, `limit`.

A query may be a lone `return`: `return 1 + 1 as two`.

`where` may follow any clause that leaves something to filter. Cypher only
accepts `WHERE` after `MATCH` or `WITH`; where it would not, Trail emits a
`WITH *` first.

## Hops

```
[optional] [shortest | all shortest] hop <from>[: <Label>] [out|in|any] <REL>[|<REL>...]
    [as <name>] [*<range>] <to>[: <Label>] [path <name>]
```

| Form | Meaning |
|---|---|
| `hop a REL b` | Direction is taken from the schema. |
| `hop a out REL b` | `a -> b` |
| `hop a in REL b` | `a <- b` |
| `hop a any REL b` | Either way. |
| `hop a REL\|OTHER b` | Any of several relationship types. |
| `hop d: Person DIRECTED m` | Where only `m` is bound: `d` is the new node. One end of a hop must already be bound; the other may be new. The relationship still reads from the first name to the second. |
| `hop a REL as r b` | Name the relationship so `r.prop` can be used. `hop a REL b as r` is accepted too. |
| `hop a REL*1..3 b` | Between 1 and 3 steps. |
| `hop a REL*2 b` | Exactly 2 steps. |
| `hop a REL*2.. b`, `*..3`, `*` | At least 2; at most 3; any number. |
| `hop a REL _: Label` | A target that needs no name. |
| `hop a REL*1..3 b path p` | Name the whole path; use `length(p)`, `nodes(p)`, `relationships(p)`. |
| `shortest hop a out REL b path p` | One shortest path (`shortestPath`). Any length unless a range is given. |
| `all shortest hop a any REL*..5 b path p` | Every shortest path (`allShortestPaths`). |

`<from>` must already be bound. If `<to>` is new, the hop binds it. If `<to>`
is already bound, the hop is a join: it requires that relationship to exist
between the two nodes.

`path` is not a reserved word; it only has this meaning after a hop target.

### Direction inference

With a schema loaded and no direction word, Trail looks at the labels on
both ends and the declared shape of the relationship type:

- It fits one way only: that direction is used. `hop m DIRECTED d` from a
  movie becomes `(m)<-[:DIRECTED]-(d)`.
- It fits both ways (for example `FOLLOWS: Person -> Person`): the hop means
  what it says, read left to right. `hop a FOLLOWS b` is `a` follows `b`;
  write `in` or `any` for the others.
- It fits neither way: error `E209`, with the shapes the schema does have.

If you write a direction word and the schema says the opposite, that is
error `E208`. Without a schema nothing can be inferred, so every hop reads
left to right unless it has a direction word.

### Starting points and inline filters

```
find p: Person {name: $name}             equality filter on the node
hop p ACTED_IN m: Movie {released: 1999} the same on a hop's target or start
hop d: Person DIRECTED m                 `m` is bound, `d` is new
hop p: Person ACTED_IN m                 neither is bound: a labelled (or
                                         filtered) start opens a new pattern
```

One end of a hop is normally bound already. A hop whose start is unknown
and has no label or filter is error `E201`: that is nearly always a
misspelt name, and accepting it would silently match a second, unconnected
pattern. `order by` is accepted as another spelling of `sort`.

`sort`, `skip` and `limit` normally follow `return` or `keep`. Written
before `return`, straight after the matching clauses, they apply to the rows
so far (`find p: Person sort p.born limit 1 return p.name`); the compiler
puts the `WITH *` in.

When the target has no written label and the schema allows only one, Trail
remembers that label, so properties on the target are still checked.

### Walking back to where you started

Each hop is matched on its own. Cypher's rule that one pattern never reuses
a relationship therefore does not apply between hops, and a walk can return
to its starting node:

```
find a: Person
where a.name = "Meg Ryan"
hop a ACTED_IN m
hop m ACTED_IN b      # b can be Meg herself
where b != a          # add this to exclude her
return distinct b.name
```

This differs from the single Cypher pattern
`(a)-[:ACTED_IN]->(m)<-[:ACTED_IN]-(b)`, which excludes `a` implicitly.
Trail makes the exclusion explicit.

## Labels

| Form | Meaning | Cypher |
|---|---|---|
| `find p: Person & Actor` | A node with both labels. | `(p:Person:Actor)` |
| `where p is Actor` | Label test. | `p:Actor` |
| `where p is not Actor` | Negated. | `NOT p:Actor` |
| `where r is DIRECTED` | Relationship type test, on a relationship variable. | `r:DIRECTED` |

A variable with several labels may use the properties of any of them.

With a schema, a hop onto an existing variable may not give it a label it
was not bound with (`E216`); bind it with `&` if it has both.

## Scope

A variable exists from the clause that binds it (`find`, `hop`, `each`,
`create`, `merge`, `call ... yield`) until the next `keep`. After `keep`,
only what it listed exists. This is the one rule for filtering on an
aggregate:

```
find p: Person
hop p ACTED_IN m: Movie
keep p, count(m) as n     # only p and n exist from here
where n > 3
return p.name, n
```

Every `keep` value that is not a plain variable needs `as name`. `return`
values may be left unnamed.

Two `where` clauses in a row are joined with `and`.

Variables bound inside `exists(...)`, `count(...)`, a list comprehension or
a quantifier stay inside it.

## Values and operators

| Kind | Examples |
|---|---|
| Numbers | `42`, `3.5` |
| Strings | `"text"`, `'text'`, with `\"`, `\'`, `\\`, `\n`, `\t` |
| Other literals | `true`, `false`, `null` |
| Lists | `[1, 2, 3]` |
| Maps | `{name: "Ann", "odd key": 1}` |
| Parameters | `$name` |
| Properties | `p.name`, `r.since`, `date("2020-03-04").year`, `{a: 1}.a` |
| Indexing | `xs[0]`, `xs[-1]`, `xs[1..3]`, `xs[..2]`, `xs[2..]` |
| Comparison | `=`, `!=`, `<`, `<=`, `>`, `>=` (`==` and `<>` are also accepted) |
| Arithmetic | `+`, `-`, `*`, `/`, `%`, `^` |
| Logic | `and`, `or`, `xor`, `not`, parentheses |
| Membership | `x in [1, 2]`, `x not in [1, 2]` |
| Text | `contains`, `starts with`, `ends with`, `matches` (regular expression) |
| Null tests | `is null`, `is not null` |
| Conditional | `case when a then b when c then d else e end`, `case x when 1 then "one" else "other" end` |
| List comprehension | `[x in xs where x > 1 \| x * 2]`; the `where` and the `\|` part are each optional |
| Quantifiers | `any(x in xs where ...)`, `all(...)`, `none(...)`, `single(...)` |
| Pattern exists | `exists(hop p ACTED_IN m where m.released > 2000)` |
| Pattern count | `count(hop p ACTED_IN _)` |
| Functions | Passed through to Cypher: `count(*)`, `count(distinct x)`, `sum`, `avg`, `min`, `max`, `collect`, `size`, `toLower`, `coalesce`, `point.distance(...)`, ... |

Binding strength, loosest first: `or`, `xor`, `and`, `not`, comparisons,
`+ -`, `* / %`, `^`, unary `-`, then property access and indexing.
Comparisons do not chain: write `a < b and b < c`. As in Cypher, `-2 ^ 2` is
`4.0`.

Inside `exists(...)` and `count(...)` only `find`, `hop` and `where` are
allowed. The pattern sees the outer variables; direction is inferred and
names are checked exactly as outside.

Function names are not validated; an unknown function is the database's to
reject. The aggregates `count`, `sum`, `avg`, `min`, `max` and `collect` are
recognised so they can be refused where Cypher refuses them (`E212`).

## Union

```
find p: Person where p.born < 1950 return p.name as name
union
find m: Movie where m.released > 1999 return m.title as name
```

`union` removes duplicate rows; `union all` keeps them. Each part is a full
query with its own variables and its own `return`, and every part must
return the same column names (`E217`).

## Writing

Write clauses are rejected (`E218`) unless the compiler is run with
`--allow-write` (`Options { allow_write: true, .. }` in the library).

| Clause | Meaning | Cypher |
|---|---|---|
| `create p: Person {name: "Ann"}` | New node. `_` for no name; labels and properties optional. | `CREATE (p:Person {name: "Ann"})` |
| `link a REL b` | New relationship from `a` to `b`. | `CREATE (a)-[:REL]->(b)` |
| `link a REL as r b {since: 2020}` | With a name and properties. | `CREATE (a)-[r:REL {since: 2020}]->(b)` |
| `merge p: Person {name: "Ann"}` | Find the node or create it. | `MERGE (p:Person {name: "Ann"})` |
| `merge link a REL b` | Find the relationship or create it. | `MERGE (a)-[:REL]->(b)` |
| `on create set ...` / `on match set ...` | After a `merge`: what to set in each case. | `ON CREATE SET` / `ON MATCH SET` |
| `set p.born = 1991` | Set a property. | `SET p.born = 1991` |
| `set p += {city: "Oslo"}` | Add or overwrite the listed properties. | `SET p += {...}` |
| `set p = {name: "Ann"}` | Replace all properties. | `SET p = {...}` |
| `set p: Actor` | Add a label. | `SET p:Actor` |
| `remove p.born, p: Actor` | Take off a property or a label. | `REMOVE p.born, p:Actor` |
| `delete r` | Delete a relationship, or a node with no relationships. | `DELETE r` |
| `detach delete p` | Delete a node and its relationships. | `DETACH DELETE p` |

Rules:

- `link` joins two variables that already exist. Bind them with `find`, or
  make them with `create`, first.
- `link` never infers direction: creating a relationship the wrong way round
  is not something to guess at. The first node is the start. With a schema,
  a link that only fits the other way is error `E208`, with the corrected
  line in the hint.
- Labels, relationship types and property names in every write clause are
  checked against the schema.
- A query that writes does not need a `return`.
- Reads may follow writes freely. Cypher wants a `WITH` between them; Trail
  emits `WITH *` where needed.
- `{...}` after a label is only for `create` and `merge`. On `find` or `hop`
  it is an error pointing at `where`.

```
create p: Person {name: "New Actor", born: 1990}
find m: Movie
where m.title = "Cast Away"
link p ACTED_IN as r m {roles: ["Wilson"]}
set m.tagline = "At the edge of the world"
return p.name, r.roles, m.tagline
```

## Procedures

```
call db.labels() yield label
where label != "Internal"
return label
```

`call name.space(args) yield field [as name], ...` runs a procedure
(`CALL ... YIELD ...`). Yielded names become variables. A query may end with
a `call` and no `return`.

`call` is rejected (`E219`) unless the compiler is run with `--allow-call`.
Trail cannot see inside a procedure, and many of them write, so this is a
separate switch from `--allow-write`. Procedure names and yielded fields are
not validated.

## Names

Names are letters, digits and `_`, not starting with a digit. Wrap anything
else, or a reserved word, in backticks: `` `first name` ``, `` `end` ``.
After a `.` and as a map key, reserved words are allowed without backticks
(`p.end`, `{set: 1}`).

Reserved words: `find hop optional where keep return sort skip limit each
union shortest call yield out in any as and or xor not contains starts ends
with matches is null true false distinct asc desc case when then else end
exists create link merge set remove delete detach`.

Not reserved, special only in one position: `all` (`union all`,
`all shortest`, `all(x in ...)`), `none`, `single`, `on`, `match` (after
`on`), `path` (after a hop target), `sub`, `foreach`, `do`, `load`, `csv`,
`without`, `headers`, `separator`, `batch`, `index`, `constraint`, `drop`,
`show`, `unique`, `required`, `key`, `nulls`, `first`, `last`, `reduce`,
`collect`.

Keywords are lowercase only. Uppercase words are ordinary names, so
relationship types such as `CONTAINS`, `IN` or `SET` need no quoting.

Names that collide with a Cypher keyword are backtick-quoted in the output
automatically.

## More forms

```
hop a out _ b                         any relationship type; direction required
                                      unless the schema settles it

sub (                                 CALL { ... }: runs once per row and sees
  hop p ACTED_IN m                    the outer variables; its return columns
  return count(m) as films            join the outer row
)
sub ( ... ) batch 1000                IN TRANSACTIONS OF 1000 ROWS (`batch` alone
                                      uses the database default)

collect(hop p ACTED_IN m return m.title)    COLLECT { }: a list, one value per match
p {.name, .born, films: n, .*}              map projection
reduce(total = 0, x in xs | total + x)
sort p.born desc nulls last                 also `nulls first`

foreach x in xs do ( set p.n = x )          needs --allow-write
load csv "file:///f.csv" as row             needs --allow-load; also
load csv $url as row without headers        `separator ";"`

create index name on Person (name)          these need --allow-schema
create index on link ACTED_IN (roles)
create constraint name on Person (name) unique      or `required`, `key`
drop index name        drop constraint name
show indexes           show constraints
```

`/* ... */` comments work as well as `#` and `//`, and `=~` is accepted for
`matches`.

## Cypher to Trail

`trail from-cypher` (and `trailql::to_trail`) does this conversion. It
writes every hop direction out, turns inline `{prop: value}` filters into
`where`, starts each pattern from a node that is already bound, and adds
`r1 != r2` (or `r not in rs` for a variable-length one) between relationships
of one `MATCH` that could otherwise be the same one, because Cypher forbids that and independent hops do not. It
refuses (`E301`) what Trail cannot say exactly:

- an `OPTIONAL MATCH` that needs more than one clause (it is all-or-nothing
  in Cypher; hop by hop it would not be);
- a path variable or `shortestPath` over more than one relationship;
- label alternatives (`:A|B`), `WHERE` inside a node pattern, properties on
  a variable-length relationship, chained comparisons (`a < b < c`);
- `MERGE` of a pattern that would create nodes; `YIELD *`.

| Cypher | Trail |
|---|---|
| `MATCH (p:Person)` | `find p: Person` |
| `MATCH (p)-[:R]->(m)` | `hop p R m` (or `hop p out R m`) |
| `MATCH (p)<-[:R]-(m)` | `hop p in R m` |
| `MATCH (p)-[r:R*1..3]-(m)` | `hop p any R as r *1..3 m` |
| `MATCH (p {name: "x"})` | `find p` + `where p.name = "x"` |
| `OPTIONAL MATCH` | `optional find` / `optional hop` |
| `MATCH q = shortestPath(...)` | `shortest hop ... path q` |
| `WITH` | `keep` |
| `UNWIND xs AS x` | `each x in xs` |
| `ORDER BY` | `sort` |
| `p:Label` in `WHERE` | `p is Label` |
| `EXISTS { MATCH ... }` | `exists(hop ...)` |
| `COUNT { MATCH ... }` | `count(hop ...)` |
| `=~` | `matches` |
| `<>` | `!=` |
| `CREATE (a)-[:R]->(b)` | `link a R b` |
| `MERGE (a)-[:R]->(b)` | `merge link a R b` |
| `MATCH (a)-[r]->(b)` | `hop a out _ as r b` |
| `CALL { ... }` | `sub ( ... )` |
| `[(a)-[:R]->(b) \| b.name]` | `collect(hop a out R b return b.name)` |
| `FOREACH (x IN xs \| ...)` | `foreach x in xs do ( ... )` |

## Not covered

These parts of Cypher have no Trail form:

- `exists`/`count` patterns containing anything but `find`, `hop` and
  `where`.
- Database, user and role administration; full-text and vector index
  creation.
- Quantified path patterns (`((a)-[:R]->(b)){1,3}`) and relationship
  property filters inside a variable-length hop.
- Creating a whole pattern in one clause; use `create` and `link` lines.
- A path variable over more than one hop, and multi-step optional patterns.

## Schema file

JSON. `nodes` maps each label to its properties; `edges` lists each
relationship shape. Property types are shown to the model by `trail prompt`
and used for type checks (`E220`) when they are one of `string`, `int`,
`float`, `bool`, `list ...` or `map` (and common synonyms); anything else is
left unchecked. An optional `"functions": ["my.func"]` list names extra
functions to accept beside the built-in ones.

```json
{
  "nodes": {
    "Person": { "name": "string", "born": "int" },
    "Movie": { "title": "string", "released": "int" }
  },
  "edges": [
    { "type": "ACTED_IN", "from": "Person", "to": "Movie", "props": { "roles": "list of string" } },
    { "type": "DIRECTED", "from": "Person", "to": "Movie" },
    { "type": "FOLLOWS", "from": "Person", "to": "Person" }
  ]
}
```

A relationship type that connects several label pairs is listed once per
pair. Every `from` and `to` must be a label under `nodes`. Unknown keys are
rejected.

## Errors

Syntax errors stop at the first one. All other errors are reported together,
in source order.

| Code | Meaning |
|---|---|
| `E001` | Unexpected character. |
| `E002` | A string or backtick-quoted name is never closed. |
| `E101` | Syntax error: something else was expected here. |
| `E201` | A variable is used but not defined. |
| `E202` | A variable is defined twice. |
| `E203` | Label is not in the schema. |
| `E204` | Relationship type is not in the schema. |
| `E205` | Property is not in the schema for that label or relationship type. |
| `E208` | Hop or link direction contradicts the schema. |
| `E209` | The schema has no such relationship between those labels. |
| `E210` | A clause is in the wrong place. |
| `E211` | The query has no `return` (and does not write). |
| `E212` | An aggregate is used where it cannot be, such as inside `where`. |
| `E213` | A `keep` value has no name. |
| `E214` | Two columns have the same name. |
| `E215` | Something that is not a node is used as one. |
| `E216` | A hop gives a label that conflicts with the one the variable already has. |
| `E217` | The parts of a `union` return different columns. |
| `E218` | A write clause is used but writes are turned off. |
| `E219` | `call` is used but procedure calls are turned off. |
| `E220` | Type mismatch, such as `"a" + 1` or a string property compared with a number. |
| `E221` | Unknown function. |
| `E222` | `load csv` is used but loading is turned off. |
| `E223` | An index or constraint command is used but schema commands are turned off. |
| `E300` | Cypher input (`from-cypher`) has a syntax error. |
| `E301` | Cypher input has no exact Trail form. |
| `E302` | Internal: a converted query was not valid Trail. Please report it. |

`E203` to `E205`, `E208` and `E209` need a schema. `E206` and `E207` are
retired: a hop without a stated or inferable direction now reads left to
right.
