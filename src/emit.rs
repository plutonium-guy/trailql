//! Checked syntax tree to Cypher text, one Cypher line per Trail clause.

use crate::ast::*;
use crate::check::{Checked, Dialect};

/// Words Cypher treats specially. A Trail name that collides with one is
/// backtick-quoted on the way out.
const CYPHER_RESERVED: &[&str] = &[
    "all",
    "and",
    "as",
    "asc",
    "ascending",
    "by",
    "call",
    "case",
    "contains",
    "create",
    "delete",
    "desc",
    "descending",
    "detach",
    "distinct",
    "else",
    "end",
    "ends",
    "exists",
    "false",
    "in",
    "is",
    "limit",
    "match",
    "merge",
    "not",
    "null",
    "on",
    "optional",
    "or",
    "order",
    "remove",
    "return",
    "set",
    "skip",
    "starts",
    "then",
    "true",
    "union",
    "unwind",
    "when",
    "where",
    "with",
    "xor",
    "yield",
];

pub fn emit(query: &Query, checked: &Checked) -> String {
    let mut out = String::new();
    for (i, part) in query.parts.iter().enumerate() {
        if i > 0 {
            out.push_str(if part.union_all {
                "\nUNION ALL\n"
            } else {
                "\nUNION\n"
            });
        }
        out.push_str(&clauses(&part.clauses, checked).join("\n"));
    }
    out
}

/// A name no query can clash with, for the filler `WITH` below.
const FILLER: &str = "WITH 1 AS _trail";

