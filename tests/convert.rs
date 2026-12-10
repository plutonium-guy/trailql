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
        "join p: Person out ACTED_IN m: Movie in DIRECTED d\n\
         where d.name = \"Lana\" and m.released > 1990\nselect p.name as name\norder by name desc\nlimit 5"
    );
}

#[test]
fn keywords_are_case_insensitive() {
    assert_eq!(
        trail("match (n) where n.x is not null return n"),
        "from n\nwhere n.x is not null\nselect n"
    );
}

#[test]
fn relationship_uniqueness_is_kept() {
    assert_eq!(
        trail("MATCH (a)-[:KNOWS]->(b), (b)-[:KNOWS]->(c) RETURN c"),
        "from a\njoin a out KNOWS b as r1\njoin b out KNOWS c as r2\nwhere r1 <> r2\nselect c"
    );
    // One pattern stays one chained join, which keeps the rule by itself.
    assert_eq!(
        trail("MATCH (a)-[:KNOWS]->(b)-[:KNOWS]->(c) RETURN c"),
        "from a\njoin a out KNOWS b out KNOWS c\nselect c"
    );
    assert_eq!(
        round("MATCH (a)-[:KNOWS]->(b)-[:KNOWS]->(c) RETURN c"),
        "MATCH (a)\nMATCH (a)-[:KNOWS]->(b)-[:KNOWS]->(c)\nRETURN c"
    );
    // Different types can never be the same relationship.
    assert!(!trail("MATCH (a)-[:X]->(b), (b)-[:Y]->(c) RETURN c").contains("<>"));
}

#[test]
fn untyped_relationship() {
    assert_eq!(
        trail("MATCH (a)--(b) RETURN b"),
        "from a\njoin a any _ b\nselect b"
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
        "from m: Movie\njoin m in ACTED_IN p: Person\nselect p"
    );
}

#[test]
fn optional_and_with() {
    assert_eq!(
        trail(
            "MATCH (p) OPTIONAL MATCH (p)-[:R]->(m) WITH p, count(m) AS n WHERE n > 0 RETURN p, n"
        ),
        "from p\nleft join p out R m\nselect p, count(m) as n\nwhere n > 0\nselect p, n"
    );
}

#[test]
fn pattern_conditions_and_comprehensions() {
    assert_eq!(
        trail("MATCH (p) WHERE NOT (p)-[:R]->(:M) RETURN [(p)-[:F]->(f) | f.name] AS fs"),
        "from p\nwhere not exists(join p out R _: M)\nselect collect(join p out F f select f.name) as fs"
    );
    assert_eq!(
        trail("MATCH (m) RETURN COUNT { (m)<-[:A]-(a) WHERE a.x > 1 } AS n"),
        "from m\nselect count(join m in A a where a.x > 1) as n"
    );
}

#[test]
fn shortest_path() {
    assert_eq!(
        trail("MATCH p = shortestPath((a:P {name: $a})-[:F*..5]-(b:P)) RETURN length(p)"),
        "from a: P\nshortest join a any F*..5 b: P path p\nwhere a.name = $a\nselect length(p)"
    );
}

#[test]
fn writes() {
    assert_eq!(
        trail(
            "MATCH (a:P), (b:P) WHERE a.x = 1 CREATE (a)-[:F {w: 1}]->(b), (c:Q {n: 1}) SET a.y = 2, b:Z"
        ),
        "from a: P\nfrom b: P\nwhere a.x = 1\nlink a F b {w: 1}\ncreate c: Q {n: 1}\nset a.y = 2, b: Z"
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
        "each x in [1]\nsub (\n  from m\n  where m.y > x\n  select count(m) as c\n)\nselect x, c\nunion\nselect 0 as x, 0 as c"
    );
    assert_eq!(
        trail("CALL db.labels() YIELD label WHERE label <> 'X' RETURN label"),
        "call db.labels() yield label\nwhere label <> \"X\"\nselect label"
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
        trail("MATCH (select:Sort) RETURN select.limit"),
        "from `select`: Sort\nselect `select`.limit"
    );
}

#[test]
fn inexact_forms_are_refused() {
    // More than one shortest path, or a shortest path over a longer pattern.
    assert_eq!(code("MATCH p = SHORTEST 3 (a)-[:R]-+(b) RETURN p"), "E301");
    assert_eq!(
        code("MATCH p = ANY SHORTEST (a)-[:R]->(x)-[:S]->+(b) RETURN p"),
        "E301"
    );
    assert_eq!(
        code("MATCH p = (a) ((x)-[:R]->(y)){1,3} (b)-[:S]->(c) RETURN p"),
        "E301"
    );
    // Cypher's own errors are passed on as such.
    assert_eq!(
        code("MATCH p = shortestPath((a)-[:R*]->(x)-[:S*]->(b)) RETURN p"),
        "E300"
    );
    assert_eq!(code("MATCH (n RETURN n"), "E300");
}

