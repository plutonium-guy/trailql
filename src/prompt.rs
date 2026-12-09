//! The text handed to a language model so it can write Trail: the whole
//! language on one screen, followed by the graph's schema. Only what the
//! given options permit is described, so a read-only deployment never
//! teaches the model the write clauses.

use crate::check::Options;
use crate::schema::{Props, Schema};

const READ: &str = r#"You write graph queries in Trail, a small language that compiles to Cypher.

A query is a list of clauses, read top to bottom. Keywords are lowercase.

  find p: Person                  bind a node variable (label optional)
  hop p ACTED_IN m: Movie         follow a relationship from p to m
  where m.released > 2000         filter (and, or, xor, not, parentheses)
  each x in [1, 2, 3]             one row per list item
  keep p, count(m) as n           carry values forward; aggregates group by the rest
  return p.name, n                the result columns; exactly one, last
  return distinct p.name          drop duplicate rows (also `keep distinct`)
  sort n desc, p.name             after return or keep, or before return to order the
                                  rows so far; `nulls first` / `nulls last`
  skip 10
  limit 5

Hops
  hop a REL b                     a -REL-> b, as it reads; if the schema only allows
                                  b -REL-> a, that is used instead
  hop a out REL b                 force a -> b
  hop a in REL b                  force a <- b
  hop a any REL b                 either way
  hop a REL|OTHER b               several relationship types
  hop a out _ b                   any relationship type (direction required)
  hop a REL as r b                name the relationship, then use r.prop
                                  (`hop a REL b as r` means the same)
  hop a REL*1..3 b                1 to 3 steps; also *2, *2.., *..3, *
  hop a REL _: Label              target you do not need a name for
  hop a REL*1..3 b path p         name the whole path: length(p), nodes(p)
  shortest hop a out REL b path p     one shortest path (any length unless *..n given)
  all shortest hop a any REL b path p every shortest path
  optional hop a REL b            keep a even when there is no match
  optional find g: Genre          same, for a node
  hop a REL b                     where b already exists: a join, no new variable
  hop d: Person DIRECTED m        where only m exists: d is the new node
  hop p: Person ACTED_IN m        a hop may start the query when its start has a label
  find p: Person {name: "Ann"}    {prop: value} after a name or label filters by equality;
  hop p ACTED_IN m {released: 1999}   the same on either end of a hop

Labels
  find p: Person & Actor          a node with both labels
  where p is Actor                label test; also `is not Actor`, and `r is REL`

Values
  42  3.5  "text"  true  false  null  [1, 2, 3]  {key: value}  $param
  = != < <= > >=   + - * / % ^   and or xor not
  in   not in   contains   starts with   ends with   matches (regex)
  is null   is not null
  xs[0]  xs[-1]  xs[1..3]  xs[..2]  xs[2..]
  [x in xs where x > 1 | x * 2]           list comprehension
  any(x in xs where ...)                  also all, none, single
  case when a then b else c end           also: case x when 1 then "one" end
  exists(hop p ACTED_IN m where m.released > 2000)    true if the pattern matches
  count(hop p ACTED_IN _)                             how many times it matches
  collect(hop p ACTED_IN m return m.title)            list of one value per match
  p {.name, .born, films: n}              map built from a node; `.*` for every property
  reduce(total = 0, x in xs | total + x)  fold a list
  functions as in Cypher: count(*), count(distinct x), sum, avg, min, max,
  collect, size, toLower, coalesce, date, point.distance, ...

Subqueries
  sub (                           runs once per row; sees the outer variables
    hop p ACTED_IN m
    return count(m) as films      its return columns join the outer row
  )

Combining
  keep *                          keep everything in scope; `keep *, expr as n` adds to it
  return *                        return everything in scope
  <query> union <query>           rows of both, duplicates removed; `union all` keeps them.
                                  Every part ends in `return` with the same column names.

