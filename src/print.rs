//! Syntax tree back to Trail text, one clause per line. Used to format
//! Trail and to write out queries converted from Cypher.

use crate::ast::*;
use crate::lexer::KEYWORDS;

pub fn print(query: &Query) -> String {
    parts(&query.parts, 0).join("\n")
}

fn parts(list: &[Part], depth: usize) -> Vec<String> {
    let pad = "  ".repeat(depth);
    let mut lines = Vec::new();
    for (i, part) in list.iter().enumerate() {
        if i > 0 {
            let joiner = if part.union_all { "union all" } else { "union" };
            lines.push(format!("{pad}{joiner}"));
        }
        lines.extend(clauses(&part.clauses, depth));
    }
    lines
}

fn clauses(list: &[Clause], depth: usize) -> Vec<String> {
    let pad = "  ".repeat(depth);
    let mut lines: Vec<String> = Vec::new();
    for c in list {
        match c {
            // A further step of the `join` on the line above.
            Clause::Hop(h) if h.chain && !lines.is_empty() => {
                let line = lines.last_mut().expect("a chained join follows a join");
                // The path's name closes the whole chain.
                let path = line.rfind(" path ").map(|at| line.split_off(at));
                line.push_str(&step(h));
                line.push_str(&path.unwrap_or_default());
            }
            Clause::Repeat(r) => {
                lines.push(format!(
                    "{pad}{}repeat {} to {} {} (",
                    if r.optional { "left " } else { "" },
                    node_spec(&r.from),
                    node_spec(&r.to),
                    range(r.range)
                ));
                lines.extend(clauses(&r.body, depth + 1));
                lines.push(match &r.path {
                    Some(path) => format!("{pad}) path {}", name(&path.name)),
                    None => format!("{pad})"),
                });
            }
            Clause::Group(g) => {
                lines.push(format!(
                    "{pad}{}join (",
                    if g.optional { "left " } else { "" }
                ));
                lines.extend(clauses(&g.body, depth + 1));
                lines.push(format!("{pad})"));
            }
            // A further step of the `link` on the line above.
            Clause::Link(l) if l.chain && !lines.is_empty() => {
                let line = lines.last_mut().expect("a chained link follows a link");
                line.push_str(&link_step(l));
            }
            // Says nothing the `select` above it does not.
            Clause::GroupBy { .. } => {}
            Clause::Sub(sub) => {
                lines.push(format!("{pad}sub ("));
                lines.extend(parts(&sub.parts, depth + 1));
                lines.push(match sub.batch {
                    None => format!("{pad})"),
                    Some(None) => format!("{pad}) batch"),
                    Some(Some(n)) => format!("{pad}) batch {n}"),
                });
            }
            Clause::Foreach(f) => {
                lines.push(format!(
                    "{pad}foreach {} in {} do (",
                    name(&f.var.name),
                    expr(&f.list, 0)
                ));
                lines.extend(clauses(&f.body, depth + 1));
                lines.push(format!("{pad})"));
            }
            Clause::Merge(m) => {
                let target = match &m.target {
                    MergeTarget::Node(n) => node_spec(n),
                    MergeTarget::Link(l) => {
                        let steps: String = m.rest.iter().map(link_step).collect();
                        format!("link {}{steps}", link(l))
                    }
                };
                lines.push(format!("{pad}merge {target}"));
                if !m.on_create.is_empty() {
                    lines.push(format!("{pad}  on create set {}", set_items(&m.on_create)));
                }
                if !m.on_match.is_empty() {
                    lines.push(format!("{pad}  on match set {}", set_items(&m.on_match)));
                }
            }
            other => lines.push(format!("{pad}{}", clause(other))),
        }
    }
    lines
}

