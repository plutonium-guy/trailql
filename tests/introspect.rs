//! `trail schema`: what the database reports, turned into a schema file.

use trailql::introspect::{EndsRow, PropRow, schema, self_joins};

fn prop(owners: &[&str], name: Option<&str>, types: &[&str]) -> PropRow {
    PropRow {
        owners: owners.iter().map(|s| s.to_string()).collect(),
        name: name.map(str::to_string),
        types: types.iter().map(|s| s.to_string()).collect(),
    }
}

fn ends(from: &[&str], ty: &str, to: &[&str]) -> EndsRow {
    EndsRow {
        from: from.iter().map(|s| s.to_string()).collect(),
        ty: ty.to_string(),
        to: to.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn rows_become_a_schema() {
    let built = schema(
        &[
            prop(&["Person"], Some("name"), &["String"]),
            prop(&["Person"], Some("born"), &["Long"]),
            // A node with two labels gives its properties to both.
            prop(&["Person", "Actor"], Some("agent"), &["String"]),
            prop(&["Movie"], Some("title"), &["String"]),
            prop(&["Movie"], Some("rating"), &["Double"]),
            prop(&["Movie"], Some("tags"), &["StringArray"]),
            // A label with no properties still exists.
            prop(&["Genre"], None, &[]),
        ],
        &[prop(&["ACTED_IN"], Some("roles"), &["StringArray"])],
        &[
            ends(&["Person"], "ACTED_IN", &["Movie"]),
            ends(&["Person", "Actor"], "ACTED_IN", &["Movie"]),
            ends(&["Person"], "FOLLOWS", &["Person"]),
            ends(&["Movie"], "IN_GENRE", &["Genre"]),
        ],
    );
    let json = serde_json::to_value(&built).unwrap();
    assert_eq!(json["nodes"]["Person"]["name"], "string");
    assert_eq!(json["nodes"]["Person"]["born"], "int");
    assert_eq!(json["nodes"]["Person"]["agent"], "string");
    assert_eq!(json["nodes"]["Actor"]["agent"], "string");
    assert_eq!(json["nodes"]["Movie"]["rating"], "float");
    assert_eq!(json["nodes"]["Movie"]["tags"], "list of string");
    assert!(json["nodes"]["Genre"].as_object().unwrap().is_empty());

    let shapes: Vec<String> = built
        .edges
        .iter()
        .map(|e| format!("{} {} {}", e.from, e.ty, e.to))
        .collect();
    assert!(shapes.contains(&"Person ACTED_IN Movie".to_string()));
    assert!(shapes.contains(&"Actor ACTED_IN Movie".to_string()));
    assert_eq!(
        shapes
            .iter()
            .filter(|s| *s == "Person ACTED_IN Movie")
            .count(),
        1
    );
    let acted = built.edges.iter().find(|e| e.ty == "ACTED_IN").unwrap();
    assert_eq!(acted.props["roles"], "list of string");

    // What it writes is a schema the compiler reads back.
    let text = serde_json::to_string(&built).unwrap();
    let read = trailql::Schema::from_json(&text).expect("the built schema loads");
    assert!(
        trailql::compile(
            "from p: Person join p ACTED_IN m select m.title",
            Some(&read)
        )
        .is_ok()
    );

    // Only the relationship that joins a label to itself needs its ends named.
    let own: Vec<&str> = self_joins(&built).iter().map(|e| e.ty.as_str()).collect();
    assert_eq!(own, ["FOLLOWS"]);
}
