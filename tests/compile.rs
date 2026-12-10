use trailql::{Options, Schema, compile, compile_with};

const SCHEMA: &str = include_str!("../examples/movies.schema.json");

fn schema() -> Schema {
    Schema::from_json(SCHEMA).expect("example schema is valid")
}

/// With TRAIL_DUMP_CYPHER set to a file path, every query these tests
/// compile is appended to it, so `scripts/explain-sweep.sh` can ask a real
/// database to plan each one.
fn dump(cypher: String) -> String {
    use std::io::Write;
    if let Ok(path) = std::env::var("TRAIL_DUMP_CYPHER") {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path);
        if let Ok(mut file) = file {
            let _ = writeln!(file, "{cypher}\n----");
        }
    }
    cypher
}

fn ok(src: &str) -> String {
    dump(compile(src, Some(&schema())).unwrap_or_else(|e| panic!("expected success, got {e:#?}")))
}

fn codes(src: &str, with_schema: bool) -> Vec<&'static str> {
    let schema = schema();
    let errs = compile(src, with_schema.then_some(&schema)).expect_err("expected errors");
    errs.iter().map(|e| e.code).collect()
}

fn hint(src: &str) -> String {
    let errs = compile(src, Some(&schema())).expect_err("expected errors");
    errs[0].hint.clone().unwrap_or_default()
}

#[test]
fn infers_direction_from_schema() {
    let cypher = ok("find m: Movie hop m DIRECTED d: Person return d.name");
    assert_eq!(
        cypher,
        "MATCH (m:Movie)\nMATCH (m)<-[:DIRECTED]-(d:Person)\nRETURN d.name"
    );
}

#[test]
fn example_file_compiles() {
    let cypher = ok(include_str!("../examples/directors.trail"));
    assert_eq!(
        cypher,
        "MATCH (p:Person)\n\
         WHERE p.name = $actor\n\
         MATCH (p)-[:ACTED_IN]->(m:Movie)\n\
         MATCH (m)<-[:DIRECTED]-(d:Person)\n\
         WITH d, count(m) AS films\n\
         WHERE films >= 2\n\
         RETURN d.name, films\n\
         ORDER BY films DESC\n\
         LIMIT 5"
    );
}

#[test]
fn explicit_direction_needs_no_schema() {
    let cypher = compile("find a hop a in KNOWS b hop a any LIKES _ return b", None).unwrap();
    assert_eq!(
        cypher,
        "MATCH (a)\nMATCH (a)<-[:KNOWS]-(b)\nMATCH (a)-[:LIKES]-()\nRETURN b"
    );
}

#[test]
fn without_schema_a_hop_reads_left_to_right() {
    let cypher = compile("find a hop a KNOWS b return b", None).unwrap();
    assert_eq!(cypher, "MATCH (a)\nMATCH (a)-[:KNOWS]->(b)\nRETURN b");
}

#[test]
fn hop_that_fits_both_ways_reads_left_to_right() {
    assert_eq!(
        ok("find a: Person hop a FOLLOWS b return b"),
        "MATCH (a:Person)\nMATCH (a)-[:FOLLOWS]->(b)\nRETURN b"
    );
    assert!(ok("find a: Person hop a in FOLLOWS b return b").contains("<-[:FOLLOWS]-"));
}

#[test]
fn inline_property_filters() {
    assert_eq!(
        ok("find p: Person {name: $n} hop p ACTED_IN m: Movie {released: 1994} return m.title"),
        "MATCH (p:Person {name: $n})\nMATCH (p)-[:ACTED_IN]->(m:Movie {released: 1994})\nRETURN m.title"
    );
    // Stays inside an optional match, where a later `where` would also sit.
    assert!(
        ok("find p: Person optional hop p DIRECTED m {released: 2000} return p, m")
            .contains("OPTIONAL MATCH (p)-[:DIRECTED]->(m {released: 2000})")
    );
    assert_eq!(codes("find p: Person {nme: 1} return p", true), ["E205"]);
    assert_eq!(codes("find p: Person {name: 1} return p", true), ["E220"]);
}

#[test]
fn hop_can_open_a_query_when_its_start_is_labelled() {
    assert_eq!(
        ok("hop p: Person {name: $n} ACTED_IN m return m.title"),
        "MATCH (p:Person {name: $n})-[:ACTED_IN]->(m)\nRETURN m.title"
    );
    // Unlabelled and unknown is still treated as a typo.
    assert_eq!(codes("hop pp ACTED_IN m return m", true), ["E201"]);
    assert!(hint("hop pp ACTED_IN m return m").contains("give it a label"));
}

#[test]
fn order_by_is_accepted_for_sort() {
    assert_eq!(
        ok("find p: Person return p.name order by p.born desc limit 2"),
        "MATCH (p:Person)\nRETURN p.name\nORDER BY p.born DESC\nLIMIT 2"
    );
}

#[test]
fn wrong_explicit_direction_is_caught() {
    let src = "find m: Movie hop m out DIRECTED d: Person return d";
    assert_eq!(codes(src, true), ["E208"]);
    assert!(hint(src).contains("`in`"));
}

#[test]
fn edge_between_wrong_labels_is_caught() {
    assert_eq!(
        codes("find m: Movie hop m ACTED_IN g: Genre return g", true),
        ["E209"]
    );
}

#[test]
fn typos_get_suggestions() {
    assert_eq!(hint("find p: Persn return p"), "did you mean `Person`?");
    assert_eq!(
        hint("find p: Person hop p ACTD_IN m return m"),
        "did you mean `ACTED_IN`?"
    );
    assert_eq!(hint("find p: Person return p.nam"), "did you mean `name`?");
    assert_eq!(
        hint("find person: Person return persn"),
        "did you mean `person`?"
    );
}

#[test]
fn unknown_label_does_not_cascade() {
    let src = "find p: Persn hop p ACTED_IN m: Movie return m.title";
    assert_eq!(codes(src, true), ["E203"]);
}

#[test]
fn target_label_is_inferred_for_property_checks() {
    // `m` has no written label, but ACTED_IN from Person can only reach Movie.
    let src = "find p: Person hop p ACTED_IN m return m.titel";
    assert_eq!(codes(src, true), ["E205"]);
}

#[test]
fn relationship_properties_are_checked() {
    ok("find p: Person hop p ACTED_IN as r m return r.roles");
    assert_eq!(
        codes("find p: Person hop p ACTED_IN as r m return r.role", true),
        ["E205"]
    );
}

#[test]
fn reports_every_problem_at_once() {
    let src = "find p: Person where p.nme = 1 hop p ACTED_IN m where count(m) > 2 return q";
    assert_eq!(codes(src, true), ["E205", "E212", "E201"]);
}

#[test]
fn aggregate_filter_goes_through_keep() {
    let cypher =
        ok("find p: Person hop p ACTED_IN m keep p, count(m) as n where n > 3 return p.name, n");
    assert!(cypher.contains("WITH p, count(m) AS n\nWHERE n > 3"));
}

#[test]
fn keep_resets_scope() {
    let src = "find p: Person hop p ACTED_IN m keep p return m";
    assert_eq!(codes(src, true), ["E201"]);
}

#[test]
fn step_columns_are_named_after_what_was_written() {
    // An unnamed value in a step is a column; writing it again refers to it.
    assert_eq!(
        ok(
            "from p: Person join p ACTED_IN m select p.name, count(m) as n where n > 1 \
            select p.name, n order by p.name"
        ),
        "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->(m)\nWITH p.name AS `p.name`, count(m) AS n\n\
         WHERE n > 1\nRETURN `p.name`, n\nORDER BY `p.name`"
    );
    // Only what the step selected exists after it.
    assert_eq!(
        codes("from p: Person select p.name select p.born", true),
        ["E201"]
    );
    assert!(hint("find p: Person keep p.name return name").contains("`p.name`"));
    // Inside a `sub`, the columns it hands back still need names.
    assert_eq!(
        codes(
            "from p: Person sub ( join p ACTED_IN m select count(m) ) select p",
            true
        ),
        ["E213"]
    );
}

#[test]
fn clause_order_is_enforced() {
    assert_eq!(
        codes("find p: Person return p find q: Person", true),
        ["E210"]
    );
    assert_eq!(
        codes("find p: Person return p limit 1 sort p.name", true),
        ["E210"]
    );
    assert_eq!(codes("find p: Person where p.born > 1", true), ["E211"]);
}

#[test]
fn consecutive_wheres_merge() {
    let cypher = ok("find p: Person where p.born > 1 or p.born < 0 where p.name = \"x\" return p");
    assert!(cypher.contains("WHERE (p.born > 1 OR p.born < 0) AND p.name = \"x\""));
    let single = ok("find p: Person where p.born > 1 or p.born < 0 return p");
    assert!(single.contains("WHERE p.born > 1 OR p.born < 0\n"));
}

#[test]
fn operators_translate() {
    let cypher = ok("find p: Person \
         where p.name != 'a' and p.name starts with \"T\" and p.name matches '.*x' \
         and p.born not in [1, 2] and p.born is not null and not (p.born > 3 or p.born = 4) \
         return (p.born + 1) * 2, -p.born");
    assert!(cypher.contains(
        "WHERE p.name <> \"a\" AND p.name STARTS WITH \"T\" AND p.name =~ \".*x\" \
         AND NOT p.born IN [1, 2] AND p.born IS NOT NULL AND NOT (p.born > 3 OR p.born = 4)"
    ));
    assert!(cypher.contains("RETURN (p.born + 1) * 2, -p.born"));
}

