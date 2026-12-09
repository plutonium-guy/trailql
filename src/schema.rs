//! The graph's shape: which labels exist, what properties they carry, and
//! which way each relationship type points. Optional, but it is what lets
//! Trail infer hop direction and catch misspelled names before the database
//! does.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

/// Property name to a free-form type description (`"string"`, `"int"`, ...).
pub type Props = BTreeMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schema {
    #[serde(default)]
    pub nodes: BTreeMap<String, Props>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    /// Extra function names to accept, beyond Cypher's built-ins: user
    /// functions that are called without a namespace.
    #[serde(default)]
    pub functions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    #[serde(rename = "type")]
    pub ty: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub props: Props,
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
}