/// A clause that fits on one line.
fn clause(c: &Clause) -> String {
    match c {
        Clause::Find(f) => format!(
            "{} {}{}",
            if f.optional { "left join" } else { "from" },
            name(&f.var.name),
            with_props(labels_of(&f.labels, f.any_label), &f.props)
        ),
        Clause::Hop(h) => hop(h),
        Clause::Where { expr: e, .. } => format!("where {}", expr(e, 0)),
        Clause::Keep(p) | Clause::Return(p) => format!("select {}", projection(p)),
        Clause::Having { expr: e, .. } => format!("having {}", expr(e, 0)),
        Clause::GroupBy { exprs, .. } => {
            let keys: Vec<String> = exprs.iter().map(|e| expr(e, 0)).collect();
            format!("group by {}", keys.join(", "))
        }
        Clause::Sort { keys, .. } => {
            let keys: Vec<String> = keys
                .iter()
                .map(|k| {
                    let mut text = expr(&k.expr, 0);
                    if k.desc {
                        text.push_str(" desc");
                    }
                    match k.nulls_first {
                        Some(true) => text.push_str(" nulls first"),
                        Some(false) => text.push_str(" nulls last"),
                        None => {}
                    }
                    text
                })
                .collect();
            format!("order by {}", keys.join(", "))
        }
        Clause::Skip { expr: e, .. } => format!("offset {}", expr(e, 0)),
        Clause::Limit { expr: e, .. } => format!("limit {}", expr(e, 0)),
        Clause::Each { var, list, .. } => {
            format!("each {} in {}", name(&var.name), expr(list, 0))
        }
        Clause::Call(c) => {
            let args: Vec<String> = c.args.iter().map(|a| expr(a, 0)).collect();
            let mut text = format!("call {}({})", c.name.name, args.join(", "));
            if !c.yields.is_empty() {
                let fields: Vec<String> = c
                    .yields
                    .iter()
                    .map(|(field, alias)| match alias {
                        Some(alias) => format!("{} as {}", name(&field.name), name(&alias.name)),
                        None => name(&field.name),
                    })
                    .collect();
                text.push_str(&format!(" yield {}", fields.join(", ")));
            }
            if c.yield_all {
                text.push_str(" yield *");
            }
            text
        }
        Clause::Create(n) => format!("create {}", node_spec(n)),
        Clause::Link(l) => format!("link {}", link(l)),
        Clause::Set { items, .. } => format!("set {}", set_items(items)),
        Clause::Remove { items, .. } => {
            let items: Vec<String> = items
                .iter()
                .map(|item| match item {
                    RemoveItem::Prop { var, prop } => {
                        format!("{}.{}", name(&var.name), prop_name(&prop.name))
                    }
                    RemoveItem::Labels { var, labels: l } => {
                        format!("{}{}", name(&var.name), labels(l))
                    }
                })
                .collect();
            format!("remove {}", items.join(", "))
        }
        Clause::Delete { detach, exprs, .. } => {
            let targets: Vec<String> = exprs.iter().map(|e| expr(e, 0)).collect();
            format!(
                "{}delete {}",
                if *detach { "detach " } else { "" },
                targets.join(", ")
            )
        }
        Clause::Load(l) => {
            let mut text = format!("load csv {} as {}", expr(&l.url, 0), name(&l.var.name));
            if !l.headers {
                text.push_str(" without headers");
            }
            if let Some(separator) = &l.separator {
                text.push_str(&format!(" separator {}", string(separator)));
            }
            text
        }
        Clause::Admin(a) => admin(a),
        // Multi-line clauses are laid out by `clauses`; inline (inside an
        // expression) they are flattened onto one line.
        Clause::Sub(_)
        | Clause::Foreach(_)
        | Clause::Merge(_)
        | Clause::Repeat(_)
        | Clause::Group(_) => {
            let lines = clauses(std::slice::from_ref(c), 0);
            let flat: Vec<&str> = lines.iter().map(|l| l.trim()).collect();
            flat.join(" ")
        }
    }
}

fn admin(a: &Admin) -> String {
    let target = |t: &IndexTarget| {
        let props: Vec<String> = t.props.iter().map(|p| prop_name(&p.name)).collect();
        format!(
            "on {}{} ({})",
            if t.is_rel { "link " } else { "" },
            name(&t.name.name),
            props.join(", ")
        )
    };
    let named = |n: &Option<Ident>| {
        n.as_ref()
            .map_or(String::new(), |n| format!("{} ", name(&n.name)))
    };
    match &a.kind {
        AdminKind::CreateIndex { name: n, target: t } => {
            format!("create index {}{}", named(n), target(t))
        }
        AdminKind::CreateConstraint {
            name: n,
            target: t,
            kind,
        } => {
            let rule = match kind {
                Constraint::Unique => "unique",
                Constraint::Required => "required",
                Constraint::Key => "key",
            };
            format!("create constraint {}{} {rule}", named(n), target(t))
        }
        AdminKind::DropIndex(n) => format!("drop index {}", name(&n.name)),
        AdminKind::DropConstraint(n) => format!("drop constraint {}", name(&n.name)),
        AdminKind::ShowIndexes => "show indexes".to_string(),
        AdminKind::ShowConstraints => "show constraints".to_string(),
    }
}