fn clauses(list: &[Clause], checked: &Checked) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    // Consecutive `where` clauses, and the line they render into.
    let mut filters: Vec<&Expr> = Vec::new();
    // Cypher only takes WHERE straight after MATCH or WITH, and wants a WITH
    // between a write and the next read. Trail has neither rule: a bare
    // `WITH *` is slipped in where Cypher needs one.
    let mut where_ok = false;
    let mut after_write = false;

    for clause in list {
        let is_where = matches!(clause, Clause::Where { .. });
        if !is_where {
            filters.clear();
        }
        let reads = matches!(
            clause,
            Clause::Find(_)
                | Clause::Each { .. }
                | Clause::Call(_)
                | Clause::Repeat(_)
                | Clause::Group(_)
        ) || matches!(clause, Clause::Hop(h) if !h.chain);
        if (reads && after_write) || (is_where && !where_ok) {
            // `WITH *` is an error when there is nothing to carry.
            lines.push(if checked.has_scope(clause) {
                "WITH *".to_string()
            } else {
                FILLER.to_string()
            });
        }

        match clause {
            Clause::Find(f) => {
                let kw = if f.optional {
                    "OPTIONAL MATCH"
                } else {
                    "MATCH"
                };
                lines.push(format!(
                    "{kw} {}",
                    node(Some(&f.var), &f.labels, f.any_label, &f.props, checked)
                ));
            }
            // A further step of the pattern on the line above.
            Clause::Hop(h) if h.chain && !lines.is_empty() => {
                let line = lines.last_mut().expect("a chained join follows a join");
                line.push_str(&step(h, checked));
            }
            Clause::Hop(h) => lines.push(format!("{} {}", matching(h.optional), hop(h, checked))),
            Clause::Repeat(r) => {
                lines.push(format!("{} {}", matching(r.optional), repeat(r, checked)));
            }
            // Several patterns in one MATCH: matched whole, and no
            // relationship used twice among them.
            Clause::Group(g) => {
                let mut patterns: Vec<String> = Vec::new();
                let mut conds: Vec<&Expr> = Vec::new();
                for inner in &g.body {
                    match inner {
                        Clause::Find(f) => patterns.push(node(
                            Some(&f.var),
                            &f.labels,
                            f.any_label,
                            &f.props,
                            checked,
                        )),
                        Clause::Hop(h) if h.chain && !patterns.is_empty() => {
                            let last = patterns.last_mut().expect("a chained join follows a join");
                            last.push_str(&step(h, checked));
                        }
                        Clause::Hop(h) => patterns.push(hop(h, checked)),
                        Clause::Repeat(r) => patterns.push(repeat(r, checked)),
                        Clause::Where { expr: e, .. } => conds.push(e),
                        _ => {}
                    }
                }
                let mut line = format!("{} {}", matching(g.optional), patterns.join(", "));
                let tests: Vec<String> = match conds.as_slice() {
                    [only] => vec![expr(only, 0, checked)],
                    many => many
                        .iter()
                        .map(|c| expr(c, prec(BinOp::And), checked))
                        .collect(),
                };
                if !tests.is_empty() {
                    line.push_str(&format!(" WHERE {}", tests.join(" AND ")));
                }
                lines.push(line);
            }
            // Grouping is implied by the projection; `having` has become a
            // `where` on a step before the result by the time it gets here.
            Clause::GroupBy { .. } | Clause::Having { .. } => {}
            Clause::Where { expr: e, .. } => {
                // Cypher allows one WHERE per MATCH/WITH, so back-to-back
                // Trail `where` lines fold into a single AND.
                filters.push(e);
                let line = if let [only] = filters[..] {
                    lines.push(String::new());
                    expr(only, 0, checked)
                } else {
                    let parts: Vec<String> = filters
                        .iter()
                        .map(|f| expr(f, prec(BinOp::And), checked))
                        .collect();
                    parts.join(" AND ")
                };
                *lines.last_mut().expect("a WHERE line exists") = format!("WHERE {line}");
            }
            Clause::Keep(p) => lines.push(format!("WITH {}", projection(p, checked))),
            Clause::Return(p) => lines.push(format!("RETURN {}", projection(p, checked))),
            Clause::Sort { keys, .. } => {
                let keys: Vec<String> = keys
                    .iter()
                    .map(|k| {
                        let text = expr(&k.expr, 0, checked);
                        let key = if k.desc { format!("{text} DESC") } else { text };
                        // Sorting on "is it null" first places the nulls on
                        // every Cypher database, whatever its default.
                        let operand = expr(&k.expr, PREC_COMPARE + 1, checked);
                        match k.nulls_first {
                            Some(true) => format!("{operand} IS NOT NULL, {key}"),
                            Some(false) => format!("{operand} IS NULL, {key}"),
                            None => key,
                        }
                    })
                    .collect();
                lines.push(format!("ORDER BY {}", keys.join(", ")));
            }
            Clause::Skip { expr: e, .. } => lines.push(format!("SKIP {}", expr(e, 0, checked))),
            Clause::Limit { expr: e, .. } => lines.push(format!("LIMIT {}", expr(e, 0, checked))),
            Clause::Each { var, list, .. } => lines.push(format!(
                "UNWIND {} AS {}",
                expr(list, 0, checked),
                name(&var.name)
            )),
            Clause::Call(c) => {
                let args: Vec<String> = c.args.iter().map(|a| expr(a, 0, checked)).collect();
                let mut line = format!("CALL {}({})", c.name.name, args.join(", "));
                if !c.yields.is_empty() {
                    let fields: Vec<String> = c
                        .yields
                        .iter()
                        .map(|(field, alias)| match alias {
                            Some(alias) => {
                                format!("{} AS {}", name(&field.name), name(&alias.name))
                            }
                            None => name(&field.name),
                        })
                        .collect();
                    line.push_str(&format!(" YIELD {}", fields.join(", ")));
                }
                if c.yield_all {
                    line.push_str(" YIELD *");
                }
                lines.push(line);
            }
            Clause::Create(n) => lines.push(format!("CREATE {}", node_spec(n, checked))),
            // A further step of the pattern on the line above.
            Clause::Link(l) if l.chain && !lines.is_empty() => {
                let line = lines.last_mut().expect("a chained link follows a link");
                line.push_str(&link_step(l, checked));
            }
            Clause::Link(l) => lines.push(format!("CREATE {}", link(l, checked))),
            Clause::Merge(m) => {
                let target = match &m.target {
                    MergeTarget::Node(n) => node_spec(n, checked),
                    MergeTarget::Link(l) => {
                        let steps: String = m.rest.iter().map(|l| link_step(l, checked)).collect();
                        format!("{}{steps}", link(l, checked))
                    }
                };
                lines.push(format!("MERGE {target}"));
                if !m.on_create.is_empty() {
                    lines.push(format!(
                        "ON CREATE SET {}",
                        set_items(&m.on_create, checked)
                    ));
                }
                if !m.on_match.is_empty() {
                    lines.push(format!("ON MATCH SET {}", set_items(&m.on_match, checked)));
                }
            }
            Clause::Set { items, .. } => lines.push(format!("SET {}", set_items(items, checked))),
            Clause::Remove { items, .. } => {
                let items: Vec<String> = items
                    .iter()
                    .map(|item| match item {
                        RemoveItem::Prop { var, prop } => {
                            format!("{}.{}", name(&var.name), name(&prop.name))
                        }
                        RemoveItem::Labels { var, labels } => {
                            format!("{}{}", name(&var.name), label_text(labels))
                        }
                    })
                    .collect();
                lines.push(format!("REMOVE {}", items.join(", ")));
            }
            Clause::Sub(sub) => {
                // Each part starts by importing the outer variables it may use.
                let imports: Vec<String> = checked.imports(sub).iter().map(|v| name(v)).collect();
                lines.push("CALL {".to_string());
                for (i, part) in sub.parts.iter().enumerate() {
                    if i > 0 {
                        let joiner = if part.union_all {
                            "  UNION ALL"
                        } else {
                            "  UNION"
                        };
                        lines.push(joiner.to_string());
                    }
                    if !imports.is_empty() {
                        lines.push(format!("  WITH {}", imports.join(", ")));
                    }
                    for line in clauses(&part.clauses, checked) {
                        lines.push(format!("  {line}"));
                    }
                }
                lines.push(match sub.batch {
                    None => "}".to_string(),
                    Some(None) => "} IN TRANSACTIONS".to_string(),
                    Some(Some(n)) => format!("}} IN TRANSACTIONS OF {n} ROWS"),
                });
            }
            Clause::Foreach(f) => lines.push(format!(
                "FOREACH ({} IN {} | {})",
                name(&f.var.name),
                expr(&f.list, 0, checked),
                clauses(&f.body, checked).join(" ")
            )),
            // Memgraph: `LOAD CSV FROM "f" WITH HEADER DELIMITER ";" AS row`.
            Clause::Load(l) if checked.dialect == Dialect::Memgraph => {
                let mut line = format!(
                    "LOAD CSV FROM {} {} HEADER",
                    expr(&l.url, 0, checked),
                    if l.headers { "WITH" } else { "NO" }
                );
                if let Some(separator) = &l.separator {
                    line.push_str(&format!(" DELIMITER {}", string(separator)));
                }
                line.push_str(&format!(" AS {}", name(&l.var.name)));
                lines.push(line);
            }
            Clause::Load(l) => {
                let mut line = format!(
                    "LOAD CSV {}FROM {} AS {}",
                    if l.headers { "WITH HEADERS " } else { "" },
                    expr(&l.url, 0, checked),
                    name(&l.var.name)
                );
                if let Some(separator) = &l.separator {
                    line.push_str(&format!(" FIELDTERMINATOR {}", string(separator)));
                }
                lines.push(line);
            }
            Clause::Admin(a) => lines.push(admin(a)),
            Clause::Delete { detach, exprs, .. } => {
                let targets: Vec<String> = exprs.iter().map(|e| expr(e, 0, checked)).collect();
                let kw = if *detach { "DETACH DELETE" } else { "DELETE" };
                lines.push(format!("{kw} {}", targets.join(", ")));
            }
        }

        // A `sub` may write; Cypher wants the WITH after it either way.
        after_write = clause.is_write() || matches!(clause, Clause::Sub(_));
        where_ok = match clause {
            // A group that filters has used up its MATCH's one WHERE.
            // And a `where` after a `left join` filters the rows, as in
            // SQL: straight after OPTIONAL MATCH it would only narrow what
            // may match, and `where x is null` would keep every row.
            Clause::Group(g) => {
                !g.optional && !g.body.iter().any(|c| matches!(c, Clause::Where { .. }))
            }
            Clause::Find(f) => !f.optional,
            Clause::Hop(h) if h.chain => where_ok,
            Clause::Hop(h) => !h.optional,
            Clause::Repeat(r) => !r.optional,
            Clause::Where { .. } | Clause::Keep(_) => true,
            // The tail of a `select` still belongs to its WITH.
            Clause::Sort { .. }
            | Clause::Skip { .. }
            | Clause::Limit { .. }
            | Clause::GroupBy { .. } => where_ok,
            _ => false,
        };
    }
    lines
}

