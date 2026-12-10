# Corp evaluation set (text-to-graph-query)

- `corp.schema.json` - schema of a mid-size company graph: 55 labels, 100 edges (11 self-edges, 12 reused relationship types, 28 edges with properties). Since run 3 the self-edges name their ends (`roles`); runs 1 and 2 were made without.
- `corp.fixture.cypher` - the data: 447 nodes, 1057 relationships, one `CREATE` after `MATCH (n) DETACH DELETE n;`.
- `gen_fixture.py` - the hand-written tables the fixture is generated from; edit there and rerun `python3 eval/gen_fixture.py`.
- `corp.questions.json` - 48 questions with reference Cypher, 8 per category: direction, property, relprop, multihop, aggregate, negation_optional.
- `validate.py` - `python3 eval/validate.py --load [--dump]`; needs a running container (default `trail-eval-neo4j`, started with `docker run -d --name trail-eval-neo4j -e NEO4J_AUTH=none neo4j:5-community`).

Validation performed (Neo4j 5.26 community):
- `trail prompt -s eval/corp.schema.json` loads the schema without error; the fixture loads without error.
- `validate.py` passes: every label, edge (type and end labels) and property of the schema occurs in the data with the declared value type, and the data holds nothing outside the schema; each label has 3+ nodes and each edge 2+ instances.
- Each reference query is read-only, returns 1-25 rows with no nulls or long decimals, and both the run and `EXPLAIN` report zero Neo4j notifications.
- Reversed-direction variants of q01-q08, q11, q20, q31 and q44, and wrong-property variants of q19, q20, q28, q37, q46 and q47, were run by hand; all return different rows from the reference.
- No self-edge has a symmetric pair, so following any of them backwards changes the result.
