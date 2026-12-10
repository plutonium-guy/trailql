//! The text handed to a language model so it can write Trail: the whole
//! language on one screen, followed by the graph's schema. Only what the
//! given options permit is described, so a read-only deployment never
//! teaches the model the write clauses.

use crate::check::Options;
use crate::schema::{Props, Schema};

const READ: &str = r#"You write graph queries in Trail. It reads like SQL, with one difference:
a `join` follows a named relationship instead of matching keys. Trail compiles to Cypher.

A query is a list of clauses, read top to bottom. Keywords are lowercase.

  from p: Person                  bind a node variable to every Person
                                  (`from a: A, b: B` binds several)
  join p ACTED_IN m: Movie        follow a relationship from p to m
  where m.released > 2000         filter (and, or, not, parentheses)
  select p.name, count(m) as n    the result columns
  order by n desc, p.name         also `nulls first` / `nulls last`
  limit 5
  offset 10

Select
  `select` returns one row per match, exactly the columns listed, duplicates
  included. `select distinct ...` drops duplicate rows.
  With an aggregate in it, `select` groups by its other values, as if they
  were listed in `group by`: `select p.name, count(m) as n` counts per name.
  Filter the result with `having`:
    select g.name, count(m) as n
    having n > 10

Steps
  Most queries need one `select`, at the end. A `select` that is not last is
  a step: only what it selects exists afterwards. Use one to aggregate and
  then carry on:
    from p: Person
    join p ACTED_IN m
    select p, count(m) as films   one row per person
    where films >= 3              filters the step
    join p DIRECTED d             continue from the people that are left
    select p.name, films, count(d) as directed
  `select *` keeps everything; `select *, expr as n` adds to it.

Joins
  join a REL b                    a -REL-> b, as it reads; if the schema only allows
                                  b -REL-> a, that is used instead
  join a out REL b                force a -> b
  join a in REL b                 force a <- b
  join a any REL b                either way
  join a REL b as r               name the relationship to use its properties: r.prop.
                                  A property the schema lists on a relationship
                                  belongs to r, never to a or b, and never stands alone.
  join a REL _                    `_`: a target you do not need a name for
  join a REL|OTHER b              several relationship types
  join a out _ b                  any relationship type (direction required)
  join a REL b                    where b already exists: no new variable, a must reach b
  join d: Person DIRECTED m       where only m exists: d is the new node
  join p: Person ACTED_IN m       a join may open the query when its start has a label
  join a R1 b R2 c                a chain: one pattern, a to b to c; each step may have
                                  its own direction: `join a R1 b in R2 c`
  join REL(parent=a, child=b)     the ends by the names the schema gives them, in
                                  either order. Required for every relationship
                                  the schema lists with "write: join ...": both
                                  its ends have the same label, so the order of
                                  a and b alone would say nothing. Labels and
                                  filters go inside: (parent=a, child=b: Account).
                                  A length goes after the type: REL*1..3(parent=a, child=b)
  left join a REL b               keep a when nothing matches; b is then null
  left join a R1 b R2 c           the whole chain matches, or none of it does
  left join g: Genre {name: "x"}  the same, for a node on its own
  where b is null                 after a left join, `where` filters rows as in SQL:
                                  this keeps the a that have no b. A test on b's
                                  values (b.x > 1) goes inside brackets instead:
                                  left join ( join a REL b where b.x > 1 )
  left join (                     several patterns as one: all of them match, or
    join a R1 b                   none does
    join c R2 b
    where c.x > b.x
  )
  from p: Person {name: "Ann"}    {prop: value} after a name or label filters by equality;
  join p ACTED_IN m {released: 1999}  the same on either end of a join

Paths
  join a REL*1..3 b               1 to 3 steps; also *2, *2.., *..3, * (one or more)
  join a REL*1..3 b path p        name the whole path: length(p), nodes(p), relationships(p)
  join a REL*1..3 b as rs         rs is the list of relationships walked:
                                  all(r.weight > 1 for r in rs)
  shortest join a any REL b path p        one shortest path (any length unless *..n given)
  all shortest join a any REL b path p    every shortest path
  repeat a to b *1..3 (           a pattern of several steps, repeated end to end;
    join x R1 y R2 z              x, y, z are new names, one node per repetition
    where z.rank > x.rank         (outside the brackets they are lists)
  ) path p

Labels
  from p: Person & Actor          a node with both labels
  from n: Person | Company        a node with either
  where p is Actor                label test; also `is not Actor`, and `r is REL`