fn admin(a: &Admin) -> String {
    let named = |n: &Option<Ident>| {
        n.as_ref()
            .map_or(String::new(), |n| format!("{} ", name(&n.name)))
    };
    // `FOR (n:Label) ... n.a, n.b` or the relationship equivalent.
    let pattern = |t: &IndexTarget| -> (String, Vec<String>) {
        let var = if t.is_rel { "r" } else { "n" };
        let pattern = if t.is_rel {
            format!("()-[r:{}]-()", name(&t.name.name))
        } else {
            format!("(n:{})", name(&t.name.name))
        };
        let props = t
            .props
            .iter()
            .map(|p| format!("{var}.{}", name(&p.name)))
            .collect();
        (pattern, props)
    };
    match &a.kind {
        AdminKind::CreateIndex { name: n, target } => {
            let (pattern, props) = pattern(target);
            format!(
                "CREATE INDEX {}IF NOT EXISTS FOR {pattern} ON ({})",
                named(n),
                props.join(", ")
            )
        }
        AdminKind::CreateConstraint {
            name: n,
            target,
            kind,
        } => {
            let (pattern, props) = pattern(target);
            let subject = match props.as_slice() {
                [one] => one.clone(),
                many => format!("({})", many.join(", ")),
            };
            let rule = match (kind, target.is_rel) {
                (Constraint::Unique, _) => "IS UNIQUE",
                (Constraint::Required, _) => "IS NOT NULL",
                (Constraint::Key, false) => "IS NODE KEY",
                (Constraint::Key, true) => "IS RELATIONSHIP KEY",
            };
            format!(
                "CREATE CONSTRAINT {}IF NOT EXISTS FOR {pattern} REQUIRE {subject} {rule}",
                named(n)
            )
        }
        AdminKind::DropIndex(n) => format!("DROP INDEX {} IF EXISTS", name(&n.name)),
        AdminKind::DropConstraint(n) => format!("DROP CONSTRAINT {} IF EXISTS", name(&n.name)),
        AdminKind::ShowIndexes => "SHOW INDEXES".to_string(),
        AdminKind::ShowConstraints => "SHOW CONSTRAINTS".to_string(),
    }
}

