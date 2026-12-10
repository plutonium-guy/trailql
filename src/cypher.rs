//! Cypher text to a Trail syntax tree: the reverse direction.
//!
//! Patterns are unrolled into `find` and `hop` clauses. Where Cypher's
//! meaning would change in the unrolling, the difference is written into
//! the result (see `add_match`) or the query is refused with `E301` rather
//! than converted loosely.

use std::collections::HashSet;

use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::lexer::{Tok, Token, lex_with};

type Res<T> = Result<T, Diagnostic>;

const CLAUSE_WORDS: &[&str] = &[
    "MATCH", "OPTIONAL", "UNWIND", "WITH", "RETURN", "CREATE", "MERGE", "SET", "REMOVE", "DELETE",
    "DETACH", "CALL", "FOREACH", "LOAD", "DROP", "SHOW", "UNION",
];

pub fn parse_cypher(src: &str) -> Result<Query, Diagnostic> {
    let trimmed = src.trim_end().trim_end_matches(';');
    let toks = lex_with(trimmed, false)?;
    let used = toks
        .iter()
        .filter_map(|t| match &t.tok {
            Tok::Ident(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut c = Cypher {
        src: trimmed,
        toks,
        pos: 0,
        fresh: 0,
        used,
        bound: HashSet::new(),
    };
    let parts = c.parts(&HashSet::new())?;
    if *c.peek() != Tok::Eof {
        return Err(c.expected("a clause"));
    }
    Ok(Query { parts })
}

#[derive(Default)]
struct Node {
    var: Option<String>,
    labels: Vec<String>,
    /// `:A|B` rather than `:A:B`.
    any_label: bool,
    props: Props,
    /// `(n WHERE ...)`.
    cond: Option<Expr>,
}

struct Rel {
    var: Option<String>,
    types: Vec<String>,
    /// Relative to the order the pattern is written in.
    dir: Dir,
    range: Option<Range>,
    props: Props,
}

struct Path {
    var: Option<String>,
    shortest: Shortest,
    nodes: Vec<Node>,
    rels: Vec<Rel>,
    /// `(a) ((x)-[:R]->(y) WHERE ...){1,3} (b)`: the group between the
    /// two nodes, its filter, and how often it repeats.
    repeat: Option<(Box<Path>, Option<Expr>, Range)>,
    span: Span,
}

struct Cypher<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
    fresh: usize,
    /// Every name in the source, so generated names cannot collide.
    used: HashSet<String>,
    /// Variables bound so far in the current query part.
    bound: HashSet<String>,
}

/// A Cypher label expression.
enum Labels {
    Name(String),
    All(Vec<Labels>),
    Any(Vec<Labels>),
    Not(Box<Labels>),
}

impl Labels {
    fn name(self) -> Option<String> {
        match self {
            Labels::Name(name) => Some(name),
            _ => None,
        }
    }

    /// The expression as a condition on the node called `node`.
    fn test(&self, node: &str) -> Expr {
        let has = |label: &str, negated: bool| {
            ex(ExprKind::HasLabel {
                expr: Box::new(var(node)),
                labels: vec![id(label)],
                negated,
            })
        };
        let join = |parts: &[Labels], op: BinOp| {
            parts
                .iter()
                .map(|p| p.test(node))
                .reduce(|a, b| binary(op, a, b))
                .expect("a label expression has at least one label")
        };
        match self {
            Labels::Name(label) => has(label, false),
            Labels::All(parts) => join(parts, BinOp::And),
            Labels::Any(parts) => join(parts, BinOp::Or),
            Labels::Not(inner) => match &**inner {
                Labels::Name(label) => has(label, true),
                other => ex(ExprKind::Unary(UnOp::Not, Box::new(other.test(node)))),
            },
        }
    }
}

fn id(name: &str) -> Ident {
    Ident {
        name: name.to_string(),
        span: Span::new(0, 0),
    }
}

fn ex(kind: ExprKind) -> Expr {
    Expr {
        kind,
        span: Span::new(0, 0),
    }
}

fn var(name: &str) -> Expr {
    ex(ExprKind::Var(name.to_string()))
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    ex(ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)))
}

