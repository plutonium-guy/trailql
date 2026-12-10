//! Browser bindings: each function takes text and returns a JSON report
//! `{ ok, output, errors: [{ code, message, line, column, hint }] }`.

use serde::Serialize;
use trailql::diag::Located;
use trailql::{Diagnostic, Options, Schema};
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct Report {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    errors: Vec<Located>,
    /// A problem with the schema itself rather than the query.
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_error: Option<String>,
}

fn report(outcome: Result<String, Vec<Diagnostic>>, src: &str) -> String {
    let report = match outcome {
        Ok(output) => Report {
            ok: true,
            output: Some(output),
            errors: Vec::new(),
            schema_error: None,
        },
        Err(errors) => Report {
            ok: false,
            output: None,
            errors: errors.iter().map(|e| e.locate(src)).collect(),
            schema_error: None,
        },
    };
    serde_json::to_string(&report).unwrap_or_default()
}

fn schema_failure(message: String) -> String {
    serde_json::to_string(&Report {
        ok: false,
        output: None,
        errors: Vec::new(),
        schema_error: Some(message),
    })
    .unwrap_or_default()
}

fn schema(text: &str) -> Result<Option<Schema>, String> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        Schema::from_json(text).map(Some)
    }
}

/// Trail to Cypher. `schema` is the schema JSON, or empty for none.
#[wasm_bindgen]
pub fn trail_to_cypher(
    src: &str,
    schema_json: &str,
    allow_write: bool,
    allow_call: bool,
    allow_load: bool,
    allow_schema: bool,
) -> String {
    let schema = match schema(schema_json) {
        Ok(schema) => schema,
        Err(message) => return schema_failure(message),
    };
    let options = Options {
        allow_write,
        allow_call,
        allow_load,
        allow_schema,
        ..Options::default()
    };
    report(trailql::compile_with(src, schema.as_ref(), options), src)
}

/// Cypher to Trail.
#[wasm_bindgen]
pub fn cypher_to_trail(src: &str) -> String {
    report(trailql::to_trail(src), src)
}

/// Reformat Trail, one clause per line.
#[wasm_bindgen]
pub fn format_trail(src: &str) -> String {
    report(trailql::format(src), src)
}

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