fn matching(optional: bool) -> &'static str {
    if optional { "OPTIONAL MATCH" } else { "MATCH" }
}

/// The pattern of a join, with its path name: `p = (a)-[:R]->(b)`.
fn hop(h: &Hop, checked: &Checked) -> String {
    let pattern = format!(
        "{}{}",
        node(
            Some(&h.from),
            &h.from_labels,
            h.from_any_label,
            &h.from_props,
            checked
        ),
        step(h, checked)
    );
    // Memgraph writes the search into the relationship instead.
    let pattern = match (h.shortest, checked.dialect) {
        (Shortest::No, _) | (_, Dialect::Memgraph) => pattern,
        (Shortest::One, Dialect::Neo4j) => format!("shortestPath({pattern})"),
        (Shortest::All, Dialect::Neo4j) => format!("allShortestPaths({pattern})"),
    };
    match &h.path {
        Some(path) => format!("{} = {pattern}", name(&path.name)),
        None => pattern,
    }
}

/// `-[r:TYPE*1..3]->(target)`: one step of a pattern, after its start.
fn step(h: &Hop, checked: &Checked) -> String {
    let (left, right) = match checked.dir(h) {
        Dir::Out => ("-", "->"),
        Dir::In => ("<-", "-"),
        Dir::Any => ("-", "-"),
    };

    let mut rel = String::new();
    if let Some(var) = &h.rel_var {
        rel.push_str(&name(&var.name));
    }
    if !h.any_type() {
        let types: Vec<String> = h.types.iter().map(|t| name(&t.name)).collect();
        rel.push(':');
        rel.push_str(&types.join("|"));
    }
    // A shortest path with no stated length may be any length.
    let range = match (h.range, h.shortest) {
        (None, Shortest::One | Shortest::All) => Some(Range {
            min: None,
            max: None,
        }),
        (range, _) => range,
    };
    let memgraph = checked.dialect == Dialect::Memgraph && h.shortest != Shortest::No;
    if let (true, Some(range)) = (memgraph, range) {
        // `*BFS ..4` is one shortest path; `*ALLSHORTEST 4 (r, n | 1)`
        // weighs every step the same, which makes it every shortest path.
        rel.push_str(match h.shortest {
            Shortest::All => " *ALLSHORTEST",
            _ => " *BFS",
        });
        match (h.shortest, range.max) {
            (Shortest::All, Some(hi)) => rel.push_str(&format!(" {hi}")),
            (_, Some(hi)) => rel.push_str(&format!(" ..{hi}")),
            (_, None) => {}
        }
        if h.shortest == Shortest::All {
            rel.push_str(" (r, n | 1)");
        }
    } else if let Some(range) = range {
        rel.push('*');
        match (range.min, range.max) {
            (None, None) => {}
            (Some(lo), Some(hi)) if lo == hi => rel.push_str(&lo.to_string()),
            (lo, hi) => {
                if let Some(lo) = lo {
                    rel.push_str(&lo.to_string());
                }
                rel.push_str("..");
                if let Some(hi) = hi {
                    rel.push_str(&hi.to_string());
                }
            }
        }
    }
    format!(
        "{left}[{rel}]{right}{}",
        node(
            h.to.as_ref(),
            &h.to_labels,
            h.to_any_label,
            &h.to_props,
            checked
        )
    )
}

