//! Trail: a small, line-oriented graph query language that compiles to
//! Cypher. See `docs/language.md` for the language itself.

pub mod ast;
pub mod check;
pub mod cypher;
pub mod diag;
pub mod emit;
pub mod introspect;
pub mod lexer;
pub mod parser;
pub mod print;
pub mod prompt;
pub mod schema;

pub use check::{Dialect, Options};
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
    bare_columns(&mut query.parts);
    name_step_columns(&mut query.parts);
    lower_having(&mut query.parts);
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

/// `having` filters the result of the final `select`. Cypher has no such
/// clause, so the select becomes a step that names every column, the
/// filter follows it, and a second step returns the columns in order.
fn lower_having(parts: &mut [ast::Part]) {
    use ast::{Clause, Expr, ExprKind, Ident, Item, Projection};

    fn fix(clauses: &mut Vec<Clause>) {
        for clause in clauses.iter_mut() {
            if let Clause::Sub(sub) = clause {
                lower_having(&mut sub.parts);
            }
        }
        let Some(first) = clauses
            .iter()
            .position(|c| matches!(c, Clause::Having { .. }))
        else {
            return;
        };
        let Some(at) = clauses[..first]
            .iter()
            .rposition(|c| matches!(c, Clause::Return(_)))
        else {
            return;
        };
        let Clause::Return(mut p) = clauses[at].clone() else {
            return;
        };

        // Every column gets a name the next step can refer to.
        let mut columns: Vec<(String, Ident)> = Vec::new();
        for item in &mut p.items {
            let text = print::expr_text(&item.expr);
            let name = match (&item.alias, &item.expr.kind) {
                (Some(alias), _) => alias.clone(),
                (None, ExprKind::Var(v)) => Ident {
                    name: v.clone(),
                    span: item.expr.span,
                },
                (None, kind) => {
                    let name = match kind {
                        ExprKind::MapProjection { var, .. } => var.name.clone(),
                        _ => text.clone(),
                    };
                    let alias = Ident {
                        name,
                        span: item.expr.span,
                    };
                    item.alias = Some(alias.clone());
                    alias
                }
            };
            columns.push((text, name));
        }
        let result = Projection {
            distinct: false,
            star: p.star,
            items: columns
                .iter()
                .map(|(_, name)| Item {
                    expr: Expr::var(&name.name, name.span),
                    alias: None,
                })
                .collect(),
            span: p.span,
        };

        // Inside `having`, a selected value is referred to by its column;
        // an aggregate that is not selected is computed alongside.
        let mut hidden = 0;
        let mut last = at;
        for (i, clause) in clauses.iter_mut().enumerate().skip(at + 1) {
            match clause {
                Clause::Having { expr, span } => {
                    expr.walk_mut(&mut |e| {
                        let text = print::expr_text(e);
                        let column = columns
                            .iter()
                            .find(|(t, name)| *t == text || name.name == text);
                        if let Some((_, name)) = column {
                            *e = Expr::var(&name.name, e.span);
                            return false;
                        }
                        let aggregate = matches!(&e.kind, ExprKind::Call { name, .. }
                            if check::AGGREGATES.contains(&name.name.to_lowercase().as_str()));
                        if aggregate {
                            hidden += 1;
                            let name = Ident {
                                name: format!("_having{hidden}"),
                                span: e.span,
                            };
                            p.items.push(Item {
                                expr: e.clone(),
                                alias: Some(name.clone()),
                            });
                            *e = Expr::var(&name.name, e.span);
                            return false;
                        }
                        true
                    });
                    *clause = Clause::Where {
                        expr: expr.clone(),
                        span: *span,
                    };
                    last = i;
                }
                Clause::GroupBy { .. } => last = i,
                // Sorting on a selected value means sorting on its column.
                Clause::Sort { keys, .. } => {
                    for key in keys {
                        let text = print::expr_text(&key.expr);
                        if let Some((_, name)) = columns.iter().find(|(t, _)| *t == text) {
                            key.expr = Expr::var(&name.name, key.expr.span);
                        }
                    }
                }
                _ => {}
            }
        }
        clauses[at] = Clause::Keep(p);
        clauses.insert(last + 1, Clause::Return(result));
    }
    for part in parts {
        fix(&mut part.clauses);
    }
}

