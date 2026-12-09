use trailql::{Options, compile_with, format, to_trail};

fn trail(cypher: &str) -> String {
    to_trail(cypher).unwrap_or_else(|e| panic!("{cypher}: {e:?}"))
}

fn code(cypher: &str) -> String {
    to_trail(cypher).expect_err("should be refused")[0]
        .code
        .to_string()
}

/// Cypher -> Trail -> Cypher.
fn round(cypher: &str) -> String {
    compile_with(&trail(cypher), None, Options::ALL).unwrap_or_else(|e| panic!("{cypher}: {e:?}"))
}

#[test]
fn pattern_becomes_find_and_hops() {
    assert_eq!(
        trail(
            "MATCH (p:Person)-[:ACTED_IN]->(m:Movie)<-[:DIRECTED]-(d {name: 'Lana'}) \
             WHERE m.released > 1990 RETURN p.name AS name ORDER BY name DESC LIMIT 5;"
        ),
        "find p: Person\nhop p out ACTED_IN m: Movie\nhop m in DIRECTED d\n\
         where d.name = \"Lana\" and m.released > 1990\nreturn p.name as name\nsort name desc\nlimit 5"
    );
}

#[test]
fn keywords_are_case_insensitive() {
    assert_eq!(
        trail("match (n) where n.x is not null return n"),
        "find n\nwhere n.x is not null\nreturn n"
    );
}

#[test]
fn relationship_uniqueness_is_kept() {
    assert_eq!(
        trail("MATCH (a)-[:KNOWS]->(b)-[:KNOWS]->(c) RETURN c"),
        "find a\nhop a out KNOWS as r1 b\nhop b out KNOWS as r2 c\nwhere r1 != r2\nreturn c"
    );
    // Different types can never be the same relationship.
    assert!(!trail("MATCH (a)-[:X]->(b)-[:Y]->(c) RETURN c").contains("!="));
}

#[test]
fn untyped_relationship() {
    assert_eq!(
        trail("MATCH (a)--(b) RETURN b"),
        "find a\nhop a any _ b\nreturn b"
    );
    assert_eq!(
        round("MATCH (a)-[r]->(b) RETURN r"),
        "MATCH (a)\nMATCH (a)-[r]->(b)\nRETURN r"
    );
}

#[test]
fn starts_from_the_bound_node() {
    assert_eq!(
        trail("MATCH (m:Movie) MATCH (p:Person)-[:ACTED_IN]->(m) RETURN p"),
        "find m: Movie\nhop m in ACTED_IN p: Person\nreturn p"
    );
}

#[test]
fn optional_and_with() {
    assert_eq!(
        trail(
            "MATCH (p) OPTIONAL MATCH (p)-[:R]->(m) WITH p, count(m) AS n WHERE n > 0 RETURN p, n"
        ),
        "find p\noptional hop p out R m\nkeep p, count(m) as n\nwhere n > 0\nreturn p, n"
    );
}

#[test]
fn pattern_conditions_and_comprehensions() {
    assert_eq!(
        trail("MATCH (p) WHERE NOT (p)-[:R]->(:M) RETURN [(p)-[:F]->(f) | f.name] AS fs"),
        "find p\nwhere not exists(hop p out R _: M)\nreturn collect(hop p out F f return f.name) as fs"
    );
    assert_eq!(
        trail("MATCH (m) RETURN COUNT { (m)<-[:A]-(a) WHERE a.x > 1 } AS n"),
        "find m\nreturn count(hop m in A a where a.x > 1) as n"
    );
}

#[test]
fn shortest_path() {
    assert_eq!(
        trail("MATCH p = shortestPath((a:P {name: $a})-[:F*..5]-(b:P)) RETURN length(p)"),
        "find a: P\nshortest hop a any F*..5 b: P path p\nwhere a.name = $a\nreturn length(p)"
    );
}