/// A quantified path pattern: `(a) ((x)-[:R]->(y) WHERE ...){1,3} (b)`.
fn repeat(r: &Repeat, checked: &Checked) -> String {
    let mut inner = String::new();
    for clause in &r.body {
        match clause {
            Clause::Hop(h) if h.chain => inner.push_str(&step(h, checked)),
            Clause::Hop(h) => {
                inner.push_str(&node(
                    Some(&h.from),
                    &h.from_labels,
                    h.from_any_label,
                    &h.from_props,
                    checked,
                ));
                inner.push_str(&step(h, checked));
            }
            Clause::Where { expr: e, .. } => {
                inner.push_str(&format!(" WHERE {}", expr(e, 0, checked)));
            }
            _ => {}
        }
    }
    let times = match (r.range.min, r.range.max) {
        (None, None) => "+".to_string(),
        (Some(lo), Some(hi)) if lo == hi => format!("{{{lo}}}"),
        (lo, hi) => format!(
            "{{{},{}}}",
            lo.map_or(String::new(), |n| n.to_string()),
            hi.map_or(String::new(), |n| n.to_string())
        ),
    };
    let pattern = format!(
        "{} ({inner}){times} {}",
        node_spec(&r.from, checked),
        node_spec(&r.to, checked)
    );
    match &r.path {
        Some(path) => format!("{} = {pattern}", name(&path.name)),
        None => pattern,
    }
}

