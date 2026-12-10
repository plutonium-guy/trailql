//! The graph's shape: which labels exist, what properties they carry, and
//! which way each relationship type points. Optional, but it is what lets
//! Trail infer hop direction and catch misspelled names before the database
//! does.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Property name to a free-form type description (`"string"`, `"int"`, ...).
pub type Props = BTreeMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Schema {
    #[serde(default)]
    pub nodes: BTreeMap<String, Props>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    /// Extra function names to accept, beyond Cypher's built-ins: user
    /// functions that are called without a namespace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<String>,
    /// Procedures `call` may use, beyond the database's own: what each
    /// takes and what it yields.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub procedures: BTreeMap<String, Procedure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    #[serde(rename = "type")]
    pub ty: String,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: Props,
    /// What the two ends are to each other, e.g. `parent` and `child` for
    /// `PARENT_OF`. Where the labels cannot tell the ends apart, a join
    /// must then name them: `join PARENT_OF(parent=a, child=b)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Roles>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Roles {
    pub from: String,
    pub to: String,
}

/// `{"args": ["string", "int"], "yields": {"node": "node", "score": "float"}}`
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Procedure {
    /// One type description per argument.
    #[serde(default)]
    pub args: Vec<String>,
    /// Field name to type description.
    #[serde(default)]
    pub yields: Props,
}

impl Schema {
    pub fn from_json(text: &str) -> Result<Schema, String> {
        let schema: Schema = serde_json::from_str(text).map_err(|e| e.to_string())?;
        for edge in &schema.edges {
            for end in [&edge.from, &edge.to] {
                if !schema.nodes.contains_key(end) {
                    return Err(format!(
                        "edge `{}` refers to label `{end}`, which is not listed under \"nodes\"",
                        edge.ty
                    ));
                }
            }
            if let Some(roles) = &edge.roles
                && roles.from == roles.to
            {
                return Err(format!(
                    "edge `{}` gives both ends the role `{}`; they need different names",
                    edge.ty, roles.from
                ));
            }
        }
        Ok(schema)
    }

    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.nodes.keys().map(String::as_str)
    }

    pub fn rel_types(&self) -> BTreeSet<&str> {
        self.edges.iter().map(|e| e.ty.as_str()).collect()
    }

    pub fn edges_of<'a>(&'a self, types: &'a [&str]) -> impl Iterator<Item = &'a Edge> {
        self.edges
            .iter()
            .filter(move |e| types.contains(&e.ty.as_str()))
    }

    /// Every property declared on any edge of the given types.
    pub fn rel_props(&self, types: &[&str]) -> BTreeSet<&str> {
        self.edges
            .iter()
            .filter(|e| types.contains(&e.ty.as_str()))
            .flat_map(|e| e.props.keys().map(String::as_str))
            .collect()
    }
}

impl Edge {
    /// `ACTED_IN: Person -> Movie`
    pub fn shape(&self) -> String {
        format!("{}: {} -> {}", self.ty, self.from, self.to)
    }

    /// `PARENT_OF(parent=a, child=b)`, for an edge with named ends.
    pub fn role_form(&self, from: &str, to: &str) -> Option<String> {
        let roles = self.roles.as_ref()?;
        Some(format!(
            "{}({}={from}, {}={to})",
            self.ty, roles.from, roles.to
        ))
    }
}
