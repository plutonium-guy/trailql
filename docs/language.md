# Trail language reference

A Trail query reads like SQL: `from`, `join`, `where`, `select`, `order by`,
`limit`. The difference is the `join`, which follows a named relationship
instead of matching keys. A query is a list of clauses, read top to bottom.
Each clause starts with a keyword, so line breaks are optional. Keywords are
lowercase. `#`, `//` and `/* ... */` are comments.

Contents: [Clauses](#clauses) · [Select](#select-steps-and-grouping) ·
[Joins](#joins) · [Paths](#paths) · [Labels](#labels) ·
[Values](#values-and-operators) · [Subqueries and union](#subqueries-and-union) ·
[Writing](#writing) · [Procedures, files, indexes](#procedures-files-indexes) ·
[One spelling](#one-spelling) · [Names](#names) ·
[Cypher to Trail](#cypher-to-trail) · [Not covered](#not-covered) ·
[Schema file](#schema-file) · [Errors](#errors)

## Clauses

| Clause | Meaning | Cypher |
|---|---|---|
| `from x: Label` | Bind a node variable. The label is optional. | `MATCH (x:Label)` |
| `join a REL b: Label` | Follow a relationship from `a` to `b`. | `MATCH (a)-[:REL]->(b:Label)` |
| `left join a REL b` | The same, but keep the row when nothing matches. | `OPTIONAL MATCH ...` |
| `where <condition>` | Filter what is in scope. | `WHERE ...` |
| `each x in <list>` | One row per item of the list. | `UNWIND <list> AS x` |
| `select <values>` | Last: the result columns. Earlier: a step that carries values forward. | `RETURN ...` / `WITH ...` |
| `having <condition>` | Filter the rows of the final `select`. | `WITH ... WHERE ... RETURN` |
| `order by a desc, b` | Order rows. `nulls first` / `nulls last` per key. | `ORDER BY ...` |
| `limit n` | Keep at most `n` rows. A whole number or a `$param`. | `LIMIT n` |
| `offset n` | Drop the first `n` rows. | `SKIP n` |

```
from p: Person {name: $actor}
join p ACTED_IN m: Movie
join d: Person DIRECTED m
select d.name, count(m) as films
having films >= 2
order by films desc
limit 5
```

The same query may be written in SQL's order, `select` first:

```
select d.name, count(m) as films
from p: Person {name: $actor}
join p ACTED_IN m: Movie
join d: Person DIRECTED m
group by d.name
having films >= 2
order by films desc
limit 5
```

A query that opens with `select` and then `from` or `join`, and has no other
`select`, is read this way. `trail fmt` prints it in pipeline order.

`where` may follow any clause that leaves something to filter. Two `where`
clauses in a row are joined with `and`. A `where` directly after a
`left join` filters the optional match, not the row.

A query may be a lone `select`: `select 1 + 1 as two`.

## Select, steps and grouping

**Grouping is implicit.** A `select` with an aggregate groups by every other
value in it. `select p.name, count(m)` counts per name; to count per person,
select the person: `select p, count(m) as n`.

`group by` may be written, and is checked: it has to list exactly the
non-aggregated values of the `select` it follows (`E224`). SQL's
`select p.name, count(m) ... group by p` is rejected for that reason. In
Cypher it would group by name, silently merging two people who share one.

**Without an aggregate, `select` returns one row per match**, duplicates
included; `select distinct` removes them.

**A `select` that is not last is a step.** Only what it selects exists after
it. A `where` after a step filters the step's rows, which is how to filter
on an aggregate and then carry on:

```
from p: Person
join p ACTED_IN m
select p, count(m) as films      # one row per person; only p and films exist now
where films >= 3
join p DIRECTED d
select p.name, films, count(d) as directed
```

A value selected in a step without `as name` is a column called what was
written, and writing the same thing again refers to it:

```
select p.name, count(m) as films   # columns `p.name` and films; p is gone
where films >= 3
select p.name, films
order by p.name
```

After the final `select`, `having` does the same job as that `where`.

In `order by` and `having`, a selected property may be named without its
variable, as in SQL: `select p.name, p.born order by born`. That works only
when the bare name is not a variable and exactly one selected value has
that property; otherwise it is `E201` as before. It may use the column
names, the selected expressions, or further aggregates:

```
select g.name, count(m) as n
having n > 10 and avg(m.released) > 1995
```

`select distinct ...` removes duplicate rows. `select *` keeps everything in
scope, and `select *, expr as n` adds to it.

`order by`, `limit` and `offset` follow a `select`. Written before the final
`select`, straight after the matching clauses, they apply to the rows so far
(`from p: Person order by p.born limit 1 select p.name`). `limit` and
`offset` may come in either order.

## Joins

```
[left] join <from>[: <Label>] [{props}] [out|in|any] <REL>[|<REL>...][*<range>]
    <to>[: <Label>] [{props}] [as <name>]  [<more steps>]  [path <name>]
```

| Form | Meaning |
|---|---|
| `join a REL b` | `a -REL-> b`, as it reads. If the schema only allows `b -REL-> a`, that is used. |
| `join a out REL b` | `a -> b` |
| `join a in REL b` | `a <- b` |
| `join a any REL b` | Either way. |
| `join a REL\|OTHER b` | Any of several relationship types. |
| `join a out _ b` | Any relationship type. |
| `join a REL b as r` | Name the relationship so `r.prop` can be used. |
| `join a REL _` | A target that needs no name. `_: Label` to require a label. |
| `join a REL b` (b bound) | No new variable: `a` must reach `b`. |
| `join d: Person DIRECTED m` (only m bound) | `d` is the new node. It still reads first name to second. |
| `join p: Person ACTED_IN m` (neither bound) | A join may open a pattern when its start has a label or filter. |
| `join a R1 b R2 c` | A chain: one pattern from `a` through `b` to `c`. |
| `left join a R1 b R2 c` | The whole chain matches, or none of it does. |
| `left join g: Genre {name: "x"}` | A node on its own, optionally. It needs a label or filter. |

`{prop: value}` after a name or label is an equality filter:
`from p: Person {name: $n}`, `join p ACTED_IN m {released: 1999}`.

A join whose start is unknown and has no label or filter is error `E201`:
that is nearly always a misspelt name, and accepting it would silently match
a second, unconnected pattern.

### Direction

With a schema loaded and no direction word, Trail looks at the labels on
both ends and the declared shape of the relationship type:

- It fits one way only: that direction is used. `join m DIRECTED d` from a
  movie becomes `(m)<-[:DIRECTED]-(d)`.
- It fits both ways (`FOLLOWS: Person -> Person`): the join means what it
  says, read left to right. `join a FOLLOWS b` is `a` follows `b`.
- It fits neither way: error `E209`, with the shapes the schema does have.

A direction word that contradicts the schema is error `E208`. Without a
schema every join reads left to right unless it has a direction word.

When the target has no written label and the schema allows only one, Trail
remembers that label, so properties on the target are still checked.

### Chains and separate joins

A chain is one pattern. Each step has its own direction, target and
relationship name:

```
join p ACTED_IN m in DIRECTED d as r
```

Within one chain a relationship is never used twice (Cypher's rule for a
pattern). Separate `join` clauses are matched independently, so a walk out
and back can land where it started:

```
from a: Person {name: "Meg Ryan"}
join a ACTED_IN m
join m ACTED_IN b      # b can be Meg herself
where b <> a           # add this to exclude her
select distinct b.name
```

Written as one chain, `join a ACTED_IN m ACTED_IN b`, she is excluded
without the `where`.

## Paths

| Form | Meaning |
|---|---|
| `join a REL*1..3 b` | Between 1 and 3 steps. |
| `join a REL*2 b` | Exactly 2 steps. |
| `join a REL*2.. b`, `*..3`, `*` | At least 2; at most 3; one or more. |
| `join a REL*1..3 b as rs` | `rs` is the list of relationships walked. |
| `join a REL*1..3 b path p` | Name the path: `length(p)`, `nodes(p)`, `relationships(p)`. On a chain it spans every step. |
| `shortest join a any REL b path p` | One shortest path (`shortestPath`). Any length unless a range is given. |
| `all shortest join a any REL*..5 b path p` | Every shortest path (`allShortestPaths`). |

`repeat` walks a pattern of several steps end to end, a stated number of
times (Cypher's quantified path pattern):

```
from a: Station {name: "Denmark Hill"}
repeat a to b: Station *1..4 (
  join x in CALLS_AT stop NEXT next_stop out CALLS_AT y
  where next_stop.time > stop.time
) path p
select b.name, length(p)
```

Inside the brackets go `join` clauses that form one chain, then at most one
`where`. The names inside are new: each stands for one node per repetition,
and outside the brackets it is the list of them. `a` and `b` are the ends of
the whole walk; either may be bound already or new.

`path` and `repeat` are not reserved words.

## Labels

| Form | Meaning | Cypher |
|---|---|---|
| `from p: Person & Actor` | A node with both labels. | `(p:Person:Actor)` |
| `from n: Person \| Company` | A node with either. | `(n:Person\|Company)` |
| `where p is Actor` | Label test. | `p:Actor` |
| `where p is not Actor` | Negated. | `NOT p:Actor` |
| `where r is DIRECTED` | Relationship type test, on a relationship variable. | `r:DIRECTED` |

A variable with several labels may use the properties of any of them. After
`A | B` Trail does not know which label the node has, so its properties are
not checked. `&` and `|` cannot be mixed on one node.

With a schema, a join onto an existing variable may not give it a label it
was not bound with (`E216`).

## Values and operators

| Kind | Examples |
|---|---|
| Numbers | `42`, `3.5`, `1.5e3`, `0x1F` |
| Strings | `"text"`, `'text'`, with `\"`, `\'`, `\\`, `\n`, `\t` |
| Other literals | `true`, `false`, `null` |
| Lists | `[1, 2, 3]` |
| Maps | `{name: "Ann", "odd key": 1}` |
| Parameters | `$name` |
| Properties | `p.name`, `r.since`, `date("2020-03-04").year` |
| Indexing | `xs[0]`, `xs[-1]`, `xs[1..3]`, `xs[..2]`, `xs[2..]` |
| Comparison | `=`, `<>`, `<`, `<=`, `>`, `>=` |
| Arithmetic | `+`, `-`, `*`, `/`, `%`, `^` |
| Logic | `and`, `or`, `xor`, `not`, parentheses |
| Membership | `x in [1, 2]`, `x not in [1, 2]` |
| Text | `contains`, `starts with`, `ends with`, `matches` (regular expression) |
| Null tests | `is null`, `is not null` |
| Conditional | `case when a then b else c end`, `case x when 1 then "one" else "other" end` |
| List comprehension | `[x in xs where x > 1 \| x * 2]`; the `where` and the `\|` part are each optional |
| Quantifiers | `any(x in xs where ...)`, `all(...)`, `none(...)`, `single(...)` |
| Pattern exists | `exists(join p ACTED_IN m where m.released > 2000)` |
| Pattern count | `count(join p ACTED_IN _)` |
| Pattern collect | `collect(join p ACTED_IN m select m.title)` |
| Map projection | `p {.name, .born, films: n, .*}` |
| Fold | `reduce(total = 0, x in xs \| total + x)` |
| Functions | As in Cypher: `count(*)`, `count(distinct x)`, `sum`, `avg`, `min`, `max`, `collect`, `size`, `toLower`, `coalesce`, `point.distance(...)`, ... |

SQL's forms are accepted and turned into the ones above:

| Written | Means |
|---|---|
| `x like "ab%"` | `x starts with "ab"` |
| `x like "%ab"`, `"%ab%"`, `"ab"` | `ends with`, `contains`, `=` |
| `x like "a_c%"` | `x matches "a.c.*"` |
| `x between 1 and 5` | `x >= 1 and x <= 5` |
| `x in (1, 2, 3)` | `x in [1, 2, 3]` |

`like` takes a pattern written out as a string; for a computed one use
`starts with`, `contains` or `matches`.

Binding strength, loosest first: `or`, `xor`, `and`, `not`, comparisons,
`+ -`, `* / %`, `^`, unary `-`, then property access and indexing.
Comparisons do not chain: write `a < b and b < c`.

Inside `exists(...)` and `count(...)` only `from`, `join`, `repeat` and
`where` are allowed. The pattern sees the outer variables.

Function names and argument types are checked. With a schema, so are
property types: `p.born = "1950"` and `p.name * 2` are errors (`E220`).
Aggregates are refused where Cypher refuses them (`E212`).

## Subqueries and union

```
from p: Person
sub (                             # runs once per row; sees the outer variables
  join p ACTED_IN m
  select count(m) as films        # its columns join the outer row
)
select p.name, films
```

`sub ( ... ) batch 1000` commits the subquery's writes every 1000 rows
(`IN TRANSACTIONS`); `batch` alone uses the database default.

```
from p: Person where p.born < 1950 select p.name as name
union
from m: Movie where m.released > 1999 select m.title as name
```

`union` removes duplicate rows; `union all` keeps them. Each part is a full
query with its own variables, and every part must return the same column
names (`E217`). To order or limit across a union, wrap it in a `sub`.

## Writing

Write clauses are rejected (`E218`) unless the compiler is run with
`--allow-write` (`Options { allow_write: true, .. }` in the library).

| Clause | Meaning | Cypher |
|---|---|---|
| `create p: Person {name: "Ann"}` | New node. `_` for no name. | `CREATE (p:Person {name: "Ann"})` |
| `link a REL b` | New relationship from `a` to `b`. | `CREATE (a)-[:REL]->(b)` |
| `link a REL b {since: 2020} as r` | With properties and a name. | `CREATE (a)-[r:REL {since: 2020}]->(b)` |
| `link a REL m: Movie {title: "X"}` | An end written with a label is created too. | `CREATE (a)-[:REL]->(m:Movie {title: "X"})` |
| `merge p: Person {name: "Ann"}` | Find the node or create it. | `MERGE (p:Person {name: "Ann"})` |
| `merge link a REL b` | Find the relationship or create it. | `MERGE (a)-[:REL]->(b)` |
| `merge link a REL m: Movie {title: "X"}` | Find the whole pattern or create all of it. | `MERGE (a)-[:REL]->(m:Movie {...})` |
| `on create set ...` / `on match set ...` | After a `merge`: what to set in each case. | `ON CREATE SET` / `ON MATCH SET` |
| `set p.born = 1991` | Set a property. | `SET p.born = 1991` |
| `set p += {city: "Oslo"}` | Add or overwrite the listed properties. | `SET p += {...}` |
| `set p = {name: "Ann"}` | Replace all properties. | `SET p = {...}` |
| `set p: Actor` | Add a label. | `SET p:Actor` |
| `remove p.born, p: Actor` | Take off a property or a label. | `REMOVE p.born, p:Actor` |
| `delete r` | Delete a relationship, or a node with no relationships. | `DELETE r` |
| `detach delete p` | Delete a node and its relationships. | `DETACH DELETE p` |
| `foreach x in xs do ( set p.n = x )` | Run write clauses per list item. | `FOREACH (x IN xs \| ...)` |

Rules:

- In `link`, a bare name is a node bound earlier. A name with a label (or
  `_`) is a new node; writing a label on a bound name is error `E202`.
- After a bare end, `{...}` belongs to the relationship. A labelled end
  takes the first `{...}` as its own properties and a second as the
  relationship's.
- `link` never infers direction: the first node is the start. With a schema,
  a link that only fits the other way is error `E208`, with the corrected
  line in the hint.
- In `create`, `link` and `merge`, `{...}` sets properties; in `from` and
  `join` it filters.
- A query that writes does not need a `select`. Reads may follow writes
  freely; Trail emits the `WITH *` Cypher wants between them.

```
create p: Person {name: "New Actor", born: 1990}
from m: Movie {title: "Cast Away"}
link p ACTED_IN m {roles: ["Wilson"]} as r
set m.tagline = "At the edge of the world"
select p.name, r.roles, m.tagline
```

## Procedures, files, indexes

```
call db.labels() yield label              needs --allow-call
where label <> "Internal"
select label

load csv "file:///f.csv" as row           needs --allow-load
load csv $url as row without headers      also `separator ";"`

create index name on Person (name)        these need --allow-schema
create index on link ACTED_IN (roles)
create constraint name on Person (name) unique      or `required`, `key`
drop index name        drop constraint name
show indexes           show constraints
```

Yielded names become variables. A query may end with a `call`. Procedure
names and yielded fields are not validated: Trail cannot see inside a
procedure, and many of them write, so `--allow-call` is its own switch.

## One spelling

Trail accepts more than one spelling where people and models reliably write
another, and `trail fmt` (and `trailql::format`) rewrites all of them to the
one in this reference. The guide given to models (`trail prompt`) teaches
only that one.

| Also accepted | Written by `trail fmt` |
|---|---|
| `find` | `from` |
| `hop` | `join` |
| `optional hop`, `optional join` | `left join` |
| `optional find x: L` | `left join x: L` |
| `keep`, `return` | `select` |
| `sort` | `order by` |
| `skip` | `offset` |
| `join a REL as r b` | `join a REL b as r` |
| `!=`, `==` | `<>`, `=` |
| `=~` | `matches` |
| `like`, `between`, `in (...)` | see [Values](#values-and-operators) |
| `select ... from ...` (SQL order) | `from ... select ...` |
| `group by ...` | dropped: the `select` already says it |
| `where` after the final `select` | `having` |
| `having` after a step | `where` |
| `limit n offset m` | `offset m`, then `limit n` |

`return` is not quite `select`: it always ends the query, so a clause after
it is an error rather than a sign that it was a step.

## Names

Names are letters, digits and `_`, not starting with a digit. Wrap anything
else, or a reserved word, in backticks: `` `first name` ``, `` `end` ``.
After a `.` and as a map key, reserved words are allowed without backticks
(`p.end`, `{set: 1}`).

Reserved words: `from join select where having offset limit like between
each union shortest call yield out in any as and or xor not contains starts
ends with matches is null true false distinct asc desc case when then else
end exists create link merge set remove delete detach`, and the older
spellings `find hop optional keep return sort skip`.

Not reserved, special only in one position: `left` (before `join`), `order`
and `group` (before `by`), `repeat`, `to`, `path`, `all`, `none`, `single`,
`on`, `match`, `sub`, `foreach`, `do`, `load`, `csv`, `without`, `headers`,
`separator`, `batch`, `index`, `constraint`, `drop`, `show`, `unique`,
`required`, `key`, `nulls`, `first`, `last`, `reduce`, `collect`. So
`left(s, 2)` is still the function and `order` is still a usable name.

Keywords are lowercase only. Uppercase words are ordinary names, so
relationship types such as `CONTAINS`, `IN` or `SET` need no quoting.

Names that collide with a Cypher keyword are backtick-quoted in the output
automatically.

## Cypher to Trail

`trail from-cypher` (and `trailql::to_trail`) converts the other way. It
writes every direction out, keeps each multi-step pattern as one chained
`join`, starts single steps from a node that is already bound, and turns
inline `{prop: value}` filters into `where`. Where two patterns of one
`MATCH` could reuse a relationship, it names both and adds `r1 <> r2` (or
`r not in rs` for a variable-length one), because Cypher forbids that and
separate joins do not.

It refuses (`E301`) what Trail cannot say exactly:

- an `OPTIONAL MATCH` of several comma-separated patterns (it is
  all-or-nothing in Cypher; clause by clause it would not be), or one whose
  several steps start at a new node with no label;
- `shortestPath` over more than one relationship;
- label expressions that mix `&` and `|`;
- `MERGE` of more than one relationship, or of an unlabelled new node;
- a quantified pattern joined to further pattern parts; `YIELD *`.

| Cypher | Trail |
|---|---|
| `MATCH (p:Person)` | `from p: Person` |
| `MATCH (p)-[:R]->(m)` | `join p out R m` |
| `MATCH (p)<-[:R]-(m)` | `join p in R m` |
| `MATCH (a)-[:R]->(b)<-[:S]-(c)` | `join a out R b in S c` |
| `MATCH (p)-[r:R*1..3]-(m)` | `join p any R*1..3 m as r` |
| `MATCH (n:A\|B)` | `from n: A \| B` |
| `MATCH (n WHERE n.x > 1)` | `from n` + `where n.x > 1` |
| `OPTIONAL MATCH (a)-[:R]->(b)-[:S]->(c)` | `left join a out R b out S c` |
| `MATCH q = shortestPath(...)` | `shortest join ... path q` |
| `MATCH (a) ((x)-[:R]->(y)){1,3} (b)` | `repeat a to b *1..3 ( join x out R y )` |
| `-[:R]->{1,3}`, `-[:R]->+` | `R*1..3`, `R*` |
| `WITH`, `RETURN` | `select` |
| `UNWIND xs AS x` | `each x in xs` |
| `ORDER BY`, `SKIP` | `order by`, `offset` |
| `p:Label` in `WHERE` | `p is Label` |
| `a < b < c` | `a < b and b < c` |
| `EXISTS { ... }`, `COUNT { ... }` | `exists(join ...)`, `count(join ...)` |
| `[(a)-[:R]->(b) \| b.name]` | `collect(join a out R b select b.name)` |
| `=~` | `matches` |
| `CREATE (a)-[:R]->(b)` | `link a R b` |
| `MERGE (a)-[:R]->(b:B {k: 1})` | `merge link a R b: B {k: 1}` |
| `CALL { ... }` | `sub ( ... )` |
| `FOREACH (x IN xs \| ...)` | `foreach x in xs do ( ... )` |

## Not covered

These parts of Cypher have no Trail form:

- Database, user and role administration; full-text and vector index
  creation.
- Quantified patterns that are only part of a longer pattern, and nested
  ones.
- `MERGE` of a pattern longer than one relationship.
- Dynamic labels and properties (`n[$key]` works; `SET n:$(label)` does not).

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
| `E208` | Join or link direction contradicts the schema. |
| `E209` | The schema has no such relationship between those labels. |
| `E210` | A clause is in the wrong place. |
| `E211` | The query returns nothing (and does not write). |
| `E212` | An aggregate is used where it cannot be, such as inside `where`. |
| `E213` | A value a `sub` hands back has no name. |
| `E214` | Two columns have the same name. |
| `E215` | Something that is not a node is used as one. |
| `E216` | A join gives a label that conflicts with the one the variable already has. |
| `E217` | The parts of a `union` return different columns. |
| `E218` | A write clause is used but writes are turned off. |
| `E219` | `call` is used but procedure calls are turned off. |
| `E220` | Type mismatch, such as `"a" + 1` or a string property compared with a number. |
| `E221` | Unknown function. |
| `E222` | `load csv` is used but loading is turned off. |
| `E223` | An index or constraint command is used but schema commands are turned off. |
| `E224` | `group by` does not match what `select` groups by. |
| `E300` | Cypher input (`from-cypher`) has a syntax error. |
| `E301` | Cypher input has no exact Trail form. |
| `E302` | Internal: a converted query was not valid Trail. Please report it. |

`E203` to `E205`, `E208` and `E209` need a schema. `E206` and `E207` are
retired.
