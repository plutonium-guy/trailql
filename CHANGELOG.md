# Changelog

## Unreleased

- An item of a list that may hold nodes can be joined from:
  `each m in ring` then `join m PLACED o`. That covers a collected list, a
  parameter, `nodes(...)`, a property, a slice and a list of nodes. It was
  `E215` before. A list written out as values (`[1, 2]`) still is.

## 0.7.0

- `E230`: a `where` straight after a `left join` that compares a value from
  the optional side is refused, since it drops every row the `left` kept.
  The hint gives the form that keeps them:
  `left join ( join a REL b where b.x > 1 )`.
- The `E225` hint (a relationship whose ends must be named) is now the whole
  corrected line. A length is accepted after the bracket as well as before
  it: `join REL(parent=a, child=b)*1..3`.
- The schema text given to models shows the form to write beside each
  relationship with named ends.
- `scripts/dataset-test.sh`: two public datasets loaded through Trail, 33
  answers checked against plain Python.
- Prebuilt binaries for Linux, macOS and Windows.

## 0.6.0

- Named ends: a schema may name the two ends of a relationship (`roles`);
  a join between like-labelled nodes is then written
  `join PARENT_OF(parent=a, child=b)`, and the bare form is `E225`.
- `join ( ... )` and `left join ( ... )`: several patterns matched as one.
- `link` and `merge link` chain; `yield *`; `from a: A, b: B`.
- Python's expression forms are accepted. `[v for x in xs if c]` and
  `any(c for x in xs)` are the standard spelling.
- Procedure calls are checked where known (`E226` to `E228`).
- `trail schema` builds the schema file from a running Neo4j.
- `--dialect memgraph`.
- **Changed:** a `where` after a `left join` filters rows, as in SQL. It used
  to narrow the optional match. Queries that relied on that return
  different rows; write `left join ( ... where ... )` for the old meaning.
- **Fixed:** a join of several steps was checked as if it were one, so
  `shortest join a any ACTED_IN b` between two people was refused.

## 0.5.0

- SQL's words are the standard spelling: `from`, `join`, `left join`,
  `select`, `having`, `order by`, `offset`. The 0.4 spellings (`find`,
  `hop`, `keep`, `return`, `sort`, `skip`) still compile; `trail fmt`
  rewrites them.
- Chained joins, `like`, `between`, `in (...)`, `group by`.