Rules
  - No arrows, no (x:Label) patterns, no semicolons.
  - Every variable is bound by find, hop or each before use.
  - A label goes right after the name it describes: `hop a: Person ACTED_IN m: Movie`.
  - Aggregates never go in where. Compute with keep, then filter:
      keep p, count(m) as n
      where n > 3
  - Every value in keep that is not a plain variable needs `as name`.
  - Hops are matched independently, so a walk out and back (a to m to b)
    can land on a again. Add `where b != a` when that is not wanted.
  - Use only labels, relationship types and properties from the schema.
  - Use $params for user-supplied values instead of pasting them in.
  - Reserved words used as names need backticks: `end`, `set`, `case`.
  - # starts a comment.
  - Function names and argument types are checked: "a" + 1 or p.name > 3 is an error.

Example
  find p: Person
  where p.name = $actor
  hop p ACTED_IN m: Movie
  hop m in DIRECTED d: Person
  keep d, count(m) as films
  where films >= 2
  return d.name, films
  sort films desc
  limit 5
"#;

const READ_ONLY: &str = "
This deployment is read-only: create, link, merge, set, remove and delete are rejected.
";

const WRITE: &str = r#"
Writing
  create p: Person {name: "Ann", born: 1990}    new node (`_` for no name)
  link a REL b                    new relationship, always a -> b
  link a REL as r b {since: 2020} with a name and properties
  merge p: Person {name: "Ann"}   find it or create it
    on create set p.born = 1990
    on match set p.seen = true
  merge link a REL b              find or create the relationship
  set p.born = 1991, p += {city: "Oslo"}, p: Actor
  remove p.born, p: Actor         take off a property or a label
  delete r                        delete a relationship or an unconnected node
  detach delete p                 delete a node and its relationships

  - `link` joins two variables that already exist; bind or create both first.
  - `link` does not infer direction: the first node is the start. Swap the
    names to point the other way.
  - A query that writes does not need `return`.
  - In create and merge, `{...}` sets properties; in find and hop it filters.
  foreach x in xs do ( set p.n = x )      run write clauses per list item
  sub ( ... ) batch 1000                  commit the subquery's writes every 1000 rows
"#;

const CALL: &str = r#"
Procedures
  call db.labels() yield label    run a procedure; yielded names become variables
  call some.proc($x) yield a as b
"#;

const NO_CALL: &str = "`call` is rejected in this deployment.\n";

const LOAD: &str = r#"
Loading files
  load csv "file:///people.csv" as row        row.column, values are strings
  load csv $url as row without headers        row[0], row[1]
  load csv $url as row separator ";"
"#;

const ADMIN: &str = r#"
Indexes and constraints
  create index person_name on Person (name)
  create index on link ACTED_IN (roles)
  create constraint person_key on Person (name) unique     also: required, key
  drop index person_name          drop constraint person_key
  show indexes                    show constraints
"#;

const CLOSING: &str = "
If the compiler rejects a query it returns errors with a code, line, column
and hint. Apply the hints and resubmit the whole query.
";

/// The guide, plus the schema when there is one.
pub fn render(schema: Option<&Schema>, options: Options) -> String {
    let mut out = String::from(READ);
    out.push_str(if options.allow_write {
        WRITE
    } else {
        READ_ONLY
    });
    out.push_str(if options.allow_call { CALL } else { NO_CALL });
    if options.allow_load {
        out.push_str(LOAD);
    }
    if options.allow_schema {
        out.push_str(ADMIN);
    }
    out.push_str(CLOSING);

    let Some(schema) = schema else {
        out.push_str(
            "\nNo schema is loaded: a hop reads left to right (a -REL-> b) unless it says `in` or `any`.\n",
        );
        return out;
    };

    out.push_str("\nSchema\n  Nodes\n");
    for (label, props) in &schema.nodes {
        out.push_str(&format!("    {label}{}\n", props_text(props)));
    }
    out.push_str("  Relationships (from -> to)\n");
    for edge in &schema.edges {
        out.push_str(&format!(
            "    {}: {} -> {}{}\n",
            edge.ty,
            edge.from,
            edge.to,
            props_text(&edge.props)
        ));
    }
    out
}

fn props_text(props: &Props) -> String {
    if props.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = props.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!(" ({})", parts.join(", "))
}