/// Clauses on one line, for hints that show the fix.
pub fn clauses_text(list: &[Clause]) -> String {
    clauses(list, 0)
        .iter()
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

/// One `join` as it would be written, for hints that show the fix.
pub fn hop_text(h: &Hop) -> String {
    hop(h)
}

fn hop(h: &Hop) -> String {
    let mut out = String::new();
    if h.optional {
        out.push_str("left ");
    }
    match h.shortest {
        Shortest::No => {}
        Shortest::One => out.push_str("shortest "),
        Shortest::All => out.push_str("all shortest "),
    }
    if let Some((from_role, to_role)) = &h.roles {
        let end = |role: &Ident, var: &str, labels: String, props: &[(Ident, Expr)]| {
            format!("{}={var}{}", name(&role.name), with_props(labels, props))
        };
        out.push_str(&format!(
            "join {}{}({}, {})",
            name(&h.types[0].name),
            h.range.map_or(String::new(), range),
            end(
                from_role,
                &if h.from.name == "_" {
                    "_".to_string()
                } else {
                    name(&h.from.name)
                },
                labels_of(&h.from_labels, h.from_any_label),
                &h.from_props
            ),
            end(
                to_role,
                &h.to.as_ref().map_or("_".to_string(), |t| name(&t.name)),
                labels_of(&h.to_labels, h.to_any_label),
                &h.to_props
            ),
        ));
        if let Some(var) = &h.rel_var {
            out.push_str(&format!(" as {}", name(&var.name)));
        }
        if let Some(path) = &h.path {
            out.push_str(&format!(" path {}", name(&path.name)));
        }
        return out;
    }
    out.push_str(&format!(
        "join {}{}",
        name(&h.from.name),
        with_props(labels_of(&h.from_labels, h.from_any_label), &h.from_props)
    ));
    out.push_str(&step(h));
    if let Some(path) = &h.path {
        out.push_str(&format!(" path {}", name(&path.name)));
    }
    out
}

/// ` [dir] REL[*range] target [as r]`: one step of a join, after its start.
fn step(h: &Hop) -> String {
    let mut out = String::from(" ");
    match h.dir {
        Some(Dir::Out) => out.push_str("out "),
        Some(Dir::In) => out.push_str("in "),
        Some(Dir::Any) => out.push_str("any "),
        None => {}
    }
    if h.any_type() {
        out.push('_');
    } else {
        let types: Vec<String> = h.types.iter().map(|t| name(&t.name)).collect();
        out.push_str(&types.join("|"));
    }
    if let Some(r) = h.range {
        out.push_str(&range(r));
    }
    match &h.to {
        Some(to) => out.push_str(&format!(" {}", name(&to.name))),
        None => out.push_str(" _"),
    }
    out.push_str(&with_props(
        labels_of(&h.to_labels, h.to_any_label),
        &h.to_props,
    ));
    if let Some(var) = &h.rel_var {
        out.push_str(&format!(" as {}", name(&var.name)));
    }
    out
}

fn range(range: Range) -> String {
    let mut out = String::from("*");
    match (range.min, range.max) {
        (None, None) => {}
        (Some(lo), Some(hi)) if lo == hi => out.push_str(&lo.to_string()),
        (lo, hi) => {
            if let Some(lo) = lo {
                out.push_str(&lo.to_string());
            }
            out.push_str("..");
            if let Some(hi) = hi {
                out.push_str(&hi.to_string());
            }
        }
    }
    out
}

fn labels_of(list: &[Ident], any: bool) -> String {
    if any {
        let names: Vec<String> = list.iter().map(|l| name(&l.name)).collect();
        format!(": {}", names.join(" | "))
    } else {
        labels(list)
    }
}

/// Label text followed by an inline `{prop: value}` filter, if any.
fn with_props(mut text: String, props: &[(Ident, Expr)]) -> String {
    if !props.is_empty() {
        text.push(' ');
        text.push_str(&map(props));
    }
    text
}

fn labels(list: &[Ident]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let names: Vec<String> = list.iter().map(|l| name(&l.name)).collect();
    format!(": {}", names.join(" & "))
}

fn map(props: &[(Ident, Expr)]) -> String {
    let entries: Vec<String> = props
        .iter()
        .map(|(key, value)| format!("{}: {}", key_name(&key.name), expr(value, 0)))
        .collect();
    format!("{{{}}}", entries.join(", "))
}

fn node_spec(n: &NodeSpec) -> String {
    let mut out = n.var.as_ref().map_or("_".to_string(), |v| name(&v.name));
    out.push_str(&labels(&n.labels));
    if !n.props.is_empty() {
        out.push_str(&format!(" {}", map(&n.props)));
    }
    out
}

fn link(l: &Link) -> String {
    format!("{}{}", node_spec(&l.from), link_step(l))
}

/// ` [in] REL target [{props}] [as r]`: one step of a link, after its start.
fn link_step(l: &Link) -> String {
    let mut out = format!(
        " {}{} {}",
        if l.reversed { "in " } else { "" },
        name(&l.ty.name),
        node_spec(&l.to)
    );
    if !l.props.is_empty() {
        out.push_str(&format!(" {}", map(&l.props)));
    }
    if let Some(var) = &l.rel_var {
        out.push_str(&format!(" as {}", name(&var.name)));
    }
    out
}

fn set_items(items: &[SetItem]) -> String {
    let items: Vec<String> = items
        .iter()
        .map(|item| match item {
            SetItem::Prop { var, prop, value } => format!(
                "{}.{} = {}",
                name(&var.name),
                prop_name(&prop.name),
                expr(value, 0)
            ),
            SetItem::Update { var, value } => {
                format!("{} += {}", name(&var.name), expr(value, 0))
            }
            SetItem::Replace { var, value } => {
                format!("{} = {}", name(&var.name), expr(value, 0))
            }
            SetItem::Labels { var, labels: l } => format!("{}{}", name(&var.name), labels(l)),
        })
        .collect();
    items.join(", ")
}

fn projection(p: &Projection) -> String {
    let mut items: Vec<String> = Vec::new();
    if p.star {
        items.push("*".to_string());
    }
    items.extend(p.items.iter().map(|item| {
        let text = expr(&item.expr, 0);
        match &item.alias {
            Some(alias) => format!("{text} as {}", name(&alias.name)),
            None => text,
        }
    }));
    format!(
        "{}{}",
        if p.distinct { "distinct " } else { "" },
        items.join(", ")
    )
}

fn plain(raw: &str) -> bool {
    let mut chars = raw.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A name where a reserved word would be read as a keyword.
fn name(raw: &str) -> String {
    if plain(raw) && raw != "_" && !KEYWORDS.iter().any(|(k, _)| *k == raw) {
        raw.to_string()
    } else {
        format!("`{raw}`")
    }
}

/// After a `.`, reserved words are fine.
fn prop_name(raw: &str) -> String {
    if plain(raw) {
        raw.to_string()
    } else {
        format!("`{raw}`")
    }
}

fn key_name(raw: &str) -> String {
    if plain(raw) {
        raw.to_string()
    } else {
        string(raw)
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
        BinOp::Add | BinOp::Sub => 6,
        BinOp::Mul | BinOp::Div | BinOp::Mod => 7,
        BinOp::Pow => 8,
        _ => PREC_COMPARE,
    }
}

fn word(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "or",
        BinOp::Xor => "xor",
        BinOp::And => "and",
        BinOp::Eq => "=",
        BinOp::Ne => "<>",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::In => "in",
        BinOp::Contains => "contains",
        BinOp::StartsWith => "starts with",
        BinOp::EndsWith => "ends with",
        BinOp::Matches => "matches",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "^",
    }
}

/// Render `e`, wrapping it in parentheses when it binds looser than `min`.
/// An expression as Trail text.
pub fn expr_text(e: &Expr) -> String {
    expr(e, 0)
}

fn expr(e: &Expr, min: u8) -> String {
    let (text, own) = match &e.kind {
        ExprKind::Int(n) | ExprKind::Float(n) => (n.clone(), PREC_ATOM),
        ExprKind::Str(s) => (string(s), PREC_ATOM),
        ExprKind::Bool(b) => (b.to_string(), PREC_ATOM),
        ExprKind::Null => ("null".to_string(), PREC_ATOM),
        ExprKind::Param(p) => (format!("${p}"), PREC_ATOM),
        ExprKind::Var(v) => (name(v), PREC_ATOM),
        ExprKind::Prop(base, prop) => (
            format!("{}.{}", expr(base, PREC_ATOM), prop_name(&prop.name)),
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
                let args: Vec<String> = args.iter().map(|a| expr(a, 0)).collect();
                format!(
                    "{}{}",
                    if *distinct { "distinct " } else { "" },
                    args.join(", ")
                )
            };
            (format!("{}({inner})", func.name), PREC_ATOM)
        }
        ExprKind::List(items) => {
            let items: Vec<String> = items.iter().map(|i| expr(i, 0)).collect();
            (format!("[{}]", items.join(", ")), PREC_ATOM)
        }
        ExprKind::Map(props) => (map(props), PREC_ATOM),
        ExprKind::Index(base, index) => (
            format!("{}[{}]", expr(base, PREC_ATOM), expr(index, 0)),
            PREC_ATOM,
        ),
        ExprKind::Slice(base, lo, hi) => {
            let bound = |b: &Option<Box<Expr>>| b.as_ref().map_or(String::new(), |b| expr(b, 0));
            (
                format!("{}[{}..{}]", expr(base, PREC_ATOM), bound(lo), bound(hi)),
                PREC_ATOM,
            )
        }
        ExprKind::Unary(UnOp::Not, inner) => match &inner.kind {
            // `a not in b` reads better than `not a in b`, and parses back
            // to the same tree.
            ExprKind::Binary(BinOp::In, lhs, rhs) => (
                format!(
                    "{} not in {}",
                    expr(lhs, PREC_COMPARE + 1),
                    expr(rhs, PREC_COMPARE + 1)
                ),
                PREC_COMPARE,
            ),
            _ => (format!("not {}", expr(inner, PREC_NOT)), PREC_NOT),
        },
        ExprKind::Unary(UnOp::Neg, inner) => (format!("-{}", expr(inner, PREC_NEG)), PREC_NEG),
        ExprKind::Binary(op, lhs, rhs) => {
            let own = prec(*op);
            let left = if own == PREC_COMPARE { own + 1 } else { own };
            (
                format!("{} {} {}", expr(lhs, left), word(*op), expr(rhs, own + 1)),
                own,
            )
        }
        ExprKind::IsNull {
            expr: inner,
            negated,
        } => (
            format!(
                "{} is {}null",
                expr(inner, PREC_COMPARE + 1),
                if *negated { "not " } else { "" }
            ),
            PREC_COMPARE,
        ),
        ExprKind::HasLabel {
            expr: inner,
            labels: l,
            negated,
        } => {
            let names: Vec<String> = l.iter().map(|l| name(&l.name)).collect();
            (
                format!(
                    "{} is {}{}",
                    expr(inner, PREC_COMPARE + 1),
                    if *negated { "not " } else { "" },
                    names.join(" & ")
                ),
                PREC_COMPARE,
            )
        }
        ExprKind::Case {
            subject,
            arms,
            default,
        } => {
            let mut text = String::from("case");
            if let Some(subject) = subject {
                text.push_str(&format!(" {}", expr(subject, 0)));
            }
            for (when, then) in arms {
                text.push_str(&format!(" when {} then {}", expr(when, 0), expr(then, 0)));
            }
            if let Some(default) = default {
                text.push_str(&format!(" else {}", expr(default, 0)));
            }
            text.push_str(" end");
            (text, PREC_ATOM)
        }
        ExprKind::ListComp {
            var,
            list,
            pred,
            value,
        } => {
            // Python's order: what to keep, from where, under what test.
            let item = name(&var.name);
            let mut text = format!(
                "[{} for {item} in {}",
                value.as_ref().map_or(item.clone(), |v| expr(v, 0)),
                expr(list, 0)
            );
            if let Some(pred) = pred {
                text.push_str(&format!(" if {}", expr(pred, 0)));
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
                "{kind}({} for {} in {})",
                expr(pred, 0),
                name(&var.name),
                expr(list, 0)
            ),
            PREC_ATOM,
        ),
        ExprKind::Subquery {
            kind,
            clauses: inner,
        } => {
            let kw = match kind {
                SubqueryKind::Exists => "exists",
                SubqueryKind::Count => "count",
                SubqueryKind::Collect => "collect",
            };
            let lines = clauses(inner, 0);
            let inner: Vec<&str> = lines.iter().map(|l| l.trim()).collect();
            (format!("{kw}({})", inner.join(" ")), PREC_ATOM)
        }
        ExprKind::MapProjection { var, items } => {
            let items: Vec<String> = items
                .iter()
                .map(|item| match item {
                    ProjectionItem::Prop(prop) => format!(".{}", prop_name(&prop.name)),
                    ProjectionItem::All => ".*".to_string(),
                    ProjectionItem::Pair(key, value) => {
                        format!("{}: {}", prop_name(&key.name), expr(value, 0))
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
                "reduce({} = {}, {} in {} | {})",
                name(&acc.name),
                expr(init, 0),
                name(&var.name),
                expr(list, 0),
                expr(body, 0)
            ),
            PREC_ATOM,
        ),
    };
    if own < min { format!("({text})") } else { text }
}
