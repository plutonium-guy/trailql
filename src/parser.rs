//! Tokens to syntax tree. Stops at the first syntax error: later ones are
//! usually noise caused by the first.

use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::lexer::{KEYWORDS, Kw, Tok, Token, lex};

const CLAUSES: &str = "from, join, where, select, order by, limit, offset, each, ...";

const NO_ARROWS: &str =
    "Trail has no arrow patterns; write `join a REL b`, or `join a out REL b` / `join a in REL b`";

pub fn parse(src: &str) -> Result<Query, Diagnostic> {
    let toks = lex(src)?;
    let mut p = Parser {
        src,
        toks,
        pos: 0,
        selects: Vec::new(),
        pending: Vec::new(),
    };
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
    /// Where each projection written as `select` starts. Whether one is the
    /// query's result or an intermediate step depends on what follows it.
    selects: Vec<usize>,
    /// Further steps of a chained `join`, waiting to follow its first.
    pending: Vec<Clause>,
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
                self.clause_into(&mut clauses)?;
            }
            let clauses = self.arrange(clauses);
            if clauses.is_empty() {
                let (message, hint) = if parts.is_empty() && *self.peek() != Tok::Kw(Kw::Union) {
                    (
                        "query is empty",
                        "start with `from x: Label` and end with `select ...`",
                    )
                } else {
                    (
                        "`union` needs a query on both sides",
                        "write a full query, ending in `select`, before and after `union`",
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

    /// Parses one clause; a chained `join` adds one clause per step.
    fn clause_into(&mut self, out: &mut Vec<Clause>) -> Res<()> {
        let clause = self.clause()?;
        out.push(clause);
        out.append(&mut self.pending);
        Ok(())
    }

    /// Settles what the clauses of one query mean where that depends on
    /// their neighbours.
    fn arrange(&self, mut list: Vec<Clause>) -> Vec<Clause> {
        let selects = &self.selects;
        let is_select =
            |c: &Clause| matches!(c, Clause::Return(p) if selects.contains(&p.span.start));
        let is_tail = |c: &Clause| {
            matches!(
                c,
                Clause::GroupBy { .. }
                    | Clause::Having { .. }
                    | Clause::Sort { .. }
                    | Clause::Skip { .. }
                    | Clause::Limit { .. }
            )
        };

        // SQL order, `select ... from ... where ...`: the `select` belongs
        // after the matching. Read as a pipeline such a query would return
        // nothing, so there is only one thing it can mean.
        if list.len() > 1
            && is_select(&list[0])
            && matches!(
                list[1],
                Clause::Find(_) | Clause::Hop(_) | Clause::Repeat(_)
            )
            && !list[1..].iter().any(|c| {
                c.is_write() || matches!(c, Clause::Keep(_) | Clause::Return(_) | Clause::Sub(_))
            })
        {
            let select = list.remove(0);
            let at = list.iter().position(is_tail).unwrap_or(list.len());
            list.insert(at, select);
        }

        // A `select` is the result when only its own trimmings follow it;
        // anywhere else it is a step that carries values forward.
        for i in 0..list.len() {
            let last = list[i + 1..]
                .iter()
                .all(|c| is_tail(c) || matches!(c, Clause::Where { .. }));
            if is_select(&list[i]) && !last {
                let Clause::Return(p) = list.remove(i) else {
                    unreachable!("is_select matched a return");
                };
                list.insert(i, Clause::Keep(p));
            }
        }

        // A filter on a step is a plain `where`; on the result it is `having`.
        let mut result: Option<bool> = None;
        for clause in &mut list {
            match clause {
                Clause::Keep(_) => result = Some(false),
                Clause::Return(_) => result = Some(true),
                Clause::Having { expr, span } if result == Some(false) => {
                    *clause = Clause::Where {
                        expr: expr.clone(),
                        span: *span,
                    };
                }
                Clause::Where { expr, span } if result == Some(true) => {
                    *clause = Clause::Having {
                        expr: expr.clone(),
                        span: *span,
                    };
                }
                c if is_tail(c) || matches!(c, Clause::Where { .. }) => {}
                _ => result = None,
            }
        }

        // `limit 5 offset 10` is SQL's order; Cypher skips first.
        for i in 1..list.len() {
            if matches!(list[i], Clause::Skip { .. }) && matches!(list[i - 1], Clause::Limit { .. })
            {
                list.swap(i - 1, i);
            }
        }
        list
    }

    /// Whether the word here begins a clause, though it is not reserved.
    fn clause_word(&self) -> bool {
        let Tok::Ident(word) = self.peek() else {
            return false;
        };
        match word.as_str() {
            "sub" => *self.nth(1) == Tok::LParen,
            "load" => self.is_word(1, "csv"),
            "order" | "group" => self.is_word(1, "by"),
            "left" => matches!(
                self.nth(1),
                Tok::Kw(Kw::Join | Kw::Hop | Kw::From | Kw::Find)
            ),
            "all" => *self.nth(1) == Tok::Kw(Kw::Shortest),
            "repeat" | "foreach" | "drop" | "show" => matches!(self.nth(1), Tok::Ident(_)),
            _ => false,
        }
    }

    fn clause(&mut self) -> Res<Clause> {
        let start = self.span();

        let optional = if self.is_word(0, "left") && self.clause_word() {
            self.bump();
            true
        } else {
            self.eat_kw(Kw::Optional)
        };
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
                Tok::Kw(Kw::Hop | Kw::Join) => {
                    self.bump();
                    self.hop(start, optional, shortest)
                }
                Tok::Kw(Kw::Find | Kw::From) if shortest == Shortest::No => {
                    self.bump();
                    self.find(start, true)
                }
                _ if shortest == Shortest::No && self.is_word(0, "repeat") => {
                    self.repeat(start, true)
                }
                _ if shortest != Shortest::No => Err(self.unexpected("`join` after `shortest`")),
                _ => Err(self.unexpected("`join` after `left`")),
            };
        }

        if self.is_word(0, "order") && self.is_word(1, "by") {
            self.toks[self.pos + 1].tok = Tok::Kw(Kw::Sort);
            self.pos += 1;
        }
        if self.is_word(0, "group") && self.is_word(1, "by") {
            self.bump();
            self.bump();
            let mut exprs = Vec::new();
            loop {
                exprs.push(self.expr()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            return Ok(Clause::GroupBy {
                exprs,
                span: start.to(self.prev_span()),
            });
        }
        if self.is_word(0, "repeat") && self.clause_word() {
            return self.repeat(start, false);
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
            Kw::Find | Kw::From => {
                self.bump();
                self.find(start, false)
            }
            Kw::Hop | Kw::Join => {
                self.bump();
                self.hop(start, false, Shortest::No)
            }
            Kw::Select => {
                self.bump();
                self.selects.push(start.start);
                Ok(Clause::Return(self.projection(start)?))
            }
            Kw::Having => {
                self.bump();
                let expr = self.expr()?;
                let span = start.to(expr.span);
                Ok(Clause::Having { expr, span })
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
            Kw::Skip | Kw::Offset => {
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
                let mut links = self.link_spec(start)?.into_iter();
                let first = links.next().expect("a link has at least one step");
                self.pending.extend(links.map(Clause::Link));
                Ok(Clause::Link(first))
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

    /// `: A & B` (all of them), `: A | B` (any of them), or nothing.
    fn labels_expr(&mut self) -> Res<(Vec<Ident>, bool)> {
        if *self.peek() != Tok::Colon || *self.nth(2) != Tok::Pipe {
            return Ok((self.labels()?, false));
        }
        self.bump();
        let mut labels = vec![self.ident("a label")?];
        while self.eat(&Tok::Pipe) {
            labels.push(self.ident("a label")?);
        }
        if *self.peek() == Tok::Amp {
            return Err(self
                .unexpected("the end of the labels")
                .hint("`&` and `|` cannot be mixed on one node; test the rest in `where`, e.g. `where n is Admin`"));
        }
        Ok((labels, true))
    }

    fn find(&mut self, start: Span, optional: bool) -> Res<Clause> {
        if *self.peek() == Tok::LParen {
            return Err(self
                .unexpected("a variable name")
                .hint("Trail has no `(x:Label)` patterns; write `from x: Label`"));
        }
        // `from a: A, b: B` binds each in turn, as SQL lists tables.
        let mut finds = Vec::new();
        loop {
            let at = if finds.is_empty() { start } else { self.span() };
            let var = self.ident("a variable name")?;
            let (labels, any_label) = self.labels_expr()?;
            let props = self.props()?;
            finds.push(Clause::Find(Find {
                optional,
                var,
                labels,
                any_label,
                props,
                span: at.to(self.prev_span()),
            }));
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        let first = finds.remove(0);
        self.pending.extend(finds);
        Ok(first)
    }

    /// Whether a relationship step starts here, rather than the next clause.
    fn starts_step(&self, first: bool) -> bool {
        match self.peek() {
            Tok::Kw(Kw::Out | Kw::In | Kw::Any) => true,
            Tok::Ident(word) => {
                !self.clause_word() && !(word == "path" && matches!(self.nth(1), Tok::Ident(_)))
            }
            // Cypher arrows: taken as a step so that the error can say so.
            Tok::Minus | Tok::Lt | Tok::LBracket => true,
            Tok::Gt | Tok::LParen => first,
            _ => false,
        }
    }

    /// `join a REL b`, a chain `join a REL b REL c`, or a bare node
    /// `join b: Label`, which is `from b: Label`.
    fn hop(&mut self, start: Span, optional: bool, shortest: Shortest) -> Res<Clause> {
        if *self.peek() == Tok::LParen {
            let grouped = matches!(
                self.nth(1),
                Tok::Kw(Kw::From | Kw::Find | Kw::Join | Kw::Hop)
            ) || self.is_word(1, "repeat");
            if grouped && shortest == Shortest::No {
                return self.group(start, optional);
            }
            return Err(self.unexpected("a variable name").hint(NO_ARROWS));
        }
        if self.starts_roles() {
            return self.hop_roles(start, optional, shortest);
        }
        let mut from = self.ident("the variable to join from")?;
        let (mut from_labels, mut from_any_label) = self.labels_expr()?;
        let mut from_props = self.props()?;

        // A node on its own: `join g: Genre`. It has to say which nodes.
        let described = !from_labels.is_empty() || !from_props.is_empty();
        if described && !self.starts_step(true) && shortest == Shortest::No {
            return Ok(Clause::Find(Find {
                optional,
                var: from,
                labels: from_labels,
                any_label: from_any_label,
                props: from_props,
                span: start.to(self.prev_span()),
            }));
        }

        let mut steps: Vec<Hop> = Vec::new();
        loop {
            let step_start = if steps.is_empty() { start } else { self.span() };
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

            if *self.peek() == Tok::LParen
                && matches!(self.nth(1), Tok::Ident(_))
                && *self.nth(2) == Tok::Eq
            {
                // `join e: Employee REPORTS_TO(report=e, manager=m)`
                let ty = &types[0].name;
                return Err(self.unexpected("the variable to join to").hint(format!(
                    "with named ends both nodes go inside the brackets and nothing comes before the type: `join {ty}(end=a: Label, end=b)`"
                )));
            }
            if matches!(self.peek(), Tok::Minus | Tok::Gt | Tok::LParen) {
                return Err(self.unexpected("the variable to join to").hint(NO_ARROWS));
            }
            let to = self.optional_name("the variable to join to (or `_` for none)")?;
            let (to_labels, to_any_label) = self.labels_expr()?;
            let to_props = self.props()?;
            // `join o CONTAINS p as line`: the relationship's name goes at
            // the end; straight after the type is accepted too.
            let rel_var = match rel_var {
                None if *self.peek() == Tok::Kw(Kw::As) => {
                    self.bump();
                    Some(self.ident("a name for the relationship")?)
                }
                other => other,
            };

            // The next step, if any, starts where this one ended.
            let next_from = to.clone().unwrap_or(Ident {
                name: "_".to_string(),
                span: self.prev_span(),
            });
            steps.push(Hop {
                optional,
                shortest,
                from: std::mem::replace(&mut from, next_from),
                from_labels: std::mem::take(&mut from_labels),
                from_any_label: std::mem::take(&mut from_any_label),
                from_props: std::mem::take(&mut from_props),
                chain: !steps.is_empty(),
                dir,
                types,
                rel_var,
                range,
                to,
                to_labels,
                to_any_label,
                to_props,
                path: None,
                roles: None,
                span: step_start.to(self.prev_span()),
            });
            if !self.starts_step(false) {
                break;
            }
            if shortest != Shortest::No {
                return Err(self
                    .unexpected("the next clause")
                    .hint("a shortest path is one step: `shortest join a REL b`; give it a length with `*1..5`"));
            }
        }

        if self.is_word(0, "path") && matches!(self.nth(1), Tok::Ident(_)) {
            self.bump();
            steps[0].path = Some(self.ident("a name for the path")?);
        }

        let mut steps = steps.into_iter();
        let first = steps.next().expect("a join has at least one step");
        self.pending.extend(steps.map(Clause::Hop));
        Ok(Clause::Hop(first))
    }

    /// `REL(role=a, role=b)` or `REL*1..3(role=a, role=b)` starts here.
    fn starts_roles(&self) -> bool {
        if !matches!(self.peek(), Tok::Ident(_)) {
            return false;
        }
        let mut n = 1;
        if *self.nth(n) == Tok::Star {
            n += 1;
            while matches!(self.nth(n), Tok::Int(_) | Tok::DotDot) {
                n += 1;
            }
        }
        *self.nth(n) == Tok::LParen
            && matches!(self.nth(n + 1), Tok::Ident(_))
            && *self.nth(n + 2) == Tok::Eq
    }

    /// `join PARENT_OF(parent=a, child=b)`: the ends by the schema's names
    /// for them, in either order.
    fn hop_roles(&mut self, start: Span, optional: bool, shortest: Shortest) -> Res<Clause> {
        let ty = self.ident("a relationship type")?;
        let range = if self.eat(&Tok::Star) {
            Some(self.range()?)
        } else {
            None
        };
        self.expect(Tok::LParen, "`(`")?;
        let mut ends = Vec::new();
        for i in 0..2 {
            if i == 1 {
                self.expect(Tok::Comma, "`,` and the other end")?;
            }
            let role = self.ident("the name of an end, e.g. `parent`")?;
            self.expect(Tok::Eq, "`=` and the node")?;
            let var = self.ident("a variable (or `_` for none)")?;
            let (labels, any_label) = self.labels_expr()?;
            let props = self.props()?;
            ends.push((role, var, labels, any_label, props));
        }
        if *self.peek() == Tok::Comma {
            return Err(self
                .unexpected("`)`")
                .hint("a relationship has two ends: `join REL(role=a, role=b)`"));
        }
        self.expect(Tok::RParen, "`)`")?;
        // The length is also taken after the bracket, where it is often put.
        let range = match range {
            None if self.eat(&Tok::Star) => Some(self.range()?),
            other => other,
        };
        let rel_var = if self.eat_kw(Kw::As) {
            Some(self.ident("a name for the relationship")?)
        } else {
            None
        };
        let path = if self.is_word(0, "path") && matches!(self.nth(1), Tok::Ident(_)) {
            self.bump();
            Some(self.ident("a name for the path")?)
        } else {
            None
        };
        let (to_role, to, to_labels, to_any_label, to_props) = ends.pop().expect("two ends");
        let (from_role, from, from_labels, from_any_label, from_props) =
            ends.pop().expect("two ends");
        Ok(Clause::Hop(Hop {
            optional,
            shortest,
            from,
            from_labels,
            from_any_label,
            from_props,
            chain: false,
            dir: None,
            types: vec![ty],
            rel_var,
            range,
            to: (to.name != "_").then_some(to),
            to_labels,
            to_any_label,
            to_props,
            path,
            roles: Some((from_role, to_role)),
            span: start.to(self.prev_span()),
        }))
    }

    /// `join ( from a: A  join a R b  where ... )`, after `join`.
    fn group(&mut self, start: Span, optional: bool) -> Res<Clause> {
        self.bump();
        let mut body = Vec::new();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            self.clause_into(&mut body)?;
        }
        self.expect(Tok::RParen, "`)` to close `join (`")?;
        let mut filtered = false;
        for clause in &body {
            let ok = match clause {
                Clause::Find(f) => !f.optional && !filtered,
                Clause::Hop(h) => !h.optional && !filtered,
                Clause::Repeat(r) => !r.optional && !filtered,
                Clause::Where { .. } => {
                    filtered = true;
                    true
                }
                _ => false,
            };
            if !ok {
                return Err(Diagnostic::new(
                    "E101",
                    clause.span(),
                    "inside `join ( ... )` go `from`, `join` and `repeat` clauses, then `where`",
                )
                .hint("the bracket is one pattern matched whole; put anything else after it"));
            }
        }
        if !body.iter().any(|c| !matches!(c, Clause::Where { .. })) {
            return Err(Diagnostic::new(
                "E101",
                start,
                "`join ( ... )` needs at least one `from` or `join` inside",
            ));
        }
        Ok(Clause::Group(Group {
            optional,
            body,
            span: start.to(self.prev_span()),
        }))
    }

    /// `repeat a to b *1..3 ( join x KNOWS y where ... ) [path p]`
    fn repeat(&mut self, start: Span, optional: bool) -> Res<Clause> {
        self.bump();
        let from = self.node_spec(self.span())?;
        if !self.eat_word("to") {
            return Err(self
                .unexpected("`to`")
                .hint("write `repeat a to b *1..3 ( join x REL y )`"));
        }
        let to = self.node_spec(self.span())?;
        self.expect(Tok::Star, "`*` and how many times, e.g. `*1..3`")?;
        let range = self.range()?;
        self.expect(Tok::LParen, "`(` and the pattern to repeat")?;
        let mut body = Vec::new();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            self.clause_into(&mut body)?;
        }
        self.expect(Tok::RParen, "`)` to close `repeat`")?;

        // The joins form one chain; a `where` may close it.
        let mut end: Option<Option<String>> = None;
        let mut filtered = false;
        for clause in &mut body {
            let bad = match clause {
                Clause::Hop(h) if !filtered && !h.optional && h.shortest == Shortest::No => {
                    let follows = match &end {
                        None => true,
                        Some(to) => h.chain || to.as_ref() == Some(&h.from.name),
                    };
                    if end.is_some() {
                        h.chain = true;
                    }
                    end = Some(h.to.as_ref().map(|t| t.name.clone()));
                    !follows
                }
                Clause::Where { .. } if end.is_some() && !filtered => {
                    filtered = true;
                    false
                }
                _ => true,
            };
            if bad {
                return Err(Diagnostic::new(
                    "E101",
                    clause.span(),
                    "inside `repeat` go `join` clauses that form one chain, then at most one `where`",
                )
                .hint("each `join` starts at the node the one before it ended at"));
            }
        }
        if end.is_none() {
            return Err(Diagnostic::new(
                "E101",
                start,
                "`repeat` needs a `join` to repeat",
            ));
        }

        let path = if self.is_word(0, "path") && matches!(self.nth(1), Tok::Ident(_)) {
            self.bump();
            Some(self.ident("a name for the path")?)
        } else {
            None
        };
        Ok(Clause::Repeat(Repeat {
            optional,
            from,
            to,
            range,
            body,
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
        let mut yield_all = false;
        if self.eat_kw(Kw::Yield) {
            if self.eat(&Tok::Star) {
                yield_all = true;
            } else {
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
        }
        Ok(Clause::Call(Call {
            name,
            args,
            yields,
            yield_all,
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

    /// `link a REL b`, or a chain `link a R1 b R2 c`: one link per step.
    fn link_spec(&mut self, start: Span) -> Res<Vec<Link>> {
        const ARROWS: &str = "Trail has no arrow patterns; write `link a REL b` to create a -> b";
        if matches!(self.peek(), Tok::LParen) {
            return Err(self.unexpected("a node").hint(ARROWS));
        }
        let mut from = self.node_spec(self.span())?;
        let mut links: Vec<Link> = Vec::new();
        loop {
            let step_start = if links.is_empty() { start } else { self.span() };
            if *self.peek() == Tok::Kw(Kw::Any) {
                return Err(self.unexpected("a relationship type").hint(
                    "a created relationship has one direction: `link a REL b` is a -> b, `link a in REL b` is b -> a",
                ));
            }
            let reversed = self.eat_kw(Kw::In);
            if !reversed {
                self.eat_kw(Kw::Out);
            }
            if matches!(self.peek(), Tok::Minus | Tok::Lt | Tok::LBracket) {
                return Err(self.unexpected("a relationship type").hint(ARROWS));
            }
            let ty = self.ident("a relationship type")?;
            let rel_var = if self.eat_kw(Kw::As) {
                Some(self.ident("a name for the relationship")?)
            } else {
                None
            };
            // After a bare name, `{...}` describes the relationship. A
            // labelled end is a new node and takes the first `{...}` as its
            // own.
            let to_start = self.span();
            let to_var = self.optional_name("the node the relationship ends at")?;
            let to_labels = self.labels()?;
            let to_props = if to_labels.is_empty() {
                Vec::new()
            } else {
                self.props()?
            };
            let to = NodeSpec {
                var: to_var,
                labels: to_labels,
                props: to_props,
                span: to_start.to(self.prev_span()),
            };
            let props = self.props()?;
            let rel_var = match rel_var {
                None if *self.peek() == Tok::Kw(Kw::As) => {
                    self.bump();
                    Some(self.ident("a name for the relationship")?)
                }
                other => other,
            };
            // The next step, if any, starts at this one's end.
            let next = NodeSpec {
                var: to.var.clone(),
                labels: Vec::new(),
                props: Vec::new(),
                span: to.span,
            };
            links.push(Link {
                chain: !links.is_empty(),
                reversed,
                from: std::mem::replace(&mut from, next),
                ty,
                rel_var,
                to,
                props,
                span: step_start.to(self.prev_span()),
            });
            let more = match self.peek() {
                Tok::Kw(Kw::In | Kw::Out) => true,
                Tok::Ident(word) => word != "on" && !self.clause_word(),
                _ => false,
            };
            if !more {
                break;
            }
        }
        // One link has one spelling: first -> second.
        if let [only] = links.as_mut_slice()
            && only.reversed
        {
            std::mem::swap(&mut only.from, &mut only.to);
            only.reversed = false;
        }
        Ok(links)
    }

    fn merge(&mut self, start: Span) -> Res<Clause> {
        let mut rest = Vec::new();
        let target = if self.eat_kw(Kw::Link) {
            let mut links = self.link_spec(start)?.into_iter();
            let first = links.next().expect("a link has at least one step");
            rest.extend(links);
            MergeTarget::Link(first)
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
            rest,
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

    /// A whole expression. `a if cond else b` is Python's spelling of
    /// `case when cond then a else b end`.
    fn expr(&mut self) -> Res<Expr> {
        let value = self.or_expr()?;
        if !self.is_word(0, "if") {
            return Ok(value);
        }
        self.bump();
        let cond = self.or_expr()?;
        if !self.eat_kw(Kw::Else) {
            return Err(self
                .unexpected("`else`")
                .hint("write `a if condition else b`, or `case when condition then a end`"));
        }
        let other = self.expr()?;
        let span = value.span.to(other.span);
        Ok(Expr {
            kind: ExprKind::Case {
                subject: None,
                arms: vec![(cond, value)],
                default: Some(Box::new(other)),
            },
            span,
        })
    }

    fn or_expr(&mut self) -> Res<Expr> {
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
            Tok::Kw(Kw::In) => {
                self.bump();
                let rhs = self.in_list()?;
                return Ok(binary(BinOp::In, lhs, rhs));
            }
            Tok::Kw(Kw::Like) => {
                self.bump();
                return self.like(lhs);
            }
            Tok::Kw(Kw::Between) => {
                self.bump();
                return self.between(lhs);
            }
            Tok::Kw(Kw::Not) if matches!(self.nth(1), Tok::Kw(Kw::Like | Kw::Between)) => {
                self.bump();
                let inner = if self.eat_kw(Kw::Like) {
                    self.like(lhs)?
                } else {
                    self.bump();
                    self.between(lhs)?
                };
                let span = inner.span;
                return Ok(Expr {
                    kind: ExprKind::Unary(UnOp::Not, Box::new(inner)),
                    span,
                });
            }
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
                let rhs = self.in_list()?;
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
                if self.eat_kw(Kw::Null) || self.eat_word("None") {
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
        let mut rhs = self.additive()?;
        let mut whole = binary(op, lhs, rhs.clone());
        // `1 < x < 5`: each neighbouring pair is compared, as in Python.
        loop {
            let op = match self.peek() {
                Tok::Eq => BinOp::Eq,
                Tok::Ne => BinOp::Ne,
                Tok::Lt => BinOp::Lt,
                Tok::Le => BinOp::Le,
                Tok::Gt => BinOp::Gt,
                Tok::Ge => BinOp::Ge,
                _ => return Ok(whole),
            };
            self.bump();
            let next = self.additive()?;
            whole = binary(BinOp::And, whole, binary(op, rhs, next.clone()));
            rhs = next;
        }
    }

    /// What follows `in`. SQL's `in (1, 2, 3)` is read as the list.
    fn in_list(&mut self) -> Res<Expr> {
        if *self.peek() != Tok::LParen {
            return self.additive();
        }
        let start = self.span();
        let save = self.pos;
        self.bump();
        let first = self.expr()?;
        let single = matches!(
            first.kind,
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_)
        );
        if *self.peek() != Tok::Comma && !(single && *self.peek() == Tok::RParen) {
            self.pos = save;
            return self.additive();
        }
        let mut items = vec![first];
        while self.eat(&Tok::Comma) {
            items.push(self.expr()?);
        }
        let end = self.expect(Tok::RParen, "`)`")?;
        Ok(Expr {
            kind: ExprKind::List(items),
            span: start.to(end),
        })
    }

    /// `x like "ab%"`, after `like`. The pattern is turned into the test
    /// it stands for: `starts with`, `ends with`, `contains`, `=` or
    /// `matches`.
    fn like(&mut self, lhs: Expr) -> Res<Expr> {
        let rhs = self.additive()?;
        let ExprKind::Str(pattern) = &rhs.kind else {
            return Err(Diagnostic::new(
                "E101",
                rhs.span,
                "`like` takes a pattern written out as a string",
            )
            .hint("for a computed value use `starts with`, `ends with`, `contains` or `matches`"));
        };
        let inner = pattern.trim_matches('%');
        let text = |value: &str| Expr {
            kind: ExprKind::Str(value.to_string()),
            span: rhs.span,
        };
        let (op, value) = if inner.contains(['%', '_']) || pattern == "%" || pattern == "%%" {
            let mut regex = String::new();
            for c in pattern.chars() {
                match c {
                    '%' => regex.push_str(".*"),
                    '_' => regex.push('.'),
                    c if r"\.^$|?*+()[]{}".contains(c) => {
                        regex.push('\\');
                        regex.push(c);
                    }
                    c => regex.push(c),
                }
            }
            (BinOp::Matches, text(&regex))
        } else {
            let op = match (pattern.starts_with('%'), pattern.ends_with('%')) {
                (true, true) => BinOp::Contains,
                (false, true) => BinOp::StartsWith,
                (true, false) => BinOp::EndsWith,
                (false, false) => BinOp::Eq,
            };
            (op, text(inner))
        };
        Ok(binary(op, lhs, value))
    }

    /// `x between a and b`, after `between`: `x >= a and x <= b`.
    fn between(&mut self, lhs: Expr) -> Res<Expr> {
        let lo = self.additive()?;
        self.expect(Tok::Kw(Kw::And), "`and` (as in `between 1 and 5`)")?;
        let hi = self.additive()?;
        Ok(binary(
            BinOp::And,
            binary(BinOp::Ge, lhs.clone(), lo),
            binary(BinOp::Le, lhs, hi),
        ))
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
        loop {
            // `**` is accepted for `^`.
            if *self.peek() == Tok::Star && *self.nth(1) == Tok::Star {
                self.bump();
            } else if *self.peek() != Tok::Caret {
                break;
            }
            self.bump();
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
                // `xs[1..3]`; Python's `xs[1:3]` is accepted.
                let kind = if self.eat(&Tok::DotDot) || self.eat(&Tok::Colon) {
                    let hi = self.slice_end()?;
                    ExprKind::Slice(Box::new(expr.clone()), None, hi)
                } else {
                    let lo = self.expr()?;
                    if self.eat(&Tok::DotDot) || self.eat(&Tok::Colon) {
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
            Tok::Kw(Kw::Find | Kw::Hop | Kw::From | Kw::Join | Kw::Optional | Kw::Shortest)
        ) || (n == 0 && self.is_word(0, "left") && self.clause_word())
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
                    return Err(self.unexpected("`join` or `from`").hint(
                        "`exists(...)` takes a pattern, e.g. `exists(join p ACTED_IN _)`; to test a property use `p.prop is not null`",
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
                    // Python's spellings of the three constants.
                    let kind = match name.as_str() {
                        "True" => ExprKind::Bool(true),
                        "False" => ExprKind::Bool(false),
                        "None" => ExprKind::Null,
                        _ => ExprKind::Var(name),
                    };
                    return Ok(Expr { kind, span });
                }
                self.bump();
                if matches!(name.as_str(), "all" | "none" | "single") {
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
    fn call_rest(&mut self, mut name: Ident) -> Res<Expr> {
        // Python's names for five conversions.
        let cypher = match name.name.as_str() {
            "len" => Some("size"),
            "str" => Some("toString"),
            "int" => Some("toInteger"),
            "float" => Some("toFloat"),
            "bool" => Some("toBoolean"),
            _ => None,
        };
        if let Some(cypher) = cypher {
            name.name = cypher.to_string();
        }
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
        let mut items = Vec::new();
        if *self.peek() != Tok::RBracket {
            loop {
                items.push(self.expr()?);
                // `[x * 2 for x in xs if x > 1]`
                if items.len() == 1 && self.is_word(0, "for") {
                    self.bump();
                    let var = self.ident("a name for each item")?;
                    self.expect(Tok::Kw(Kw::In), "`in`")?;
                    let list = Box::new(self.or_expr()?);
                    let pred = if self.eat_word("if") {
                        Some(Box::new(self.or_expr()?))
                    } else {
                        None
                    };
                    let end = self.expect(Tok::RBracket, "`]`")?;
                    let value = items.pop().expect("one item");
                    let same = matches!(&value.kind, ExprKind::Var(v) if *v == var.name);
                    return Ok(Expr {
                        kind: ExprKind::ListComp {
                            var,
                            list,
                            pred,
                            value: (!same).then(|| Box::new(value)),
                        },
                        span: start.to(end),
                    });
                }
                // The older `[x in xs where x > 1 | x * 2]`.
                if items.len() == 1
                    && matches!(self.peek(), Tok::Kw(Kw::Where) | Tok::Pipe | Tok::RBracket)
                    && let Some((var, list)) = each_in(&items[0])
                {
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
                            list: Box::new(list),
                            pred,
                            value,
                        },
                        span: start.to(end),
                    });
                }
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

    /// `cond for x in list)`, after the `(`. The older `x in list where
    /// cond)` is accepted too.
    fn quantifier(&mut self, kind: &str, start: Span) -> Res<Expr> {
        let hint = format!("write `{kind}(<condition> for x in list)`");
        let test = self.expr()?;
        let (var, list, pred) = if self.eat_word("for") {
            let var = self.ident("a name for each item")?;
            self.expect(Tok::Kw(Kw::In), "`in`")?;
            let list = self.or_expr()?;
            // `if` narrows the items the test is asked of.
            let pred = if self.eat_word("if") {
                let only = self.or_expr()?;
                if kind == "all" {
                    let span = only.span;
                    let not = Expr {
                        kind: ExprKind::Unary(UnOp::Not, Box::new(only)),
                        span,
                    };
                    binary(BinOp::Or, not, test)
                } else {
                    binary(BinOp::And, only, test)
                }
            } else {
                test
            };
            (var, list, pred)
        } else if let (Some((var, list)), true) = (each_in(&test), self.eat_kw(Kw::Where)) {
            // The older `any(x in xs where x > 1)`.
            (var, list, self.expr()?)
        } else {
            return Err(self.unexpected("`for`").hint(hint));
        };
        let end = self.expect(Tok::RParen, "`)`")?;
        Ok(Expr {
            kind: ExprKind::Quantifier {
                kind: kind.to_string(),
                var,
                list: Box::new(list),
                pred: Box::new(pred),
            },
            span: start.to(end),
        })
    }

    /// The pattern inside `exists(...)`, `count(...)` or `collect(...)`,
    /// after the `(`.
    fn subquery(&mut self, kind: SubqueryKind, start: Span) -> Res<Expr> {
        let (outer, allowed) = match kind {
            SubqueryKind::Exists => ("exists", "only `from`, `join` and `where` go inside"),
            SubqueryKind::Count => ("count", "only `from`, `join` and `where` go inside"),
            SubqueryKind::Collect => (
                "collect",
                "inside go `from`, `join`, `where`, `each`, then `select` of one value (and `order by`, `offset`, `limit`)",
            ),
        };
        let mut clauses = Vec::new();
        let mut parsed = Vec::new();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            self.clause_into(&mut parsed)?;
        }
        for clause in self.arrange(parsed) {
            let pattern = matches!(
                clause,
                Clause::Find(_) | Clause::Hop(_) | Clause::Repeat(_) | Clause::Where { .. }
            );
            let shaping = matches!(
                clause,
                Clause::Each { .. }
                    | Clause::Keep(_)
                    | Clause::Return(_)
                    | Clause::GroupBy { .. }
                    | Clause::Having { .. }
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
            self.clause_into(&mut body)?;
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

/// `x in xs`, taken apart: the head of a comprehension in Cypher's order.
fn each_in(expr: &Expr) -> Option<(Ident, Expr)> {
    let ExprKind::Binary(BinOp::In, lhs, rhs) = &expr.kind else {
        return None;
    };
    let ExprKind::Var(name) = &lhs.kind else {
        return None;
    };
    let var = Ident {
        name: name.clone(),
        span: lhs.span,
    };
    Some((var, (**rhs).clone()))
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
        Tok::Kw(Kw::With) => return Some("to carry values forward, use `select`".to_string()),
        Tok::Kw(Kw::And | Kw::Or) => return Some("a condition must follow `where`".to_string()),
        Tok::Kw(Kw::As) => {
            return Some("`as` names a value in `select`".to_string());
        }
        _ => return None,
    };
    let lower = word.to_lowercase();
    let trail = match lower.as_str() {
        "match" => {
            return Some(
                "in Trail, write `from x: Label` to bind a node and `join a REL b` to follow a relationship"
                    .to_string(),
            );
        }
        "with" => "select",
        "order" => "order by",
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
