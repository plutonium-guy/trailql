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
    let mut query = parser::parse(src).map_err(|e| vec![e])?;
    carry_before_tail(&mut query.parts);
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

/// `sort`, `skip` and `limit` written straight after the matching clauses
/// (`find p ... sort p.born limit 1 return p.name`) apply to the rows so
/// far. Cypher only allows them after a projection, so a `keep *` is put
/// in front; the query then compiles like any other.
fn carry_before_tail(parts: &mut [ast::Part]) {
    use ast::{Clause, Projection};
    fn fix(clauses: &mut Vec<Clause>) {
        let mut out: Vec<Clause> = Vec::with_capacity(clauses.len());
        for mut clause in clauses.drain(..) {
            match &mut clause {
                Clause::Sub(sub) => carry_before_tail(&mut sub.parts),
                Clause::Foreach(each) => fix(&mut each.body),
                _ => {}
            }
            let is_tail = matches!(
                clause,
                Clause::Sort { .. } | Clause::Skip { .. } | Clause::Limit { .. }
            );
            let after_projection = matches!(
                out.last(),
                Some(
                    Clause::Keep(_)
                        | Clause::Return(_)
                        | Clause::Sort { .. }
                        | Clause::Skip { .. }
                        | Clause::Limit { .. }
                )
            );
            if is_tail && !after_projection && !out.is_empty() {
                out.push(Clause::Keep(Projection {
                    distinct: false,
                    star: true,
                    items: Vec::new(),
                    span: clause.span(),
                }));
            }
            out.push(clause);
        }
        *clauses = out;
    }
    for part in parts {
        fix(&mut part.clauses);
    }
}