#[test]
fn writes() {
    assert_eq!(
        trail(
            "MATCH (a:P), (b:P) WHERE a.x = 1 CREATE (a)-[:F {w: 1}]->(b), (c:Q {n: 1}) SET a.y = 2, b:Z"
        ),
        "find a: P\nfind b: P\nwhere a.x = 1\nlink a F b {w: 1}\ncreate c: Q {n: 1}\nset a.y = 2, b: Z"
    );
    assert_eq!(
        trail("MERGE (p:P {k: 1}) ON CREATE SET p.c = 1 ON MATCH SET p.m = 1"),
        "merge p: P {k: 1}\n  on create set p.c = 1\n  on match set p.m = 1"
    );
    assert_eq!(
        trail("CREATE (a:P {n: 1})-[:F]->(b:P) DETACH DELETE a"),
        "create a: P {n: 1}\ncreate b: P\nlink a F b\ndetach delete a"
    );
}

#[test]
fn subquery_union_and_call() {
    assert_eq!(
        trail(
            "UNWIND [1] AS x CALL { WITH x MATCH (m) WHERE m.y > x RETURN count(m) AS c } RETURN x, c UNION RETURN 0 AS x, 0 AS c"
        ),
        "each x in [1]\nsub (\n  find m\n  where m.y > x\n  return count(m) as c\n)\nreturn x, c\nunion\nreturn 0 as x, 0 as c"
    );
    assert_eq!(
        trail("CALL db.labels() YIELD label WHERE label <> 'X' RETURN label"),
        "call db.labels() yield label\nwhere label != \"X\"\nreturn label"
    );
}

#[test]
fn schema_commands() {
    assert_eq!(
        trail("CREATE CONSTRAINT pn IF NOT EXISTS FOR (p:Person) REQUIRE p.name IS UNIQUE"),
        "create constraint pn on Person (name) unique"
    );
    assert_eq!(trail("SHOW INDEXES"), "show indexes");
}

#[test]
fn reserved_words_are_quoted() {
    assert_eq!(
        trail("MATCH (find:Sort) RETURN find.limit"),
        "find `find`: `Sort`\nreturn `find`.limit".replace("`Sort`", "Sort")
    );
}

#[test]
fn inexact_forms_are_refused() {
    assert_eq!(
        code("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m)<-[:B]-(d) RETURN p"),
        "E301"
    );
    assert_eq!(code("MATCH p = (a)-[:A]->(b)-[:B]->(c) RETURN p"), "E301");
    assert_eq!(code("MATCH (n:A|B) RETURN n"), "E301");
    assert_eq!(code("MERGE (a:A)-[:R]->(b:B)"), "E301");
    assert_eq!(code("RETURN 1 < 2 < 3"), "E301");
    assert_eq!(code("MATCH (n RETURN n"), "E300");
}

#[test]
fn formatter_is_stable() {
    let src = "find p:Person   hop p ACTED_IN m where m.x>1 and (p.a or p.b) return p.name as n sort n desc";
    let once = format(src).unwrap();
    assert_eq!(
        once,
        "find p: Person\nhop p ACTED_IN m\nwhere m.x > 1 and (p.a or p.b)\nreturn p.name as n\nsort n desc"
    );
    assert_eq!(format(&once).unwrap(), once);
}

#[test]
fn uniqueness_covers_variable_length() {
    assert_eq!(
        trail("MATCH (a)-[:R*1..2]->(b)-[:R]->(c) RETURN c"),
        "find a\nhop a out R as r1 *1..2 b\nhop b out R as r2 c\nwhere r2 not in r1\nreturn c"
    );
    assert!(
        trail("MATCH (a)-[:R*]->(b)-[:R*]->(c) RETURN c").contains("none(x3 in r1 where x3 in r2)")
    );
    assert_eq!(code("MATCH (a)-[r:R]->(b)-[r]->(c) RETURN c"), "E300");
}

#[test]
fn number_forms() {
    assert_eq!(
        trail("RETURN 1.5e3 AS a, 2E-2 AS b, 0x1F AS c"),
        "return 1.5e3 as a, 2E-2 as b, 31 as c"
    );
}