Values
  42  3.5  "text"  'text'  true  false  null  [1, 2, 3]  {key: value}  $param
  = <> < <= > >=   + - * / % ^   and or xor not
  in [1, 2]   not in   contains   starts with   ends with   matches (regex)
  like "ab%"   between 1 and 5   in (1, 2)        accepted, as in SQL
  ==  True False None  xs[1:3]  len(xs)  1 < x < 5  a if c else b   accepted, as in Python
  is null   is not null
  xs[0]  xs[-1]  xs[1..3]  xs[..2]  xs[2..]
  [x * 2 for x in xs if x > 1]            list comprehension, as in Python
  any(x > 1 for x in xs)                  also all, none, single
  case when a then b else c end           also: case x when 1 then "one" end
  exists(join p ACTED_IN m where m.released > 2000)   true if the pattern matches
  count(join p ACTED_IN _)                            how many times it matches
  collect(join p ACTED_IN m select m.title)           list of one value per match
  p {.name, .born, films: n}              map built from a node; `.*` for every property
  reduce(total = 0, x in xs | total + x)  fold a list
  each x in [1, 2, 3]                     a clause: one row per list item
  functions as in Cypher: count(*), count(distinct x), sum, avg, min, max,
  collect, size, toLower, coalesce, date, point.distance, ...

Subqueries
  sub (                           runs once per row; sees the outer variables
    join p ACTED_IN m
    select count(m) as films      its columns join the outer row
  )
  <query> union <query>           rows of both, duplicates removed; `union all` keeps them.
                                  Every part ends in `select` with the same column names.

Rules
  - No arrows, no (x:Label) patterns, no `on` conditions, no semicolons.
  - Every variable is bound by from, join or each before use.
  - A label goes right after the name it describes: `join a: Person ACTED_IN m: Movie`.
  - Aggregates never go in where. Use `having`, or a step and then `where`.
  - Separate joins are matched independently, so a walk out and back (a to m to b)
    can land on a again. Add `where b <> a` when that is not wanted.
  - Use only labels, relationship types and properties from the schema, spelled
    exactly as there. Property names differ between labels: look each one up.
  - Reserved words used as names need backticks: `end`, `set`, `from`.
  - # starts a comment.
  - Function names and argument types are checked: "a" + 1 or p.name > 3 is an error.

Examples
  from p: Person {name: $actor}
  join p ACTED_IN m: Movie
  join d: Person DIRECTED m
  select d.name, count(m) as films
  having films >= 2
  order by films desc
  limit 5

  from o: Order
  join o CONTAINS p: Product as line        quantity is a property of CONTAINS
  where line.quantity > 1
  select o.id, p.name, line.quantity
"#;

const READ_ONLY: &str = "
This deployment is read-only: create, link, merge, set, remove and delete are rejected.
";

const WRITE: &str = r#"
Writing
  create p: Person {name: "Ann", born: 1990}    new node (`_` for no name)
  link a REL b                    new relationship, always a -> b
  link a REL b {since: 2020} as r  with properties and a name
  link a REL m: Movie {title: "X"}        an end with a label is created too
  link a R1 b R2 c                a chain, created as one pattern; `in R2` points
                                  that step back (c -> b)
  merge p: Person {name: "Ann"}   find it or create it
    on create set p.born = 1990
    on match set p.seen = true
  merge link a REL b              find or create the relationship (chains work too)
  set p.born = 1991, p += {city: "Oslo"}, p: Actor
  remove p.born, p: Actor         take off a property or a label
  delete r                        delete a relationship or an unconnected node
  detach delete p                 delete a node and its relationships

  - `link` does not infer direction: the first node is the start. Swap the
    names to point the other way.
  - A bare name in `link` is a node bound earlier; one with a label is new.
  - A query that writes does not need `select`.
  - In create, link and merge, `{...}` sets properties; in from and join it filters.
  foreach x in xs do ( set p.n = x )      run write clauses per list item
  sub ( ... ) batch 1000                  commit the subquery's writes every 1000 rows
"#;

const CALL: &str = r#"
Procedures
  call db.labels() yield label    run a procedure; yielded names become variables
  call some.proc($x) yield a as b
  call db.labels() yield *        every field; only when the call is the whole query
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
            "\nNo schema is loaded: a join reads left to right (a -REL-> b) unless it says `in` or `any`.\n",
        );
        return out;
    };

    out.push_str("\nSchema\n  Nodes\n");
    for (label, props) in &schema.nodes {
        out.push_str(&format!("    {label}{}\n", props_text(props)));
    }
    out.push_str("  Relationships (from -> to)\n");
    for edge in &schema.edges {
        let ends = edge.roles.as_ref().map_or(String::new(), |r| {
            format!(
                "   write: join {}",
                edge.role_form("a", "b").unwrap_or_default()
            ) + &format!(" ({} -> {})", r.from, r.to)
        });
        out.push_str(&format!(
            "    {}: {} -> {}{}{ends}\n",
            edge.ty,
            edge.from,
            edge.to,
            props_text(&edge.props)
        ));
    }
    if options.allow_call && !schema.procedures.is_empty() {
        out.push_str("  Procedures\n");
        for (name, procedure) in &schema.procedures {
            let yields: Vec<String> = procedure
                .yields
                .iter()
                .map(|(field, ty)| format!("{field}: {ty}"))
                .collect();
            out.push_str(&format!(
                "    {name}({}) yields {}\n",
                procedure.args.join(", "),
                if yields.is_empty() {
                    "nothing".to_string()
                } else {
                    yields.join(", ")
                }
            ));
        }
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