impl Cypher<'_> {
    fn nth(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }

    fn peek(&self) -> &Tok {
        self.nth(0)
    }

    fn span(&self) -> Span {
        self.toks[self.pos].span
    }

    fn bump(&mut self) -> Tok {
        let t = self.toks[self.pos].tok.clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        let hit = self.peek() == tok;
        if hit {
            self.bump();
        }
        hit
    }

    /// Cypher keywords are case-insensitive words.
    fn kw(&self, n: usize, word: &str) -> bool {
        matches!(self.nth(n), Tok::Ident(w) if w.eq_ignore_ascii_case(word))
    }

    fn eat_kw(&mut self, word: &str) -> bool {
        let hit = self.kw(0, word);
        if hit {
            self.bump();
        }
        hit
    }

    fn found(&self) -> String {
        match self.peek() {
            Tok::Eof => "end of query".to_string(),
            _ => {
                let s = self.span();
                format!("`{}`", &self.src[s.start..s.end])
            }
        }
    }

    fn expected(&self, what: &str) -> Diagnostic {
        Diagnostic::new(
            "E300",
            self.span(),
            format!("Cypher: expected {what}, found {}", self.found()),
        )
    }

    fn unsupported(&self, span: Span, what: &str, hint: &str) -> Diagnostic {
        Diagnostic::new("E301", span, format!("{what} has no exact Trail form")).hint(hint)
    }

    fn expect(&mut self, tok: Tok, what: &str) -> Res<()> {
        if self.eat(&tok) {
            Ok(())
        } else {
            Err(self.expected(what))
        }
    }

    fn expect_kw(&mut self, word: &str) -> Res<()> {
        if self.eat_kw(word) {
            Ok(())
        } else {
            Err(self.expected(&format!("`{word}`")))
        }
    }

    fn name(&mut self, what: &str) -> Res<String> {
        match self.peek().clone() {
            Tok::Ident(name) => {
                self.bump();
                Ok(name)
            }
            _ => Err(self.expected(what)),
        }
    }

    fn fresh(&mut self, prefix: &str) -> String {
        loop {
            self.fresh += 1;
            let name = format!("{prefix}{}", self.fresh);
            if self.used.insert(name.clone()) {
                return name;
            }
        }
    }

    fn at_clause(&self) -> bool {
        CLAUSE_WORDS.iter().any(|w| self.kw(0, w))
    }

    // ---- queries and clauses ----

    fn parts(&mut self, outer: &HashSet<String>) -> Res<Vec<Part>> {
        let mut parts = Vec::new();
        let mut union_all = false;
        loop {
            self.bound = outer.clone();
            self.skip_import(outer);
            let mut clauses = Vec::new();
            while !matches!(self.peek(), Tok::Eof | Tok::RBrace | Tok::RParen)
                && !self.kw(0, "UNION")
            {
                self.clause(&mut clauses)?;
            }
            if clauses.is_empty() {
                return Err(self.expected("a clause"));
            }
            parts.push(Part {
                clauses,
                union_all,
                end: Span::new(0, 0),
            });
            if !self.eat_kw("UNION") {
                return Ok(parts);
            }
            union_all = self.eat_kw("ALL");
        }
    }

    /// `CALL { WITH a, b ...`: the importing WITH says only which outer
    /// variables are visible. Trail's `sub` sees them all, so it is dropped.
    fn skip_import(&mut self, outer: &HashSet<String>) {
        if !self.kw(0, "WITH") {
            return;
        }
        let mut n = 1;
        if *self.nth(1) == Tok::Star {
            n = 2;
        } else {
            loop {
                match self.nth(n) {
                    Tok::Ident(name) if outer.contains(name) => n += 1,
                    _ => return,
                }
                if *self.nth(n) == Tok::Comma {
                    n += 1;
                } else {
                    break;
                }
            }
        }
        let next_is_clause = matches!(self.nth(n), Tok::Ident(w) if CLAUSE_WORDS.iter().any(|c| w.eq_ignore_ascii_case(c)));
        if next_is_clause {
            self.pos += n;
        }
    }

    fn clause(&mut self, out: &mut Vec<Clause>) -> Res<()> {
        let start = self.span();
        if self.eat_kw("OPTIONAL") {
            self.expect_kw("MATCH")?;
            return self.matching(true, start, out);
        }
        if self.eat_kw("MATCH") {
            return self.matching(false, start, out);
        }
        if self.eat_kw("UNWIND") {
            let list = self.expr()?;
            self.expect_kw("AS")?;
            let name = self.name("a variable")?;
            self.bound.insert(name.clone());
            out.push(Clause::Each {
                var: id(&name),
                list,
                span: start,
            });
            return Ok(());
        }
        if self.eat_kw("WITH") {
            let p = self.projection(start)?;
            let mut next = if p.star {
                self.bound.clone()
            } else {
                HashSet::new()
            };
            for item in &p.items {
                match (&item.alias, &item.expr.kind) {
                    (Some(alias), _) => next.insert(alias.name.clone()),
                    (None, ExprKind::Var(v)) => next.insert(v.clone()),
                    _ => {
                        return Err(self.unsupported(
                            item.expr.span,
                            "a WITH value without `AS name`",
                            "name it with AS",
                        ));
                    }
                };
            }
            self.bound = next;
            out.push(Clause::Keep(p));
            self.tail(out)?;
            if self.eat_kw("WHERE") {
                let expr = self.expr()?;
                out.push(Clause::Where { expr, span: start });
            }
            return Ok(());
        }
        if self.eat_kw("RETURN") {
            let p = self.projection(start)?;
            out.push(Clause::Return(p));
            return self.tail(out);
        }
        if self.kw(0, "CREATE") && (self.kw(1, "INDEX") || self.kw(1, "CONSTRAINT")) {
            return self.admin(start, out);
        }
        if self.kw(0, "DROP") || self.kw(0, "SHOW") {
            return self.admin(start, out);
        }
        if self.eat_kw("CREATE") {
            loop {
                let path = self.path()?;
                self.create(path, out)?;
                if !self.eat(&Tok::Comma) {
                    return Ok(());
                }
            }
        }
        if self.eat_kw("MERGE") {
            return self.merge(start, out);
        }
        if self.eat_kw("SET") {
            let items = self.set_items()?;
            out.push(Clause::Set { items, span: start });
            return Ok(());
        }
        if self.eat_kw("REMOVE") {
            let mut items = Vec::new();
            loop {
                let var = id(&self.name("a variable")?);
                if self.eat(&Tok::Dot) {
                    let prop = id(&self.name("a property name")?);
                    items.push(RemoveItem::Prop { var, prop });
                } else {
                    let labels = self.labels()?;
                    if labels.is_empty() {
                        return Err(self.expected("`.property` or `:Label`"));
                    }
                    items.push(RemoveItem::Labels { var, labels });
                }
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            out.push(Clause::Remove { items, span: start });
            return Ok(());
        }
        if self.kw(0, "DETACH") || self.kw(0, "DELETE") {
            let detach = self.eat_kw("DETACH");
            self.expect_kw("DELETE")?;
            let mut exprs = Vec::new();
            loop {
                exprs.push(self.expr()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            out.push(Clause::Delete {
                detach,
                exprs,
                span: start,
            });
            return Ok(());
        }
        if self.eat_kw("CALL") {
            return self.call(start, out);
        }
        if self.eat_kw("FOREACH") {
            self.expect(Tok::LParen, "`(`")?;
            let name = self.name("a variable")?;
            self.expect_kw("IN")?;
            let list = self.expr()?;
            self.expect(Tok::Pipe, "`|`")?;
            let outer = self.bound.clone();
            self.bound.insert(name.clone());
            let mut body = Vec::new();
            while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
                self.clause(&mut body)?;
            }
            self.bound = outer;
            self.expect(Tok::RParen, "`)`")?;
            out.push(Clause::Foreach(Foreach {
                var: id(&name),
                list,
                body,
                span: start,
            }));
            return Ok(());
        }
        if self.eat_kw("LOAD") {
            self.expect_kw("CSV")?;
            let headers = self.eat_kw("WITH");
            if headers {
                self.expect_kw("HEADERS")?;
            }
            self.expect_kw("FROM")?;
            let url = self.expr()?;
            self.expect_kw("AS")?;
            let name = self.name("a variable")?;
            let separator = if self.eat_kw("FIELDTERMINATOR") {
                match self.bump() {
                    Tok::Str(s) => Some(s),
                    _ => return Err(self.expected("the separator string")),
                }
            } else {
                None
            };
            self.bound.insert(name.clone());
            out.push(Clause::Load(Load {
                url,
                var: id(&name),
                headers,
                separator,
                span: start,
            }));
            return Ok(());
        }
        Err(self.expected("a clause"))
    }

    fn projection(&mut self, span: Span) -> Res<Projection> {
        let distinct = self.eat_kw("DISTINCT");
        let star = self.eat(&Tok::Star);
        let mut items = Vec::new();
        if !star || self.eat(&Tok::Comma) {
            loop {
                let expr = self.expr()?;
                let alias = if self.eat_kw("AS") {
                    Some(id(&self.name("a name after AS")?))
                } else {
                    None
                };
                items.push(Item { expr, alias });
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        Ok(Projection {
            distinct,
            star,
            items,
            span,
        })
    }

    /// `ORDER BY`, `SKIP`, `LIMIT` after a projection.
    fn tail(&mut self, out: &mut Vec<Clause>) -> Res<()> {
        let span = self.span();
        if self.eat_kw("ORDER") {
            self.expect_kw("BY")?;
            let mut keys = Vec::new();
            loop {
                let expr = self.expr()?;
                let desc = if self.eat_kw("DESC") || self.eat_kw("DESCENDING") {
                    true
                } else {
                    let _ = self.eat_kw("ASC") || self.eat_kw("ASCENDING");
                    false
                };
                keys.push(SortKey {
                    expr,
                    desc,
                    nulls_first: None,
                });
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            out.push(Clause::Sort { keys, span });
        }
        if self.eat_kw("SKIP") {
            let expr = self.expr()?;
            out.push(Clause::Skip { expr, span });
        }
        if self.eat_kw("LIMIT") {
            let expr = self.expr()?;
            out.push(Clause::Limit { expr, span });
        }
        Ok(())
    }

    fn matching(&mut self, optional: bool, span: Span, out: &mut Vec<Clause>) -> Res<()> {
        let mut paths = vec![self.path()?];
        while self.eat(&Tok::Comma) {
            paths.push(self.path()?);
        }
        let filter = self.filter(&paths)?;
        self.add_match(optional, paths, filter, span, out)
    }

    /// Marks the variables of these patterns as visible.
    fn see(&mut self, paths: &[Path]) {
        for path in paths {
            let nodes = path.nodes.iter().filter_map(|n| n.var.clone());
            let rels = path.rels.iter().filter_map(|r| r.var.clone());
            self.bound.extend(nodes.chain(rels).chain(path.var.clone()));
        }
    }

    /// The optional WHERE after patterns. Their variables are visible in
    /// it, but are not yet bound for the unrolling that follows.
    fn filter(&mut self, paths: &[Path]) -> Res<Option<Expr>> {
        if !self.eat_kw("WHERE") {
            return Ok(None);
        }
        let outer = self.bound.clone();
        self.see(paths);
        let filter = self.expr();
        self.bound = outer;
        filter.map(Some)
    }

    // ---- patterns ----

    fn labels(&mut self) -> Res<Vec<Ident>> {
        let mut labels = Vec::new();
        while self.eat(&Tok::Colon) {
            labels.push(id(&self.name("a label")?));
            while self.eat(&Tok::Amp) {
                labels.push(id(&self.name("a label")?));
            }
        }
        Ok(labels)
    }

    fn map(&mut self) -> Res<Props> {
        let mut entries = Vec::new();
        if !self.eat(&Tok::LBrace) {
            return Ok(entries);
        }
        if !self.eat(&Tok::RBrace) {
            loop {
                let key = match self.bump() {
                    Tok::Ident(name) | Tok::Str(name) => id(&name),
                    _ => return Err(self.expected("a map key")),
                };
                self.expect(Tok::Colon, "`:`")?;
                entries.push((key, self.expr()?));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RBrace, "`}`")?;
        }
        Ok(entries)
    }

    fn node(&mut self) -> Res<Node> {
        self.expect(Tok::LParen, "`(` to start a node")?;
        let var = match self.peek() {
            Tok::Ident(name) => {
                let name = name.clone();
                self.bump();
                Some(name)
            }
            _ => None,
        };
        let mut var = var;
        let mut labels = Vec::new();
        let mut any_label = false;
        let mut label_test = None;
        if self.eat(&Tok::Colon) {
            match self.label_or()? {
                Labels::Name(one) => labels.push(one),
                Labels::All(parts) if parts.iter().all(|p| matches!(p, Labels::Name(_))) => {
                    labels.extend(parts.into_iter().filter_map(Labels::name));
                }
                Labels::Any(parts) if parts.iter().all(|p| matches!(p, Labels::Name(_))) => {
                    any_label = true;
                    labels.extend(parts.into_iter().filter_map(Labels::name));
                }
                // `:A&(B|C)`, `:!A`: said as a test on the node instead.
                mixed => {
                    let name = match &var {
                        Some(name) => name.clone(),
                        None => self.fresh("n"),
                    };
                    label_test = Some(mixed.test(&name));
                    var = Some(name);
                }
            }
        }
        let props = self.map()?;
        let cond = if self.eat_kw("WHERE") {
            let outer = self.bound.clone();
            self.bound.extend(var.clone());
            let cond = self.expr();
            self.bound = outer;
            Some(cond?)
        } else {
            None
        };
        let cond = match (label_test, cond) {
            (Some(a), Some(b)) => Some(binary(BinOp::And, a, b)),
            (a, b) => a.or(b),
        };
        self.expect(Tok::RParen, "`)` to close the node")?;
        Ok(Node {
            var,
            labels,
            any_label,
            props,
            cond,
        })
    }

    /// A label expression after its first `:`: `A`, `A:B`, `A&B`, `A|B`,
    /// `!A`, `(A|B)&C`.
    fn label_or(&mut self) -> Res<Labels> {
        let mut parts = vec![self.label_and()?];
        while self.eat(&Tok::Pipe) {
            self.eat(&Tok::Colon);
            parts.push(self.label_and()?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Labels::Any(parts)
        })
    }

    fn label_and(&mut self) -> Res<Labels> {
        let mut parts = vec![self.label_not()?];
        while matches!(self.peek(), Tok::Amp | Tok::Colon) {
            self.bump();
            parts.push(self.label_not()?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Labels::All(parts)
        })
    }

    fn label_not(&mut self) -> Res<Labels> {
        if self.eat(&Tok::Bang) {
            return Ok(Labels::Not(Box::new(self.label_not()?)));
        }
        if self.eat(&Tok::LParen) {
            let inner = self.label_or()?;
            self.expect(Tok::RParen, "`)` to close the label expression")?;
            return Ok(inner);
        }
        Ok(Labels::Name(self.name("a label")?))
    }

    /// `+`, `*`, `{2}`, `{1,3}`, `{2,}`, `{,3}` after a relationship or a
    /// bracketed pattern.
    fn quantifier(&mut self) -> Res<Option<Range>> {
        let int = |c: &mut Self| match c.peek().clone() {
            Tok::Int(n) => {
                c.bump();
                n.parse::<u32>().ok()
            }
            _ => None,
        };
        if self.eat(&Tok::Plus) {
            return Ok(Some(Range {
                min: None,
                max: None,
            }));
        }
        if self.eat(&Tok::Star) {
            return Ok(Some(Range {
                min: Some(0),
                max: None,
            }));
        }
        if *self.peek() != Tok::LBrace || !matches!(self.nth(1), Tok::Int(_) | Tok::Comma) {
            return Ok(None);
        }
        self.bump();
        let min = int(self);
        let range = if self.eat(&Tok::Comma) {
            Range {
                min,
                max: int(self),
            }
        } else {
            Range { min, max: min }
        };
        self.expect(Tok::RBrace, "`}`")?;
        Ok(Some(range))
    }

    fn rel(&mut self) -> Res<Rel> {
        let left = self.eat(&Tok::Lt);
        self.expect(Tok::Minus, "`-`")?;
        let mut rel = Rel {
            var: None,
            types: Vec::new(),
            dir: Dir::Any,
            range: None,
            props: Vec::new(),
        };
        if self.eat(&Tok::LBracket) {
            if let Tok::Ident(name) = self.peek().clone() {
                self.bump();
                rel.var = Some(name);
            }
            if self.eat(&Tok::Colon) {
                rel.types.push(self.name("a relationship type")?);
                while self.eat(&Tok::Pipe) {
                    self.eat(&Tok::Colon);
                    rel.types.push(self.name("a relationship type")?);
                }
            }
            if self.eat(&Tok::Star) {
                let bound = |c: &mut Self| match c.peek().clone() {
                    Tok::Int(n) => {
                        c.bump();
                        n.parse::<u32>().ok()
                    }
                    _ => None,
                };
                let min = bound(self);
                rel.range = Some(if self.eat(&Tok::DotDot) {
                    Range {
                        min,
                        max: bound(self),
                    }
                } else {
                    Range { min, max: min }
                });
            }
            rel.props = self.map()?;
            self.expect(Tok::RBracket, "`]`")?;
        }
        self.expect(Tok::Minus, "`-`")?;
        let right = self.eat(&Tok::Gt);
        rel.dir = match (left, right) {
            (true, false) => Dir::In,
            (false, true) => Dir::Out,
            _ => Dir::Any,
        };
        // `-[:R]->{1,3}` and `-[:R]->+` say what `-[:R*1..3]->` does.
        if rel.range.is_none() {
            rel.range = self.quantifier()?;
        }
        Ok(rel)
    }

    fn path(&mut self) -> Res<Path> {
        let span = self.span();
        let var = if matches!(self.peek(), Tok::Ident(_)) && *self.nth(1) == Tok::Eq {
            let name = self.name("a path variable")?;
            self.bump();
            Some(name)
        } else {
            None
        };
        let shortest = if self.kw(0, "shortestPath") && *self.nth(1) == Tok::LParen {
            Shortest::One
        } else if self.kw(0, "allShortestPaths") && *self.nth(1) == Tok::LParen {
            Shortest::All
        } else {
            Shortest::No
        };
        let mut wrapped = shortest != Shortest::No;
        if wrapped {
            self.bump();
            self.bump();
        }
        // `SHORTEST 1 (a)-[:R]-+(b)`, `ANY SHORTEST`, `ALL SHORTEST`.
        let mut shortest = shortest;
        if !wrapped {
            let one = self.kw(0, "SHORTEST") && matches!(self.nth(1), Tok::Int(_));
            let any = self.kw(0, "ANY") && self.kw(1, "SHORTEST");
            let all = self.kw(0, "ALL") && self.kw(1, "SHORTEST");
            if one && *self.nth(1) != Tok::Int("1".to_string()) {
                return Err(self.unsupported(
                    span,
                    "SHORTEST k for more than one path",
                    "Trail has `shortest join` (one path) and `all shortest join` (every shortest path)",
                ));
            }
            if one || any || all {
                self.bump();
                self.bump();
                if !self.eat_kw("PATH") {
                    self.eat_kw("PATHS");
                }
                shortest = if all { Shortest::All } else { Shortest::One };
            }
        }
        let keyword_form = shortest != Shortest::No && !wrapped;
        wrapped &= shortest != Shortest::No;
        let mut nodes = vec![self.node()?];
        let mut rels = Vec::new();
        let mut repeat = None;
        if *self.peek() == Tok::LParen && *self.nth(1) == Tok::LParen && shortest == Shortest::No {
            self.bump();
            let inner = self.path()?;
            let filter = self.filter(std::slice::from_ref(&inner))?;
            self.expect(Tok::RParen, "`)` to close the repeated pattern")?;
            let Some(range) = self.quantifier()? else {
                return Err(self.expected("how often the pattern repeats, e.g. `{1,3}` or `+`"));
            };
            nodes.push(if *self.peek() == Tok::LParen {
                self.node()?
            } else {
                Node::default()
            });
            if matches!(self.peek(), Tok::Minus | Tok::Lt | Tok::LParen)
                || inner.var.is_some()
                || inner.repeat.is_some()
                || inner.rels.is_empty()
            {
                return Err(self.unsupported(
                    span,
                    "a quantified pattern joined to further pattern parts",
                    "Trail repeats one chain between two nodes: `repeat a to b *1..3 ( join x REL y )`",
                ));
            }
            repeat = Some((Box::new(inner), filter, range));
        }
        while repeat.is_none()
            && (matches!(self.peek(), Tok::Minus)
                || (*self.peek() == Tok::Lt && *self.nth(1) == Tok::Minus))
        {
            rels.push(self.rel()?);
            nodes.push(self.node()?);
        }
        if wrapped {
            self.expect(Tok::RParen, "`)`")?;
        }
        if shortest != Shortest::No {
            // Cypher's own rule for shortestPath; the keyword form allows
            // more, which Trail's one-step `shortest join` cannot say.
            if rels.len() != 1 {
                return Err(if keyword_form {
                    self.unsupported(
                        span,
                        "a shortest path over a pattern of several relationships",
                        "Trail's `shortest join` walks one relationship type (or several with `A|B`) any number of times",
                    )
                } else {
                    Diagnostic::new(
                        "E300",
                        span,
                        "Cypher: shortestPath takes a pattern with exactly one relationship",
                    )
                    .hint(
                        "use a single variable-length relationship: `shortestPath((a)-[:R*]-(b))`",
                    )
                });
            }
            // Without a length the relationship is walked once.
            if rels[0].range.is_none() {
                rels[0].range = Some(Range {
                    min: Some(1),
                    max: Some(1),
                });
            }
        }
        Ok(Path {
            var,
            shortest,
            nodes,
            rels,
            repeat,
            span,
        })
    }

    /// Conditions that a node's inline labels and properties stand for.
    fn node_conds(name: &str, node: &mut Node, conds: &mut Vec<Expr>) {
        let has = |labels: Vec<Ident>| {
            ex(ExprKind::HasLabel {
                expr: Box::new(var(name)),
                labels,
                negated: false,
            })
        };
        let labels: Vec<Ident> = node.labels.drain(..).map(|l| id(&l)).collect();
        if node.any_label {
            let tests = labels.into_iter().map(|l| has(vec![l]));
            conds.extend(tests.reduce(|a, b| binary(BinOp::Or, a, b)));
        } else if !labels.is_empty() {
            conds.push(has(labels));
        }
        Self::prop_conds(name, std::mem::take(&mut node.props), conds);
    }

    /// One pattern as a single chained `join`, left to right. Conditions
    /// that its inline properties stand for are added to `conds`.
    fn chain(
        &mut self,
        mut nodes: Vec<Node>,
        rels: Vec<Rel>,
        optional: bool,
        path_var: Option<&str>,
        span: Span,
        conds: &mut Vec<Expr>,
    ) -> Vec<Clause> {
        let mut out = Vec::new();
        let start = match nodes[0].var.clone() {
            Some(name) => name,
            None => self.fresh("n"),
        };
        let start_bound = !self.bound.insert(start.clone());
        let (mut from_labels, mut from_any) = (Vec::new(), false);
        if start_bound {
            Self::node_conds(&start, &mut nodes[0], conds);
        } else {
            from_labels = nodes[0].labels.iter().map(|l| id(l)).collect();
            from_any = nodes[0].any_label;
            Self::prop_conds(&start, std::mem::take(&mut nodes[0].props), conds);
        }
        let mut from = id(&start);
        for (k, rel) in rels.into_iter().enumerate() {
            let to = &mut nodes[k + 1];
            if to.var.is_none() && !to.props.is_empty() {
                to.var = Some(self.fresh("n"));
            }
            let to_name = to.var.clone();
            let to_bound = to_name.as_ref().is_some_and(|v| self.bound.contains(v));
            let (mut to_labels, mut to_any) = (Vec::new(), false);
            match &to_name {
                Some(name) if to_bound => Self::node_conds(name, to, conds),
                Some(name) => {
                    to_labels = to.labels.iter().map(|l| id(l)).collect();
                    to_any = to.any_label;
                    Self::prop_conds(name, std::mem::take(&mut to.props), conds);
                    self.bound.insert(name.clone());
                }
                None => {
                    to_labels = to.labels.iter().map(|l| id(l)).collect();
                    to_any = to.any_label;
                }
            }
            let mut rel_var = rel.var.clone();
            if !rel.props.is_empty() && rel_var.is_none() {
                rel_var = Some(self.fresh("r"));
            }
            if let Some(name) = &rel_var {
                self.bound.insert(name.clone());
                self.rel_conds(name, rel.range.is_some(), rel.props, conds);
            }
            let next = id(to_name.as_deref().unwrap_or("_"));
            out.push(Clause::Hop(Hop {
                optional,
                shortest: Shortest::No,
                from: std::mem::replace(&mut from, next),
                from_labels: std::mem::take(&mut from_labels),
                from_any_label: std::mem::take(&mut from_any),
                from_props: Vec::new(),
                chain: k > 0,
                dir: Some(rel.dir),
                types: if rel.types.is_empty() {
                    vec![id("_")]
                } else {
                    rel.types.iter().map(|t| id(t)).collect()
                },
                rel_var: rel_var.as_deref().map(id),
                range: rel.range,
                to: to_name.as_deref().map(id),
                to_labels,
                to_any_label: to_any,
                to_props: Vec::new(),
                path: path_var.filter(|_| k == 0).map(id),
                roles: None,
                span,
            }));
        }
        out
    }

    /// The conditions a relationship's inline properties stand for. On a
    /// variable-length relationship they hold for every step.
    fn rel_conds(&mut self, name: &str, many: bool, props: Props, conds: &mut Vec<Expr>) {
        if !many {
            return Self::prop_conds(name, props, conds);
        }
        let item = self.fresh("r");
        let mut each = Vec::new();
        Self::prop_conds(&item, props, &mut each);
        if let Some(pred) = each.into_iter().reduce(|a, b| binary(BinOp::And, a, b)) {
            conds.push(ex(ExprKind::Quantifier {
                kind: "all".to_string(),
                var: id(&item),
                list: Box::new(var(name)),
                pred: Box::new(pred),
            }));
        }
    }

    fn prop_conds(name: &str, props: Props, conds: &mut Vec<Expr>) {
        for (key, value) in props {
            let prop = ex(ExprKind::Prop(Box::new(var(name)), key));
            conds.push(binary(BinOp::Eq, prop, value));
        }
    }

    /// Unrolls MATCH patterns into `find` / `hop` clauses plus one `where`.
    ///
    /// Two things keep the meaning exact:
    /// - Cypher never uses one relationship twice within a MATCH. Trail's
    ///   hops are independent, so where two relationships could be the
    ///   same one, both are named and `r1 != r2` is added.
    /// - An OPTIONAL MATCH is all-or-nothing. That only survives the
    ///   unrolling when it becomes a single clause; otherwise it is refused.
    fn add_match(
        &mut self,
        optional: bool,
        paths: Vec<Path>,
        filter: Option<Expr>,
        span: Span,
        out: &mut Vec<Clause>,
    ) -> Res<()> {
        if !optional {
            return self.unroll(paths, filter, span, out, false);
        }
        // An OPTIONAL MATCH is all-or-nothing. As one clause it stays so
        // with `left`; as several it goes into `left join ( ... )`, which
        // is one MATCH again.
        let mut inner = Vec::new();
        self.unroll(paths, filter, span, &mut inner, true)?;
        let steps = inner
            .iter()
            .filter(|c| !matches!(c, Clause::Where { .. }))
            .filter(|c| !matches!(c, Clause::Hop(h) if h.chain))
            .count();
        // A condition written on the OPTIONAL MATCH narrows what may
        // match; after a `left join` it would filter rows instead.
        let filtered = inner.iter().any(|c| matches!(c, Clause::Where { .. }));
        if steps == 1 && !filtered {
            for clause in &mut inner {
                match clause {
                    Clause::Find(f) => f.optional = true,
                    Clause::Hop(h) => h.optional = true,
                    Clause::Repeat(r) => r.optional = true,
                    _ => {}
                }
            }
            out.extend(inner);
        } else if steps >= 1 {
            out.push(Clause::Group(Group {
                optional: true,
                body: inner,
                span,
            }));
        } else {
            // Only conditions on nodes that are already bound: nothing to
            // match, so nothing that could fail to.
            out.extend(inner);
        }
        Ok(())
    }

    /// `whole`: the clauses will sit in one `join ( ... )`, which is one
    /// MATCH, so Cypher's rule about relationships holds without help.
    fn unroll(
        &mut self,
        mut paths: Vec<Path>,
        filter: Option<Expr>,
        span: Span,
        out: &mut Vec<Clause>,
        whole: bool,
    ) -> Res<()> {
        let optional = false;
        let mut conds: Vec<Expr> = Vec::new();
        for node in paths.iter_mut().flat_map(|p| &mut p.nodes) {
            conds.extend(node.cond.take());
        }
        // A pattern of several relationships stays one pattern: a chained
        // `join`. That keeps an OPTIONAL MATCH all-or-nothing, lets a named
        // path span it, and keeps its relationships distinct.
        let chained: Vec<bool> = paths
            .iter()
            .map(|p| p.rels.len() > 1 && p.shortest == Shortest::No)
            .collect();

        // Name the relationships that need telling apart.
        let mut plain: Vec<(usize, usize)> = Vec::new();
        for (p, path) in paths.iter().enumerate() {
            for r in 0..path.rels.len() {
                if path.shortest == Shortest::No {
                    plain.push((p, r));
                }
            }
        }
        // Cypher itself rejects one relationship variable used twice in a
        // MATCH: it could never match under the uniqueness rule.
        let mut seen = HashSet::new();
        for rel in paths.iter().flat_map(|p| &p.rels) {
            if let Some(name) = &rel.var
                && !seen.insert(name.clone())
            {
                return Err(Diagnostic::new(
                    "E300",
                    span,
                    format!("Cypher: relationship variable `{name}` is used twice in one MATCH"),
                )
                .hint(
                    "a relationship is matched once per MATCH; give the second one its own name",
                ));
            }
        }
        let mut distinct_pairs = Vec::new();
        for (i, a) in plain.iter().enumerate() {
            for b in &plain[i + 1..] {
                let (ta, tb) = (&paths[a.0].rels[a.1].types, &paths[b.0].rels[b.1].types);
                let overlap = ta.is_empty() || tb.is_empty() || ta.iter().any(|t| tb.contains(t));
                // The same variable twice is one relationship, by intent.
                let (va, vb) = (&paths[a.0].rels[a.1].var, &paths[b.0].rels[b.1].var);
                let same = va.is_some() && va == vb;
                // Within one chained pattern the rule holds by itself.
                let together = a.0 == b.0 && chained[a.0];
                if overlap && !same && !together && !(whole && paths.len() > 1) {
                    distinct_pairs.push((*a, *b));
                }
            }
        }
        for (a, b) in &distinct_pairs {
            for (p, r) in [*a, *b] {
                if paths[p].rels[r].var.is_none() {
                    paths[p].rels[r].var = Some(self.fresh("r"));
                }
            }
        }
        for (a, b) in &distinct_pairs {
            let name = |(p, r): (usize, usize)| paths[p].rels[r].var.clone().unwrap_or_default();
            let many = |(p, r): (usize, usize)| paths[p].rels[r].range.is_some();
            let not = |e: Expr| ex(ExprKind::Unary(UnOp::Not, Box::new(e)));
            // A variable-length relationship is a list of relationships.
            let cond = match (many(*a), many(*b)) {
                (false, false) => binary(BinOp::Ne, var(&name(*a)), var(&name(*b))),
                (false, true) => not(binary(BinOp::In, var(&name(*a)), var(&name(*b)))),
                (true, false) => not(binary(BinOp::In, var(&name(*b)), var(&name(*a)))),
                (true, true) => {
                    let item = self.fresh("x");
                    ex(ExprKind::Quantifier {
                        kind: "none".to_string(),
                        var: id(&item),
                        list: Box::new(var(&name(*a))),
                        pred: Box::new(binary(BinOp::In, var(&item), var(&name(*b)))),
                    })
                }
            };
            conds.push(cond);
        }

        for (path, chained) in paths.into_iter().zip(chained) {
            if let Some((inner, filter, range)) = path.repeat {
                let mut ends = path.nodes.into_iter().map(|mut n| {
                    self.bound.extend(n.var.clone());
                    NodeSpec {
                        var: n.var.as_deref().map(id),
                        labels: n.labels.drain(..).map(|l| id(&l)).collect(),
                        props: std::mem::take(&mut n.props),
                        span,
                    }
                });
                let (from, to) = (ends.next(), ends.next());
                let mut inner = *inner;
                let mut inner_conds: Vec<Expr> = inner
                    .nodes
                    .iter_mut()
                    .filter_map(|n| n.cond.take())
                    .collect();
                let mut body =
                    self.chain(inner.nodes, inner.rels, false, None, span, &mut inner_conds);
                inner_conds.extend(filter);
                if let Some(expr) = inner_conds
                    .into_iter()
                    .reduce(|a, b| binary(BinOp::And, a, b))
                {
                    body.push(Clause::Where { expr, span });
                }
                self.bound.extend(path.var.clone());
                out.push(Clause::Repeat(Repeat {
                    optional,
                    from: from.expect("a repeated pattern has two ends"),
                    to: to.expect("a repeated pattern has two ends"),
                    range,
                    body,
                    path: path.var.as_deref().map(id),
                    span,
                }));
                continue;
            }
            if chained {
                let Path {
                    var,
                    mut nodes,
                    mut rels,
                    ..
                } = path;
                let usable = |n: &Node, bound: &HashSet<String>| {
                    n.var.as_ref().is_some_and(|v| bound.contains(v))
                        || !n.labels.is_empty()
                        || !n.props.is_empty()
                };
                // A join starts at a node that is bound or described.
                let last = nodes.len() - 1;
                if !usable(&nodes[0], &self.bound) {
                    if usable(&nodes[last], &self.bound) && var.is_none() {
                        nodes.reverse();
                        rels.reverse();
                        for rel in &mut rels {
                            rel.dir = match rel.dir {
                                Dir::Out => Dir::In,
                                Dir::In => Dir::Out,
                                Dir::Any => Dir::Any,
                            };
                        }
                    } else {
                        let name = match nodes[0].var.clone() {
                            Some(name) => name,
                            None => self.fresh("n"),
                        };
                        nodes[0].var = Some(name.clone());
                        self.bound.insert(name.clone());
                        out.push(Clause::Find(Find {
                            optional: false,
                            var: id(&name),
                            labels: Vec::new(),
                            any_label: false,
                            props: Vec::new(),
                            span,
                        }));
                    }
                }
                out.extend(self.chain(nodes, rels, optional, var.as_deref(), span, &mut conds));
                self.bound.extend(var);
                continue;
            }
            let Path {
                var: path_var,
                shortest,
                mut nodes,
                rels,
                ..
            } = path;

            // Start from a node that is already bound, if there is one.
            let start = nodes
                .iter()
                .position(|n| n.var.as_ref().is_some_and(|v| self.bound.contains(v)))
                .unwrap_or(0);
            let start_name = match &nodes[start].var {
                Some(name) => name.clone(),
                None => {
                    let name = self.fresh("n");
                    nodes[start].var = Some(name.clone());
                    name
                }
            };
            let labels = std::mem::take(&mut nodes[start].labels);
            let props = std::mem::take(&mut nodes[start].props);
            let any_label = nodes[start].any_label;
            let mut carried: Option<(Vec<Ident>, bool)> = None;
            if self.bound.contains(&start_name) {
                let mut again = Node {
                    labels,
                    any_label,
                    props,
                    ..Node::default()
                };
                Self::node_conds(&start_name, &mut again, &mut conds);
            } else if whole && start == 0 && !rels.is_empty() && !labels.is_empty() {
                // `join a: A out R b` binds its own start, which keeps an
                // optional pattern of one relationship one clause.
                self.bound.insert(start_name.clone());
                carried = Some((labels.iter().map(|l| id(l)).collect(), any_label));
                Self::prop_conds(&start_name, props, &mut conds);
            } else {
                self.bound.insert(start_name.clone());
                out.push(Clause::Find(Find {
                    optional,
                    var: id(&start_name),
                    labels: labels.iter().map(|l| id(l)).collect(),
                    any_label,
                    props: Vec::new(),
                    span,
                }));
                Self::prop_conds(&start_name, props, &mut conds);
            }

            // Walk right from the start, then left from it.
            let mut rels: Vec<Option<Rel>> = rels.into_iter().map(Some).collect();
            let right = (start..rels.len()).map(|k| (k, k, k + 1, false));
            let left = (0..start).rev().map(|k| (k, k + 1, k, true));
            let steps: Vec<_> = right.chain(left).collect();
            for (k, from, to, flipped) in steps {
                let rel = rels[k].take().expect("each relationship is walked once");
                let from_name = nodes[from].var.clone().expect("named when reached");
                // The far node needs a name if anything refers to it later:
                // a further hop, or a property condition.
                let terminal = to == 0 || to == nodes.len() - 1;
                let to_node = &mut nodes[to];
                if to_node.var.is_none() && (!terminal || !to_node.props.is_empty()) {
                    to_node.var = Some(self.fresh("n"));
                }
                let to_name = to_node.var.clone();
                let to_labels = std::mem::take(&mut to_node.labels);
                let to_any_label = to_node.any_label;
                let to_props = std::mem::take(&mut to_node.props);

                let mut rel_var = rel.var.clone();
                if !rel.props.is_empty() && rel_var.is_none() {
                    rel_var = Some(self.fresh("r"));
                }
                let dir = match (rel.dir, flipped) {
                    (Dir::Out, true) => Dir::In,
                    (Dir::In, true) => Dir::Out,
                    (dir, _) => dir,
                };
                let types = if rel.types.is_empty() {
                    vec![id("_")]
                } else {
                    rel.types.iter().map(|t| id(t)).collect()
                };
                out.push(Clause::Hop(Hop {
                    optional,
                    shortest,
                    from: id(&from_name),
                    from_labels: carried.as_ref().map_or(Vec::new(), |c| c.0.clone()),
                    from_any_label: carried.take().is_some_and(|c| c.1),
                    from_props: Vec::new(),
                    chain: false,
                    dir: Some(dir),
                    types,
                    rel_var: rel_var.as_deref().map(id),
                    range: rel.range,
                    to: to_name.as_deref().map(id),
                    to_labels: to_labels.iter().map(|l| id(l)).collect(),
                    to_any_label,
                    to_props: Vec::new(),
                    path: path_var.as_deref().map(id),
                    roles: None,
                    span,
                }));
                if let Some(name) = &rel_var {
                    self.bound.insert(name.clone());
                    self.rel_conds(name, rel.range.is_some(), rel.props, &mut conds);
                }
                if let Some(name) = &to_name {
                    self.bound.insert(name.clone());
                    Self::prop_conds(name, to_props, &mut conds);
                }
            }
            if let Some(name) = path_var {
                self.bound.insert(name);
            }
        }

        conds.extend(filter);
        if let Some(expr) = conds.into_iter().reduce(|a, b| binary(BinOp::And, a, b)) {
            out.push(Clause::Where { expr, span });
        }
        Ok(())
    }

    /// A pattern used as a condition or inside a comprehension.
    fn pattern_clauses(&mut self, path: Path, filter: Option<Expr>) -> Res<Vec<Clause>> {
        let outer = self.bound.clone();
        let mut inner = Vec::new();
        let span = path.span;
        let result = self.add_match(false, vec![path], filter, span, &mut inner);
        self.bound = outer;
        result.map(|()| inner)
    }

    fn create(&mut self, mut path: Path, out: &mut Vec<Clause>) -> Res<()> {
        if path.var.is_some() || path.shortest != Shortest::No {
            return Err(self.unsupported(
                path.span,
                "a path variable in CREATE",
                "create the nodes and relationships without naming the path",
            ));
        }
        let linked = !path.rels.is_empty();
        for node in &mut path.nodes {
            if node.var.is_none() && linked {
                node.var = Some(self.fresh("n"));
            }
            let is_bound = node.var.as_ref().is_some_and(|v| self.bound.contains(v));
            if is_bound {
                continue;
            }
            if let Some(name) = &node.var {
                self.bound.insert(name.clone());
            }
            out.push(Clause::Create(NodeSpec {
                var: node.var.as_deref().map(id),
                labels: node.labels.iter().map(|l| id(l)).collect(),
                props: std::mem::take(&mut node.props),
                span: path.span,
            }));
        }
        for (k, rel) in path.rels.into_iter().enumerate() {
            let link = self.link(&path.nodes[k], rel, &path.nodes[k + 1], path.span, None)?;
            out.push(Clause::Link(link));
        }
        Ok(())
    }

    /// `step`: which step of a chained pattern this is, if it is one; the
    /// ends then stay in the order written and `in` says which way.
    fn link(
        &mut self,
        left: &Node,
        rel: Rel,
        right: &Node,
        span: Span,
        step: Option<usize>,
    ) -> Res<Link> {
        let [ty] = rel.types.as_slice() else {
            return Err(self.expected("exactly one relationship type to create"));
        };
        let (from, to) = match (rel.dir, step) {
            (Dir::Any, _) => {
                return Err(self.expected("a direction (`->` or `<-`) on a created relationship"));
            }
            (Dir::In, None) => (right, left),
            _ => (left, right),
        };
        if let Some(var) = &rel.var {
            self.bound.insert(var.clone());
        }
        // An end that is not bound yet is created with the relationship.
        let mut end = |n: &Node| {
            let known = n
                .var
                .as_ref()
                .is_some_and(|v| !self.bound.insert(v.clone()));
            NodeSpec {
                var: n.var.as_deref().map(id),
                labels: if known {
                    Vec::new()
                } else {
                    n.labels.iter().map(|l| id(l)).collect()
                },
                props: if known { Vec::new() } else { n.props.clone() },
                span,
            }
        };
        let from = match step {
            // A further step starts at the node the last one ended at.
            Some(k) if k > 0 => NodeSpec {
                var: from.var.as_deref().map(id),
                labels: Vec::new(),
                props: Vec::new(),
                span,
            },
            _ => end(from),
        };
        Ok(Link {
            chain: step.is_some_and(|k| k > 0),
            reversed: step.is_some() && rel.dir == Dir::In,
            from,
            ty: id(ty),
            rel_var: rel.var.as_deref().map(id),
            to: end(to),
            props: rel.props,
            span,
        })
    }

    fn merge(&mut self, span: Span, out: &mut Vec<Clause>) -> Res<()> {
        let mut path = self.path()?;
        let mut rest = Vec::new();
        let target = if path.rels.is_empty() {
            let node = path.nodes.remove(0);
            if node.var.as_ref().is_some_and(|v| self.bound.contains(v)) {
                return Err(self.expected("a new variable to MERGE"));
            }
            if let Some(name) = &node.var {
                self.bound.insert(name.clone());
            }
            MergeTarget::Node(NodeSpec {
                var: node.var.as_deref().map(id),
                labels: node.labels.iter().map(|l| id(l)).collect(),
                props: node.props,
                span,
            })
        } else {
            // A bound end written with a label is an error in Cypher; a
            // new end without one cannot be told from a bound name.
            let clear = path.nodes.iter().all(|n| {
                let bound = n.var.as_ref().is_some_and(|v| self.bound.contains(v));
                let described = !n.labels.is_empty() || !n.props.is_empty();
                bound != described || (n.var.is_none() && !described)
            });
            if !clear || path.var.is_some() || path.shortest != Shortest::No {
                return Err(self.unsupported(
                    path.span,
                    "MERGE of this pattern",
                    "in `merge link a REL b: B {..}` a new end carries a label or properties, and an end bound earlier carries neither",
                ));
            }
            let chained = path.rels.len() > 1;
            let mut links = Vec::new();
            for (k, rel) in std::mem::take(&mut path.rels).into_iter().enumerate() {
                let step = chained.then_some(k);
                links.push(self.link(&path.nodes[k], rel, &path.nodes[k + 1], span, step)?);
            }
            let mut links = links.into_iter();
            let first = links.next().expect("a pattern with relationships");
            rest.extend(links);
            MergeTarget::Link(first)
        };
        let mut on_create = Vec::new();
        let mut on_match = Vec::new();
        while self.eat_kw("ON") {
            let slot = if self.eat_kw("CREATE") {
                &mut on_create
            } else if self.eat_kw("MATCH") {
                &mut on_match
            } else {
                return Err(self.expected("`CREATE` or `MATCH` after ON"));
            };
            self.expect_kw("SET")?;
            let items = self.set_items()?;
            slot.extend(items);
        }
        out.push(Clause::Merge(Merge {
            target,
            rest,
            on_create,
            on_match,
            span,
        }));
        Ok(())
    }

    fn set_items(&mut self) -> Res<Vec<SetItem>> {
        let mut items = Vec::new();
        loop {
            let var = id(&self.name("a variable")?);
            let item = if self.eat(&Tok::Dot) {
                let prop = id(&self.name("a property name")?);
                self.expect(Tok::Eq, "`=`")?;
                SetItem::Prop {
                    var,
                    prop,
                    value: self.expr()?,
                }
            } else if self.eat(&Tok::PlusEq) {
                SetItem::Update {
                    var,
                    value: self.expr()?,
                }
            } else if self.eat(&Tok::Eq) {
                SetItem::Replace {
                    var,
                    value: self.expr()?,
                }
            } else {
                let labels = self.labels()?;
                if labels.is_empty() {
                    return Err(self.expected("`.property = value`, `+= {...}` or `:Label`"));
                }
                SetItem::Labels { var, labels }
            };
            items.push(item);
            if !self.eat(&Tok::Comma) {
                return Ok(items);
            }
        }
    }

    fn call(&mut self, span: Span, out: &mut Vec<Clause>) -> Res<()> {
        // `CALL (a, b) { ... }` lists the imported variables up front.
        if *self.peek() == Tok::LParen {
            let mut n = 1;
            while !matches!(self.nth(n), Tok::RParen | Tok::Eof) {
                n += 1;
            }
            if *self.nth(n + 1) == Tok::LBrace {
                self.pos += n + 1;
            }
        }
        if self.eat(&Tok::LBrace) {
            let outer = self.bound.clone();
            let parts = self.parts(&outer)?;
            self.expect(Tok::RBrace, "`}`")?;
            self.bound = outer;
            let returned = parts[0].clauses.iter().find_map(|c| match c {
                Clause::Return(p) => Some(p),
                _ => None,
            });
            for item in returned.into_iter().flat_map(|p| &p.items) {
                match (&item.alias, &item.expr.kind) {
                    (Some(alias), _) => self.bound.insert(alias.name.clone()),
                    (None, ExprKind::Var(v)) => self.bound.insert(v.clone()),
                    _ => {
                        return Err(self.unsupported(
                            span,
                            "a subquery RETURN value without `AS name`",
                            "name it with AS",
                        ));
                    }
                };
            }
            let batch = if self.eat_kw("IN") {
                self.expect_kw("TRANSACTIONS")?;
                if self.eat_kw("OF") {
                    let n = match self.bump() {
                        Tok::Int(n) => n.parse::<u32>().ok(),
                        _ => return Err(self.expected("a row count")),
                    };
                    if !self.eat_kw("ROWS") {
                        self.expect_kw("ROW")?;
                    }
                    Some(n)
                } else {
                    Some(None)
                }
            } else {
                None
            };
            out.push(Clause::Sub(Sub { parts, batch, span }));
            return Ok(());
        }

        let mut name = self.name("a procedure name")?;
        while self.eat(&Tok::Dot) {
            name.push('.');
            name.push_str(&self.name("a procedure name")?);
        }
        let mut args = Vec::new();
        if self.eat(&Tok::LParen) && !self.eat(&Tok::RParen) {
            loop {
                args.push(self.expr()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RParen, "`)`")?;
        }
        let mut yields = Vec::new();
        let mut filter = None;
        let mut yield_all = false;
        if self.eat_kw("YIELD") {
            if self.eat(&Tok::Star) {
                yield_all = true;
            } else {
                loop {
                    let field = self.name("a field to yield")?;
                    let alias = if self.eat_kw("AS") {
                        Some(self.name("a name after AS")?)
                    } else {
                        None
                    };
                    self.bound
                        .insert(alias.clone().unwrap_or_else(|| field.clone()));
                    yields.push((id(&field), alias.as_deref().map(id)));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
            }
            if self.eat_kw("WHERE") {
                filter = Some(self.expr()?);
            }
        }
        out.push(Clause::Call(Call {
            name: id(&name),
            args,
            yields,
            yield_all,
            span,
        }));
        if let Some(expr) = filter {
            out.push(Clause::Where { expr, span });
        }
        Ok(())
    }

    fn admin(&mut self, span: Span, out: &mut Vec<Clause>) -> Res<()> {
        let kind = if self.eat_kw("SHOW") {
            if self.eat_kw("INDEXES") || self.eat_kw("INDEX") {
                AdminKind::ShowIndexes
            } else if self.eat_kw("CONSTRAINTS") || self.eat_kw("CONSTRAINT") {
                AdminKind::ShowConstraints
            } else {
                return Err(self.unsupported(
                    span,
                    "this SHOW command",
                    "Trail has `show indexes` and `show constraints`",
                ));
            }
        } else if self.eat_kw("DROP") {
            let is_index = self.eat_kw("INDEX");
            if !is_index {
                self.expect_kw("CONSTRAINT")?;
            }
            let name = id(&self.name("a name")?);
            if self.eat_kw("IF") {
                self.expect_kw("EXISTS")?;
            }
            if is_index {
                AdminKind::DropIndex(name)
            } else {
                AdminKind::DropConstraint(name)
            }
        } else {
            self.bump();
            let is_index = self.eat_kw("INDEX");
            if !is_index {
                self.expect_kw("CONSTRAINT")?;
            }
            let name = if self.kw(0, "IF") || self.kw(0, "FOR") {
                None
            } else {
                Some(id(&self.name("a name")?))
            };
            if self.eat_kw("IF") {
                self.expect_kw("NOT")?;
                self.expect_kw("EXISTS")?;
            }
            self.expect_kw("FOR")?;
            // `(n:Label)` or `()-[r:TYPE]-()`
            self.expect(Tok::LParen, "`(`")?;
            let is_rel = self.eat(&Tok::RParen);
            if is_rel {
                self.eat(&Tok::Lt);
                self.expect(Tok::Minus, "`-`")?;
                self.expect(Tok::LBracket, "`[`")?;
            }
            self.name("a variable")?;
            self.expect(Tok::Colon, "`:`")?;
            let target = id(&self.name("a label or type")?);
            if is_rel {
                self.expect(Tok::RBracket, "`]`")?;
                self.expect(Tok::Minus, "`-`")?;
                self.eat(&Tok::Gt);
                self.expect(Tok::LParen, "`(`")?;
            }
            self.expect(Tok::RParen, "`)`")?;
            if is_index {
                self.expect_kw("ON")?;
            } else if !self.eat_kw("REQUIRE") {
                self.expect_kw("ASSERT")?;
            }
            let wrapped = self.eat(&Tok::LParen);
            let mut props = Vec::new();
            loop {
                self.name("a variable")?;
                self.expect(Tok::Dot, "`.`")?;
                props.push(id(&self.name("a property name")?));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            if wrapped {
                self.expect(Tok::RParen, "`)`")?;
            }
            let target = IndexTarget {
                is_rel,
                name: target,
                props,
            };
            if is_index {
                AdminKind::CreateIndex { name, target }
            } else {
                self.expect_kw("IS")?;
                let kind = if self.eat_kw("UNIQUE") {
                    Constraint::Unique
                } else if self.eat_kw("NOT") {
                    self.expect_kw("NULL")?;
                    Constraint::Required
                } else if self.eat_kw("NODE") || self.eat_kw("RELATIONSHIP") {
                    self.expect_kw("KEY")?;
                    Constraint::Key
                } else {
                    return Err(self.expected("`UNIQUE`, `NOT NULL` or `NODE KEY`"));
                };
                AdminKind::CreateConstraint { name, target, kind }
            }
        };
        out.push(Clause::Admin(Admin { kind, span }));
        Ok(())
    }

    // ---- expressions ----

    fn expr(&mut self) -> Res<Expr> {
        let mut lhs = self.xor()?;
        while self.eat_kw("OR") {
            let rhs = self.xor()?;
            lhs = binary(BinOp::Or, lhs, rhs);
        }
        Ok(lhs)
    }

    fn xor(&mut self) -> Res<Expr> {
        let mut lhs = self.and()?;
        while self.eat_kw("XOR") {
            let rhs = self.and()?;
            lhs = binary(BinOp::Xor, lhs, rhs);
        }
        Ok(lhs)
    }

    fn and(&mut self) -> Res<Expr> {
        let mut lhs = self.not()?;
        while self.eat_kw("AND") {
            let rhs = self.not()?;
            lhs = binary(BinOp::And, lhs, rhs);
        }
        Ok(lhs)
    }

    fn not(&mut self) -> Res<Expr> {
        if self.eat_kw("NOT") {
            let inner = self.not()?;
            return Ok(ex(ExprKind::Unary(UnOp::Not, Box::new(inner))));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Res<Expr> {
        let lhs = self.additive()?;
        let op = match self.peek() {
            Tok::Eq => BinOp::Eq,
            Tok::Ne => BinOp::Ne,
            Tok::Lt => BinOp::Lt,
            Tok::Le => BinOp::Le,
            Tok::Gt => BinOp::Gt,
            Tok::Ge => BinOp::Ge,
            Tok::RegexEq => BinOp::Matches,
            _ if self.kw(0, "IN") => BinOp::In,
            _ if self.kw(0, "CONTAINS") => BinOp::Contains,
            _ if self.kw(0, "STARTS") && self.kw(1, "WITH") => {
                self.bump();
                BinOp::StartsWith
            }
            _ if self.kw(0, "ENDS") && self.kw(1, "WITH") => {
                self.bump();
                BinOp::EndsWith
            }
            _ if self.kw(0, "IS") => {
                self.bump();
                let negated = self.eat_kw("NOT");
                self.expect_kw("NULL")?;
                return Ok(ex(ExprKind::IsNull {
                    expr: Box::new(lhs),
                    negated,
                }));
            }
            _ => return Ok(lhs),
        };
        self.bump();
        let mut rhs = self.additive()?;
        let mut all = binary(op, lhs, rhs.clone());
        // `a < b <= c` is `a < b AND b <= c`.
        loop {
            let op = match self.peek() {
                Tok::Eq => BinOp::Eq,
                Tok::Ne => BinOp::Ne,
                Tok::Lt => BinOp::Lt,
                Tok::Le => BinOp::Le,
                Tok::Gt => BinOp::Gt,
                Tok::Ge => BinOp::Ge,
                _ => return Ok(all),
            };
            self.bump();
            let next = self.additive()?;
            all = binary(BinOp::And, all, binary(op, rhs, next.clone()));
            rhs = next;
        }
    }

    fn additive(&mut self) -> Res<Expr> {
        let mut lhs = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => return Ok(lhs),
            };
            self.bump();
            let rhs = self.multiplicative()?;
            lhs = binary(op, lhs, rhs);
        }
    }

    fn multiplicative(&mut self) -> Res<Expr> {
        let mut lhs = self.power()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::Percent => BinOp::Mod,
                _ => return Ok(lhs),
            };
            self.bump();
            let rhs = self.power()?;
            lhs = binary(op, lhs, rhs);
        }
    }

    fn power(&mut self) -> Res<Expr> {
        let mut lhs = self.unary()?;
        while self.eat(&Tok::Caret) {
            let rhs = self.unary()?;
            lhs = binary(BinOp::Pow, lhs, rhs);
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Res<Expr> {
        if self.eat(&Tok::Minus) {
            let inner = self.unary()?;
            return Ok(ex(ExprKind::Unary(UnOp::Neg, Box::new(inner))));
        }
        self.eat(&Tok::Plus);
        self.postfix()
    }

    fn postfix(&mut self) -> Res<Expr> {
        let mut expr = self.primary()?;
        loop {
            if self.eat(&Tok::Dot) {
                let prop = self.name("a property name")?;
                if *self.peek() == Tok::LParen
                    && let Some(prefix) = dotted(&expr)
                {
                    self.bump();
                    expr = self.call_rest(&format!("{prefix}.{prop}"))?;
                    continue;
                }
                expr = ex(ExprKind::Prop(Box::new(expr), id(&prop)));
            } else if self.eat(&Tok::LBracket) {
                let kind = if self.eat(&Tok::DotDot) {
                    ExprKind::Slice(Box::new(expr), None, self.slice_end()?)
                } else {
                    let lo = self.expr()?;
                    if self.eat(&Tok::DotDot) {
                        ExprKind::Slice(Box::new(expr), Some(Box::new(lo)), self.slice_end()?)
                    } else {
                        ExprKind::Index(Box::new(expr), Box::new(lo))
                    }
                };
                self.expect(Tok::RBracket, "`]`")?;
                expr = ex(kind);
            } else if let (ExprKind::Var(name), Tok::Colon, Tok::Ident(_)) =
                (&expr.kind, self.peek(), self.nth(1))
            {
                // `n:Label` as a condition.
                let name = name.clone();
                let labels = self.labels()?;
                expr = ex(ExprKind::HasLabel {
                    expr: Box::new(var(&name)),
                    labels,
                    negated: false,
                });
            } else if let (ExprKind::Var(name), Tok::LBrace) = (&expr.kind, self.peek()) {
                // Map projection `n {.name, .*, key: value, other}`.
                let name = name.clone();
                self.bump();
                let mut items = Vec::new();
                if *self.peek() != Tok::RBrace {
                    loop {
                        if self.eat(&Tok::Dot) {
                            if self.eat(&Tok::Star) {
                                items.push(ProjectionItem::All);
                            } else {
                                items.push(ProjectionItem::Prop(id(&self.name("a property")?)));
                            }
                        } else {
                            let key = id(&self.name("a map projection entry")?);
                            if self.eat(&Tok::Colon) {
                                items.push(ProjectionItem::Pair(key, self.expr()?));
                            } else {
                                items.push(ProjectionItem::Var(key));
                            }
                        }
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                }
                self.expect(Tok::RBrace, "`}`")?;
                expr = ex(ExprKind::MapProjection {
                    var: id(&name),
                    items,
                });
            } else {
                return Ok(expr);
            }
        }
    }

    fn slice_end(&mut self) -> Res<Option<Box<Expr>>> {
        if *self.peek() == Tok::RBracket {
            Ok(None)
        } else {
            Ok(Some(Box::new(self.expr()?)))
        }
    }

    /// Tries to read a relationship pattern here; rewinds if it is not one.
    fn try_pattern(&mut self) -> Option<Path> {
        let (pos, fresh) = (self.pos, self.fresh);
        match self.path() {
            Ok(path) if !path.rels.is_empty() => Some(path),
            _ => {
                self.pos = pos;
                self.fresh = fresh;
                None
            }
        }
    }

    fn primary(&mut self) -> Res<Expr> {
        let span = self.span();
        match self.peek().clone() {
            Tok::Int(n) => {
                self.bump();
                Ok(ex(ExprKind::Int(n)))
            }
            Tok::Float(n) => {
                self.bump();
                Ok(ex(ExprKind::Float(n)))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(ex(ExprKind::Str(s)))
            }
            Tok::Param(p) => {
                self.bump();
                Ok(ex(ExprKind::Param(p)))
            }
            Tok::LParen => {
                // `(a)-[:R]->(b)` used as a condition.
                if let Some(path) = self.try_pattern() {
                    let clauses = self.pattern_clauses(path, None)?;
                    return Ok(ex(ExprKind::Subquery {
                        kind: SubqueryKind::Exists,
                        clauses,
                    }));
                }
                self.bump();
                let inner = self.expr()?;
                self.expect(Tok::RParen, "`)`")?;
                Ok(inner)
            }
            Tok::LBracket => {
                self.bump();
                self.list()
            }
            Tok::LBrace => Ok(ex(ExprKind::Map(self.map()?))),
            Tok::Ident(name) => {
                let upper = name.to_ascii_uppercase();
                let call = *self.nth(1) == Tok::LParen;
                let block = *self.nth(1) == Tok::LBrace;
                match upper.as_str() {
                    "TRUE" | "FALSE" | "NULL" if !call => {
                        self.bump();
                        Ok(ex(match upper.as_str() {
                            "TRUE" => ExprKind::Bool(true),
                            "FALSE" => ExprKind::Bool(false),
                            _ => ExprKind::Null,
                        }))
                    }
                    "CASE" if !call || self.kw(2, "WHEN") => {
                        self.bump();
                        self.case()
                    }
                    "EXISTS" | "COUNT" | "COLLECT" if block => {
                        self.bump();
                        self.bump();
                        let kind = match upper.as_str() {
                            "EXISTS" => SubqueryKind::Exists,
                            "COUNT" => SubqueryKind::Count,
                            _ => SubqueryKind::Collect,
                        };
                        self.block(kind, span)
                    }
                    "EXISTS" if call => {
                        self.bump();
                        self.bump();
                        if let Some(path) = self.try_pattern() {
                            self.expect(Tok::RParen, "`)`")?;
                            let clauses = self.pattern_clauses(path, None)?;
                            return Ok(ex(ExprKind::Subquery {
                                kind: SubqueryKind::Exists,
                                clauses,
                            }));
                        }
                        // `exists(n.prop)` is the old spelling of IS NOT NULL.
                        let inner = self.expr()?;
                        self.expect(Tok::RParen, "`)`")?;
                        Ok(ex(ExprKind::IsNull {
                            expr: Box::new(inner),
                            negated: true,
                        }))
                    }
                    "ANY" | "ALL" | "NONE" | "SINGLE"
                        if call && matches!(self.nth(2), Tok::Ident(_)) && self.kw(3, "IN") =>
                    {
                        self.bump();
                        self.bump();
                        let item = self.name("a variable")?;
                        self.bump();
                        let list = Box::new(self.expr()?);
                        self.expect_kw("WHERE")?;
                        let pred = Box::new(self.expr()?);
                        self.expect(Tok::RParen, "`)`")?;
                        Ok(ex(ExprKind::Quantifier {
                            kind: upper.to_ascii_lowercase(),
                            var: id(&item),
                            list,
                            pred,
                        }))
                    }
                    "REDUCE" if call => {
                        self.bump();
                        self.bump();
                        let acc = id(&self.name("a variable")?);
                        self.expect(Tok::Eq, "`=`")?;
                        let init = Box::new(self.expr()?);
                        self.expect(Tok::Comma, "`,`")?;
                        let item = id(&self.name("a variable")?);
                        self.expect_kw("IN")?;
                        let list = Box::new(self.expr()?);
                        self.expect(Tok::Pipe, "`|`")?;
                        let body = Box::new(self.expr()?);
                        self.expect(Tok::RParen, "`)`")?;
                        Ok(ex(ExprKind::Reduce {
                            acc,
                            init,
                            var: item,
                            list,
                            body,
                        }))
                    }
                    "SHORTESTPATH" | "ALLSHORTESTPATHS" if call => Err(self.unsupported(
                        span,
                        "shortestPath used as a value",
                        "bind it in MATCH: `MATCH p = shortestPath(...)`",
                    )),
                    _ if call => {
                        self.bump();
                        self.bump();
                        self.call_rest(&name)
                    }
                    _ => {
                        self.bump();
                        Ok(var(&name))
                    }
                }
            }
            _ => Err(self.expected("a value")),
        }
    }

    /// A function call, after its `(`.
    fn call_rest(&mut self, name: &str) -> Res<Expr> {
        let mut args = Vec::new();
        let mut distinct = false;
        let mut star = false;
        if self.eat(&Tok::Star) {
            star = true;
        } else if *self.peek() != Tok::RParen {
            distinct = self.eat_kw("DISTINCT");
            loop {
                args.push(self.expr()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        self.expect(Tok::RParen, "`)`")?;
        Ok(ex(ExprKind::Call {
            name: id(name),
            distinct,
            star,
            args,
        }))
    }

    /// A list, list comprehension or pattern comprehension, after its `[`.
    fn list(&mut self) -> Res<Expr> {
        // `[(a)-[:R]->(b) WHERE cond | value]` collects one value per match.
        if *self.peek() == Tok::LParen
            && let Some(path) = self.try_pattern()
        {
            let outer = self.bound.clone();
            let filter = self.filter(std::slice::from_ref(&path))?;
            self.expect(Tok::Pipe, "`|`")?;
            self.see(std::slice::from_ref(&path));
            let value = self.expr();
            self.bound = outer;
            let value = value?;
            self.expect(Tok::RBracket, "`]`")?;
            let span = path.span;
            let mut clauses = self.pattern_clauses(path, filter)?;
            clauses.push(Clause::Return(Projection {
                distinct: false,
                star: false,
                items: vec![Item {
                    expr: value,
                    alias: None,
                }],
                span,
            }));
            return Ok(ex(ExprKind::Subquery {
                kind: SubqueryKind::Collect,
                clauses,
            }));
        }
        if matches!(self.peek(), Tok::Ident(_)) && self.kw(1, "IN") {
            let item = id(&self.name("a variable")?);
            self.bump();
            let list = Box::new(self.expr()?);
            let pred = if self.eat_kw("WHERE") {
                Some(Box::new(self.expr()?))
            } else {
                None
            };
            let value = if self.eat(&Tok::Pipe) {
                Some(Box::new(self.expr()?))
            } else {
                None
            };
            self.expect(Tok::RBracket, "`]`")?;
            return Ok(ex(ExprKind::ListComp {
                var: item,
                list,
                pred,
                value,
            }));
        }
        let mut items = Vec::new();
        if *self.peek() != Tok::RBracket {
            loop {
                items.push(self.expr()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        self.expect(Tok::RBracket, "`]`")?;
        Ok(ex(ExprKind::List(items)))
    }

    fn case(&mut self) -> Res<Expr> {
        let subject = if self.kw(0, "WHEN") {
            None
        } else {
            Some(Box::new(self.expr()?))
        };
        let mut arms = Vec::new();
        while self.eat_kw("WHEN") {
            let when = self.expr()?;
            self.expect_kw("THEN")?;
            arms.push((when, self.expr()?));
        }
        let default = if self.eat_kw("ELSE") {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        self.expect_kw("END")?;
        Ok(ex(ExprKind::Case {
            subject,
            arms,
            default,
        }))
    }

    /// The inside of `EXISTS { }`, `COUNT { }` or `COLLECT { }`, after `{`.
    fn block(&mut self, kind: SubqueryKind, span: Span) -> Res<Expr> {
        let outer = self.bound.clone();
        let mut clauses = if self.at_clause() {
            let mut parts = self.parts(&outer)?;
            if parts.len() != 1 {
                return Err(self.unsupported(
                    span,
                    "a UNION inside a subquery expression",
                    "use a `CALL { ... UNION ... }` subquery instead",
                ));
            }
            parts.remove(0).clauses
        } else {
            let path = self.path()?;
            let filter = self.filter(std::slice::from_ref(&path))?;
            self.pattern_clauses(path, filter)?
        };
        self.bound = outer;
        self.expect(Tok::RBrace, "`}`")?;

        // EXISTS and COUNT only ask whether, or how often, the pattern
        // matches, so a plain RETURN at the end changes nothing.
        if kind != SubqueryKind::Collect
            && matches!(clauses.last(), Some(Clause::Return(p)) if !p.distinct)
        {
            clauses.pop();
        }
        let allowed = |c: &Clause| match kind {
            SubqueryKind::Collect => matches!(
                c,
                Clause::Find(_)
                    | Clause::Hop(_)
                    | Clause::Where { .. }
                    | Clause::Each { .. }
                    | Clause::Keep(_)
                    | Clause::Return(_)
                    | Clause::Sort { .. }
                    | Clause::Skip { .. }
                    | Clause::Limit { .. }
            ),
            _ => matches!(c, Clause::Find(_) | Clause::Hop(_) | Clause::Where { .. }),
        };
        if let Some(bad) = clauses.iter().find(|c| !allowed(c)) {
            return Err(self.unsupported(
                span,
                &format!("`{}` inside this subquery expression", bad.keyword()),
                "Trail's exists(...) and count(...) take only patterns and conditions",
            ));
        }
        Ok(ex(ExprKind::Subquery { kind, clauses }))
    }
}

fn dotted(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Var(name) => Some(name.clone()),
        ExprKind::Prop(base, prop) => Some(format!("{}.{}", dotted(base)?, prop.name)),
        _ => None,
    }
}