/// A step may select a value without naming it: `select c.name, count(o) as n`.
/// The column is then called what was written, and writing the same thing
/// again further down refers to it, as a SQL reader expects:
///
///   select c.name, count(o) as n
///   where n > 1
///   select c.name, n
fn name_step_columns(parts: &mut [ast::Part]) {
    use ast::{Clause, Expr, ExprKind, Ident};

    fn fix(clauses: &mut [Clause]) {
        // What was written, and the column that now holds it.
        let mut columns: Vec<(String, String)> = Vec::new();
        for clause in clauses.iter_mut() {
            match clause {
                Clause::Sub(sub) => name_step_columns(&mut sub.parts),
                // `group by` restates the select in the select's own words.
                Clause::GroupBy { .. } => continue,
                _ => {}
            }
            if !columns.is_empty() {
                for expr in clause.exprs_mut() {
                    expr.walk_mut(&mut |e| {
                        if matches!(e.kind, ExprKind::Var(_)) {
                            return false;
                        }
                        let text = print::expr_text(e);
                        match columns.iter().find(|(written, _)| *written == text) {
                            Some((_, column)) => {
                                *e = Expr::var(column, e.span);
                                false
                            }
                            None => true,
                        }
                    });
                }
            }
            let Clause::Keep(p) = clause else {
                continue;
            };
            // Only what this step selects exists after it.
            let before = std::mem::take(&mut columns);
            for item in &mut p.items {
                match (&item.alias, &item.expr.kind) {
                    (None, ExprKind::Var(name)) => {
                        columns.extend(before.iter().filter(|(_, c)| c == name).cloned());
                    }
                    (None, ExprKind::MapProjection { .. }) | (Some(_), _) => {}
                    (None, _) => {
                        let text = print::expr_text(&item.expr);
                        item.alias = Some(Ident {
                            name: text.clone(),
                            span: item.expr.span,
                        });
                        columns.push((text.clone(), text));
                    }
                }
            }
            if p.star {
                columns.extend(before);
            }
        }
    }
    for part in parts {
        fix(&mut part.clauses);
    }
}

/// `select i.ref, i.minutes order by minutes`: in SQL a column may be named
/// without its table. After a `select`, a bare name that is not a variable
/// and is the property of exactly one selected value means that value.
fn bare_columns(parts: &mut [ast::Part]) {
    use ast::{Clause, Expr, ExprKind, MergeTarget};
    use std::collections::HashSet;

    fn fix(clauses: &mut [Clause]) {
        let mut names: HashSet<String> = HashSet::new();
        let mut selected: Vec<(String, Expr)> = Vec::new();
        for clause in clauses.iter_mut() {
            match clause {
                Clause::Sub(sub) => {
                    bare_columns(&mut sub.parts);
                    // What it returns is not tracked: leave bare names alone.
                    selected.clear();
                }
                Clause::Find(f) => drop(names.insert(f.var.name.clone())),
                Clause::Hop(h) => {
                    names.insert(h.from.name.clone());
                    names.extend(h.to.iter().map(|v| v.name.clone()));
                    names.extend(h.rel_var.iter().map(|v| v.name.clone()));
                    names.extend(h.path.iter().map(|v| v.name.clone()));
                }
                Clause::Each { var, .. } => drop(names.insert(var.name.clone())),
                Clause::Call(c) => {
                    names.extend(
                        c.yields
                            .iter()
                            .map(|(f, a)| a.as_ref().unwrap_or(f).name.clone()),
                    );
                }
                Clause::Create(n) => names.extend(n.var.iter().map(|v| v.name.clone())),
                Clause::Merge(m) => {
                    if let MergeTarget::Node(n) = &m.target {
                        names.extend(n.var.iter().map(|v| v.name.clone()));
                    }
                    selected.clear();
                }
                Clause::Keep(p) | Clause::Return(p) => {
                    selected.clear();
                    for item in &p.items {
                        match (&item.alias, &item.expr.kind) {
                            (Some(alias), _) => drop(names.insert(alias.name.clone())),
                            (None, ExprKind::Prop(_, prop)) => {
                                selected.push((prop.name.clone(), item.expr.clone()));
                            }
                            _ => {}
                        }
                    }
                    continue;
                }
                Clause::Sort { .. } | Clause::Having { .. } => {
                    for expr in clause.exprs_mut() {
                        expr.walk_mut(&mut |e| {
                            let ExprKind::Var(name) = &e.kind else {
                                return true;
                            };
                            let mut hits = selected.iter().filter(|(prop, _)| prop == name);
                            if let (false, Some((_, value)), None) =
                                (names.contains(name), hits.next(), hits.next())
                            {
                                *e = Expr {
                                    kind: value.kind.clone(),
                                    span: e.span,
                                };
                            }
                            false
                        });
                    }
                    continue;
                }
                Clause::GroupBy { .. } | Clause::Skip { .. } | Clause::Limit { .. } => continue,
                // Anything else that may bind a name ends the select's reach.
                _ => {}
            }
            if !matches!(clause, Clause::Where { .. }) {
                selected.clear();
            }
        }
    }
    for part in parts {
        fix(&mut part.clauses);
    }
}