#[test]
fn hop_forms() {
    let cypher = ok("find a: Person \
         hop a out FOLLOWS*1..3 b \
         hop a out FOLLOWS*2 c \
         hop a out FOLLOWS* d \
         optional hop b ACTED_IN|DIRECTED as r m: Movie \
         return distinct b, c, d, r, count(distinct m) as n, count(*)");
    assert_eq!(
        cypher,
        "MATCH (a:Person)\n\
         MATCH (a)-[:FOLLOWS*1..3]->(b)\n\
         MATCH (a)-[:FOLLOWS*2]->(c)\n\
         MATCH (a)-[:FOLLOWS*]->(d)\n\
         OPTIONAL MATCH (b)-[r:ACTED_IN|DIRECTED]->(m:Movie)\n\
         RETURN DISTINCT b, c, d, r, count(DISTINCT m) AS n, count(*)"
    );
}

#[test]
fn hop_to_existing_variable_is_a_join() {
    let cypher = ok("find p: Person hop p ACTED_IN m hop p DIRECTED m return m.title");
    assert!(cypher.contains("MATCH (p)-[:DIRECTED]->(m)"));
    assert_eq!(
        codes(
            "find p: Person hop p ACTED_IN m hop p FOLLOWS m: Person return m",
            true
        ),
        ["E216"]
    );
}

#[test]
fn names_are_quoted_when_cypher_needs_it() {
    let cypher = compile("find `match`: `My Label` return `match`.`first name`", None).unwrap();
    assert_eq!(
        cypher,
        "MATCH (`match`:`My Label`)\nRETURN `match`.`first name`"
    );
}