#[test]
fn optional_patterns_stay_whole() {
    // Several patterns in one OPTIONAL MATCH: all of them or none.
    assert_eq!(
        trail("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m), (p)-[:B]->(d) WHERE m.x > d.x RETURN p"),
        "from p\nleft join (\n  join p out A m\n  join p out B d\n  where m.x > d.x\n)\nselect p"
    );
    assert_eq!(
        round("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m), (p)-[:B]->(d) WHERE m.x > d.x RETURN p"),
        "MATCH (p)\nOPTIONAL MATCH (p)-[:A]->(m), (p)-[:B]->(d) WHERE m.x > d.x\nRETURN p"
    );
    // One MATCH never uses a relationship twice; the bracket keeps that.
    assert_eq!(
        round("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m), (p)-[:A]->(d) RETURN p"),
        "MATCH (p)\nOPTIONAL MATCH (p)-[:A]->(m), (p)-[:A]->(d)\nRETURN p"
    );
    // A chain that starts at a new node with no label.
    assert_eq!(
        trail("OPTIONAL MATCH (x)-[:A]->(y)-[:B]->(z) RETURN z"),
        "left join (\n  from x\n  join x out A y out B z\n)\nselect z"
    );
    assert_eq!(
        round("OPTIONAL MATCH (x)-[:A]->(y)-[:B]->(z) RETURN z"),
        "OPTIONAL MATCH (x), (x)-[:A]->(y)-[:B]->(z)\nRETURN z"
    );
    // One relationship from a new labelled node is still one clause.
    assert_eq!(
        trail("OPTIONAL MATCH (x:X)-[:A]->(y) RETURN y"),
        "left join x: X out A y\nselect y"
    );
    // A condition on the OPTIONAL MATCH narrows the match; after a
    // `left join` it would drop rows, so it goes inside the bracket.
    assert_eq!(
        trail("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m) WHERE m.x > 1 RETURN p, m"),
        "from p\nleft join (\n  join p out A m\n  where m.x > 1\n)\nselect p, m"
    );
    assert_eq!(
        round("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m) WHERE m.x > 1 RETURN p, m"),
        "MATCH (p)\nOPTIONAL MATCH (p)-[:A]->(m) WHERE m.x > 1\nRETURN p, m"
    );
    assert_eq!(
        round("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m) WITH * WHERE m IS NULL RETURN p"),
        "MATCH (p)\nOPTIONAL MATCH (p)-[:A]->(m)\nWITH *\nWHERE m IS NULL\nRETURN p"
    );
}

#[test]
fn label_expressions_become_tests() {
    assert_eq!(
        trail("MATCH (n:A|B&C) RETURN n"),
        "from n\nwhere n is A or n is B and n is C\nselect n"
    );
    assert_eq!(
        trail("MATCH (n:(A|B)&!C) WHERE n.x = 1 RETURN n"),
        "from n\nwhere (n is A or n is B) and n is not C and n.x = 1\nselect n"
    );
    assert_eq!(
        round("MATCH (a:A)-[:R]->(:!B) RETURN a"),
        "MATCH (a:A)\nMATCH (a)-[:R]->(n1)\nWHERE NOT n1:B\nRETURN a"
    );
}

#[test]
fn shortest_keywords_and_merged_chains() {
    assert_eq!(
        trail("MATCH p = SHORTEST 1 (a:A)-[:R]-+(b:B) RETURN length(p)"),
        "from a: A\nshortest join a any R* b: B path p\nselect length(p)"
    );
    assert_eq!(
        trail("MATCH (a:A), (b:B) MATCH p = ALL SHORTEST (a)-[:R]->{1,4}(b) RETURN p"),
        "from a: A\nfrom b: B\nall shortest join a out R*1..4 b path p\nselect p"
    );
    // Without a length, shortestPath walks one relationship.
    assert_eq!(
        trail("MATCH (a:A), (b:B) MATCH p = shortestPath((a)-[:R]->(b)) RETURN p"),
        "from a: A\nfrom b: B\nshortest join a out R*1 b path p\nselect p"
    );
    assert_eq!(
        trail(
            "MERGE (a:A {k: 1})-[:R]->(b:B {k: 2})<-[:S {w: 1}]-(c:C {k: 3}) ON CREATE SET c.new = true"
        ),
        "merge link a: A {k: 1} R b: B {k: 2} in S c: C {k: 3} {w: 1}\n  on create set c.new = true"
    );
    assert_eq!(
        round("MERGE (a:A {k: 1})-[:R]->(b:B {k: 2})<-[:S {w: 1}]-(c:C {k: 3})"),
        "MERGE (a:A {k: 1})-[:R]->(b:B {k: 2})<-[:S {w: 1}]-(c:C {k: 3})"
    );
    assert_eq!(
        trail("CALL db.labels() YIELD *"),
        "call db.labels() yield *"
    );
}

