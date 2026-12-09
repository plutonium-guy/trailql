//! Tokens to syntax tree. Stops at the first syntax error: later ones are
//! usually noise caused by the first.

use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::lexer::{KEYWORDS, Kw, Tok, Token, lex};

const CLAUSES: &str = "find, hop, where, keep, return, sort, skip, limit, each, ...";

const NO_ARROWS: &str =
    "Trail has no arrow patterns; write `hop a REL b`, or `hop a out REL b` / `hop a in REL b`";

pub fn parse(src: &str) -> Result<Query, Diagnostic> {
    let toks = lex(src)?;
    let mut p = Parser { src, toks, pos: 0 };
    let parts = p.parts()?;
    if *p.peek() != Tok::Eof {
        return Err(p.unexpected(&format!("a clause ({CLAUSES})")));
    }
    Ok(Query { parts })
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
}

type Res<T> = Result<T, Diagnostic>;

impl Parser<'_> {
    fn nth(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }

    fn peek(&self) -> &Tok {
        self.nth(0)
    }

    fn span(&self) -> Span {
        self.toks[self.pos].span
    }

    fn prev_span(&self) -> Span {
        self.toks[self.pos.saturating_sub(1)].span
    }

    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == tok {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, kw: Kw) -> bool {
        self.eat(&Tok::Kw(kw))
    }

    /// Words that only mean something in one position (`all`, `on`, `path`,
    /// `match`) are not reserved; they are recognised where they apply.
    fn is_word(&self, n: usize, word: &str) -> bool {
        matches!(self.nth(n), Tok::Ident(w) if w == word)
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let hit = self.is_word(0, word);
        if hit {
            self.bump();
        }
        hit
    }

    fn text(&self, span: Span) -> &str {
        &self.src[span.start..span.end]
    }

    /// How the current token reads in an error message.
    fn found(&self) -> String {
        match self.peek() {
            Tok::Eof => "end of query".to_string(),
            _ => format!("`{}`", self.text(self.span())),
        }
    }

    fn unexpected(&self, expected: &str) -> Diagnostic {
        Diagnostic::new(
            "E101",
            self.span(),
            format!("expected {expected}, found {}", self.found()),
        )
    }

    fn expect(&mut self, tok: Tok, expected: &str) -> Res<Span> {
        if *self.peek() == tok {
            Ok(self.bump().span)
        } else {
            Err(self.unexpected(expected))
        }
    }

    fn ident(&mut self, expected: &str) -> Res<Ident> {
        match self.peek() {
            Tok::Ident(name) => {
                let name = name.clone();
                let span = self.bump().span;
                Ok(Ident { name, span })
            }
            Tok::Kw(_) => Err(self.unexpected(expected).hint(format!(
                "{} is a reserved word; wrap it in backticks to use it as a name",
                self.found()
            ))),
            _ => Err(self.unexpected(expected)),
        }
    }

    /// A name where reserved words are harmless: after `.`, or as a map key.
    fn any_name(&mut self, expected: &str) -> Res<Ident> {
        let span = self.span();
        let name = match self.peek() {
            Tok::Ident(name) => name.clone(),
            Tok::Kw(_) => self.text(span).to_string(),
            _ => return Err(self.unexpected(expected)),
        };
        self.bump();
        Ok(Ident { name, span })
    }

    /// `_` stands for "no name".
    fn optional_name(&mut self, expected: &str) -> Res<Option<Ident>> {
        let name = self.ident(expected)?;
        Ok((name.name != "_").then_some(name))
    }

    /// One or more queries joined by `union`, up to the end or a `)`.
    fn parts(&mut self) -> Res<Vec<Part>> {
        let mut parts = Vec::new();
        let mut union_all = false;
        loop {
            let mut clauses = Vec::new();
            while !matches!(self.peek(), Tok::Eof | Tok::RParen | Tok::Kw(Kw::Union)) {
                clauses.push(self.clause()?);
            }
            if clauses.is_empty() {
                let (message, hint) = if parts.is_empty() && *self.peek() != Tok::Kw(Kw::Union) {
                    (
                        "query is empty",
                        "start with `find x: Label` and end with `return ...`",
                    )
                } else {
                    (
                        "`union` needs a query on both sides",
                        "write a full query, ending in `return`, before and after `union`",
                    )
                };
                return Err(Diagnostic::new("E101", self.span(), message).hint(hint));
            }
            let last = self.prev_span().end;
            parts.push(Part {
                clauses,
                union_all,
                end: Span::new(last, last),
            });
            if !self.eat_kw(Kw::Union) {
                return Ok(parts);
            }
            union_all = self.eat_word("all");
        }
    }

    fn clause(&mut self) -> Res<Clause> {
        let start = self.span();

        let optional = self.eat_kw(Kw::Optional);
        let shortest = if self.is_word(0, "all") && *self.nth(1) == Tok::Kw(Kw::Shortest) {
            self.bump();
            self.bump();
            Shortest::All
        } else if self.eat_kw(Kw::Shortest) {
            Shortest::One
        } else {
            Shortest::No
        };
        if optional || shortest != Shortest::No {
            return match self.peek() {
                Tok::Kw(Kw::Hop) => {
                    self.bump();
                    self.hop(start, optional, shortest)
                }
                Tok::Kw(Kw::Find) if shortest == Shortest::No => {
                    self.bump();
                    self.find(start, true)
                }
                _ if shortest != Shortest::No => Err(self.unexpected("`hop` after `shortest`")),
                _ => Err(self.unexpected("`find` or `hop` after `optional`")),
            };
        }

        // `order by` is so common a habit that it is accepted for `sort`.
        if self.is_word(0, "order") && self.is_word(1, "by") {
            self.toks[self.pos + 1].tok = Tok::Kw(Kw::Sort);
            self.pos += 1;
        }

        // Clause words that are not reserved: recognised by what follows.
        if self.is_word(0, "sub") && *self.nth(1) == Tok::LParen {
            return self.sub(start);
        }
        if self.is_word(0, "foreach") {
            return self.foreach(start);
        }
        if self.is_word(0, "load") && self.is_word(1, "csv") {
            return self.load(start);
        }
        if (self.is_word(0, "drop") || self.is_word(0, "show"))
            && matches!(self.nth(1), Tok::Ident(_))
        {
            return self.admin(start);
        }

        let Tok::Kw(kw) = self.peek().clone() else {
            let err = self.unexpected(&format!("a clause ({CLAUSES})"));
            return Err(err.maybe_hint(clause_hint(self.peek())));
        };
        match kw {
            Kw::Find => {
                self.bump();
                self.find(start, false)
            }
            Kw::Hop => {
                self.bump();
                self.hop(start, false, Shortest::No)
            }
            Kw::Where => {
                self.bump();
                let expr = self.expr()?;
                let span = start.to(expr.span);
                Ok(Clause::Where { expr, span })
            }
            Kw::Keep => {
                self.bump();
                Ok(Clause::Keep(self.projection(start)?))
            }
            Kw::Return => {
                self.bump();
                Ok(Clause::Return(self.projection(start)?))
            }
            Kw::Sort => {
                self.bump();
                let mut keys = Vec::new();
                loop {
                    let expr = self.expr()?;
                    let desc = if self.eat_kw(Kw::Desc) {
                        true
                    } else {
                        self.eat_kw(Kw::Asc);
                        false
                    };
                    let nulls_first = if self.eat_word("nulls") {
                        if self.eat_word("first") {
                            Some(true)
                        } else if self.eat_word("last") {
                            Some(false)
                        } else {
                            return Err(self.unexpected("`first` or `last` after `nulls`"));
                        }
                    } else {
                        None
                    };
                    keys.push(SortKey {
                        expr,
                        desc,
                        nulls_first,
                    });
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                Ok(Clause::Sort {
                    keys,
                    span: start.to(self.prev_span()),
                })
            }
            Kw::Skip => {
                self.bump();
                let expr = self.expr()?;
                let span = start.to(expr.span);
                Ok(Clause::Skip { expr, span })
            }
            Kw::Limit => {
                self.bump();
                let expr = self.expr()?;
                let span = start.to(expr.span);
                Ok(Clause::Limit { expr, span })
            }
            Kw::Each => {
                self.bump();
                let var = self.ident("a name for each item")?;
                self.expect(Tok::Kw(Kw::In), "`in` (as in `each x in list`)")?;
                let list = self.expr()?;
                let span = start.to(list.span);
                Ok(Clause::Each { var, list, span })
            }
            Kw::Call => {
                self.bump();
                self.call(start)
            }
            Kw::Create => {
                // `create index ...` / `create constraint ...` are schema
                // commands; `create index: Label` is still a node.
                if (self.is_word(1, "index") || self.is_word(1, "constraint"))
                    && matches!(self.nth(2), Tok::Ident(_))
                {
                    return self.admin(start);
                }
                self.bump();
                Ok(Clause::Create(self.node_spec(start)?))
            }
            Kw::Link => {
                self.bump();
                Ok(Clause::Link(self.link_spec(start)?))
            }
            Kw::Merge => {
                self.bump();
                self.merge(start)
            }
            Kw::Set => {
                self.bump();
                let items = self.set_items()?;
                Ok(Clause::Set {
                    items,
                    span: start.to(self.prev_span()),
                })
            }
            Kw::Remove => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    let var = self.ident("a variable")?;
                    if self.eat(&Tok::Dot) {
                        let prop = self.any_name("a property name after `.`")?;
                        items.push(RemoveItem::Prop { var, prop });
                    } else if *self.peek() == Tok::Colon {
                        let labels = self.labels()?;
                        items.push(RemoveItem::Labels { var, labels });
                    } else {
                        return Err(self.unexpected("`.property` or `: Label`").hint(
                            "`remove` takes off a property or label; to delete the node itself use `delete`",
                        ));
                    }
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                Ok(Clause::Remove {
                    items,
                    span: start.to(self.prev_span()),
                })
            }
            Kw::Detach | Kw::Delete => {
                let detach = self.eat_kw(Kw::Detach);
                self.expect(Tok::Kw(Kw::Delete), "`delete` after `detach`")?;
                let mut exprs = Vec::new();
                loop {
                    exprs.push(self.expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                Ok(Clause::Delete {
                    detach,
                    exprs,
                    span: start.to(self.prev_span()),
                })
            }
            _ => {
                let err = self.unexpected(&format!("a clause ({CLAUSES})"));
                Err(err.maybe_hint(clause_hint(self.peek())))
            }
        }
    }

    /// `: A & B`, or nothing.
    fn labels(&mut self) -> Res<Vec<Ident>> {
        let mut labels = Vec::new();
        if self.eat(&Tok::Colon) {
            loop {
                labels.push(self.ident("a label")?);
                if !self.eat(&Tok::Amp) {
                    break;
                }
            }
            if *self.peek() == Tok::Colon {
                return Err(self
                    .unexpected("`&` between labels")
                    .hint("join several labels with `&`, e.g. `p: Person & Actor`"));
            }
        }
        Ok(labels)
    }

    fn find(&mut self, start: Span, optional: bool) -> Res<Clause> {
        if *self.peek() == Tok::LParen {
            return Err(self
                .unexpected("a variable name")
                .hint("Trail has no `(x:Label)` patterns; write `find x: Label`"));
        }
        let var = self.ident("a variable name")?;
        let labels = self.labels()?;
        let props = self.props()?;
        Ok(Clause::Find(Find {
            optional,
            var,
            labels,
            props,
            span: start.to(self.prev_span()),
        }))
    }

    fn hop(&mut self, start: Span, optional: bool, shortest: Shortest) -> Res<Clause> {
        if *self.peek() == Tok::LParen {
            return Err(self.unexpected("a variable name").hint(NO_ARROWS));
        }
        let from = self.ident("the variable to hop from")?;
        let from_labels = self.labels()?;
        let from_props = self.props()?;

        let dir = match self.peek() {
            Tok::Kw(Kw::Out) => Some(Dir::Out),
            Tok::Kw(Kw::In) => Some(Dir::In),
            Tok::Kw(Kw::Any) => Some(Dir::Any),
            _ => None,
        };
        if dir.is_some() {
            self.bump();
        }

        if matches!(
            self.peek(),
            Tok::Minus | Tok::Lt | Tok::Gt | Tok::LBracket | Tok::LParen
        ) {
            return Err(self.unexpected("a relationship type").hint(NO_ARROWS));
        }
        let mut types = vec![self.ident("a relationship type")?];
        while self.eat(&Tok::Pipe) {
            types.push(self.ident("a relationship type")?);
        }

        let rel_var = if self.eat_kw(Kw::As) {
            Some(self.ident("a name for the relationship")?)
        } else {
            None
        };

        let range = if self.eat(&Tok::Star) {
            Some(self.range()?)
        } else {
            None
        };

        if matches!(self.peek(), Tok::Minus | Tok::Gt | Tok::LParen) {
            return Err(self.unexpected("the variable to hop to").hint(NO_ARROWS));
        }
        let to = self.optional_name("the variable to hop to (or `_` for none)")?;
        let to_labels = self.labels()?;
        let to_props = self.props()?;
        // `hop o CONTAINS p as line`: the relationship's name is also
        // accepted at the end, where people tend to put it.
        let rel_var = match rel_var {
            None if *self.peek() == Tok::Kw(Kw::As) => {
                self.bump();
                Some(self.ident("a name for the relationship")?)
            }
            other => other,
        };

        let path = if self.is_word(0, "path") && matches!(self.nth(1), Tok::Ident(_)) {
            self.bump();
            Some(self.ident("a name for the path")?)
        } else {
            None
        };

        Ok(Clause::Hop(Hop {
            optional,
            shortest,
            from,
            from_labels,
            from_props,
            dir,
            types,
            rel_var,
            range,
            to,
            to_labels,
            to_props,
            path,
            span: start.to(self.prev_span()),
        }))
    }

    fn range(&mut self) -> Res<Range> {
        let min = self.bound()?;
        if self.eat(&Tok::DotDot) {
            let max = self.bound()?;
            if let (Some(lo), Some(hi)) = (min, max)
                && lo > hi
            {
                return Err(Diagnostic::new(
                    "E101",
                    self.prev_span(),
                    format!("hop range {lo}..{hi} is backwards"),
                )
                .hint(format!("write `*{hi}..{lo}`")));
            }
            Ok(Range { min, max })
        } else {
            // `*` alone is unbounded; `*3` is exactly three hops.
            Ok(Range { min, max: min })
        }
    }

    fn bound(&mut self) -> Res<Option<u32>> {
        let Tok::Int(text) = self.peek() else {
            return Ok(None);
        };
        let Ok(n) = text.parse::<u32>() else {
            return Err(Diagnostic::new(
                "E101",
                self.span(),
                "hop count is too large",
            ));
        };
        self.bump();
        Ok(Some(n))
    }

    fn projection(&mut self, start: Span) -> Res<Projection> {
        let distinct = self.eat_kw(Kw::Distinct);
        let star = self.eat(&Tok::Star);
        let mut items = Vec::new();
        if !star || self.eat(&Tok::Comma) {
            loop {
                let expr = self.expr()?;
                let alias = if self.eat_kw(Kw::As) {
                    Some(self.ident("a name after `as`")?)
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
            span: start.to(self.prev_span()),
        })
    }

    fn call(&mut self, start: Span) -> Res<Clause> {
        let first = self.ident("a procedure name")?;
        let mut name = first.name;
        while self.eat(&Tok::Dot) {
            name.push('.');
            name.push_str(&self.any_name("a procedure name after `.`")?.name);
        }
        let name = Ident {
            name,
            span: first.span.to(self.prev_span()),
        };
        self.expect(Tok::LParen, "`(` after the procedure name")?;
        let mut args = Vec::new();
        if *self.peek() != Tok::RParen {
            loop {
                args.push(self.expr()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        self.expect(Tok::RParen, "`)`")?;

        let mut yields = Vec::new();
        if self.eat_kw(Kw::Yield) {
            loop {
                let field = self.ident("a result field to yield")?;
                let alias = if self.eat_kw(Kw::As) {
                    Some(self.ident("a name after `as`")?)
                } else {
                    None
                };
                yields.push((field, alias));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        Ok(Clause::Call(Call {
            name,
            args,
            yields,
            span: start.to(self.prev_span()),
        }))
    }

    /// `{key: value, ...}` if one starts here.
    fn props(&mut self) -> Res<Props> {
        if self.eat(&Tok::LBrace) {
            self.map_entries()
        } else {
            Ok(Vec::new())
        }
    }

    /// The rest of a map after its `{`.
    fn map_entries(&mut self) -> Res<Props> {
        let mut entries = Vec::new();
        if !self.eat(&Tok::RBrace) {
            loop {
                let key = match self.peek() {
                    Tok::Str(s) => {
                        let name = s.clone();
                        let span = self.bump().span;
                        Ident { name, span }
                    }
                    _ => self.any_name("a property name")?,
                };
                self.expect(Tok::Colon, "`:` after the property name")?;
                entries.push((key, self.expr()?));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RBrace, "`}`")?;
        }
        Ok(entries)
    }

    fn node_spec(&mut self, start: Span) -> Res<NodeSpec> {
        if *self.peek() == Tok::LParen {
            return Err(self.unexpected("a variable name").hint(
                "Trail has no `(x:Label {..})` patterns; write `create x: Label {prop: value}`",
            ));
        }
        let var = self.optional_name("a variable name (or `_` for none)")?;
        let labels = self.labels()?;
        let props = self.props()?;
        Ok(NodeSpec {
            var,
            labels,
            props,
            span: start.to(self.prev_span()),
        })
    }

    fn link_spec(&mut self, start: Span) -> Res<Link> {
        let from = self.ident("the node the relationship starts at")?;
        if matches!(self.peek(), Tok::Kw(Kw::Out | Kw::In | Kw::Any)) {
            return Err(self.unexpected("a relationship type").hint(
                "`link a REL b` always creates a -> b; to point the other way, swap the two names",
            ));
        }
        if matches!(self.peek(), Tok::Minus | Tok::Lt | Tok::LBracket) {
            return Err(self
                .unexpected("a relationship type")
                .hint("Trail has no arrow patterns; write `link a REL b` to create a -> b"));
        }
        let ty = self.ident("a relationship type")?;
        let rel_var = if self.eat_kw(Kw::As) {
            Some(self.ident("a name for the relationship")?)
        } else {
            None
        };
        let to = self.ident("the node the relationship ends at")?;
        if *self.peek() == Tok::Colon {
            return Err(self.unexpected("the next clause").hint(
                "`link` joins two nodes that already exist; bind or `create` the node first",
            ));
        }
        let props = self.props()?;
        Ok(Link {
            from,
            ty,
            rel_var,
            to,
            props,
            span: start.to(self.prev_span()),
        })
    }

    fn merge(&mut self, start: Span) -> Res<Clause> {
        let target = if self.eat_kw(Kw::Link) {
            MergeTarget::Link(self.link_spec(start)?)
        } else {
            MergeTarget::Node(self.node_spec(start)?)
        };
        let mut on_create = Vec::new();
        let mut on_match = Vec::new();
        while self.eat_word("on") {
            let slot = if self.eat_kw(Kw::Create) {
                &mut on_create
            } else if self.eat_word("match") {
                &mut on_match
            } else {
                return Err(self.unexpected("`create` or `match` after `on`"));
            };
            self.expect(Tok::Kw(Kw::Set), "`set`")?;
            let items = self.set_items()?;
            slot.extend(items);
        }
        Ok(Clause::Merge(Merge {
            target,
            on_create,
            on_match,
            span: start.to(self.prev_span()),
        }))
    }

    fn set_items(&mut self) -> Res<Vec<SetItem>> {
        let mut items = Vec::new();
        loop {
            let var = self.ident("a variable")?;
            let item = if self.eat(&Tok::Dot) {
                let prop = self.any_name("a property name after `.`")?;
                self.expect(Tok::Eq, "`=`")?;
                let value = self.expr()?;
                SetItem::Prop { var, prop, value }
            } else if self.eat(&Tok::PlusEq) {
                let value = self.expr()?;
                SetItem::Update { var, value }
            } else if self.eat(&Tok::Eq) {
                let value = self.expr()?;
                SetItem::Replace { var, value }
            } else if *self.peek() == Tok::Colon {
                let labels = self.labels()?;
                SetItem::Labels { var, labels }
            } else {
                return Err(self.unexpected("`.property = value`, `+= {...}` or `: Label`"));
            };
            items.push(item);
            if !self.eat(&Tok::Comma) {
                return Ok(items);
            }
        }
    }

    // Expressions, loosest binding first.

    fn expr(&mut self) -> Res<Expr> {
        let mut lhs = self.xor()?;
        while self.eat_kw(Kw::Or) {
            let rhs = self.xor()?;
            lhs = binary(BinOp::Or, lhs, rhs);
        }
        Ok(lhs)
    }

    fn xor(&mut self) -> Res<Expr> {
        let mut lhs = self.and()?;
        while self.eat_kw(Kw::Xor) {
            let rhs = self.and()?;
            lhs = binary(BinOp::Xor, lhs, rhs);
        }
        Ok(lhs)
    }

    fn and(&mut self) -> Res<Expr> {
        let mut lhs = self.not()?;
        while self.eat_kw(Kw::And) {
            let rhs = self.not()?;
            lhs = binary(BinOp::And, lhs, rhs);
        }
        Ok(lhs)
    }

    fn not(&mut self) -> Res<Expr> {
        let start = self.span();
        if self.eat_kw(Kw::Not) {
            let inner = self.not()?;
            let span = start.to(inner.span);
            return Ok(Expr {
                kind: ExprKind::Unary(UnOp::Not, Box::new(inner)),
                span,
            });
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
            Tok::Kw(Kw::In) => BinOp::In,
            Tok::Kw(Kw::Contains) => BinOp::Contains,
            Tok::Kw(Kw::Matches) | Tok::RegexEq => BinOp::Matches,
            Tok::Kw(Kw::Starts) => {
                self.bump();
                self.expect(Tok::Kw(Kw::With), "`with` after `starts`")?;
                let rhs = self.additive()?;
                return Ok(binary(BinOp::StartsWith, lhs, rhs));
            }
            Tok::Kw(Kw::Ends) => {
                self.bump();
                self.expect(Tok::Kw(Kw::With), "`with` after `ends`")?;
                let rhs = self.additive()?;
                return Ok(binary(BinOp::EndsWith, lhs, rhs));
            }
            Tok::Kw(Kw::Not) if *self.nth(1) == Tok::Kw(Kw::In) => {
                self.bump();
                self.bump();
                let rhs = self.additive()?;
                let inner = binary(BinOp::In, lhs, rhs);
                let span = inner.span;
                return Ok(Expr {
                    kind: ExprKind::Unary(UnOp::Not, Box::new(inner)),
                    span,
                });
            }
            Tok::Kw(Kw::Is) => {
                self.bump();
                let negated = self.eat_kw(Kw::Not);
                if self.eat_kw(Kw::Null) {
                    let span = lhs.span.to(self.prev_span());
                    return Ok(Expr {
                        kind: ExprKind::IsNull {
                            expr: Box::new(lhs),
                            negated,
                        },
                        span,
                    });
                }
                let mut labels = vec![self.ident("`null` or a label after `is`")?];
                while self.eat(&Tok::Amp) {
                    labels.push(self.ident("a label")?);
                }
                let span = lhs.span.to(self.prev_span());
                return Ok(Expr {
                    kind: ExprKind::HasLabel {
                        expr: Box::new(lhs),
                        labels,
                        negated,
                    },
                    span,
                });
            }
            _ => return Ok(lhs),
        };
        self.bump();
        let rhs = self.additive()?;
        Ok(binary(op, lhs, rhs))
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
        let start = self.span();
        if self.eat(&Tok::Minus) {
            let inner = self.unary()?;
            let span = start.to(inner.span);
            return Ok(Expr {
                kind: ExprKind::Unary(UnOp::Neg, Box::new(inner)),
                span,
            });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Res<Expr> {
        let mut expr = self.primary()?;
        loop {
            if self.eat(&Tok::Dot) {
                let prop = self.any_name("a property name after `.`")?;
                let span = expr.span.to(prop.span);
                // `a.b.c(` is a namespaced function, not a property.
                if *self.peek() == Tok::LParen
                    && let Some(prefix) = dotted(&expr)
                {
                    self.bump();
                    let name = Ident {
                        name: format!("{prefix}.{}", prop.name),
                        span,
                    };
                    expr = self.call_rest(name)?;
                    continue;
                }
                expr = Expr {
                    kind: ExprKind::Prop(Box::new(expr), prop),
                    span,
                };
            } else if self.starts_map_projection(&expr) {
                let ExprKind::Var(name) = &expr.kind else {
                    unreachable!("checked by starts_map_projection");
                };
                let var = Ident {
                    name: name.clone(),
                    span: expr.span,
                };
                self.bump();
                let mut items = Vec::new();
                if *self.peek() != Tok::RBrace {
                    loop {
                        if self.eat(&Tok::Dot) {
                            if self.eat(&Tok::Star) {
                                items.push(ProjectionItem::All);
                            } else {
                                items.push(ProjectionItem::Prop(
                                    self.any_name("a property name after `.`")?,
                                ));
                            }
                        } else {
                            let key = self.any_name("`.property`, `key: value` or a variable")?;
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
                let end = self.expect(Tok::RBrace, "`}`")?;
                expr = Expr {
                    kind: ExprKind::MapProjection { var, items },
                    span: expr.span.to(end),
                };
            } else if self.eat(&Tok::LBracket) {
                let kind = if self.eat(&Tok::DotDot) {
                    let hi = self.slice_end()?;
                    ExprKind::Slice(Box::new(expr.clone()), None, hi)
                } else {
                    let lo = self.expr()?;
                    if self.eat(&Tok::DotDot) {
                        let hi = self.slice_end()?;
                        ExprKind::Slice(Box::new(expr.clone()), Some(Box::new(lo)), hi)
                    } else {
                        ExprKind::Index(Box::new(expr.clone()), Box::new(lo))
                    }
                };
                let end = self.expect(Tok::RBracket, "`]`")?;
                expr = Expr {
                    kind,
                    span: expr.span.to(end),
                };
            } else {
                return Ok(expr);
            }
        }
    }

    /// `p {.name, ...}`: a `{` straight after a variable, opening with
    /// something only a projection can open with.
    fn starts_map_projection(&self, base: &Expr) -> bool {
        if *self.peek() != Tok::LBrace || !matches!(base.kind, ExprKind::Var(_)) {
            return false;
        }
        let named = matches!(self.nth(1), Tok::Ident(_) | Tok::Kw(_));
        match self.nth(1) {
            Tok::Dot | Tok::RBrace => true,
            _ => named && matches!(self.nth(2), Tok::Colon | Tok::Comma | Tok::RBrace),
        }
    }

    fn slice_end(&mut self) -> Res<Option<Box<Expr>>> {
        if *self.peek() == Tok::RBracket {
            Ok(None)
        } else {
            Ok(Some(Box::new(self.expr()?)))
        }
    }

    fn starts_pattern(&self, n: usize) -> bool {
        matches!(
            self.nth(n),
            Tok::Kw(Kw::Find | Kw::Hop | Kw::Optional | Kw::Shortest)
        )
    }

    fn primary(&mut self) -> Res<Expr> {
        let span = self.span();
        let kind = match self.peek().clone() {
            Tok::Int(n) => ExprKind::Int(n),
            Tok::Float(n) => ExprKind::Float(n),
            Tok::Str(s) => ExprKind::Str(s),
            Tok::Param(p) => ExprKind::Param(p),
            Tok::Kw(Kw::True) => ExprKind::Bool(true),
            Tok::Kw(Kw::False) => ExprKind::Bool(false),
            Tok::Kw(Kw::Null) => ExprKind::Null,
            Tok::LParen => {
                self.bump();
                let inner = self.expr()?;
                let end = self.expect(Tok::RParen, "`)`")?;
                return Ok(Expr {
                    kind: inner.kind,
                    span: span.to(end),
                });
            }
            Tok::LBracket => {
                self.bump();
                return self.list(span);
            }
            Tok::LBrace => {
                self.bump();
                let entries = self.map_entries()?;
                return Ok(Expr {
                    kind: ExprKind::Map(entries),
                    span: span.to(self.prev_span()),
                });
            }
            Tok::Kw(Kw::Case) => {
                self.bump();
                return self.case(span);
            }
            Tok::Kw(Kw::Exists) => {
                self.bump();
                self.expect(Tok::LParen, "`(` after `exists`")?;
                if !self.starts_pattern(0) {
                    return Err(self.unexpected("`hop` or `find`").hint(
                        "`exists(...)` takes a pattern, e.g. `exists(hop p ACTED_IN _)`; to test a property use `p.prop is not null`",
                    ));
                }
                return self.subquery(SubqueryKind::Exists, span);
            }
            Tok::Kw(Kw::Any) if *self.nth(1) == Tok::LParen => {
                self.bump();
                self.bump();
                return self.quantifier("any", span);
            }
            Tok::Ident(name) => {
                self.bump();
                if *self.peek() != Tok::LParen {
                    return Ok(Expr {
                        kind: ExprKind::Var(name),
                        span,
                    });
                }
                self.bump();
                let is_quantifier = matches!(name.as_str(), "all" | "none" | "single")
                    && matches!(self.peek(), Tok::Ident(_))
                    && *self.nth(1) == Tok::Kw(Kw::In);
                if is_quantifier {
                    return self.quantifier(&name, span);
                }
                if name == "count" && self.starts_pattern(0) {
                    return self.subquery(SubqueryKind::Count, span);
                }
                if name == "collect" && self.starts_pattern(0) {
                    return self.subquery(SubqueryKind::Collect, span);
                }
                if name == "reduce"
                    && matches!(self.peek(), Tok::Ident(_))
                    && *self.nth(1) == Tok::Eq
                {
                    return self.reduce(span);
                }
                return self.call_rest(Ident { name, span });
            }
            _ => return Err(self.unexpected("a value")),
        };
        self.bump();
        Ok(Expr { kind, span })
    }

    /// A function call, after its `(`.
    fn call_rest(&mut self, name: Ident) -> Res<Expr> {
        let mut args = Vec::new();
        let mut distinct = false;
        let mut star = false;
        if self.eat(&Tok::Star) {
            star = true;
        } else if *self.peek() != Tok::RParen {
            distinct = self.eat_kw(Kw::Distinct);
            loop {
                args.push(self.expr()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
        }
        let end = self.expect(Tok::RParen, "`)`")?;
        let span = name.span.to(end);
        Ok(Expr {
            kind: ExprKind::Call {
                name,
                distinct,
                star,
                args,
            },
            span,
        })
    }

    /// A list literal or comprehension, after its `[`.
    fn list(&mut self, start: Span) -> Res<Expr> {
        if matches!(self.peek(), Tok::Ident(_)) && *self.nth(1) == Tok::Kw(Kw::In) {
            let var = self.ident("a name")?;
            self.bump();
            let list = Box::new(self.expr()?);
            let pred = if self.eat_kw(Kw::Where) {
                Some(Box::new(self.expr()?))
            } else {
                None
            };
            let value = if self.eat(&Tok::Pipe) {
                Some(Box::new(self.expr()?))
            } else {
                None
            };
            let end = self.expect(Tok::RBracket, "`]`")?;
            return Ok(Expr {
                kind: ExprKind::ListComp {
                    var,
                    list,
                    pred,
                    value,
                },
                span: start.to(end),
            });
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
        let end = self.expect(Tok::RBracket, "`]`")?;
        Ok(Expr {
            kind: ExprKind::List(items),
            span: start.to(end),
        })
    }

    /// `case [subject] when a then b ... [else c] end`, after `case`.
    fn case(&mut self, start: Span) -> Res<Expr> {
        let subject = if *self.peek() == Tok::Kw(Kw::When) {
            None
        } else {
            Some(Box::new(self.expr()?))
        };
        let mut arms = Vec::new();
        while self.eat_kw(Kw::When) {
            let when = self.expr()?;
            self.expect(Tok::Kw(Kw::Then), "`then`")?;
            arms.push((when, self.expr()?));
        }
        if arms.is_empty() {
            return Err(self.unexpected("`when`"));
        }
        let default = if self.eat_kw(Kw::Else) {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        let end = self.expect(Tok::Kw(Kw::End), "`when`, `else` or `end`")?;
        Ok(Expr {
            kind: ExprKind::Case {
                subject,
                arms,
                default,
            },
            span: start.to(end),
        })
    }

    /// `x in list where pred)`, after the `(`.
    fn quantifier(&mut self, kind: &str, start: Span) -> Res<Expr> {
        let var = self.ident("a name for each item")?;
        self.expect(Tok::Kw(Kw::In), "`in`")?;
        let list = Box::new(self.expr()?);
        if *self.peek() != Tok::Kw(Kw::Where) {
            return Err(self
                .unexpected("`where`")
                .hint(format!("write `{kind}(x in list where <condition>)`")));
        }
        self.bump();
        let pred = Box::new(self.expr()?);
        let end = self.expect(Tok::RParen, "`)`")?;
        Ok(Expr {
            kind: ExprKind::Quantifier {
                kind: kind.to_string(),
                var,
                list,
                pred,
            },
            span: start.to(end),
        })
    }

    /// The pattern inside `exists(...)`, `count(...)` or `collect(...)`,
    /// after the `(`.
    fn subquery(&mut self, kind: SubqueryKind, start: Span) -> Res<Expr> {
        let (outer, allowed) = match kind {
            SubqueryKind::Exists => ("exists", "only `find`, `hop` and `where` go inside"),
            SubqueryKind::Count => ("count", "only `find`, `hop` and `where` go inside"),
            SubqueryKind::Collect => (
                "collect",
                "inside go `find`, `hop`, `where`, `each`, `keep`, then `return` of one value (and `sort`, `skip`, `limit`)",
            ),
        };
        let mut clauses = Vec::new();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            let clause = self.clause()?;
            let pattern = matches!(
                clause,
                Clause::Find(_) | Clause::Hop(_) | Clause::Where { .. }
            );
            let shaping = matches!(
                clause,
                Clause::Each { .. }
                    | Clause::Keep(_)
                    | Clause::Return(_)
                    | Clause::Sort { .. }
                    | Clause::Skip { .. }
                    | Clause::Limit { .. }
            );
            if !pattern && !(kind == SubqueryKind::Collect && shaping) {
                return Err(Diagnostic::new(
                    "E101",
                    clause.span(),
                    format!(
                        "`{}` cannot be used inside `{outer}(...)`",
                        clause.keyword()
                    ),
                )
                .hint(allowed));
            }
            clauses.push(clause);
        }
        let end = self.expect(Tok::RParen, "`)`")?;
        Ok(Expr {
            kind: ExprKind::Subquery { kind, clauses },
            span: start.to(end),
        })
    }

    /// `acc = init, x in list | body)`, after `reduce(`.
    fn reduce(&mut self, start: Span) -> Res<Expr> {
        let acc = self.ident("a name for the running value")?;
        self.expect(Tok::Eq, "`=`")?;
        let init = Box::new(self.expr()?);
        self.expect(Tok::Comma, "`,`")?;
        let var = self.ident("a name for each item")?;
        self.expect(Tok::Kw(Kw::In), "`in`")?;
        let list = Box::new(self.expr()?);
        if !self.eat(&Tok::Pipe) {
            return Err(self
                .unexpected("`|`")
                .hint("write `reduce(total = 0, x in xs | total + x)`"));
        }
        let body = Box::new(self.expr()?);
        let end = self.expect(Tok::RParen, "`)`")?;
        Ok(Expr {
            kind: ExprKind::Reduce {
                acc,
                init,
                var,
                list,
                body,
            },
            span: start.to(end),
        })
    }

    /// `sub ( <query> [union <query>] ) [batch [n]]`
    fn sub(&mut self, start: Span) -> Res<Clause> {
        self.bump();
        self.bump();
        let parts = self.parts()?;
        self.expect(Tok::RParen, "`)` to close `sub (`")?;
        let batch = if self.eat_word("batch") {
            Some(self.bound()?)
        } else {
            None
        };
        Ok(Clause::Sub(Sub {
            parts,
            batch,
            span: start.to(self.prev_span()),
        }))
    }

    /// `foreach x in list do ( <write clauses> )`
    fn foreach(&mut self, start: Span) -> Res<Clause> {
        self.bump();
        let var = self.ident("a name for each item")?;
        self.expect(Tok::Kw(Kw::In), "`in`")?;
        let list = self.expr()?;
        if !self.eat_word("do") {
            return Err(self
                .unexpected("`do`")
                .hint("write `foreach x in list do ( set x.seen = true )`"));
        }
        self.expect(Tok::LParen, "`(` after `do`")?;
        let mut body = Vec::new();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            body.push(self.clause()?);
        }
        self.expect(Tok::RParen, "`)` to close `foreach`")?;
        Ok(Clause::Foreach(Foreach {
            var,
            list,
            body,
            span: start.to(self.prev_span()),
        }))
    }

    /// `load csv <url> as row [without headers] [separator ";"]`
    fn load(&mut self, start: Span) -> Res<Clause> {
        self.bump();
        self.bump();
        let url = self.expr()?;
        if !self.eat_kw(Kw::As) {
            return Err(self
                .unexpected("`as`")
                .hint("write `load csv \"file:///data.csv\" as row`"));
        }
        let var = self.ident("a name for each row")?;
        let mut headers = true;
        let mut separator = None;
        loop {
            if self.is_word(0, "without") && self.is_word(1, "headers") {
                self.bump();
                self.bump();
                headers = false;
            } else if self.is_word(0, "separator") {
                self.bump();
                let Tok::Str(text) = self.peek().clone() else {
                    return Err(self.unexpected("the separator as a string, e.g. `\";\"`"));
                };
                self.bump();
                separator = Some(text);
            } else {
                break;
            }
        }
        Ok(Clause::Load(Load {
            url,
            var,
            headers,
            separator,
            span: start.to(self.prev_span()),
        }))
    }

    /// Schema commands: indexes and constraints.
    fn admin(&mut self, start: Span) -> Res<Clause> {
        let kind = if self.eat_kw(Kw::Create) {
            let is_index = self.eat_word("index");
            if !is_index {
                self.bump();
            }
            let name = if self.is_word(0, "on") {
                None
            } else {
                Some(self.ident("a name, or `on`")?)
            };
            if !self.eat_word("on") {
                return Err(self
                    .unexpected("`on`")
                    .hint("write `create index [name] on Label (property)`"));
            }
            let is_rel = self.eat_kw(Kw::Link);
            let target = self.ident(if is_rel {
                "a relationship type"
            } else {
                "a label"
            })?;
            self.expect(Tok::LParen, "`(` and the property names")?;
            let mut props = Vec::new();
            loop {
                props.push(self.any_name("a property name")?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RParen, "`)`")?;
            let target = IndexTarget {
                is_rel,
                name: target,
                props,
            };
            if is_index {
                AdminKind::CreateIndex { name, target }
            } else {
                let kind = if self.eat_word("unique") {
                    Constraint::Unique
                } else if self.eat_word("required") {
                    Constraint::Required
                } else if self.eat_word("key") {
                    Constraint::Key
                } else {
                    return Err(self.unexpected("`unique`, `required` or `key`"));
                };
                AdminKind::CreateConstraint { name, target, kind }
            }
        } else if self.eat_word("drop") {
            if self.eat_word("index") {
                AdminKind::DropIndex(self.ident("the index name")?)
            } else if self.eat_word("constraint") {
                AdminKind::DropConstraint(self.ident("the constraint name")?)
            } else {
                return Err(self.unexpected("`index` or `constraint` after `drop`"));
            }
        } else {
            self.bump();
            if self.eat_word("indexes") || self.eat_word("index") {
                AdminKind::ShowIndexes
            } else if self.eat_word("constraints") || self.eat_word("constraint") {
                AdminKind::ShowConstraints
            } else {
                return Err(self.unexpected("`indexes` or `constraints`"));
            }
        };
        Ok(Clause::Admin(Admin {
            kind,
            span: start.to(self.prev_span()),
        }))
    }
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    let span = lhs.span.to(rhs.span);
    Expr {
        kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
        span,
    }
}

/// `a.b` for a chain of plain names, which may be a function namespace.
fn dotted(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Var(name) => Some(name.clone()),
        ExprKind::Prop(base, prop) => Some(format!("{}.{}", dotted(base)?, prop.name)),
        _ => None,
    }
}

/// Point someone writing Cypher (or shouting keywords) at the Trail spelling.
fn clause_hint(tok: &Tok) -> Option<String> {
    let word = match tok {
        Tok::Ident(word) => word,
        Tok::Kw(Kw::With) => return Some("to carry values forward, use `keep`".to_string()),
        Tok::Kw(Kw::And | Kw::Or) => return Some("a condition must follow `where`".to_string()),
        Tok::Kw(Kw::As) => {
            return Some("`as` names a value in `keep` or `return`".to_string());
        }
        _ => return None,
    };
    let lower = word.to_lowercase();
    let trail = match lower.as_str() {
        "match" => {
            return Some(
                "in Trail, write `find x: Label` to bind a node and `hop a REL b` to follow a relationship"
                    .to_string(),
            );
        }
        "with" => "keep",
        "order" => "sort",
        "select" => "return",
        "unwind" => "each x in list",
        "foreach" => "each x in list",
        _ => {
            if *word != lower && KEYWORDS.iter().any(|(k, _)| *k == lower) {
                return Some(format!("keywords are lowercase: write `{lower}`"));
            }
            return None;
        }
    };
    Some(format!("in Trail, write `{trail}`"))
}