#[test]
fn strings_are_escaped() {
    let cypher = compile(r#"find p where p.q = 'say "hi"\\' return p"#, None).unwrap();
    assert!(cypher.contains(r#"WHERE p.q = "say \"hi\"\\""#));
}

#[test]
fn cypher_habits_get_pointed_hints() {
    assert!(hint("MATCH (p:Person) RETURN p").contains("from x: Label"));
    assert!(hint("find p: Person hop p -[:ACTED_IN]-> m return m").contains("no arrow patterns"));
    assert!(hint("find (p:Person) return p").contains("from x: Label"));
    assert!(hint("FIND p: Person return p").contains("lowercase"));
    assert!(hint("find p: Person CREATE (q) return p").contains("write `create`"));
    assert!(hint("find p: Person:Actor return p").contains("`&`"));
    assert!(hint("UNWIND [1] AS x return x").contains("each x in list"));
    assert!(hint("find p: Person where exists(p.name) return p").contains("is not null"));
    assert!(hint("find p: Person with p return p").contains("select"));
}

#[test]
fn schema_rejects_edges_to_unknown_labels() {
    let err = Schema::from_json(r#"{"nodes":{},"edges":[{"type":"T","from":"A","to":"B"}]}"#)
        .unwrap_err();
    assert!(err.contains("`A`"));
}

// ---- everything below covers the features added after 0.1 ----

const ALL: Options = Options::ALL;

fn ok_all(src: &str) -> String {
    dump(
        compile_with(src, Some(&schema()), ALL)
            .unwrap_or_else(|e| panic!("expected success, got {e:#?}")),
    )
}

fn codes_all(src: &str) -> Vec<&'static str> {
    let errs = compile_with(src, Some(&schema()), ALL).expect_err("expected errors");
    errs.iter().map(|e| e.code).collect()
}

fn hint_all(src: &str) -> String {
    let errs = compile_with(src, Some(&schema()), ALL).expect_err("expected errors");
    errs[0].hint.clone().unwrap_or_default()
}

#[test]
fn multiple_labels() {
    assert_eq!(
        ok("find p: Person & Actor return p.name, p.awards"),
        "MATCH (p:Person:Actor)\nRETURN p.name, p.awards"
    );
    // `awards` belongs to Actor only.
    assert_eq!(codes("find p: Person return p.awards", true), ["E205"]);
    assert_eq!(codes("find p: Person & Actr return p", true), ["E203"]);
}

#[test]
fn label_and_type_tests() {
    let cypher = ok("find p: Person hop p ACTED_IN|DIRECTED as r m \
         where p is Actor and p is not Actor and r is DIRECTED and m is Movie & Genre return p");
    assert!(cypher.contains("WHERE p:Actor AND NOT p:Actor AND r:DIRECTED AND m:Movie:Genre"));
    assert_eq!(
        codes("find p: Person where p is Actr return p", true),
        ["E203"]
    );
    assert_eq!(
        codes(
            "find p: Person hop p ACTED_IN as r m where r is ACTD return p",
            true
        ),
        ["E204"]
    );
    // A label test binds like a comparison under `not`.
    assert!(
        ok("find p: Person where not (p is Actor or p.born > 1) return p")
            .contains("WHERE NOT (p:Actor OR p.born > 1)")
    );
}

#[test]
fn case_expressions() {
    let cypher = ok("find p: Person return \
         case when p.born < 1950 then 'old' else 'young' end as era, \
         case p.name when 'x' then 1 when 'y' then 2 end as n");
    assert!(cypher.contains("CASE WHEN p.born < 1950 THEN \"old\" ELSE \"young\" END AS era"));
    assert!(cypher.contains("CASE p.name WHEN \"x\" THEN 1 WHEN \"y\" THEN 2 END AS n"));
    assert_eq!(
        codes("find p: Person return case p.name end", true),
        ["E101"]
    );
    assert_eq!(
        codes("find p: Person return case when q then 1 end", true),
        ["E201"]
    );
}

#[test]
fn lists_and_maps() {
    let cypher = ok(
        "each xs in [[1, 2, 3]] return xs[0], xs[-1], xs[1..2], xs[..2], xs[1..], \
         [x in xs where x > 1 | x * 2], [x in xs], [x in xs where x > 1], \
         {a: 1, 'b c': xs}.a, size(xs)",
    );
    assert_eq!(
        cypher,
        "UNWIND [[1, 2, 3]] AS xs\n\
         RETURN xs[0], xs[-1], xs[1..2], xs[..2], xs[1..], \
         [x IN xs WHERE x > 1 | x * 2], [x IN xs], [x IN xs WHERE x > 1], \
         {a: 1, `b c`: xs}.a, size(xs)"
    );
    // The comprehension variable does not leak.
    assert_eq!(
        codes("each xs in [[1]] return [x in xs | x], x", true),
        ["E201"]
    );
}

#[test]
fn quantifiers() {
    let cypher = ok(
        "each xs in [[1, 2]] where any(x in xs where x > 1) and all(x in xs where x > 0) \
         and none(x in xs where x > 5) and single(x in xs where x = 1) return xs",
    );
    assert!(cypher.contains(
        "WHERE any(x IN xs WHERE x > 1) AND all(x IN xs WHERE x > 0) \
         AND none(x IN xs WHERE x > 5) AND single(x IN xs WHERE x = 1)"
    ));
    assert!(
        hint("each xs in [[1]] return any(x in xs)").contains("any(<condition> for x in list)")
    );
    // `all`, `none`, `single` stay usable as ordinary names.
    ok("each all in [1] keep all as none return none");
}

#[test]
fn each_unwinds() {
    assert_eq!(
        ok("find p: Person each r in [1, 2] return p.name, r"),
        "MATCH (p:Person)\nUNWIND [1, 2] AS r\nRETURN p.name, r"
    );
    assert_eq!(
        codes("find p: Person each p in [1] return p", true),
        ["E202"]
    );
    assert_eq!(codes("each x in [count(*)] return x", true), ["E212"]);
}

#[test]
fn where_gets_a_with_when_cypher_needs_one() {
    assert_eq!(
        ok("each x in [1, 2] where x > 1 where x < 5 return x"),
        "UNWIND [1, 2] AS x\nWITH *\nWHERE x > 1 AND x < 5\nRETURN x"
    );
    // After `find`, `keep` or a `keep` tail, WHERE attaches directly.
    let cypher = ok("find p: Person keep p sort p.name limit 3 where p.born > 1 return p");
    assert!(cypher.contains("LIMIT 3\nWHERE p.born > 1"));
    assert!(!cypher.contains("WITH *"));
}

#[test]
fn unions() {
    assert_eq!(
        ok("find p: Person return p.name as name union find m: Movie return m.title as name"),
        "MATCH (p:Person)\nRETURN p.name AS name\nUNION\nMATCH (m:Movie)\nRETURN m.title AS name"
    );
    assert!(
        ok("each x in [1] return x union all each x in [2] return x").contains("\nUNION ALL\n")
    );
    // Each part has its own variables.
    assert_eq!(
        codes(
            "find p: Person return p.name as n union return p.name as n",
            true
        ),
        ["E201"]
    );
    assert_eq!(
        codes(
            "find p: Person return p.name union find m: Movie return m.title",
            true
        ),
        ["E217"]
    );
    assert_eq!(codes("find p: Person return p union", true), ["E101"]);
    assert_eq!(
        codes("find p: Person return p union find m: Movie", true),
        ["E211"]
    );
}

#[test]
fn subqueries() {
    let cypher = ok("find p: Person \
         where exists(hop p ACTED_IN m where m.released < 1995) \
         and not exists(hop p out FOLLOWS _) \
         return p.name, count(hop p ACTED_IN _) as roles, count(p) as n");
    assert!(cypher.contains(
        "WHERE EXISTS { MATCH (p)-[:ACTED_IN]->(m) WHERE m.released < 1995 } \
         AND NOT EXISTS { MATCH (p)-[:FOLLOWS]->() }"
    ));
    assert!(cypher.contains("COUNT { MATCH (p)-[:ACTED_IN]->() } AS roles, count(p) AS n"));
    // Direction is inferred inside the pattern too, and its variables stay inside.
    assert!(
        ok("find m: Movie where exists(hop m DIRECTED d) return m")
            .contains("EXISTS { MATCH (m)<-[:DIRECTED]-(d) }")
    );
    assert_eq!(
        codes(
            "find m: Movie where exists(hop m DIRECTED d) return d",
            true
        ),
        ["E201"]
    );
    assert_eq!(
        codes(
            "find m: Movie where exists(hop m DIRECTD d where d.nme = 1) return m",
            true
        ),
        ["E204"]
    );
    assert_eq!(
        codes(
            "find m: Movie where exists(hop m DIRECTED d return d) return m",
            true
        ),
        ["E101"]
    );
}

#[test]
fn paths_and_shortest() {
    assert_eq!(
        ok("find a: Person hop a out FOLLOWS*1..3 b path p return length(p)"),
        "MATCH (a:Person)\nMATCH p = (a)-[:FOLLOWS*1..3]->(b)\nRETURN length(p)"
    );
    let cypher = ok("find a: Person find b: Person \
         shortest hop a out FOLLOWS b path p \
         all shortest hop a any FOLLOWS*..4 b path q \
         optional shortest hop a in FOLLOWS b \
         return p, q");
    assert!(cypher.contains("MATCH p = shortestPath((a)-[:FOLLOWS*]->(b))"));
    assert!(cypher.contains("MATCH q = allShortestPaths((a)-[:FOLLOWS*..4]-(b))"));
    assert!(cypher.contains("OPTIONAL MATCH shortestPath((a)<-[:FOLLOWS*]-(b))"));
    // `path` is only special after a hop target.
    ok("find path: Person hop path out FOLLOWS b path route return path, route");
    assert_eq!(
        codes("find a: Person hop a out FOLLOWS b path a return a", true),
        ["E202"]
    );
    assert_eq!(
        codes("find a: Person shortest find b return b", true),
        ["E101"]
    );
}

#[test]
fn star_projection() {
    assert_eq!(
        ok("find p: Person keep *, p.born + 1 as next return *"),
        "MATCH (p:Person)\nWITH *, p.born + 1 AS next\nRETURN *"
    );
    // `keep *` keeps what was in scope, so `p` is still usable.
    ok("find p: Person keep * where p.born > 1 return p.name");
    assert_eq!(
        codes("find p: Person keep *, 1 as p return p", true),
        ["E214"]
    );
}

#[test]
fn more_operators() {
    let cypher =
        ok("return true xor false or true and false, 2 ^ 3 ^ 2, -2 ^ 2, (1 + 2) ^ 2, 2 * 3 ^ 2");
    assert_eq!(
        cypher,
        "RETURN true XOR false OR true AND false, 2 ^ 3 ^ 2, -2 ^ 2, (1 + 2) ^ 2, 2 * 3 ^ 2"
    );
    assert_eq!(
        ok("return (true or false) xor true"),
        "RETURN (true OR false) XOR true"
    );
}

#[test]
fn namespaced_functions_and_chained_access() {
    assert_eq!(
        ok(
            "return point.distance(point({x: 0, y: 0}), point({x: 3, y: 4})), date('2020-01-02').year, a.b.c(1)"
        ),
        "RETURN point.distance(point({x: 0, y: 0}), point({x: 3, y: 4})), date(\"2020-01-02\").year, a.b.c(1)"
    );
}

#[test]
fn return_alone_is_a_query() {
    assert_eq!(ok("return 1 + 1 as two"), "RETURN 1 + 1 AS two");
}

#[test]
fn calls_are_off_by_default() {
    let src = "call db.labels() yield label as l where l != 'x' return l";
    assert_eq!(codes(src, true), ["E219"]);
    assert_eq!(
        ok_all(src),
        "CALL db.labels() YIELD label AS l\nWITH *\nWHERE l <> \"x\"\nRETURN l"
    );
    // A procedure with no result to return may end the query.
    assert_eq!(
        ok_all("call apoc.create.thing($a, 1)"),
        "CALL apoc.create.thing($a, 1)"
    );
    assert_eq!(
        codes_all("call db.labels() yield label return lable"),
        ["E201"]
    );
}

#[test]
fn writes_are_off_by_default() {
    for src in [
        "create p: Person {name: 'x'}",
        "find a: Person find b: Movie link a ACTED_IN b",
        "merge p: Person {name: 'x'}",
        "find p: Person set p.born = 1",
        "find p: Person remove p.born",
        "find p: Person delete p",
        "find p: Person detach delete p",
    ] {
        assert_eq!(codes(src, true), ["E218"], "{src}");
        assert!(hint(src).contains("--allow-write"));
        ok_all(src);
    }
}

#[test]
fn create_and_link() {
    assert_eq!(
        ok_all(
            "create p: Person & Actor {name: $n, born: 1 + 1} create _: Genre create q \
                find m: Movie link p ACTED_IN as r m {roles: ['a']} link p FOLLOWS p return r.roles"
        ),
        "CREATE (p:Person:Actor {name: $n, born: 1 + 1})\n\
         CREATE (:Genre)\n\
         CREATE (q)\n\
         WITH *\n\
         MATCH (m:Movie)\n\
         CREATE (p)-[r:ACTED_IN {roles: [\"a\"]}]->(m)\n\
         CREATE (p)-[:FOLLOWS]->(p)\n\
         RETURN r.roles"
    );
}

#[test]
fn writes_are_checked_against_the_schema() {
    assert_eq!(codes_all("create p: Persn {name: 'x'}"), ["E203"]);
    assert_eq!(codes_all("create p: Person {nme: 'x'}"), ["E205"]);
    assert_eq!(codes_all("create p: Person {name: q.name}"), ["E201"]);
    assert_eq!(codes_all("find p: Person create p: Person"), ["E202"]);
    assert_eq!(codes_all("find p: Person set p.nme = 1"), ["E205"]);
    assert_eq!(codes_all("find p: Person set q.name = 1"), ["E201"]);
    assert_eq!(codes_all("find p: Person set p: Actr"), ["E203"]);
    assert_eq!(codes_all("find p: Person remove p.nme"), ["E205"]);
    assert_eq!(codes_all("find p: Person delete q"), ["E201"]);
    assert_eq!(
        codes_all("find p: Person find m: Movie link p ACTED_IN m {role: 1}"),
        ["E205"]
    );
    assert_eq!(
        codes_all("find p: Person find m: Movie link p ACTD_IN m"),
        ["E204"]
    );
    assert_eq!(codes_all("find p: Person link p ACTED_IN m"), ["E201"]);
}

#[test]
fn link_direction_is_checked_not_inferred() {
    let src = "find p: Person find m: Movie link m ACTED_IN p";
    assert_eq!(codes_all(src), ["E208"]);
    assert_eq!(
        hint_all(src),
        "`link` creates first -> second; write `link p ACTED_IN m`"
    );
    assert_eq!(
        codes_all("find g: Genre find m: Movie link g ACTED_IN m"),
        ["E209"]
    );
    // `in` points a link back; alone it is just the other order.
    assert_eq!(
        ok_all("from p: Person, m: Movie link m in ACTED_IN p"),
        "MATCH (p:Person)\nMATCH (m:Movie)\nCREATE (p)-[:ACTED_IN]->(m)"
    );
    assert!(hint_all("from p: Person, m: Movie link p any ACTED_IN m").contains("one direction"));
    // An end written with a label is created along with the relationship.
    assert_eq!(
        ok_all("find p: Person link p ACTED_IN m: Movie {title: 'x'}"),
        "MATCH (p:Person)\nCREATE (p)-[:ACTED_IN]->(m:Movie {title: \"x\"})"
    );
    assert_eq!(
        codes_all("find p: Person find m: Movie link p ACTED_IN m: Movie"),
        ["E202"]
    );
}

#[test]
fn merge_forms() {
    assert_eq!(
        ok_all(
            "merge p: Person {name: 'x'} on create set p.born = 1, p: Actor on match set p.born = 2 \
                find m: Movie merge link p ACTED_IN as r m on create set r.roles = [] return p"
        ),
        "MERGE (p:Person {name: \"x\"})\n\
         ON CREATE SET p.born = 1, p:Actor\n\
         ON MATCH SET p.born = 2\n\
         WITH *\n\
         MATCH (m:Movie)\n\
         MERGE (p)-[r:ACTED_IN]->(m)\n\
         ON CREATE SET r.roles = []\n\
         RETURN p"
    );
    assert_eq!(
        codes_all("merge p: Person {name: 'x'} on create set p.nme = 1"),
        ["E205"]
    );
    assert_eq!(
        codes_all("merge p: Person on delete set p.born = 1"),
        ["E101"]
    );
}

#[test]
fn set_remove_delete_forms() {
    assert_eq!(
        ok_all(
            "find p: Person hop p ACTED_IN as r m \
                set p.born = 1, p += {name: 'x'}, p = {name: 'y'}, p: Actor, r.roles = [] \
                remove p.born, p: Actor \
                delete r detach delete p, m"
        ),
        "MATCH (p:Person)\n\
         MATCH (p)-[r:ACTED_IN]->(m)\n\
         SET p.born = 1, p += {name: \"x\"}, p = {name: \"y\"}, p:Actor, r.roles = []\n\
         REMOVE p.born, p:Actor\n\
         DELETE r\n\
         DETACH DELETE p, m"
    );
    // A label added by `set` brings its properties into scope.
    ok_all("find p: Person set p: Actor set p.awards = 1");
    assert_eq!(codes_all("find p: Person set p.awards = 1"), ["E205"]);
    assert!(hint_all("find p: Person remove p").contains("use `delete`"));
}

#[test]
fn reads_after_writes_get_a_with() {
    assert_eq!(
        ok_all("find p: Person set p.born = 1 where p.born > 0 find m: Movie return m"),
        "MATCH (p:Person)\nSET p.born = 1\nWITH *\nWHERE p.born > 0\nMATCH (m:Movie)\nRETURN m"
    );
    assert_eq!(
        ok_all("find p: Person delete p each x in [1] return x"),
        "MATCH (p:Person)\nDELETE p\nWITH *\nUNWIND [1] AS x\nRETURN x"
    );
}

#[test]
fn nothing_follows_return_even_a_write() {
    assert_eq!(
        codes_all("find p: Person return p set p.born = 1"),
        ["E210"]
    );
    assert_eq!(codes_all("find p: Person return p each x in [1]"), ["E210"]);
}

#[test]
fn new_reserved_words_need_backticks_as_names() {
    assert!(hint("find end: Person return end").contains("backticks"));
    assert_eq!(
        compile("find `end`: Person return `end`.set, `end`.case", None).unwrap(),
        "MATCH (`end`:Person)\nRETURN `end`.`set`, `end`.`case`"
    );
}

// ---- nested queries, bulk forms, schema commands, static checks ----

#[test]
fn sub_runs_a_nested_query_per_row() {
    assert_eq!(
        ok(
            "find p: Person sub ( hop p ACTED_IN m return count(m) as roles ) where roles > 1 return p.name, roles"
        ),
        "MATCH (p:Person)\nCALL {\n  WITH p\n  MATCH (p)-[:ACTED_IN]->(m)\n  RETURN count(m) AS roles\n}\nWITH *\nWHERE roles > 1\nRETURN p.name, roles"
    );
    // Nothing to import when nothing is in scope; a union inside is the point.
    assert_eq!(
        ok(
            "sub ( find p: Person return p.name as n union all find m: Movie return m.title as n ) return n sort n"
        ),
        "CALL {\n  MATCH (p:Person)\n  RETURN p.name AS n\n  UNION ALL\n  MATCH (m:Movie)\n  RETURN m.title AS n\n}\nRETURN n\nORDER BY n"
    );
    // What the sub binds stays inside; what it returns comes out.
    assert_eq!(
        codes(
            "find p: Person sub ( hop p ACTED_IN m return count(m) as n ) return m",
            true
        ),
        ["E201"]
    );
    assert_eq!(
        codes(
            "find p: Person sub ( hop p ACTED_IN m return m.title ) return p",
            true
        ),
        ["E213"]
    );
    assert_eq!(
        codes(
            "find p: Person sub ( hop p ACTED_IN m return p ) return p",
            true
        ),
        ["E202"]
    );
    assert_eq!(
        codes("find p: Person sub ( hop p ACTED_IN m ) return p", true),
        ["E211"]
    );
}

#[test]
fn sub_in_batches_and_writes_inside() {
    assert_eq!(
        codes("find p: Person sub ( set p.born = 1 ) return p", true),
        ["E218"]
    );
    assert_eq!(
        ok_all("find p: Person sub ( set p.born = 1 ) batch 500 return count(*)"),
        "MATCH (p:Person)\nCALL {\n  WITH p\n  SET p.born = 1\n} IN TRANSACTIONS OF 500 ROWS\nRETURN count(*)"
    );
    assert!(ok_all("find p: Person sub ( set p.born = 1 ) batch").ends_with("} IN TRANSACTIONS"));
    // `sub` and `batch` are not reserved.
    ok("find sub: Person keep sub as batch return batch");
}

#[test]
fn collect_subquery() {
    assert_eq!(
        ok(
            "find p: Person return collect(hop p ACTED_IN m where m.released > 1 return m.title sort m.title limit 2) as t, collect(p.name)"
        ),
        "MATCH (p:Person)\nRETURN COLLECT { MATCH (p)-[:ACTED_IN]->(m) WHERE m.released > 1 RETURN m.title ORDER BY m.title LIMIT 2 } AS t, collect(p.name)"
    );
    assert_eq!(
        codes("find p: Person return collect(hop p ACTED_IN m)", true),
        ["E101"]
    );
    assert_eq!(
        codes(
            "find p: Person return collect(hop p ACTED_IN m return m.title, m.released)",
            true
        ),
        ["E101"]
    );
    assert_eq!(
        codes(
            "find p: Person return exists(hop p ACTED_IN m keep m)",
            true
        ),
        ["E101"]
    );
}

#[test]
fn map_projection_and_reduce() {
    assert_eq!(
        ok(
            "find p: Person keep p, 1 as extra return p {.name, .*, age: 2000 - p.born, extra} as full, p {} as empty, reduce(t = 0, x in [1, 2] | t + x)"
        ),
        "MATCH (p:Person)\nWITH p, 1 AS extra\nRETURN p {.name, .*, age: 2000 - p.born, extra} AS full, p {} AS empty, reduce(t = 0, x IN [1, 2] | t + x)"
    );
    assert_eq!(codes("find p: Person return p {.nme}", true), ["E205"]);
    assert_eq!(codes("find p: Person return q {.name}", true), ["E201"]);
    assert_eq!(codes("find p: Person return p {name}", true), ["E201"]);
    assert_eq!(
        codes("return reduce(t = 0, x in [1] | t + y)", true),
        ["E201"]
    );
    assert_eq!(
        codes("return reduce(t = 0, x in [1] | t + x) + t", true),
        ["E201"]
    );
    assert!(hint("return reduce(t = 0, x in [1])").contains("reduce(total = 0"));
}

#[test]
fn nulls_ordering() {
    assert_eq!(
        ok(
            "find p: Person return p.name sort p.born desc nulls last, p.name nulls first, p.born + 1 nulls last"
        ),
        "MATCH (p:Person)\nRETURN p.name\nORDER BY p.born IS NULL, p.born DESC, p.name IS NOT NULL, p.name, p.born + 1 IS NULL, p.born + 1"
    );
    assert_eq!(
        codes("find p: Person return p sort p.name nulls", true),
        ["E101"]
    );
    ok("find nulls: Person return nulls sort nulls.name");
}

#[test]
fn foreach_forms() {
    assert_eq!(
        ok_all(
            "find p: Person foreach x in [1, 2] do ( set p.born = x foreach y in [x] do ( create _: Genre ) ) return p"
        ),
        "MATCH (p:Person)\nFOREACH (x IN [1, 2] | SET p.born = x FOREACH (y IN [x] | CREATE (:Genre)))\nRETURN p"
    );
    assert_eq!(
        codes(
            "find p: Person foreach x in [1] do ( set p.born = x )",
            true
        ),
        ["E218"]
    );
    assert_eq!(
        codes_all("find p: Person foreach x in [1] do ( find q: Person )"),
        ["E210"]
    );
    // The loop variable does not outlive the loop.
    assert_eq!(
        codes_all("find p: Person foreach x in [1] do ( set p.born = x ) return x"),
        ["E201"]
    );
    assert!(hint_all("find p: Person foreach x in [1] ( set p.born = x )").contains("do ("));
}

#[test]
fn load_csv_forms() {
    let src = "load csv $url as row without headers separator '\\t' return row[0]";
    assert_eq!(codes(src, true), ["E222"]);
    assert_eq!(
        ok_all(src),
        "LOAD CSV FROM $url AS row FIELDTERMINATOR \"\\t\"\nRETURN row[0]"
    );
    assert!(
        ok_all("load csv 'file:///a.csv' as row return row.x")
            .starts_with("LOAD CSV WITH HEADERS FROM")
    );
    ok("find load: Person return load");
}

#[test]
fn schema_commands() {
    for (src, cypher) in [
        (
            "create index on Person (name)",
            "CREATE INDEX IF NOT EXISTS FOR (n:Person) ON (n.name)",
        ),
        (
            "create index by_name on Person (name, born)",
            "CREATE INDEX by_name IF NOT EXISTS FOR (n:Person) ON (n.name, n.born)",
        ),
        (
            "create index on link ACTED_IN (roles)",
            "CREATE INDEX IF NOT EXISTS FOR ()-[r:ACTED_IN]-() ON (r.roles)",
        ),
        (
            "create constraint u on Person (name) unique",
            "CREATE CONSTRAINT u IF NOT EXISTS FOR (n:Person) REQUIRE n.name IS UNIQUE",
        ),
        (
            "create constraint on Person (name, born) key",
            "CREATE CONSTRAINT IF NOT EXISTS FOR (n:Person) REQUIRE (n.name, n.born) IS NODE KEY",
        ),
        (
            "create constraint on Person (name) required",
            "CREATE CONSTRAINT IF NOT EXISTS FOR (n:Person) REQUIRE n.name IS NOT NULL",
        ),
        ("drop index by_name", "DROP INDEX by_name IF EXISTS"),
        ("drop constraint u", "DROP CONSTRAINT u IF EXISTS"),
        ("show indexes", "SHOW INDEXES"),
        ("show constraints", "SHOW CONSTRAINTS"),
    ] {
        assert_eq!(codes(src, true), ["E223"], "{src}");
        assert_eq!(ok_all(src), cypher);
    }
    assert_eq!(codes_all("create index on Persn (name)"), ["E203"]);
    assert_eq!(codes_all("create index on Person (nme)"), ["E205"]);
    assert_eq!(codes_all("create index on link ACTD (roles)"), ["E204"]);
    assert_eq!(
        codes_all("find p: Person create index on Person (name)"),
        ["E210"]
    );
    assert_eq!(codes_all("create constraint on Person (name)"), ["E101"]);
    assert_eq!(codes_all("drop table x"), ["E101"]);
    // Nodes may still be called `index`, `drop` or `show`.
    ok_all("create index: Person {name: 'x'} create drop create show: Genre");
}

#[test]
fn with_filler_when_nothing_is_in_scope() {
    assert_eq!(
        ok_all("create _: Genre {name: 'x'} find g: Genre return count(g)"),
        "CREATE (:Genre {name: \"x\"})\nWITH 1 AS _trail\nMATCH (g:Genre)\nRETURN count(g)"
    );
}

#[test]
fn types_are_checked_against_the_schema() {
    for src in [
        "find p: Person where p.born > 'abc' return p",
        "find p: Person where p.name = 5 return p",
        "find p: Person where p.name * 2 > 1 return p",
        "find p: Person where p.born contains 'x' return p",
        "find p: Person where p.name matches 5 return p",
        "find p: Person where not p.born return p",
        "find p: Person where p.born and true return p",
        "find p: Person where p.name in 'abc' return p",
        "find p: Person return -p.name",
        "find p: Person hop p ACTED_IN as r m where r.roles = 'x' return p",
    ] {
        assert_eq!(codes(src, true), ["E220"], "{src}");
    }
    assert_eq!(codes_all("find p: Person set p.born = 'x'"), ["E220"]);
    assert_eq!(codes_all("create p: Person {name: 1}"), ["E220"]);
    assert_eq!(
        codes_all("find p: Person find m: Movie link p ACTED_IN m {roles: 'x'}"),
        ["E220"]
    );
    assert!(hint("find p: Person where p.born > 'abc' return p").contains("`born` is a number"));
}

#[test]
fn unknown_types_never_cause_type_errors() {
    // Parameters, nulls, function results and schemaless queries are trusted.
    ok(
        "find p: Person where p.born > $x and p.name = null and p.born = toInteger('1') and p.born = 1.5 return p.name + 1, p.born + 'x'",
    );
    compile(
        "find p where p.born > 'abc' and p.name * 2 > 1 return p",
        None,
    )
    .unwrap();
}

#[test]
fn function_names_are_checked() {
    assert_eq!(
        codes("find p: Person return toUper(p.name)", true),
        ["E221"]
    );
    assert_eq!(
        hint("find p: Person return toUper(p.name)"),
        "did you mean `toUpper`?"
    );
    assert_eq!(
        compile("return lenght([1])", None).unwrap_err()[0].code,
        "E221"
    );
    // Any case, any namespace.
    ok("return TOUPPER('a'), toupper('a'), apoc.text.join(['a'], ','), my.fn(1)");
    // Extra names come from the schema.
    let mut schema = schema();
    schema.functions.push("myScore".to_string());
    compile("return myscore(1)", Some(&schema)).unwrap();
}

#[test]
fn hop_may_bind_its_start() {
    assert_eq!(
        ok("find m: Movie hop d DIRECTED m return d.name"),
        "MATCH (m:Movie)\nMATCH (d)-[:DIRECTED]->(m)\nRETURN d.name"
    );
    assert_eq!(
        ok("find g: Genre hop m: Movie IN_GENRE g return m.title"),
        "MATCH (g:Genre)\nMATCH (m:Movie)-[:IN_GENRE]->(g)\nRETURN m.title"
    );
    // The new start gets its label from the schema.
    assert_eq!(
        codes("find m: Movie hop d DIRECTED m return d.title", true),
        ["E205"]
    );
    // Neither end bound is still an error.
    assert_eq!(
        codes("find m: Movie hop d DIRECTED x return d", true),
        ["E201", "E201"]
    );
    assert!(hint("find m: Movie hop a ACTED_IN m: Person return a").contains("join a: Person"));
}

#[test]
fn unnamed_map_projection_is_named_after_its_variable() {
    assert_eq!(codes("find p: Person return p {.name}, p", true), ["E214"]);
    ok("find p: Person return p {.name} as card, p");
}

#[test]
fn relationship_name_may_follow_the_target() {
    assert_eq!(
        ok("find p: Person hop p ACTED_IN m: Movie as r return r.roles"),
        ok("find p: Person hop p ACTED_IN as r m: Movie return r.roles")
    );
}

#[test]
fn sort_and_limit_may_come_before_return() {
    assert_eq!(
        ok("find p: Person sort p.born limit 1 return p.name"),
        "MATCH (p:Person)\nWITH *\nORDER BY p.born\nLIMIT 1\nRETURN p.name"
    );
}

#[test]
fn relationship_property_on_a_node_gets_a_pointed_hint() {
    assert!(
        hint("find p: Person hop p ACTED_IN m return m.roles").contains("join a ACTED_IN b as r")
    );
}

#[test]
fn bare_property_name_gets_a_pointed_hint() {
    assert!(hint("find p: Person return born").contains("`p.born`"));
    assert!(hint("find p: Person hop p ACTED_IN m return roles").contains("b as r"));
}

// ---- 0.5: SQL-shaped clauses, chains, repeats ----

#[test]
fn sql_words_are_the_same_clauses() {
    let sql = ok(
        "from p: Person join p ACTED_IN m: Movie where m.released > 2000 \
         select p.name, count(m) as n order by n desc limit 5 offset 10",
    );
    let old = ok(
        "find p: Person hop p ACTED_IN m: Movie where m.released > 2000 \
         return p.name, count(m) as n sort n desc skip 10 limit 5",
    );
    assert_eq!(sql, old);
    assert!(sql.ends_with("ORDER BY n DESC\nSKIP 10\nLIMIT 5"));
}

#[test]
fn select_first_is_read_as_sql() {
    assert_eq!(
        ok(
            "select p.name, m.title from p: Person join p ACTED_IN m where m.released > 2000 order by p.name"
        ),
        "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->(m)\nWHERE m.released > 2000\nRETURN p.name, m.title\nORDER BY p.name"
    );
}

#[test]
fn a_select_that_is_not_last_is_a_step() {
    assert_eq!(
        ok("from p: Person join p ACTED_IN m select p, count(m) as n where n > 1 select p.name, n"),
        "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->(m)\nWITH p, count(m) AS n\nWHERE n > 1\nRETURN p.name, n"
    );
}

#[test]
fn having_filters_the_result() {
    let want = "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->(m)\n\
                WITH p.name AS `p.name`, count(m) AS n\nWHERE n > 1\nRETURN `p.name`, n\nORDER BY `p.name`";
    assert_eq!(
        ok(
            "from p: Person join p ACTED_IN m select p.name, count(m) as n having n > 1 order by p.name"
        ),
        want
    );
    // A `where` after the final select means the same.
    assert_eq!(
        ok(
            "from p: Person join p ACTED_IN m select p.name, count(m) as n where n > 1 order by p.name"
        ),
        want
    );
    // An aggregate that is not selected is computed alongside.
    assert_eq!(
        ok("from p: Person join p ACTED_IN m select p.name having count(m) > 1"),
        "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->(m)\n\
         WITH p.name AS `p.name`, count(m) AS _having1\nWHERE _having1 > 1\nRETURN `p.name`"
    );
    assert_eq!(
        codes("from p: Person having p.born > 1 select p", true),
        ["E210"]
    );
}

#[test]
fn group_by_must_say_what_select_does() {
    let base = "from p: Person join p ACTED_IN m select p.name, count(m) as n";
    assert_eq!(ok(&format!("{base} group by p.name")), ok(base));
    // Grouping by the node is not what `select p.name` does: two people
    // with one name would be merged.
    assert_eq!(codes(&format!("{base} group by p"), true), ["E224", "E224"]);
    assert_eq!(
        codes("from p: Person group by p.name select p.name", true),
        ["E210"]
    );
    assert_eq!(
        ok("from p: Person select p.name as who, count(*) as n group by who"),
        "MATCH (p:Person)\nRETURN p.name AS who, count(*) AS n"
    );
}

#[test]
fn sql_operators() {
    let cypher = ok(
        "from p: Person where p.name like 'T%' and p.name like '%s' and p.name like '%an%' \
         and p.name like 'Tom' and p.name not like 'a_c%' and p.born between 1950 and 1960 \
         and p.born in (1951, 1952) and p.born not in (1953) and p.born <> 1 select p",
    );
    assert!(cypher.contains(
        "WHERE p.name STARTS WITH \"T\" AND p.name ENDS WITH \"s\" AND p.name CONTAINS \"an\" \
         AND p.name = \"Tom\" AND NOT p.name =~ \"a.c.*\" AND (p.born >= 1950 AND p.born <= 1960) \
         AND p.born IN [1951, 1952] AND NOT p.born IN [1953] AND p.born <> 1"
    ));
    assert_eq!(
        codes("from p: Person where p.name like p.name select p", true),
        ["E101"]
    );
}

#[test]
fn chained_joins_are_one_pattern() {
    assert_eq!(
        ok(
            "from p: Person {name: 'x'} join p ACTED_IN m DIRECTED d as r path w select d.name, r, length(w)"
        ),
        "MATCH (p:Person {name: \"x\"})\nMATCH w = (p)-[:ACTED_IN]->(m)<-[r:DIRECTED]-(d)\nRETURN d.name, r, length(w)"
    );
    // An anonymous node in the middle.
    assert_eq!(
        ok("from p: Person join p ACTED_IN _ IN_GENRE g select distinct g.name"),
        "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->()-[:IN_GENRE]->(g)\nRETURN DISTINCT g.name"
    );
    // The schema still checks every step.
    assert_eq!(
        codes(
            "from p: Person join p ACTED_IN m ACTED_IN g: Genre select g",
            true
        ),
        ["E209"]
    );
    assert_eq!(
        codes(
            "from p: Person shortest join p any FOLLOWS q FOLLOWS r select r",
            true
        ),
        ["E101"]
    );
}

#[test]
fn left_join_keeps_the_row() {
    assert_eq!(
        ok("from p: Person left join p ACTED_IN m IN_GENRE g select p.name, g.name"),
        "MATCH (p:Person)\nOPTIONAL MATCH (p)-[:ACTED_IN]->(m)-[:IN_GENRE]->(g)\nRETURN p.name, g.name"
    );
    assert_eq!(
        ok("from p: Person left join g: Genre {name: 'x'} select p.name, g.name"),
        "MATCH (p:Person)\nOPTIONAL MATCH (g:Genre {name: \"x\"})\nRETURN p.name, g.name"
    );
    // `left` is still an ordinary function name.
    assert!(ok("from p: Person select left(p.name, 2)").contains("left(p.name, 2)"));
}

#[test]
fn label_alternatives() {
    assert_eq!(
        ok("from n: Person | Movie select count(n)"),
        "MATCH (n:Person|Movie)\nRETURN count(n)"
    );
    assert_eq!(codes("from n: Person | Nope select n", true), ["E203"]);
    assert_eq!(
        codes("from n: Person | Movie & Actor select n", true),
        ["E101"]
    );
}

#[test]
fn repeat_is_a_quantified_pattern() {
    assert_eq!(
        ok("from a: Person {name: 'x'} \
            repeat a to b: Person *1..3 ( join x FOLLOWS y where y.born >= x.born ) path p \
            select b.name, length(p), size(x)"),
        "MATCH (a:Person {name: \"x\"})\n\
         MATCH p = (a) ((x)-[:FOLLOWS]->(y) WHERE y.born >= x.born){1,3} (b:Person)\n\
         RETURN b.name, length(p), size(x)"
    );
    assert_eq!(
        ok("repeat a: Person to b * ( join x ACTED_IN m in ACTED_IN y ) select b"),
        "MATCH (a:Person) ((x)-[:ACTED_IN]->(m)<-[:ACTED_IN]-(y))+ (b)\nRETURN b"
    );
    assert_eq!(
        codes(
            "from a: Person repeat a to b *1..2 ( from x: Person ) select b",
            true
        ),
        ["E101"]
    );
    assert_eq!(
        codes(
            "from a: Person repeat a to b *1..2 ( join a FOLLOWS y ) select b",
            true
        ),
        ["E202"]
    );
}

#[test]
fn formatting_gives_one_spelling() {
    let old = "find p: Person optional hop p ACTED_IN as r m keep p, count(m) as n where n != 1 \
               return p.name, n sort n desc skip 1 limit 2";
    let new = "from p: Person\nleft join p ACTED_IN m as r\nselect p, count(m) as n\nwhere n <> 1\n\
               select p.name, n\norder by n desc\noffset 1\nlimit 2";
    assert_eq!(trailql::format(old).unwrap(), new);
    assert_eq!(trailql::format(new).unwrap(), new);
    assert_eq!(
        trailql::format(
            "select p.name from p: Person where p.name like 'A%' group by p.name limit 3 offset 1"
        )
        .unwrap(),
        "from p: Person\nwhere p.name starts with \"A\"\nselect p.name\noffset 1\nlimit 3"
    );
}

#[test]
fn a_selected_column_may_be_named_bare() {
    assert_eq!(
        ok("from p: Person select p.name, p.born order by born desc, name"),
        "MATCH (p:Person)\nRETURN p.name, p.born\nORDER BY p.born DESC, p.name"
    );
    // A variable of that name wins, and two candidates are not guessed at.
    assert_eq!(
        ok("from p: Person join p ACTED_IN m select m.title, m.released as born order by born"),
        "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->(m)\nRETURN m.title, m.released AS born\nORDER BY born"
    );
    assert_eq!(
        codes(
            "from p: Person join p FOLLOWS q select p.name, q.name order by name",
            true
        ),
        ["E201"]
    );
}

fn named_ends() -> Schema {
    Schema::from_json(
        r#"{"nodes": {"Account": {"caption": "string", "code": "int"}, "Person": {"name": "string"}},
            "edges": [
              {"type": "PARENT_OF", "from": "Account", "to": "Account",
               "roles": {"from": "parent", "to": "child"}, "props": {"since": "int"}},
              {"type": "OWNS", "from": "Person", "to": "Account",
               "roles": {"from": "owner", "to": "account"}}],
            "procedures": {"my.search": {"args": ["string"], "yields": {"node": "node", "score": "float"}}}}"#,
    )
    .expect("schema parses")
}

fn with_named_ends(src: &str) -> Result<String, Vec<&'static str>> {
    compile_with(src, Some(&named_ends()), ALL)
        .map_err(|errs| errs.iter().map(|e| e.code).collect())
}

#[test]
fn a_relationship_between_like_nodes_needs_its_ends_named() {
    // Read left to right this would be a guess.
    assert_eq!(
        with_named_ends("from a: Account join a PARENT_OF b select b.caption"),
        Err(vec!["E225"])
    );
    assert_eq!(
        with_named_ends("from a: Account join a PARENT_OF*1..3 b select b.caption"),
        Err(vec!["E225"])
    );
    // Named, either order means the same.
    let down = "MATCH (a:Account)\nMATCH (a)-[:PARENT_OF]->(b)\nRETURN b.caption";
    assert_eq!(
        with_named_ends("from a: Account join PARENT_OF(parent=a, child=b) select b.caption")
            .as_deref(),
        Ok(down)
    );
    assert_eq!(
        with_named_ends("from a: Account join PARENT_OF(child=b, parent=a) select b.caption")
            .as_deref(),
        Ok("MATCH (a:Account)\nMATCH (b)<-[:PARENT_OF]-(a)\nRETURN b.caption")
    );
    // A word for the direction is as explicit as the names.
    assert_eq!(
        with_named_ends("from a: Account join a out PARENT_OF b select b.caption").as_deref(),
        Ok(down)
    );
    // Labels, filters, a length, a name for the relationship and the path.
    assert_eq!(
        with_named_ends(
            "from a: Account join PARENT_OF*1..3(child=a, parent=top: Account {code: 1}) as rs path p \
             select top.caption, length(p), size(rs)"
        )
        .as_deref(),
        Ok("MATCH (a:Account)\nMATCH p = (a)<-[rs:PARENT_OF*1..3]-(top:Account {code: 1})\n\
            RETURN top.caption, length(p), size(rs)")
    );
    // Where the labels already tell the ends apart, nothing more is asked.
    assert!(with_named_ends("from p: Person join p OWNS a select a.caption").is_ok());
    assert!(
        with_named_ends("from p: Person join OWNS(account=a, owner=p) select a.caption").is_ok()
    );
    // A wrong name is one error, not two.
    assert_eq!(
        with_named_ends("from a: Account join PARENT_OF(parent=a, kid=b) select b"),
        Err(vec!["E225"])
    );
    // Names need a schema that has them.
    assert_eq!(
        codes(
            "from a: Movie join ACTED_IN(actor=p, film=a) select p",
            true
        ),
        ["E225"]
    );
    assert_eq!(
        codes("from a: A join R(x=a, y=b) select b", false),
        ["E225"]
    );
    assert_eq!(
        trailql::format(
            "from a: Account join PARENT_OF*2(child=a,parent=t:Account{code:1}) as rs select t"
        )
        .unwrap(),
        "from a: Account\njoin PARENT_OF*2(child=a, parent=t: Account {code: 1}) as rs\nselect t"
    );
}

#[test]
fn patterns_matched_as_one() {
    assert_eq!(
        ok(
            "from p: Person left join ( join p ACTED_IN m  join d: Person DIRECTED m where d.born > 1950 ) \
            select p.name, d.name"
        ),
        "MATCH (p:Person)\nOPTIONAL MATCH (p)-[:ACTED_IN]->(m), (d:Person)-[:DIRECTED]->(m) WHERE d.born > 1950\n\
         RETURN p.name, d.name"
    );
    // A `where` after a group that has none is the group's own; after one
    // that has, it filters the rows.
    assert_eq!(
        ok("join ( from p: Person from m: Movie ) where p.born = m.released select p.name"),
        "MATCH (p:Person), (m:Movie)\nWHERE p.born = m.released\nRETURN p.name"
    );
    assert_eq!(
        ok(
            "from p: Person left join ( join p ACTED_IN m where m.released > 2000 ) where m is null select p.name"
        ),
        "MATCH (p:Person)\nOPTIONAL MATCH (p)-[:ACTED_IN]->(m) WHERE m.released > 2000\nWITH *\nWHERE m IS NULL\nRETURN p.name"
    );
    assert_eq!(
        codes("from p: Person join ( select p ) select p", true),
        ["E101"]
    );
    assert_eq!(
        codes(
            "from p: Person join ( left join p ACTED_IN m ) select p",
            true
        ),
        ["E101"]
    );
    assert_eq!(
        trailql::format(
            "from p:Person left join(join p ACTED_IN m join d:Person DIRECTED m) select p"
        )
        .unwrap(),
        "from p: Person\nleft join (\n  join p ACTED_IN m\n  join d: Person DIRECTED m\n)\nselect p"
    );
    // SQL's list of tables.
    assert_eq!(
        ok("from p: Person, m: Movie where p.born = m.released select p.name"),
        "MATCH (p:Person)\nMATCH (m:Movie)\nWHERE p.born = m.released\nRETURN p.name"
    );
}

#[test]
fn links_chain_like_joins() {
    assert_eq!(
        ok_all(
            "from p: Person link p ACTED_IN m: Movie {title: 'x'} in DIRECTED d: Person {name: 'y'}"
        ),
        "MATCH (p:Person)\nCREATE (p)-[:ACTED_IN]->(m:Movie {title: \"x\"})<-[:DIRECTED]-(d:Person {name: \"y\"})"
    );
    assert_eq!(
        ok_all(
            "from p: Person merge link p ACTED_IN m: Movie {title: 'x'} IN_GENRE g: Genre {name: 'z'} \
                on create set m.released = 2000"
        ),
        "MATCH (p:Person)\nMERGE (p)-[:ACTED_IN]->(m:Movie {title: \"x\"})-[:IN_GENRE]->(g:Genre {name: \"z\"})\n\
         ON CREATE SET m.released = 2000"
    );
    // Each step is checked against the schema on its own.
    assert_eq!(
        codes_all(
            "from p: Person link p ACTED_IN m: Movie {title: 'x'} DIRECTED d: Person {name: 'y'}"
        ),
        ["E208"]
    );
    assert_eq!(
        trailql::format("link a R b in S c: C {n:1} as s").unwrap(),
        "link a R b in S c: C {n: 1} as s"
    );
}

#[test]
fn procedures_are_checked_where_they_are_known() {
    assert_eq!(
        with_named_ends(
            "call my.search('x') yield node, score where score > 0.5 select node.caption"
        )
        .as_deref(),
        Ok(
            "CALL my.search(\"x\") YIELD node, score\nWITH *\nWHERE score > 0.5\nRETURN node.caption"
        )
    );
    assert_eq!(
        with_named_ends("call my.search('x') yield node, scor select node"),
        Err(vec!["E227"])
    );
    assert_eq!(
        with_named_ends("call my.search('x', 2) yield node select node"),
        Err(vec!["E228"])
    );
    // The database's own procedures are known without a schema.
    assert_eq!(
        codes_all("call db.label() yield label select label"),
        ["E226"]
    );
    assert_eq!(
        codes_all("call db.labels() yield name select name"),
        ["E227"]
    );
    assert_eq!(
        codes_all("call db.labels(1) yield label select label"),
        ["E228"]
    );
    // Anything else is not Trail's to judge.
    ok_all("call apoc.meta.stats() yield labels select labels");
    ok_all("call db.somethingNew(1, 2) yield x select x");
    // `yield *` is for a call on its own.
    assert_eq!(
        ok_all("call db.labels() yield *"),
        "CALL db.labels() YIELD *"
    );
    assert_eq!(codes_all("call db.labels() yield * select label"), ["E210"]);
}

#[test]
fn the_relationships_of_a_long_join_are_checked_one_by_one() {
    let src = "from a: Person join a ACTED_IN*1..2 b as rs";
    assert_eq!(codes(&format!("{src} select rs.roles"), true), ["E215"]);
    assert_eq!(
        codes(&format!("{src} select [r.rolez for r in rs]"), true),
        ["E205"]
    );
    assert_eq!(
        codes(
            &format!("{src} where all(size(r.rolez) > 1 for r in rs) select b"),
            true
        ),
        ["E205"]
    );
    assert_eq!(
        codes(&format!("{src} each r in rs select r.rolez"), true),
        ["E205"]
    );
    ok(&format!("{src} select [r.roles for r in rs], size(rs)"));
}

#[test]
fn an_item_of_a_list_that_may_hold_nodes_can_be_joined_from() {
    // A collected list, a parameter, `nodes(...)`, a list of nodes: any of
    // them may hold nodes, so a join from an item is let through.
    assert_eq!(
        ok(
            "from p: Person keep collect(p) as ring each m in ring join m ACTED_IN o: Movie select o.title"
        ),
        "MATCH (p:Person)\nWITH collect(p) AS ring\nUNWIND ring AS m\n\
         MATCH (m)-[:ACTED_IN]->(o:Movie)\nRETURN o.title"
    );
    ok("each m in $people join m ACTED_IN o: Movie select o.title");
    ok("each m in nodes($path) join m ACTED_IN o: Movie select o.title");
    ok("from p: Person from q: Person each m in [p, q] join m ACTED_IN o: Movie select o.title");
    // Nothing is known of such a node, so nothing is claimed about it.
    ok("each m in $people where m > 1 select m.anything, m + 1");
    // A list written out as values holds no nodes.
    assert_eq!(
        codes(
            "each m in [1, 2] join m ACTED_IN o: Movie select o.title",
            true
        ),
        ["E215"]
    );
    assert_eq!(
        codes(
            "from p: Person each m in [p, 1] join m ACTED_IN o: Movie select o.title",
            true
        ),
        ["E215"]
    );
}

#[test]
fn python_spellings() {
    let python = ok("each xs in [[1, 2, 3]] select \
        [x * 2 for x in xs if x > 1] as a, [x for x in xs if x > 1] as b, [x * 2 for x in xs] as c, \
        any(x > 1 for x in xs) as d, all(x > 1 for x in xs if x < 3) as e, \
        'big' if size(xs) > 1_000 else 'small' as f, 0 < size(xs) <= 5 as g, \
        len(xs) as h, xs[0] is None as i, xs[1:2] as j, xs[:2] as k, 2 ** 3 as l, True as m, None as n, str(1) as o");
    assert_eq!(
        python,
        "UNWIND [[1, 2, 3]] AS xs\nRETURN [x IN xs WHERE x > 1 | x * 2] AS a, [x IN xs WHERE x > 1] AS b, \
         [x IN xs | x * 2] AS c, any(x IN xs WHERE x > 1) AS d, all(x IN xs WHERE NOT x < 3 OR x > 1) AS e, \
         CASE WHEN size(xs) > 1000 THEN \"big\" ELSE \"small\" END AS f, 0 < size(xs) AND size(xs) <= 5 AS g, \
         size(xs) AS h, xs[0] IS NULL AS i, xs[1..2] AS j, xs[..2] AS k, 2 ^ 3 AS l, true AS m, null AS n, toString(1) AS o"
    );
    // The older spellings mean the same, and `fmt` writes Python's.
    assert_eq!(
        trailql::format("each xs in [[1]] select [x in xs where x > 1 | x * 2], any(x in xs where x > 1), a if b else c").unwrap(),
        "each xs in [[1]]\nselect [x * 2 for x in xs if x > 1], any(x > 1 for x in xs), case when b then a else c end"
    );
    assert!(hint("each xs in [[1]] select 1 if size(xs) > 1").contains("else"));
}

#[test]
fn cypher_for_memgraph() {
    use trailql::Dialect;
    let memgraph = |src: &str| {
        let options = Options {
            dialect: Dialect::Memgraph,
            ..ALL
        };
        compile_with(src, Some(&schema()), options)
            .map_err(|e| e.iter().map(|e| e.code).collect::<Vec<_>>())
    };
    assert_eq!(
        memgraph("from a: Person {name: 'x'}, b: Person {name: 'y'} shortest join a FOLLOWS b path p select length(p)")
            .as_deref(),
        Ok("MATCH (a:Person {name: \"x\"})\nMATCH (b:Person {name: \"y\"})\n\
            MATCH p = (a)-[:FOLLOWS *BFS]->(b)\nRETURN length(p)")
    );
    assert_eq!(
        memgraph("from a: Person, b: Person all shortest join a any FOLLOWS*..4 b path p select length(p)")
            .as_deref(),
        Ok("MATCH (a:Person)\nMATCH (b:Person)\nMATCH p = (a)-[:FOLLOWS *ALLSHORTEST 4 (r, n | 1)]-(b)\nRETURN length(p)")
    );
    assert_eq!(
        memgraph(
            "from p: Person join p ACTED_IN|DIRECTED m as r where r is ACTED_IN select m.title"
        )
        .as_deref(),
        Ok(
            "MATCH (p:Person)\nMATCH (p)-[r:ACTED_IN|DIRECTED]->(m)\nWHERE type(r) = \"ACTED_IN\"\nRETURN m.title"
        )
    );
    assert_eq!(
        memgraph("load csv 'file:///x.csv' as row separator ';' select row.name").as_deref(),
        Ok("LOAD CSV FROM \"file:///x.csv\" WITH HEADER DELIMITER \";\" AS row\nRETURN row.name")
    );
    assert_eq!(
        memgraph("from a: Person repeat a to b *1..3 ( join x FOLLOWS y ) select b.name"),
        Err(vec!["E229"])
    );
    assert_eq!(memgraph("drop index person_name"), Err(vec!["E229"]));
}

#[test]
fn where_after_a_left_join_filters_rows() {
    // As in SQL: this is how "those without" is asked.
    assert_eq!(
        ok("from m: Movie left join d: Person DIRECTED m where d is null select m.title"),
        "MATCH (m:Movie)\nOPTIONAL MATCH (d:Person)-[:DIRECTED]->(m)\nWITH *\nWHERE d IS NULL\nRETURN m.title"
    );
    assert_eq!(
        ok("from p: Person left join p ACTED_IN m in DIRECTED d where d is null select p.name"),
        "MATCH (p:Person)\nOPTIONAL MATCH (p)-[:ACTED_IN]->(m)<-[:DIRECTED]-(d)\nWITH *\nWHERE d IS NULL\nRETURN p.name"
    );
    assert_eq!(
        ok("from p: Person left join g: Genre {name: 'x'} where g is null select p.name"),
        "MATCH (p:Person)\nOPTIONAL MATCH (g:Genre {name: \"x\"})\nWITH *\nWHERE g IS NULL\nRETURN p.name"
    );
    assert_eq!(
        ok("from p: Person left join ( join p ACTED_IN m ) where m is null select p.name"),
        "MATCH (p:Person)\nOPTIONAL MATCH (p)-[:ACTED_IN]->(m)\nWITH *\nWHERE m IS NULL\nRETURN p.name"
    );
    // A condition that is part of the match goes inside the bracket.
    assert_eq!(
        ok(
            "from p: Person left join ( join p ACTED_IN m where m.released > 2000 ) select p.name, m.title"
        ),
        "MATCH (p:Person)\nOPTIONAL MATCH (p)-[:ACTED_IN]->(m) WHERE m.released > 2000\nRETURN p.name, m.title"
    );
    // A plain join is unchanged.
    assert_eq!(
        ok("from p: Person join p ACTED_IN m where m.released > 2000 select p.name"),
        "MATCH (p:Person)\nMATCH (p)-[:ACTED_IN]->(m)\nWHERE m.released > 2000\nRETURN p.name"
    );
}

#[test]
fn a_long_join_may_end_on_a_label_one_step_could_not_reach() {
    // Person to Person through films: no single ACTED_IN does that.
    assert_eq!(
        ok(
            "from a: Person {name: 'x'}, b: Person {name: 'y'} shortest join a any ACTED_IN b path p select length(p)"
        ),
        "MATCH (a:Person {name: \"x\"})\nMATCH (b:Person {name: \"y\"})\n\
         MATCH p = shortestPath((a)-[:ACTED_IN*]-(b))\nRETURN length(p)"
    );
    ok("from a: Person join a any ACTED_IN*2 b: Person select b.name");
    ok("from a: Person join a any _*2..4 g: Genre select g.name");
    // One step still has to fit.
    assert_eq!(
        codes(
            "from a: Person join a any ACTED_IN b: Person select b.name",
            true
        ),
        ["E209"]
    );
    assert_eq!(
        codes(
            "from a: Person join a any ACTED_IN*1 b: Person select b.name",
            true
        ),
        ["E209"]
    );
    // In one direction no walk gets there; the hint says how.
    assert_eq!(
        codes(
            "from a: Person join a ACTED_IN*2 b: Person select b.name",
            true
        ),
        ["E209"]
    );
    assert!(
        hint("from a: Person join a ACTED_IN*2 b: Person select b.name").contains("any ACTED_IN")
    );
    // An end the relationship never touches is still wrong.
    assert_eq!(
        codes(
            "from a: Person join a any ACTED_IN*2 g: Genre select g.name",
            true
        ),
        ["E209"]
    );
    // A directed walk can cross types and still be checked at each end.
    ok("from a: Person join a ACTED_IN|IN_GENRE*2 g: Genre select g.name");
    // Read from the far end, the same walk is found backwards.
    assert_eq!(
        ok("from g: Genre join g ACTED_IN|IN_GENRE*2 a: Person select a.name"),
        "MATCH (g:Genre)\nMATCH (g)<-[:ACTED_IN|IN_GENRE*2]-(a:Person)\nRETURN a.name"
    );
}

#[test]
fn the_hint_for_unnamed_ends_is_the_corrected_line() {
    let hint = |src: &str| {
        compile_with(src, Some(&named_ends()), ALL).expect_err("E225")[0]
            .hint
            .clone()
            .unwrap_or_default()
    };
    // Everything written on the line is kept, so nothing has to be re-placed.
    let h = hint(
        "from a: Account {code: 1} join a PARENT_OF*1..3 b: Account {code: 2} as rs path p select b",
    );
    assert!(
        h.contains("`join PARENT_OF*1..3(parent=a, child=b: Account {code: 2}) as rs path p`"),
        "{h}"
    );
    assert!(
        h.contains("`join PARENT_OF*1..3(child=a, parent=b: Account {code: 2}) as rs path p`"),
        "{h}"
    );
    // Both lines it offers compile.
    for line in h.split('`').skip(1).step_by(2) {
        with_named_ends(&format!("from a: Account {{code: 1}} {line} select b")).unwrap();
    }
    // A step of a chain cannot take the bracket form: there, a direction word.
    let h = hint("from a: Account join a PARENT_OF b PARENT_OF c select c");
    assert!(
        h.contains("`out PARENT_OF`") && h.contains("`in PARENT_OF`"),
        "{h}"
    );
    assert!(
        with_named_ends("from a: Account join a out PARENT_OF b out PARENT_OF c select c").is_ok()
    );
    // The length is also taken after the bracket; `fmt` moves it.
    assert_eq!(
        with_named_ends("from a: Account join PARENT_OF(parent=a, child=b)*1..3 select b.caption")
            .as_deref(),
        Ok("MATCH (a:Account)\nMATCH (a)-[:PARENT_OF*1..3]->(b)\nRETURN b.caption")
    );
    assert_eq!(
        trailql::format("join PARENT_OF(parent=a, child=b)*2 as rs").unwrap(),
        "join PARENT_OF*2(parent=a, child=b) as rs"
    );
    // A node before the type and names after it: say where the node goes.
    let errs = compile_with(
        "from m: Account join e: Account PARENT_OF(parent=m, child=e) select e",
        Some(&named_ends()),
        ALL,
    )
    .expect_err("E101");
    assert_eq!(errs[0].code, "E101");
    assert!(
        errs[0]
            .hint
            .as_deref()
            .unwrap_or("")
            .contains("inside the brackets")
    );
}

#[test]
fn a_where_that_undoes_a_left_join_is_refused() {
    let first = |src: &str| compile(src, Some(&schema())).expect_err("E230").remove(0);
    let e = first(
        "from p: Person left join p ACTED_IN m where m.released > 2000 select p.name, m.title",
    );
    assert_eq!(e.code, "E230");
    let hint = e.hint.unwrap();
    assert!(
        hint.contains("`left join ( join p ACTED_IN m where m.released > 2000 )`"),
        "{hint}"
    );
    // The form it offers compiles, and keeps the rows.
    assert_eq!(
        ok(
            "from p: Person left join ( join p ACTED_IN m where m.released > 2000 ) select p.name, m.title"
        ),
        "MATCH (p:Person)\nOPTIONAL MATCH (p)-[:ACTED_IN]->(m) WHERE m.released > 2000\nRETURN p.name, m.title"
    );
    // Only the tests on the optional side are moved.
    let e = first(
        "from p: Person left join p ACTED_IN m in DIRECTED d where p.born > 1 and d.name = 'x' select p.name",
    );
    let hint = e.hint.unwrap();
    assert!(
        hint.contains("where d.name = \"x\" )` , leaving")
            || hint.contains("where d.name = \"x\" )`, leaving"),
        "{hint}"
    );
    assert_eq!(
        codes(
            "from p: Person left join g: Genre where g.name = 'x' select p.name",
            true
        ),
        ["E230"]
    );
    assert_eq!(
        codes(
            "from p: Person left join ( join p ACTED_IN m ) where m.title contains 'x' select p.name",
            true
        ),
        ["E230"]
    );
    // Without a schema too: it is about the shape of the query.
    assert_eq!(
        codes("from p: P left join p R m where m.x = 1 select p", false),
        ["E230"]
    );
    // Tests that can hold with nothing matched are what `where` is for.
    ok("from p: Person left join p ACTED_IN m where m is null select p.name");
    ok("from p: Person left join p ACTED_IN m where m.released > 2000 or m is null select p.name");
    ok("from p: Person left join p ACTED_IN m where coalesce(m.released, 0) > 2000 select p.name");
    ok("from p: Person left join p ACTED_IN m where p.born > 1950 select p.name, m.title");
    // A node that was there before the `left join` is not its to lose.
    ok(
        "from p: Person, m: Movie left join p ACTED_IN m as r where m.released > 2000 select p.name, r.roles",
    );
    // After a step in between, the rows are the writer's to filter.
    ok("from p: Person left join p ACTED_IN m select p, m where m.released > 2000 select p.name");
}