#[test]
fn patterns_that_must_stay_whole() {
    assert_eq!(
        trail("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m)<-[:B]-(d) RETURN p"),
        "from p\nleft join p out A m in B d\nselect p"
    );
    assert_eq!(
        round("MATCH (p) OPTIONAL MATCH (p)-[:A]->(m)<-[:B]-(d) RETURN p"),
        "MATCH (p)\nOPTIONAL MATCH (p)-[:A]->(m)<-[:B]-(d)\nRETURN p"
    );
    assert_eq!(
        trail("MATCH p = (a)-[:A]->(b)-[:B]->(c) RETURN p"),
        "from a\njoin a out A b out B c path p\nselect p"
    );
    // The chain starts from the end that is already bound.
    assert_eq!(
        trail("MATCH (a:A) MATCH (x)-[:R]->()-[:S]->(a) RETURN x"),
        "from a: A\njoin a in S _ in R x\nselect x"
    );
}

#[test]
fn forms_that_used_to_be_refused() {
    assert_eq!(trail("MATCH (n:A|B) RETURN n"), "from n: A | B\nselect n");
    assert_eq!(round("MATCH (n:A|B) RETURN n"), "MATCH (n:A|B)\nRETURN n");
    assert_eq!(trail("MERGE (a:A)-[:R]->(b:B)"), "merge link a: A R b: B");
    assert_eq!(round("MERGE (a:A)-[:R]->(b:B)"), "MERGE (a:A)-[:R]->(b:B)");
    assert_eq!(trail("RETURN 1 < 2 < 3"), "select 1 < 2 and 2 < 3");
    assert_eq!(
        trail("MATCH (n:A WHERE n.x > 1) RETURN n"),
        "from n: A\nwhere n.x > 1\nselect n"
    );
    assert_eq!(
        trail("MATCH (a)-[:R*1..2 {w: 1}]->(b) RETURN b"),
        "from a\njoin a out R*1..2 b as r1\nwhere all(r2.w = 1 for r2 in r1)\nselect b"
    );
}

#[test]
fn quantified_patterns() {
    let cypher = "MATCH (a:A) ((x)-[:R]->(y) WHERE x.v < y.v){1,3} (b) RETURN b";
    assert_eq!(
        trail(cypher),
        "repeat a: A to b *1..3 (\n  join x out R y\n  where x.v < y.v\n)\nselect b"
    );
    assert_eq!(
        round(cypher),
        "MATCH (a:A) ((x)-[:R]->(y) WHERE x.v < y.v){1,3} (b)\nRETURN b"
    );
    assert_eq!(
        trail("MATCH (a:A)-[:R]->{1,3}(b) RETURN b"),
        "from a: A\njoin a out R*1..3 b\nselect b"
    );
    assert_eq!(
        trail("MATCH (a:A)-[:R]->+(b) RETURN b"),
        "from a: A\njoin a out R* b\nselect b"
    );
}

#[test]
fn formatter_is_stable() {
    let src = "find p:Person   hop p ACTED_IN m where m.x>1 and (p.a or p.b) return p.name as n sort n desc";
    let once = format(src).unwrap();
    assert_eq!(
        once,
        "from p: Person\njoin p ACTED_IN m\nwhere m.x > 1 and (p.a or p.b)\nselect p.name as n\norder by n desc"
    );
    assert_eq!(format(&once).unwrap(), once);
}

#[test]
fn uniqueness_covers_variable_length() {
    assert_eq!(
        trail("MATCH (a)-[:R*1..2]->(b), (b)-[:R]->(c) RETURN c"),
        "from a\njoin a out R*1..2 b as r1\njoin b out R c as r2\nwhere r2 not in r1\nselect c"
    );
    assert!(
        trail("MATCH (a)-[:R*]->(b), (b)-[:R*]->(c) RETURN c")
            .contains("none(x3 in r2 for x3 in r1)")
    );
    assert_eq!(code("MATCH (a)-[r:R]->(b)-[r]->(c) RETURN c"), "E300");
}

#[test]
fn number_forms() {
    assert_eq!(
        trail("RETURN 1.5e3 AS a, 2E-2 AS b, 0x1F AS c"),
        "select 1.5e3 as a, 2E-2 as b, 31 as c"
    );
}