fn label_text(labels: &[Ident]) -> String {
    labels
        .iter()
        .map(|l| format!(":{}", name(&l.name)))
        .collect()
}

fn map(props: &[(Ident, Expr)], checked: &Checked) -> String {
    let entries: Vec<String> = props
        .iter()
        .map(|(key, value)| format!("{}: {}", name(&key.name), expr(value, 0, checked)))
        .collect();
    format!("{{{}}}", entries.join(", "))
}

fn node(
    var: Option<&Ident>,
    labels: &[Ident],
    any_label: bool,
    props: &[(Ident, Expr)],
    checked: &Checked,
) -> String {
    let mut out = String::from("(");
    // `_` continues a chain from a node that has no name.
    if let Some(var) = var.filter(|v| v.name != "_") {
        out.push_str(&name(&var.name));
    }
    if any_label {
        let names: Vec<String> = labels.iter().map(|l| name(&l.name)).collect();
        out.push_str(&format!(":{}", names.join("|")));
    } else {
        out.push_str(&label_text(labels));
    }
    if !props.is_empty() {
        if out.len() > 1 {
            out.push(' ');
        }
        out.push_str(&map(props, checked));
    }
    out.push(')');
    out
}

fn node_spec(n: &NodeSpec, checked: &Checked) -> String {
    node(n.var.as_ref(), &n.labels, false, &n.props, checked)
}

fn link(l: &Link, checked: &Checked) -> String {
    format!("{}{}", node_spec(&l.from, checked), link_step(l, checked))
}

/// `-[r:TYPE {..}]->(to)`: one step of a link, after its start.
fn link_step(l: &Link, checked: &Checked) -> String {
    let mut rel = String::new();
    if let Some(var) = &l.rel_var {
        rel.push_str(&name(&var.name));
    }
    rel.push(':');
    rel.push_str(&name(&l.ty.name));
    if !l.props.is_empty() {
        rel.push(' ');
        rel.push_str(&map(&l.props, checked));
    }
    let (left, right) = if l.reversed { ("<-", "-") } else { ("-", "->") };
    format!("{left}[{rel}]{right}{}", node_spec(&l.to, checked))
}

fn set_items(items: &[SetItem], checked: &Checked) -> String {
    let items: Vec<String> = items
        .iter()
        .map(|item| match item {
            SetItem::Prop { var, prop, value } => format!(
                "{}.{} = {}",
                name(&var.name),
                name(&prop.name),
                expr(value, 0, checked)
            ),
            SetItem::Update { var, value } => {
                format!("{} += {}", name(&var.name), expr(value, 0, checked))
            }
            SetItem::Replace { var, value } => {
                format!("{} = {}", name(&var.name), expr(value, 0, checked))
            }
            SetItem::Labels { var, labels } => {
                format!("{}{}", name(&var.name), label_text(labels))
            }
        })
        .collect();
    items.join(", ")
}

fn projection(p: &Projection, checked: &Checked) -> String {
    let mut items: Vec<String> = Vec::new();
    if p.star {
        items.push("*".to_string());
    }
    items.extend(p.items.iter().map(|item| {
        let text = expr(&item.expr, 0, checked);
        match &item.alias {
            Some(alias) => format!("{text} AS {}", name(&alias.name)),
            None => text,
        }
    }));
    let distinct = if p.distinct { "DISTINCT " } else { "" };
    format!("{distinct}{}", items.join(", "))
}

fn name(raw: &str) -> String {
    let mut chars = raw.chars();
    let plain = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !CYPHER_RESERVED.contains(&raw.to_lowercase().as_str());
    if plain {
        raw.to_string()
    } else {
        format!("`{}`", raw.replace('`', "``"))
    }
}

fn string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

