//! Builds a schema from what a database says about itself. The database is
//! asked elsewhere (`trail schema`); this turns its answers into a
//! [`Schema`], so it can be tested without one.

use std::collections::{BTreeMap, BTreeSet};

use crate::schema::{Edge, Props, Schema};

/// What Neo4j reports about itself, one query each.
pub const NODE_PROPS: &str = "CALL db.schema.nodeTypeProperties() \
    YIELD nodeLabels, propertyName, propertyTypes \
    RETURN nodeLabels, propertyName, propertyTypes";
pub const REL_PROPS: &str = "CALL db.schema.relTypeProperties() \
    YIELD relType, propertyName, propertyTypes \
    RETURN relType, propertyName, propertyTypes";

/// Which labels each relationship type connects. Reads every
/// relationship unless told to stop after `sample`.
pub fn ends_query(sample: Option<u64>) -> String {
    let limit = sample.map_or(String::new(), |n| format!("WITH a, r, b LIMIT {n} "));
    format!(
        "MATCH (a)-[r]->(b) {limit}RETURN DISTINCT labels(a) AS start, type(r) AS type, labels(b) AS end"
    )
}

/// One row of [`NODE_PROPS`] or [`REL_PROPS`]: who has the property (labels,
/// or a single relationship type), its name, and the types seen for it.
pub struct PropRow {
    pub owners: Vec<String>,
    pub name: Option<String>,
    pub types: Vec<String>,
}

/// One row of [`ends_query`].
pub struct EndsRow {
    pub from: Vec<String>,
    pub ty: String,
    pub to: Vec<String>,
}

/// A node with several labels gives its properties, and its relationships,
/// to each of them: the schema has no way to say "both at once".
pub fn schema(nodes: &[PropRow], rels: &[PropRow], ends: &[EndsRow]) -> Schema {
    let mut out = Schema::default();
    for row in nodes {
        for label in &row.owners {
            let props = out.nodes.entry(label.clone()).or_default();
            if let Some(name) = &row.name {
                merge(props, name, &row.types);
            }
        }
    }

    let mut rel_props: BTreeMap<String, Props> = BTreeMap::new();
    for row in rels {
        for ty in &row.owners {
            let props = rel_props.entry(rel_name(ty)).or_default();
            if let Some(name) = &row.name {
                merge(props, name, &row.types);
            }
        }
    }

    let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();
    for row in ends {
        for from in &row.from {
            for to in &row.to {
                seen.insert((row.ty.clone(), from.clone(), to.clone()));
            }
        }
    }
    for (ty, from, to) in seen {
        // A label that only ever appears at the end of a relationship.
        out.nodes.entry(from.clone()).or_default();
        out.nodes.entry(to.clone()).or_default();
        out.edges.push(Edge {
            props: rel_props.get(&ty).cloned().unwrap_or_default(),
            ty,
            from,
            to,
            roles: None,
        });
    }
    out
}

/// Relationship types that join a label to itself. Their direction cannot
/// be checked until the schema names their ends.
pub fn self_joins(schema: &Schema) -> Vec<&Edge> {
    schema.edges.iter().filter(|e| e.from == e.to).collect()
}

fn merge(props: &mut Props, name: &str, types: &[String]) {
    let described = match types {
        [one] => type_name(one),
        _ => "any".to_string(),
    };
    props
        .entry(name.to_string())
        .and_modify(|have| {
            if *have != described {
                *have = "any".to_string();
            }
        })
        .or_insert(described);
}

/// `` :`ACTED_IN` `` as the procedure writes it, to `ACTED_IN`.
fn rel_name(raw: &str) -> String {
    raw.trim_start_matches(':').trim_matches('`').to_string()
}

/// Neo4j's type names to the ones the checker reads.
fn type_name(neo4j: &str) -> String {
    if let Some(item) = neo4j.strip_suffix("Array") {
        return format!("list of {}", type_name(item));
    }
    match neo4j {
        "String" => "string",
        "Long" | "Integer" => "int",
        "Double" | "Float" => "float",
        "Boolean" => "bool",
        other => return other.to_lowercase(),
    }
    .to_string()
}
