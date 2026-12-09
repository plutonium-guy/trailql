//! Trail: a small, line-oriented graph query language that compiles to
//! Cypher. See `docs/language.md` for the language itself.

pub mod ast;
pub mod check;
pub mod cypher;
pub mod diag;
pub mod emit;
pub mod lexer;
pub mod parser;
pub mod print;
pub mod prompt;
pub mod schema;

pub use check::Options;
pub use diag::Diagnostic;
pub use schema::Schema;

/// Compile a read-only Trail query to Cypher. With a schema, names and hop
/// directions are validated against it and omitted directions are inferred.
pub fn compile(src: &str, schema: Option<&Schema>) -> Result<String, Vec<Diagnostic>> {
    compile_with(src, schema, Options::default())
}

/// Like [`compile`], with write clauses and procedure calls permitted as
/// `options` says.
pub fn compile_with(
    src: &str,
    schema: Option<&Schema>,
    options: Options,
) -> Result<String, Vec<Diagnostic>> {
    let query = parser::parse(src).map_err(|e| vec![e])?;
    let checked = check::check(&query, schema, options)?;
    Ok(emit::emit(&query, &checked))
}

/// Convert a Cypher query to Trail. Hop directions are always written out,
/// so the result needs no schema. A query whose meaning Trail cannot keep
/// exactly is refused (`E301`) rather than converted loosely.
pub fn to_trail(cypher: &str) -> Result<String, Vec<Diagnostic>> {
    let query = cypher::parse_cypher(cypher).map_err(|e| vec![e])?;
    let trail = print::print(&query);
    // The result must itself be valid Trail; anything else is a bug here.
    match parser::parse(&trail) {
        Ok(_) => Ok(trail),
        Err(e) => Err(vec![Diagnostic::new(
            "E302",
            diag::Span::new(0, 0),
            format!(
                "internal error: the converted query is not valid Trail ({}): {trail}",
                e.message
            ),
        )]),
    }
}

/// Reformat Trail source: one clause per line, standard spacing.
pub fn format(src: &str) -> Result<String, Vec<Diagnostic>> {
    parser::parse(src)
        .map(|q| print::print(&q))
        .map_err(|e| vec![e])
}