const PREC_NOT: u8 = 4;
const PREC_COMPARE: u8 = 5;
const PREC_NEG: u8 = 9;
const PREC_ATOM: u8 = 10;

fn prec(op: BinOp) -> u8 {
    match op {
        BinOp::Or => 1,
        BinOp::Xor => 2,
        BinOp::And => 3,
        BinOp::Eq
        | BinOp::Ne
        | BinOp::Lt
        | BinOp::Le
        | BinOp::Gt
        | BinOp::Ge
        | BinOp::In
        | BinOp::Contains
        | BinOp::StartsWith
        | BinOp::EndsWith
        | BinOp::Matches => PREC_COMPARE,
        BinOp::Add | BinOp::Sub => 6,
        BinOp::Mul | BinOp::Div | BinOp::Mod => 7,
        BinOp::Pow => 8,
    }
}

fn symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "OR",
        BinOp::Xor => "XOR",
        BinOp::And => "AND",
        BinOp::Eq => "=",
        BinOp::Ne => "<>",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::In => "IN",
        BinOp::Contains => "CONTAINS",
        BinOp::StartsWith => "STARTS WITH",
        BinOp::EndsWith => "ENDS WITH",
        BinOp::Matches => "=~",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "^",
    }
}

/// The column name Cypher gives an unnamed expression: its own text.
pub(crate) fn column_text(e: &Expr, checked: &Checked) -> String {
    expr(e, 0, checked)
}

/// Render `e`, wrapping it in parentheses when it binds looser than `min`.
fn expr(e: &Expr, min: u8, checked: &Checked) -> String {
    let sub = |e: &Expr, min: u8| expr(e, min, checked);
    let (text, own) = match &e.kind {
        ExprKind::Int(n) | ExprKind::Float(n) => (n.clone(), PREC_ATOM),
        ExprKind::Str(s) => (string(s), PREC_ATOM),
        ExprKind::Bool(true) => ("true".to_string(), PREC_ATOM),
        ExprKind::Bool(false) => ("false".to_string(), PREC_ATOM),
        ExprKind::Null => ("null".to_string(), PREC_ATOM),
        ExprKind::Param(p) => (format!("${p}"), PREC_ATOM),
        ExprKind::Var(v) => (name(v), PREC_ATOM),
        ExprKind::Prop(base, prop) => (
            format!("{}.{}", sub(base, PREC_ATOM), name(&prop.name)),
            PREC_ATOM,
        ),
        ExprKind::Call {
            name: func,
            distinct,
            star,
            args,
        } => {
            let inner = if *star {
                "*".to_string()
            } else {
                let args: Vec<String> = args.iter().map(|a| sub(a, 0)).collect();
                let distinct = if *distinct { "DISTINCT " } else { "" };
                format!("{distinct}{}", args.join(", "))
            };
            (format!("{}({inner})", func.name), PREC_ATOM)
        }
        ExprKind::List(items) => {
            let items: Vec<String> = items.iter().map(|i| sub(i, 0)).collect();
            (format!("[{}]", items.join(", ")), PREC_ATOM)
        }
        ExprKind::Map(props) => (map(props, checked), PREC_ATOM),
        ExprKind::Index(base, index) => (
            format!("{}[{}]", sub(base, PREC_ATOM), sub(index, 0)),
            PREC_ATOM,
        ),
        ExprKind::Slice(base, lo, hi) => {
            let bound = |b: &Option<Box<Expr>>| b.as_ref().map_or(String::new(), |b| sub(b, 0));
            (
                format!("{}[{}..{}]", sub(base, PREC_ATOM), bound(lo), bound(hi)),
                PREC_ATOM,
            )
        }
        ExprKind::Unary(UnOp::Not, inner) => (format!("NOT {}", sub(inner, PREC_NOT)), PREC_NOT),
        ExprKind::Unary(UnOp::Neg, inner) => (format!("-{}", sub(inner, PREC_NEG)), PREC_NEG),
        ExprKind::Binary(op, lhs, rhs) => {
            let own = prec(*op);
            // Comparisons do not chain, so both sides must bind tighter.
            let left = if own == PREC_COMPARE { own + 1 } else { own };
            (
                format!("{} {} {}", sub(lhs, left), symbol(*op), sub(rhs, own + 1)),
                own,
            )
        }
        ExprKind::IsNull {
            expr: inner,
            negated,
        } => {
            let test = if *negated { "IS NOT NULL" } else { "IS NULL" };
            (
                format!("{} {test}", sub(inner, PREC_COMPARE + 1)),
                PREC_COMPARE,
            )
        }
        ExprKind::HasLabel {
            expr: inner,
            labels,
            negated,
        } => {
            let test = if checked.dialect == Dialect::Memgraph && checked.is_rel_test(e) {
                // Memgraph has no `r:TYPE` test.
                format!("type({}) = {}", sub(inner, 0), string(&labels[0].name))
            } else {
                format!("{}{}", sub(inner, PREC_ATOM), label_text(labels))
            };
            if *negated {
                (format!("NOT {test}"), PREC_NOT)
            } else {
                (test, PREC_COMPARE)
            }
        }
        ExprKind::Case {
            subject,
            arms,
            default,
        } => {
            let mut text = String::from("CASE");
            if let Some(subject) = subject {
                text.push_str(&format!(" {}", sub(subject, 0)));
            }
            for (when, then) in arms {
                text.push_str(&format!(" WHEN {} THEN {}", sub(when, 0), sub(then, 0)));
            }
            if let Some(default) = default {
                text.push_str(&format!(" ELSE {}", sub(default, 0)));
            }
            text.push_str(" END");
            (text, PREC_ATOM)
        }
        ExprKind::ListComp {
            var,
            list,
            pred,
            value,
        } => {
            let mut text = format!("[{} IN {}", name(&var.name), sub(list, 0));
            if let Some(pred) = pred {
                text.push_str(&format!(" WHERE {}", sub(pred, 0)));
            }
            if let Some(value) = value {
                text.push_str(&format!(" | {}", sub(value, 0)));
            }
            text.push(']');
            (text, PREC_ATOM)
        }
        ExprKind::Quantifier {
            kind,
            var,
            list,
            pred,
        } => (
            format!(
                "{kind}({} IN {} WHERE {})",
                name(&var.name),
                sub(list, 0),
                sub(pred, 0)
            ),
            PREC_ATOM,
        ),
        ExprKind::Subquery {
            kind,
            clauses: inner,
        } => {
            let kw = match kind {
                SubqueryKind::Exists => "EXISTS",
                SubqueryKind::Count => "COUNT",
                SubqueryKind::Collect => "COLLECT",
            };
            (
                format!("{kw} {{ {} }}", clauses(inner, checked).join(" ")),
                PREC_ATOM,
            )
        }
        ExprKind::MapProjection { var, items } => {
            let items: Vec<String> = items
                .iter()
                .map(|item| match item {
                    ProjectionItem::Prop(prop) => format!(".{}", name(&prop.name)),
                    ProjectionItem::All => ".*".to_string(),
                    ProjectionItem::Pair(key, value) => {
                        format!("{}: {}", name(&key.name), sub(value, 0))
                    }
                    ProjectionItem::Var(v) => name(&v.name),
                })
                .collect();
            (
                format!("{} {{{}}}", name(&var.name), items.join(", ")),
                PREC_ATOM,
            )
        }
        ExprKind::Reduce {
            acc,
            init,
            var,
            list,
            body,
        } => (
            format!(
                "reduce({} = {}, {} IN {} | {})",
                name(&acc.name),
                sub(init, 0),
                name(&var.name),
                sub(list, 0),
                sub(body, 0)
            ),
            PREC_ATOM,
        ),
    };
    if own < min { format!("({text})") } else { text }
}
