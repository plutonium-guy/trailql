//! Semantic checks. Reports every problem it can find in one pass, so a
//! writer (human or model) can fix them all in a single round trip, and
//! resolves the direction of each hop.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ast::*;
use crate::diag::{Diagnostic, Span, suggest};
use crate::emit::column_text;
use crate::schema::Schema;

/// What a query is permitted to do. Everything is off by default: a plain
/// Trail query can only read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Permit `create`, `link`, `merge`, `set`, `remove` and `delete`.
    pub allow_write: bool,
    /// Permit `call`. Procedures are opaque to Trail and may write.
    pub allow_call: bool,
    /// Permit `load csv`, which reads a file or URL from the database server.
    pub allow_load: bool,
    /// Permit schema commands: creating and dropping indexes and constraints.
    pub allow_schema: bool,
    /// Which database the Cypher is for.
    pub dialect: Dialect,
}

/// The Cypher a database accepts differs at the edges: shortest paths,
/// loading files, a few tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Dialect {
    #[default]
    Neo4j,
    Memgraph,
}

impl Options {
    /// Everything switched on.
    pub const ALL: Options = Options {
        allow_write: true,
        allow_call: true,
        allow_load: true,
        allow_schema: true,
        dialect: Dialect::Neo4j,
    };
}

/// What the checker worked out that the emitter needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    /// Resolved direction of each hop, keyed by where the hop starts.
    dirs: HashMap<usize, Dir>,
    /// Clauses (by start position) reached with no variable in scope.
    empty_before: HashSet<usize>,
    /// The outer variables each `sub` can see, keyed by where it starts.
    imports: HashMap<usize, Vec<String>>,
    /// `r is REL` tests (by start position) whose subject is a relationship.
    rel_tests: HashSet<usize>,
    pub(crate) dialect: Dialect,
}

impl Checked {
    /// Whether this `x is Name` test asks a relationship for its type.
    pub fn is_rel_test(&self, test: &Expr) -> bool {
        self.rel_tests.contains(&test.span.start)
    }

    /// Whether any variable exists when this clause starts.
    pub fn has_scope(&self, clause: &Clause) -> bool {
        !self.empty_before.contains(&clause.span().start)
    }

    pub fn imports(&self, sub: &Sub) -> &[String] {
        self.imports.get(&sub.span.start).map_or(&[], Vec::as_slice)
    }

    pub fn dir(&self, hop: &Hop) -> Dir {
        self.dirs
            .get(&hop.span.start)
            .copied()
            .or(hop.dir)
            .unwrap_or(Dir::Out)
    }
}

pub(crate) const AGGREGATES: &[&str] = &[
    "count",
    "sum",
    "avg",
    "min",
    "max",
    "collect",
    "stdev",
    "stdevp",
    "percentilecont",
    "percentiledisc",
];

/// Cypher's built-in functions; matched without regard to case. A plain (un-namespaced) call to
/// anything else is almost always a misspelling or an invention.
const FUNCTIONS: &[&str] = &[
    "abs",
    "acos",
    "all",
    "allShortestPaths",
    "any",
    "asin",
    "atan",
    "atan2",
    "avg",
    "btrim",
    "ceil",
    "char_length",
    "character_length",
    "coalesce",
    "collect",
    "cos",
    "cosh",
    "cot",
    "coth",
    "count",
    "date",
    "datetime",
    "degrees",
    "duration",
    "e",
    "elementId",
    "endNode",
    "exists",
    "exp",
    "floor",
    "haversin",
    "head",
    "id",
    "isEmpty",
    "isNaN",
    "keys",
    "labels",
    "last",
    "left",
    "length",
    "localdatetime",
    "localtime",
    "log",
    "log10",
    "lower",
    "ltrim",
    "max",
    "min",
    "nodes",
    "none",
    "normalize",
    "nullIf",
    "percentileCont",
    "percentileDisc",
    "pi",
    "point",
    "properties",
    "radians",
    "rand",
    "randomUUID",
    "range",
    "reduce",
    "relationships",
    "replace",
    "reverse",
    "right",
    "round",
    "rtrim",
    "shortestPath",
    "sign",
    "sin",
    "single",
    "sinh",
    "size",
    "split",
    "sqrt",
    "startNode",
    "stDev",
    "stDevP",
    "substring",
    "sum",
    "tail",
    "tan",
    "tanh",
    "time",
    "timestamp",
    "toBoolean",
    "toBooleanList",
    "toBooleanOrNull",
    "toFloat",
    "toFloatList",
    "toFloatOrNull",
    "toInteger",
    "toIntegerList",
    "toIntegerOrNull",
    "toLower",
    "toString",
    "toStringList",
    "toStringOrNull",
    "toUpper",
    "trim",
    "type",
    "upper",
    "valueType",
];

/// The type of a value, as far as it can be known without running anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ty {
    Unknown,
    Int,
    Float,
    Str,
    Bool,
    List,
    Map,
}

impl Ty {
    /// Reads a schema type description such as `"int"` or `"list of string"`.
    fn parse(text: &str) -> Ty {
        let text = text.trim().to_lowercase();
        if text.starts_with("list") || text.ends_with("[]") {
            return Ty::List;
        }
        match text.as_str() {
            "string" | "str" | "text" => Ty::Str,
            "int" | "integer" | "long" => Ty::Int,
            "float" | "double" | "number" | "decimal" => Ty::Float,
            "bool" | "boolean" => Ty::Bool,
            "map" => Ty::Map,
            _ => Ty::Unknown,
        }
    }

    fn numeric(self) -> bool {
        matches!(self, Ty::Int | Ty::Float)
    }

    fn is(self, want: Ty) -> bool {
        self == Ty::Unknown || self == want
    }

    fn number_or_unknown(self) -> bool {
        self == Ty::Unknown || self.numeric()
    }

    fn fits(self, other: Ty) -> bool {
        self == Ty::Unknown
            || other == Ty::Unknown
            || self == other
            || (self.numeric() && other.numeric())
    }

    fn describe(self) -> &'static str {
        match self {
            Ty::Unknown => "an unknown value",
            Ty::Int | Ty::Float => "a number",
            Ty::Str => "a string",
            Ty::Bool => "true/false",
            Ty::List => "a list",
            Ty::Map => "a map",
        }
    }
}

fn op_word(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "or",
        BinOp::Xor => "xor",
        BinOp::And => "and",
        BinOp::Eq => "=",
        BinOp::Ne => "!=",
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

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// A node, with the labels known for it (none if unknown).
    Node(Vec<String>),
    /// A single relationship, with its candidate types.
    Rel(Vec<String>),
    /// The relationships of a variable-length join: a list of them.
    Rels(Vec<String>),
    /// Anything else: a scalar, a list, a path, an aggregate.
    Value,
}

type Scope = HashMap<String, Kind>;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Start,
    /// Matching, unwinding, writing: anything before a projection.
    Open,
    /// After `keep` or `return`. `tail` is the rank of the last
    /// sort/skip/limit seen (0 = none), which fixes their order.
    Projected {
        returned: bool,
        tail: u8,
    },
}

pub fn check(
    query: &Query,
    schema: Option<&Schema>,
    options: Options,
) -> Result<Checked, Vec<Diagnostic>> {
    let mut cx = Checker {
        schema,
        options,
        errs: Vec::new(),
        dirs: HashMap::new(),
        empty_before: HashSet::new(),
        imports: HashMap::new(),
        strict_return: false,
        sole: query.parts.len() == 1 && query.parts[0].clauses.len() == 1,
        scope: Scope::new(),
        sort_scope: Scope::new(),
        phase: Phase::Start,
        last_to: Vec::new(),
        last_link: Vec::new(),
        chain_ahead: false,
        optional_new: BTreeSet::new(),
        optional_from: None,
        in_repeat: false,
        rel_tests: HashSet::new(),
    };
    let returns: Vec<Option<&Projection>> = query.parts.iter().map(|p| cx.part(p)).collect();
    let checked = Checked {
        dirs: cx.dirs,
        empty_before: cx.empty_before,
        imports: cx.imports,
        rel_tests: cx.rel_tests,
        dialect: options.dialect,
    };
    let mut errs = cx.errs;

    // Every part of a union must produce the same columns.
    let columns = |p: &Projection| -> Option<Vec<String>> {
        if p.star {
            return None;
        }
        Some(
            p.items
                .iter()
                .map(|item| match &item.alias {
                    Some(alias) => alias.name.clone(),
                    None => column_text(&item.expr, &checked),
                })
                .collect(),
        )
    };
    if let Some(Some(first)) = returns.first()
        && let Some(want) = columns(first)
    {
        for other in returns.iter().skip(1).flatten() {
            if let Some(have) = columns(other)
                && have != want
            {
                errs.push(
                    Diagnostic::new(
                        "E217",
                        other.span,
                        format!(
                            "this part of the union returns ({}), but the first returns ({})",
                            have.join(", "),
                            want.join(", ")
                        ),
                    )
                    .hint("give every part the same column names with `as`"),
                );
            }
        }
    }

    if errs.is_empty() {
        Ok(checked)
    } else {
        errs.sort_by_key(|e| e.span.start);
        Err(errs)
    }
}

struct Checker<'a> {
    schema: Option<&'a Schema>,
    options: Options,
    errs: Vec<Diagnostic>,
    dirs: HashMap<usize, Dir>,
    empty_before: HashSet<usize>,
    imports: HashMap<usize, Vec<String>>,
    /// Inside a `sub`, every returned value must have a name.
    strict_return: bool,
    /// The whole query is this one clause (schema commands require it).
    sole: bool,
    scope: Scope,
    /// What `sort` may refer to: the projected names plus what came before.
    sort_scope: Scope,
    phase: Phase,
    /// The labels of the node the last `join` ended at, for a chained step
    /// that continues from it without a name.
    last_to: Vec<String>,
    /// The same for `link`.
    last_link: Vec<String>,
    /// The join being checked is the first step of a chain.
    chain_ahead: bool,
    /// Variables the `left join` just before this clause introduced, and
    /// where that `left join` began.
    optional_new: BTreeSet<String>,
    optional_from: Option<usize>,
    /// Inside `repeat (...)`, where the first `join` starts from a new name.
    in_repeat: bool,
    rel_tests: HashSet<usize>,
}

impl Checker<'_> {
    /// Checks one part of a union; returns its `return`, if it has one.
    fn part<'q>(&mut self, part: &'q Part) -> Option<&'q Projection> {
        self.scope.clear();
        self.sort_scope.clear();
        self.phase = Phase::Start;
        let (returned, wrote) = self.run(&part.clauses);

        let complete_without_return = matches!(
            part.clauses.last(),
            Some(Clause::Call(_) | Clause::Admin(_))
        );
        if returned.is_none() && !wrote && !complete_without_return {
            self.errs.push(
                Diagnostic::new("E211", part.end, "query never returns anything")
                    .hint("end the query with `select ...`"),
            );
        }
        returned
    }

    /// Checks a run of clauses against the current scope. Returns the
    /// `return` it contains, if any, and whether it writes.
    fn run<'q>(&mut self, clauses: &'q [Clause]) -> (Option<&'q Projection>, bool) {
        let mut returned = None;
        let mut wrote = false;
        // The projection a `group by` straight after it would describe.
        let mut grouped: Option<&Projection> = None;

        for (at, clause) in clauses.iter().enumerate() {
            self.chain_ahead = matches!(clauses.get(at + 1), Some(Clause::Hop(next)) if next.chain);
            self.track_optional(clauses, at);
            let projection = std::mem::take(&mut grouped);
            if self.scope.is_empty() {
                self.empty_before.insert(clause.span().start);
            }
            match clause {
                Clause::Find(f) => {
                    self.open(clause);
                    self.find(f);
                }
                Clause::Hop(h) => {
                    self.open(clause);
                    self.hop(h);
                }
                Clause::Where { expr, span } => {
                    match self.phase {
                        Phase::Start => self.errs.push(
                            Diagnostic::new("E210", *span, "`where` has nothing to filter yet")
                                .hint("start with `from x: Label`"),
                        ),
                        Phase::Projected { returned: true, .. } => {
                            self.after_return("where", *span)
                        }
                        _ => self.phase = Phase::Open,
                    }
                    self.left_join_undone(clauses, at, expr);
                    self.expr_here(expr, false);
                }
                Clause::Keep(p) => {
                    if matches!(self.phase, Phase::Projected { returned: true, .. }) {
                        self.after_return("select", p.span);
                    }
                    self.project(p, true);
                    self.phase = Phase::Projected {
                        returned: false,
                        tail: 0,
                    };
                    grouped = Some(p);
                }
                Clause::GroupBy { exprs, span } => match projection {
                    Some(p) => self.group_by(p, exprs, *span),
                    None => self.errs.push(
                        Diagnostic::new(
                            "E210",
                            *span,
                            "`group by` must directly follow `select`",
                        )
                        .hint("rows are grouped by the values in `select` that are not aggregates; `group by` is optional"),
                    ),
                },
                Clause::Having { expr, span } => {
                    match self.phase {
                        Phase::Projected { tail: 0, .. } => {}
                        Phase::Projected { .. } => self.errs.push(Diagnostic::new(
                            "E210",
                            *span,
                            "`having` must come before `order by`, `offset` and `limit`",
                        )),
                        _ => self.errs.push(
                            Diagnostic::new("E210", *span, "`having` must follow `select`")
                                .hint("to filter rows before they are selected, use `where`"),
                        ),
                    }
                    let scope = match self.phase {
                        Phase::Projected { .. } => self.sort_scope.clone(),
                        _ => self.scope.clone(),
                    };
                    self.expr(expr, &scope, true);
                }
                Clause::Repeat(r) => {
                    self.open(clause);
                    self.repeat(r);
                }
                Clause::Group(g) => {
                    self.open(clause);
                    for inner in &g.body {
                        match inner {
                            Clause::Find(f) => self.find(f),
                            Clause::Hop(h) => self.hop(h),
                            Clause::Repeat(r) => self.repeat(r),
                            Clause::Where { expr, .. } => self.expr_here(expr, false),
                            _ => {}
                        }
                    }
                }
                Clause::Return(p) => {
                    if returned.is_some() {
                        self.errs.push(
                            Diagnostic::new("E210", p.span, "a query returns once").hint(
                                "`return` ends a query; to carry values forward use `select`, and to combine two queries use `union`",
                            ),
                        );
                    }
                    returned = Some(p);
                    grouped = Some(p);
                    self.project(p, false);
                    self.phase = Phase::Projected {
                        returned: true,
                        tail: 0,
                    };
                }
                Clause::Sort { keys, span } => {
                    self.tail("order by", 1, *span);
                    // A misplaced `sort` is already reported; check its names
                    // against what is visible here rather than add noise.
                    let scope = match self.phase {
                        Phase::Projected { .. } => self.sort_scope.clone(),
                        _ => self.scope.clone(),
                    };
                    for key in keys {
                        self.expr(&key.expr, &scope, true);
                    }
                }
                Clause::Skip { expr, span } => {
                    self.tail("offset", 2, *span);
                    self.count_expr("offset", expr);
                }
                Clause::Limit { expr, span } => {
                    self.tail("limit", 3, *span);
                    self.count_expr("limit", expr);
                }
                Clause::Each { var, list, .. } => {
                    self.open(clause);
                    self.expr_here(list, false);
                    let kind = item_kind(list, &self.scope);
                    self.bind(var, kind);
                }
                Clause::Call(c) => {
                    self.open(clause);
                    if !self.options.allow_call {
                        self.errs.push(
                            Diagnostic::new(
                                "E219",
                                c.span,
                                "`call` is turned off: procedures can do anything, including change data",
                            )
                            .hint("run with `--allow-call` to permit procedure calls"),
                        );
                    }
                    for arg in &c.args {
                        self.expr_here(arg, false);
                    }
                    self.call(c);
                }
                Clause::Create(n) => {
                    self.write(clause, &mut wrote);
                    self.node_spec(n);
                }
                Clause::Link(l) => {
                    self.write(clause, &mut wrote);
                    self.link(l);
                }
                Clause::Merge(m) => {
                    self.write(clause, &mut wrote);
                    match &m.target {
                        MergeTarget::Node(n) => self.node_spec(n),
                        MergeTarget::Link(l) => self.link(l),
                    }
                    for step in &m.rest {
                        self.link(step);
                    }
                    self.set_items(&m.on_create);
                    self.set_items(&m.on_match);
                }
                Clause::Set { items, .. } => {
                    self.write(clause, &mut wrote);
                    self.set_items(items);
                }
                Clause::Remove { items, .. } => {
                    self.write(clause, &mut wrote);
                    for item in items {
                        match item {
                            RemoveItem::Prop { var, prop } => {
                                if let Some(kind) = self.lookup(var) {
                                    self.prop_known(&kind, prop);
                                }
                            }
                            RemoveItem::Labels { var, labels } => {
                                self.lookup(var);
                                for label in labels {
                                    self.label_known(label);
                                }
                            }
                        }
                    }
                }
                Clause::Sub(sub) => {
                    self.open(clause);
                    let mut visible: Vec<String> = self.scope.keys().cloned().collect();
                    visible.sort();
                    self.imports.insert(sub.span.start, visible);

                    let outer = self.scope.clone();
                    let outer_sort = std::mem::take(&mut self.sort_scope);
                    let outer_phase = self.phase;
                    let outer_strict = std::mem::replace(&mut self.strict_return, true);
                    let mut produced: Option<(Scope, Span)> = None;
                    for part in &sub.parts {
                        self.scope = outer.clone();
                        self.phase = if outer.is_empty() {
                            Phase::Start
                        } else {
                            Phase::Open
                        };
                        let (ret, inner_wrote) = self.run(&part.clauses);
                        wrote |= inner_wrote;
                        match ret {
                            Some(p) if produced.is_none() => {
                                produced = Some((self.scope.clone(), p.span));
                            }
                            None if !inner_wrote => self.errs.push(
                                Diagnostic::new(
                                    "E211",
                                    part.end,
                                    "this `sub` neither returns nor writes anything",
                                )
                                .hint("end it with `select ... as name`"),
                            ),
                            _ => {}
                        }
                    }
                    self.scope = outer;
                    self.sort_scope = outer_sort;
                    self.phase = outer_phase;
                    self.strict_return = outer_strict;

                    if let Some((columns, span)) = produced {
                        let mut names: Vec<_> = columns.into_iter().collect();
                        names.sort_by(|a, b| a.0.cmp(&b.0));
                        for (name, kind) in names {
                            if let std::collections::hash_map::Entry::Vacant(slot) =
                                self.scope.entry(name.clone())
                            {
                                slot.insert(kind);
                            } else {
                                self.errs.push(
                                    Diagnostic::new(
                                        "E202",
                                        span,
                                        format!(
                                            "`sub` returns `{name}`, which already exists outside it"
                                        ),
                                    )
                                    .hint("return it under a new name with `as`"),
                                );
                            }
                        }
                    }
                }
                Clause::Foreach(f) => {
                    self.write(clause, &mut wrote);
                    self.expr_here(&f.list, false);
                    for inner in &f.body {
                        if !inner.is_write() {
                            self.errs.push(
                                Diagnostic::new(
                                    "E210",
                                    inner.span(),
                                    format!(
                                        "`{}` cannot be used inside `foreach`",
                                        inner.keyword()
                                    ),
                                )
                                .hint("only write clauses go inside: create, link, merge, set, remove, delete, foreach"),
                            );
                        }
                    }
                    let outer = self.scope.clone();
                    self.bind(&f.var, Kind::Value);
                    // The `foreach` itself has been reported if writes are
                    // off; do not repeat that for every clause inside it.
                    let allowed = std::mem::replace(&mut self.options.allow_write, true);
                    self.run(&f.body);
                    self.options.allow_write = allowed;
                    self.scope = outer;
                }
                Clause::Load(l) => {
                    self.open(clause);
                    if !self.options.allow_load {
                        self.errs.push(
                            Diagnostic::new(
                                "E222",
                                l.span,
                                "`load csv` is turned off: it makes the database server read a file or URL",
                            )
                            .hint("run with `--allow-load` to permit it"),
                        );
                    }
                    self.expr_here(&l.url, false);
                    self.bind(&l.var, Kind::Value);
                }
                Clause::Admin(a) => {
                    if !self.options.allow_schema {
                        self.errs.push(
                            Diagnostic::new(
                                "E223",
                                a.span,
                                format!(
                                    "`{}` is turned off: it changes or inspects the database's indexes and constraints",
                                    a.kind.keyword()
                                ),
                            )
                            .hint("run with `--allow-schema` to permit schema commands"),
                        );
                    }
                    if !self.sole {
                        self.errs.push(
                            Diagnostic::new(
                                "E210",
                                a.span,
                                format!("`{}` must be a query on its own", a.kind.keyword()),
                            )
                            .hint("run it separately from other clauses"),
                        );
                    }
                    if self.options.dialect == Dialect::Memgraph
                        && matches!(a.kind, AdminKind::DropIndex(_) | AdminKind::DropConstraint(_))
                    {
                        self.errs.push(
                            Diagnostic::new(
                                "E229",
                                a.span,
                                format!("`{}` by name is not available on Memgraph", a.kind.keyword()),
                            )
                            .hint("Memgraph drops an index or constraint by what it is on; run that command directly"),
                        );
                    }
                    if let AdminKind::CreateIndex { target, .. }
                    | AdminKind::CreateConstraint { target, .. } = &a.kind
                    {
                        let kind = if target.is_rel {
                            self.type_known(&target.name)
                                .then(|| Kind::Rel(vec![target.name.name.clone()]))
                        } else {
                            self.label_known(&target.name)
                                .then(|| Kind::Node(vec![target.name.name.clone()]))
                        };
                        if let Some(kind) = kind {
                            for prop in &target.props {
                                self.prop_known(&kind, prop);
                            }
                        }
                    }
                }
                Clause::Delete { exprs, .. } => {
                    self.write(clause, &mut wrote);
                    for e in exprs {
                        self.expr_here(e, false);
                    }
                }
            }
        }

        (returned, wrote)
    }

    /// Checks a procedure call against what is known of the procedure, and
    /// binds what it yields.
    fn call(&mut self, c: &Call) {
        // What the procedure takes and yields: the schema's word first,
        // then the built-in table. `None` means nothing is known of it.
        let listed = self.schema.and_then(|s| s.procedures.get(&c.name.name));
        let builtin = PROCEDURES
            .iter()
            .find(|(name, ..)| name.eq_ignore_ascii_case(&c.name.name));
        let known: Option<Signature> = match (listed, builtin) {
            (Some(p), _) => Some((
                p.args.len(),
                p.args.len(),
                p.yields
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect(),
            )),
            (None, Some((_, min, max, fields))) => {
                Some((*min, *max, fields.iter().map(|f| (*f, *f)).collect()))
            }
            (None, None) => None,
        };

        if known.is_none() {
            // An unknown name in the database's own namespaces, close to a
            // real one, is a slip. Anything else (apoc, gds, your own) is
            // not Trail's to judge unless the schema lists procedures.
            let own = ["db.", "dbms.", "tx."]
                .iter()
                .any(|ns| c.name.name.starts_with(ns));
            let names = PROCEDURES.iter().map(|(name, ..)| *name).chain(
                self.schema
                    .iter()
                    .flat_map(|s| s.procedures.keys().map(String::as_str)),
            );
            let near = crate::diag::closest(&c.name.name, names);
            let near = near.filter(|n| n.len().abs_diff(c.name.name.len()) <= 2);
            if let (true, Some(near)) = (own, near) {
                self.errs.push(
                    Diagnostic::new(
                        "E226",
                        c.name.span,
                        format!("unknown procedure `{}`", c.name.name),
                    )
                    .hint(format!("did you mean `{near}`?")),
                );
            }
        }

        if let Some((min, max, fields)) = &known {
            if c.args.len() < *min || c.args.len() > *max {
                let takes = match (min, max) {
                    (0, 0) => "no arguments".to_string(),
                    (a, b) if a == b => format!("{a} argument{}", if *a == 1 { "" } else { "s" }),
                    (a, b) => format!("{a} to {b} arguments"),
                };
                self.errs.push(Diagnostic::new(
                    "E228",
                    c.name.span,
                    format!(
                        "`{}` takes {takes}, but {} {} given",
                        c.name.name,
                        c.args.len(),
                        if c.args.len() == 1 { "is" } else { "are" }
                    ),
                ));
            }
            for (field, _) in &c.yields {
                if !fields.iter().any(|(name, _)| *name == field.name) {
                    let names = fields.iter().map(|(name, _)| *name);
                    let hint = suggest(&field.name, names.clone()).unwrap_or_else(|| {
                        if fields.is_empty() {
                            "it yields nothing".to_string()
                        } else {
                            format!("it yields: {}", names.collect::<Vec<_>>().join(", "))
                        }
                    });
                    self.errs.push(
                        Diagnostic::new(
                            "E227",
                            field.span,
                            format!("`{}` does not yield `{}`", c.name.name, field.name),
                        )
                        .hint(hint),
                    );
                }
            }
        }

        if c.yield_all && !self.sole {
            let hint = match &known {
                Some((_, _, fields)) if !fields.is_empty() => format!(
                    "name the fields: `yield {}`",
                    fields
                        .iter()
                        .map(|(n, _)| *n)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                _ => "name the fields to yield".to_string(),
            };
            self.errs.push(
                Diagnostic::new(
                    "E210",
                    c.span,
                    "`yield *` only works when the call is the whole query",
                )
                .hint(hint),
            );
        }

        if c.yield_all
            && let Some((_, _, fields)) = &known
        {
            // Bound so that the one mistake is reported once.
            for (name, _) in fields {
                self.scope.entry(name.to_string()).or_insert(Kind::Value);
            }
        }
        for (field, alias) in &c.yields {
            let ty = known
                .as_ref()
                .and_then(|(_, _, fields)| fields.iter().find(|(name, _)| *name == field.name))
                .map_or("", |(_, ty)| ty);
            let kind = match ty.to_lowercase().as_str() {
                "node" => Kind::Node(Vec::new()),
                "relationship" => Kind::Rel(Vec::new()),
                _ => Kind::Value,
            };
            self.bind(alias.as_ref().unwrap_or(field), kind);
        }
    }

    fn after_return(&mut self, what: &str, span: Span) {
        self.errs.push(
            Diagnostic::new(
                "E210",
                span,
                format!("`{what}` cannot come after the result"),
            )
            .hint("only `having`, `order by`, `offset` and `limit` may follow the final `select`"),
        );
    }

    /// A clause that reads or writes the graph: fine anywhere before `return`.
    fn open(&mut self, clause: &Clause) {
        if matches!(self.phase, Phase::Projected { returned: true, .. }) {
            self.after_return(clause.keyword(), clause.span());
        } else {
            self.phase = Phase::Open;
        }
    }

    fn write(&mut self, clause: &Clause, wrote: &mut bool) {
        *wrote = true;
        self.open(clause);
        if !self.options.allow_write {
            self.errs.push(
                Diagnostic::new(
                    "E218",
                    clause.span(),
                    format!(
                        "`{}` changes data, and writes are turned off",
                        clause.keyword()
                    ),
                )
                .hint("run with `--allow-write` to permit write clauses"),
            );
        }
    }

    fn tail(&mut self, what: &str, rank: u8, span: Span) {
        const NAMES: [&str; 4] = ["", "order by", "offset", "limit"];
        match self.phase {
            Phase::Projected { returned, tail } if tail < rank => {
                self.phase = Phase::Projected {
                    returned,
                    tail: rank,
                };
            }
            Phase::Projected { tail, .. } if tail == rank => self.errs.push(Diagnostic::new(
                "E210",
                span,
                format!("`{what}` appears twice in a row"),
            )),
            Phase::Projected { tail, .. } => self.errs.push(
                Diagnostic::new(
                    "E210",
                    span,
                    format!("`{what}` must come before `{}`", NAMES[tail as usize]),
                )
                .hint("the order is `order by`, then `offset` / `limit`"),
            ),
            _ => self.errs.push(
                Diagnostic::new("E210", span, format!("`{what}` must follow `select`"))
                    .hint(format!("move `{what}` after the `select` line")),
            ),
        }
    }

    fn count_expr(&mut self, what: &str, expr: &Expr) {
        if !matches!(expr.kind, ExprKind::Int(_) | ExprKind::Param(_)) {
            self.errs.push(
                Diagnostic::new(
                    "E101",
                    expr.span,
                    format!("`{what}` takes a whole number or a parameter"),
                )
                .hint(format!("for example `{what} 10` or `{what} $n`")),
            );
        }
    }

    /// Returns false (after reporting) when the schema does not know the label.
    fn label_known(&mut self, label: &Ident) -> bool {
        let Some(schema) = self.schema else {
            return true;
        };
        if schema.nodes.contains_key(&label.name) {
            return true;
        }
        self.errs.push(
            Diagnostic::new(
                "E203",
                label.span,
                format!("unknown label `{}`", label.name),
            )
            .maybe_hint(suggest(&label.name, schema.labels())),
        );
        false
    }

    /// The labels the schema recognises. An unknown label is reported once,
    /// then dropped so it does not also fail everything that touches the
    /// variable.
    fn known_labels(&mut self, labels: &[Ident]) -> (Vec<String>, bool) {
        let mut known = Vec::new();
        let mut all = true;
        for label in labels {
            if self.label_known(label) {
                known.push(label.name.clone());
            } else {
                all = false;
            }
        }
        (known, all)
    }

    fn type_known(&mut self, ty: &Ident) -> bool {
        let Some(schema) = self.schema else {
            return true;
        };
        let known = schema.rel_types();
        if known.contains(ty.name.as_str()) {
            return true;
        }
        self.errs.push(
            Diagnostic::new(
                "E204",
                ty.span,
                format!("unknown relationship type `{}`", ty.name),
            )
            .maybe_hint(suggest(&ty.name, known.iter().copied())),
        );
        false
    }

    /// Reports a property the schema does not list for this kind of thing.
    fn prop_known(&mut self, kind: &Kind, prop: &Ident) {
        let Some(schema) = self.schema else {
            return;
        };
        let (owner, known): (String, BTreeSet<&str>) = match kind {
            Kind::Node(labels) if !labels.is_empty() => (
                labels.join(" & "),
                labels
                    .iter()
                    .filter_map(|l| schema.nodes.get(l))
                    .flat_map(|props| props.keys().map(String::as_str))
                    .collect(),
            ),
            Kind::Rel(types) if !types.is_empty() => {
                let types: Vec<&str> = types.iter().map(String::as_str).collect();
                (types.join("|"), schema.rel_props(&types))
            }
            _ => return,
        };
        if !known.contains(prop.name.as_str()) {
            // A property of the relationship, asked of the node it leads to,
            // is the usual reason for this on a node.
            let on_edge = matches!(kind, Kind::Node(_))
                .then(|| {
                    schema
                        .edges
                        .iter()
                        .find(|e| e.props.contains_key(&prop.name))
                })
                .flatten();
            let hint = match on_edge {
                Some(edge) => format!(
                    "`{0}` belongs to the `{1}` relationship; name it (`join a {1} b as r`) and use `r.{0}`",
                    prop.name, edge.ty
                ),
                None => suggest(&prop.name, known.iter().copied()).unwrap_or_else(|| {
                    format!(
                        "`{owner}` has: {}",
                        if known.is_empty() {
                            "no properties in the schema".to_string()
                        } else {
                            known.iter().copied().collect::<Vec<_>>().join(", ")
                        }
                    )
                }),
            };
            self.errs.push(
                Diagnostic::new(
                    "E205",
                    prop.span,
                    format!("`{owner}` has no property `{}`", prop.name),
                )
                .hint(hint),
            );
        }
    }

    /// Introduces a new variable; reports it if the name is taken.
    fn bind(&mut self, var: &Ident, kind: Kind) {
        if self.scope.contains_key(&var.name) {
            self.errs.push(
                Diagnostic::new(
                    "E202",
                    var.span,
                    format!("`{}` is already defined", var.name),
                )
                .hint("pick a new name, or use `join` / `where` to constrain the existing one"),
            );
        } else {
            self.scope.insert(var.name.clone(), kind);
        }
    }

    /// What a variable is; reports it if it does not exist.
    fn lookup(&mut self, var: &Ident) -> Option<Kind> {
        if let Some(kind) = self.scope.get(&var.name) {
            return Some(kind.clone());
        }
        let hint = self
            .bare_property(&var.name, &self.scope)
            .or_else(|| suggest(&var.name, self.scope.keys().map(String::as_str)))
            .unwrap_or_else(|| format!("bind it first with `from {}: Label`", var.name));
        self.errs.push(
            Diagnostic::new("E201", var.span, format!("`{}` is not defined", var.name)).hint(hint),
        );
        None
    }

    /// A hint for a property name written on its own, as in `sum(units)`.
    fn bare_property(&self, name: &str, scope: &Scope) -> Option<String> {
        let schema = self.schema?;
        let mut owners: Vec<&String> = scope
            .iter()
            .filter(|(_, kind)| match kind {
                Kind::Node(labels) => labels
                    .iter()
                    .any(|l| schema.nodes.get(l).is_some_and(|p| p.contains_key(name))),
                Kind::Rel(types) => schema
                    .edges
                    .iter()
                    .any(|e| types.contains(&e.ty) && e.props.contains_key(name)),
                Kind::Rels(_) | Kind::Value => false,
            })
            .map(|(var, _)| var)
            .collect();
        owners.sort();
        if let Some(owner) = owners.first() {
            return Some(format!("`{name}` is a property; write `{owner}.{name}`"));
        }
        let edge = schema.edges.iter().find(|e| e.props.contains_key(name))?;
        Some(format!(
            "`{name}` is a property of the `{0}` relationship; name it (`join a {0} b as r`) and use `r.{name}`",
            edge.ty
        ))
    }

    /// The labels of a variable that must be a node; `None` if it is not one.
    fn node_labels(&mut self, var: &Ident, role: &str) -> Option<Vec<String>> {
        match self.lookup(var)? {
            Kind::Node(labels) => Some(labels),
            _ => {
                self.errs.push(Diagnostic::new(
                    "E215",
                    var.span,
                    format!("`{}` is not a node, so {role}", var.name),
                ));
                None
            }
        }
    }

    /// The labels a node is known to carry. With `A | B` it has one of
    /// them, and which is not known.
    fn written_labels(&mut self, labels: &[Ident], any: bool) -> (Vec<String>, bool) {
        let (known, ok) = self.known_labels(labels);
        if any { (Vec::new(), ok) } else { (known, ok) }
    }

    fn find(&mut self, f: &Find) {
        let (labels, _) = self.written_labels(&f.labels, f.any_label);
        let kind = Kind::Node(labels);
        // The filter may not refer to the node it is filtering.
        self.props(&kind, &f.props);
        self.bind(&f.var, kind);
    }

    fn hop(&mut self, h: &Hop) {
        let (written_from, from_ok) = self.written_labels(&h.from_labels, h.from_any_label);
        // A chained step that continues from a node without a name.
        let anonymous = h.from.name == "_";
        // `hop d DIRECTED m` where only `m` exists: the hop arrives at a
        // bound node and binds its start. Read the same way round as any
        // other hop; `d` is simply the new name.
        let target_bound =
            h.to.as_ref()
                .is_some_and(|to| matches!(self.scope.get(&to.name), Some(Kind::Node(_))));
        // With neither end bound, a labelled start opens a new pattern:
        // `hop p: Person ACTED_IN m`. An unlabelled unknown name is far
        // more likely a typo, so that stays an error.
        let declared = !h.from_labels.is_empty() || !h.from_props.is_empty();
        let unknown = !self.scope.contains_key(&h.from.name);
        let new_from = unknown && (target_bound || declared || anonymous || self.in_repeat);
        if unknown && !new_from {
            let hint = suggest(&h.from.name, self.scope.keys().map(String::as_str)).map_or_else(
                || {
                    format!(
                        "give it a label to start here (`join {0}: Label ...`), or bind it first with `from {0}: Label`",
                        h.from.name
                    )
                },
                |near| format!("{near}; or give it a label to start a new pattern here"),
            );
            self.errs.push(
                Diagnostic::new(
                    "E201",
                    h.from.span,
                    format!("`{}` is not defined", h.from.name),
                )
                .hint(hint),
            );
        }
        let from = if anonymous {
            Some(if h.chain {
                self.last_to.clone()
            } else {
                Vec::new()
            })
        } else if new_from {
            Some(written_from.clone())
        } else if unknown {
            None
        } else {
            self.node_labels(&h.from, "nothing can join from it")
        };
        let mut sound = from.is_some() && from_ok;
        let mut from = from.unwrap_or_default();
        for label in written_from {
            if !from.contains(&label) {
                from.push(label);
            }
        }

        for ty in h.types.iter().filter(|_| !h.any_type()) {
            sound &= self.type_known(ty);
        }
        let types_known = sound;

        let (mut to_labels, labels_ok) = self.written_labels(&h.to_labels, h.to_any_label);
        sound &= labels_ok;

        // An existing target makes this hop a join back onto a bound node.
        let existing =
            h.to.as_ref()
                .and_then(|to| self.scope.get(&to.name).cloned());
        match (&h.to, &existing) {
            (Some(to), Some(Kind::Node(bound))) => {
                for written in &h.to_labels {
                    // With a schema, labels are taken to be exclusive unless
                    // the query said otherwise when it bound the variable.
                    let clash = self.schema.is_some()
                        && !bound.is_empty()
                        && !bound.contains(&written.name);
                    if clash {
                        self.errs.push(Diagnostic::new(
                            "E216",
                            written.span,
                            format!(
                                "`{}` is already a `{}`, it cannot also be a `{}`",
                                to.name,
                                bound.join(" & "),
                                written.name
                            ),
                        ).hint(format!(
                            "a label describes the name just before it; to label the start of the join write `join {}: {} ...`",
                            h.from.name, written.name
                        )));
                        sound = false;
                    }
                }
                for label in bound {
                    if !to_labels.contains(label) {
                        to_labels.push(label.clone());
                    }
                }
            }
            (Some(to), Some(_)) => {
                self.errs.push(Diagnostic::new(
                    "E215",
                    to.span,
                    format!("`{}` is not a node, so nothing can join to it", to.name),
                ));
                sound = false;
            }
            _ => {}
        }

        let named = match &h.roles {
            Some((a, b)) if types_known => self.roles(h, a, b),
            _ => None,
        };
        let dir = self.direction(h, named.or(h.dir), sound, &from, &to_labels);
        self.dirs.insert(h.span.start, dir);

        if new_from {
            if from.is_empty() {
                let back = match dir {
                    Dir::Out => Dir::In,
                    Dir::In => Dir::Out,
                    Dir::Any => Dir::Any,
                };
                from = self.infer_target(h, back, &to_labels);
            }
            if !anonymous {
                self.scope
                    .insert(h.from.name.clone(), Kind::Node(from.clone()));
            }
        }

        if let Some(to) = &h.to
            && !matches!(existing, Some(Kind::Rel(_) | Kind::Rels(_) | Kind::Value))
        {
            if to_labels.is_empty() {
                to_labels = self.infer_target(h, dir, &from);
            }
            self.scope
                .insert(to.name.clone(), Kind::Node(to_labels.clone()));
        } else if h.to.is_none() && to_labels.is_empty() {
            to_labels = self.infer_target(h, dir, &from);
        }
        self.last_to = to_labels.clone();

        self.props(&Kind::Node(from.clone()), &h.from_props);
        if !h.to_props.is_empty() {
            let kind =
                h.to.as_ref()
                    .and_then(|to| self.scope.get(&to.name).cloned())
                    .unwrap_or_else(|| Kind::Node(to_labels.clone()));
            self.props(&kind, &h.to_props);
        }

        if let Some(rel) = &h.rel_var {
            // A variable-length hop binds a list of relationships.
            let types: Vec<String> = if h.any_type() {
                Vec::new()
            } else {
                h.types.iter().map(|t| t.name.clone()).collect()
            };
            let kind = match (h.range, h.shortest, types_known) {
                (None, Shortest::No, true) => Kind::Rel(types),
                (_, _, true) => Kind::Rels(types),
                _ => Kind::Value,
            };
            self.bind(rel, kind);
        }
        if let Some(path) = &h.path {
            self.bind(path, Kind::Value);
        }
    }

    /// The direction that naming the ends gives: `PARENT_OF(parent=a,
    /// child=b)` runs from the `parent` to the `child`, whichever is
    /// written first.
    fn roles(&mut self, h: &Hop, first: &Ident, second: &Ident) -> Option<Dir> {
        let ty = &h.types[0];
        let Some(schema) = self.schema else {
            self.errs.push(
                Diagnostic::new(
                    "E225",
                    first.span,
                    "naming the ends of a relationship needs a schema that names them",
                )
                .hint(format!(
                    "without a schema write `join a out {0} b` or `join a in {0} b`",
                    ty.name
                )),
            );
            return None;
        };
        let named: Vec<&crate::schema::Roles> = schema
            .edges
            .iter()
            .filter(|e| e.ty == ty.name)
            .filter_map(|e| e.roles.as_ref())
            .collect();
        if named.is_empty() {
            self.errs.push(
                Diagnostic::new(
                    "E225",
                    first.span,
                    format!("the schema does not name the ends of `{}`", ty.name),
                )
                .hint(format!("write `join a {} b`", ty.name)),
            );
            return None;
        }
        if named
            .iter()
            .any(|r| r.from == first.name && r.to == second.name)
        {
            return Some(Dir::Out);
        }
        if named
            .iter()
            .any(|r| r.to == first.name && r.from == second.name)
        {
            return Some(Dir::In);
        }
        let roles = named[0];
        let wrong = if [&roles.from, &roles.to].contains(&&first.name) {
            second
        } else {
            first
        };
        self.errs.push(
            Diagnostic::new(
                "E225",
                wrong.span,
                format!("`{}` has no end called `{}`", ty.name, wrong.name),
            )
            .hint(format!(
                "its ends are `{0}` and `{1}`: `join {2}({0}=a, {1}=b)`",
                roles.from, roles.to, ty.name
            )),
        );
        None
    }

    /// Remember what a `left join` binds, for the `where` that may follow.
    fn track_optional(&mut self, clauses: &[Clause], at: usize) {
        let mut names: Vec<&Ident> = Vec::new();
        fn of<'a>(clause: &'a Clause, names: &mut Vec<&'a Ident>) {
            match clause {
                Clause::Find(f) => names.push(&f.var),
                Clause::Hop(h) => {
                    names.push(&h.from);
                    names.extend(&h.to);
                    names.extend(&h.rel_var);
                }
                Clause::Group(g) => g.body.iter().for_each(|c| of(c, names)),
                _ => {}
            }
        }
        let clause = &clauses[at];
        let head = match clause {
            Clause::Find(f) => f.optional,
            Clause::Hop(h) => h.optional && !h.chain,
            Clause::Group(g) => g.optional,
            _ => false,
        };
        let step = matches!(clause, Clause::Hop(h) if h.chain) && self.optional_from.is_some();
        if head {
            self.optional_new.clear();
            self.optional_from = Some(at);
        } else if !step {
            if !matches!(clause, Clause::Where { .. }) {
                self.optional_new.clear();
                self.optional_from = None;
            }
            return;
        }
        of(clause, &mut names);
        for name in names {
            if !self.scope.contains_key(&name.name) {
                self.optional_new.insert(name.name.clone());
            }
        }
    }

    /// `left join a R b` then `where b.x > 1`: no `b` means no `b.x`, the
    /// test is never true for the rows the `left` was there to keep, and
    /// the join has silently become a plain one.
    fn left_join_undone(&mut self, clauses: &[Clause], at: usize, expr: &Expr) {
        let Some(from) = self.optional_from.take() else {
            return;
        };
        let new = std::mem::take(&mut self.optional_new);
        fn terms<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
            match &e.kind {
                ExprKind::Binary(BinOp::And, l, r) => {
                    terms(l, out);
                    terms(r, out);
                }
                _ => out.push(e),
            }
        }
        let of_new = |e: &Expr| match &e.kind {
            ExprKind::Prop(base, _) => match &base.kind {
                ExprKind::Var(v) if new.contains(v) => Some(v.clone()),
                _ => None,
            },
            ExprKind::Var(v) if new.contains(v) => Some(v.clone()),
            _ => None,
        };
        let mut all = Vec::new();
        terms(expr, &mut all);
        let found: Vec<(&Expr, String)> = all
            .iter()
            .filter_map(|term| match &term.kind {
                ExprKind::Binary(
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
                    | BinOp::Matches,
                    l,
                    r,
                ) => of_new(l).or_else(|| of_new(r)).map(|v| (*term, v)),
                _ => None,
            })
            .collect();
        let Some((term, var)) = found.first().cloned() else {
            return;
        };
        // Only the tests on the optional side move; the rest stay put.
        let tests = found
            .iter()
            .map(|(t, _)| crate::print::expr_text(t))
            .collect::<Vec<_>>()
            .join(" and ");
        let rest = if found.len() < all.len() {
            ", leaving the other tests in `where`"
        } else {
            ""
        };
        // The same pattern with the condition inside it.
        let mut inner: Vec<Clause> = Vec::new();
        for clause in &clauses[from..at] {
            match clause.clone() {
                Clause::Find(mut f) => {
                    f.optional = false;
                    inner.push(Clause::Find(f));
                }
                Clause::Hop(mut h) => {
                    h.optional = false;
                    inner.push(Clause::Hop(h));
                }
                Clause::Group(g) => inner.extend(g.body),
                other => inner.push(other),
            }
        }
        let plain = crate::print::clauses_text(&inner);
        let moved = if inner.iter().any(|c| matches!(c, Clause::Where { .. })) {
            "move the condition into the bracket".to_string()
        } else {
            format!("write `left join ( {plain} where {tests} )`{rest}")
        };
        self.errs.push(
            Diagnostic::new(
                "E230",
                term.span,
                format!(
                    "this drops every row the `left join` kept: where there is no `{var}`, the test is not true"
                ),
            )
            .hint(format!(
                "to keep those rows, {moved}; to drop them, write a plain `join`; to test for them, `{var} is null`"
            )),
        );
    }

    fn direction(
        &mut self,
        h: &Hop,
        given: Option<Dir>,
        sound: bool,
        from: &[String],
        to: &[String],
    ) -> Dir {
        let rel = h.types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>();
        let rel_text = rel.join("|");
        let span = h.types[0].span.to(h.types[h.types.len() - 1].span);

        // Without a schema there is nothing to infer from: the hop means
        // what it says, read left to right.
        let Some(schema) = self.schema else {
            return given.unwrap_or(Dir::Out);
        };
        if !sound {
            return given.unwrap_or(Dir::Out);
        }

        let edges = hop_edges(schema, h);
        // Both ways fit and the schema names the ends: reading left to
        // right would be a guess, and a wrong one returns plausible rows.
        let both = edges
            .iter()
            .find(|e| {
                e.roles.is_some()
                    && fits(from, &e.from)
                    && fits(to, &e.to)
                    && fits(from, &e.to)
                    && fits(to, &e.from)
            })
            .copied();
        if let (None, None, Some(edge)) = (given, &h.roles, both) {
            let roles = edge.roles.as_ref().expect("filtered on roles");
            let to_name = h.to.as_ref().map_or("_", |t| t.name.as_str());
            self.errs.push(
                Diagnostic::new(
                    "E225",
                    span,
                    format!(
                        "`{rel_text}` joins `{}` to `{}`, so which end is which has to be said",
                        edge.from, edge.to
                    ),
                )
                .hint(if h.chain || self.chain_ahead || h.types.len() > 1 {
                    format!(
                        "say which way this step goes: `out {rel_text}` if `{}` is the {} and `{to_name}` the {}, `in {rel_text}` if the reverse",
                        h.from.name, roles.from, roles.to
                    )
                } else {
                    // The whole line, so nothing written has to be re-placed.
                    let line = |a: &str, b: &str| {
                        let named = |name: &str| Ident {
                            name: name.to_string(),
                            span: h.span,
                        };
                        crate::print::hop_text(&Hop {
                            roles: Some((named(a), named(b))),
                            dir: None,
                            ..h.clone()
                        })
                    };
                    format!(
                        "replace the line with `{}` or, if it is the other way round, `{}`",
                        line(&roles.from, &roles.to),
                        line(&roles.to, &roles.from)
                    )
                }),
            );
            return Dir::Out;
        }
        // A walk of several relationships passes through other nodes, so
        // its two ends are judged apart: the first step must be able to
        // leave the start and the last to arrive at the end.
        let long = h.shortest != Shortest::No
            || h.range
                .is_some_and(|r| !(r.min == Some(1) && r.max == Some(1)));
        let (out, inn) = if long {
            (
                edges.iter().any(|e| fits(from, &e.from)) && edges.iter().any(|e| fits(to, &e.to)),
                edges.iter().any(|e| fits(from, &e.to)) && edges.iter().any(|e| fits(to, &e.from)),
            )
        } else {
            (
                edges.iter().any(|e| fits(from, &e.from) && fits(to, &e.to)),
                edges.iter().any(|e| fits(from, &e.to) && fits(to, &e.from)),
            )
        };
        let touches = |labels: &[String]| {
            edges
                .iter()
                .any(|e| fits(labels, &e.from) || fits(labels, &e.to))
        };
        let either = long && touches(from) && touches(to);
        let shapes = edges
            .iter()
            .map(|e| e.shape())
            .collect::<Vec<_>>()
            .join("; ");
        let ends = format!("{} and {}", end_text(from), end_text(to));

        let wrong_way = |want: &str, flip: &str| {
            Diagnostic::new(
                "E208",
                span,
                format!("`{rel_text}` does not go `{want}` here ({shapes})"),
            )
            .hint(format!(
                "write `{flip}` instead of `{want}`, or leave the direction out and let the schema decide"
            ))
        };

        match (given, out, inn) {
            // When both ways fit (`FOLLOWS: Person -> Person`) the hop
            // means what it says, read left to right.
            (None, true, _) | (Some(Dir::Out), true, _) => Dir::Out,
            (None, false, true) | (Some(Dir::In), _, true) => Dir::In,
            (Some(Dir::Any), true, _) | (Some(Dir::Any), _, true) => Dir::Any,
            (Some(Dir::Any), false, false) if either => Dir::Any,
            // Reachable, but only by turning round on the way.
            (None, false, false) if either => {
                self.errs.push(
                    Diagnostic::new(
                        "E209",
                        span,
                        format!("no walk along `{rel_text}` in one direction joins {ends}"),
                    )
                    .hint(format!(
                        "the schema has {shapes}; to follow it both ways write `any {rel_text}`"
                    )),
                );
                Dir::Out
            }
            (Some(Dir::Out), false, true) => {
                self.errs.push(wrong_way("out", "in"));
                Dir::Out
            }
            (Some(Dir::In), true, false) => {
                self.errs.push(wrong_way("in", "out"));
                Dir::In
            }
            (dir, false, false) => {
                self.errs.push(
                    Diagnostic::new(
                        "E209",
                        span,
                        format!("no `{rel_text}` relationship connects {ends}"),
                    )
                    .hint(format!("the schema has {shapes}")),
                );
                dir.unwrap_or(Dir::Out)
            }
        }
    }

    /// With the direction settled, the schema may pin down the label of an
    /// unlabelled target, which lets later property checks apply to it.
    fn infer_target(&self, h: &Hop, dir: Dir, from: &[String]) -> Vec<String> {
        let Some(schema) = self.schema else {
            return Vec::new();
        };
        let long = h.shortest != Shortest::No
            || h.range
                .is_some_and(|r| !(r.min == Some(1) && r.max == Some(1)));
        let targets: BTreeSet<&str> = hop_edges(schema, h)
            .into_iter()
            .filter_map(|e| match dir {
                // A longer walk may end on any relationship of the type.
                Dir::Out if long => Some(e.to.as_str()),
                Dir::In if long => Some(e.from.as_str()),
                Dir::Out => fits(from, &e.from).then_some(e.to.as_str()),
                Dir::In => fits(from, &e.to).then_some(e.from.as_str()),
                Dir::Any => None,
            })
            .collect();
        match targets.len() {
            1 => targets.iter().map(|l| l.to_string()).collect(),
            _ => Vec::new(),
        }
    }

    fn props(&mut self, kind: &Kind, props: &Props) {
        for (key, value) in props {
            self.prop_known(kind, key);
            self.expr_here(value, false);
            self.assignable(kind, key, value);
        }
    }

    fn node_spec(&mut self, n: &NodeSpec) {
        let (labels, _) = self.known_labels(&n.labels);
        let kind = Kind::Node(labels);
        self.props(&kind, &n.props);
        if let Some(var) = &n.var {
            self.bind(var, kind);
        }
    }

    /// One end of a `link`: a node bound earlier, or (written with a label
    /// or properties, or as `_`) one created along with the relationship.
    fn link_end(&mut self, n: &NodeSpec, role: &str) -> Option<Vec<String>> {
        match &n.var {
            Some(var) if !n.declared() => self.node_labels(var, role),
            _ => {
                let (labels, _) = self.known_labels(&n.labels);
                let kind = Kind::Node(labels.clone());
                self.props(&kind, &n.props);
                if let Some(var) = &n.var {
                    if self.scope.contains_key(&var.name) {
                        self.errs.push(
                            Diagnostic::new(
                                "E202",
                                var.span,
                                format!("`{}` is already defined", var.name),
                            )
                            .hint(format!(
                                "a label or `{{...}}` here creates a new node; to link the existing one write just `{}`",
                                var.name
                            )),
                        );
                    } else {
                        self.scope.insert(var.name.clone(), kind);
                    }
                }
                Some(labels)
            }
        }
    }

    fn link(&mut self, l: &Link) {
        // A chained step starts where the last one ended.
        let from = if l.chain && l.from.var.is_none() {
            Some(self.last_link.clone())
        } else {
            self.link_end(&l.from, "no relationship can start at it")
        };
        let to = self.link_end(&l.to, "no relationship can end at it");
        self.last_link = to.clone().unwrap_or_default();
        let type_ok = self.type_known(&l.ty);
        let (from, to) = if l.reversed { (to, from) } else { (from, to) };

        if let (Some(schema), Some(from), Some(to), true) = (self.schema, &from, &to, type_ok) {
            let ty = [l.ty.name.as_str()];
            let edges: Vec<_> = schema.edges_of(&ty).collect();
            let forward = edges.iter().any(|e| fits(from, &e.from) && fits(to, &e.to));
            let backward = edges.iter().any(|e| fits(from, &e.to) && fits(to, &e.from));
            let shapes = edges
                .iter()
                .map(|e| e.shape())
                .collect::<Vec<_>>()
                .join("; ");
            if !forward && backward {
                self.errs.push(
                    Diagnostic::new(
                        "E208",
                        l.ty.span,
                        format!("`{}` would point the wrong way here ({shapes})", l.ty.name),
                    )
                    .hint(if l.chain || l.reversed {
                        format!(
                            "in a chain, `{0}` points onward and `in {0}` points back; this step needs the other one",
                            l.ty.name
                        )
                    } else {
                        format!(
                            "`link` creates first -> second; write `link {} {} {}`",
                            l.to.var.as_ref().map_or("_", |v| &v.name),
                            l.ty.name,
                            l.from.var.as_ref().map_or("_", |v| &v.name)
                        )
                    }),
                );
            } else if !forward {
                self.errs.push(
                    Diagnostic::new(
                        "E209",
                        l.ty.span,
                        format!(
                            "no `{}` relationship connects {} and {}",
                            l.ty.name,
                            end_text(from),
                            end_text(to)
                        ),
                    )
                    .hint(format!("the schema has {shapes}")),
                );
            }
        }

        let kind = if type_ok {
            Kind::Rel(vec![l.ty.name.clone()])
        } else {
            Kind::Value
        };
        self.props(&kind, &l.props);
        if let Some(var) = &l.rel_var {
            self.bind(var, kind);
        }
    }

    /// `repeat a to b *1..3 ( join x R y where ... )`.
    fn repeat(&mut self, r: &Repeat) {
        if self.options.dialect == Dialect::Memgraph {
            self.errs.push(
                Diagnostic::new("E229", r.span, "`repeat` is not available on Memgraph")
                    .hint("Memgraph has no quantified path patterns; a single relationship can repeat as `join a REL*1..3 b`"),
            );
        }
        let end = |cx: &mut Self, n: &NodeSpec| {
            let (labels, _) = cx.known_labels(&n.labels);
            let Some(var) = &n.var else {
                cx.props(&Kind::Node(labels), &n.props);
                return;
            };
            let kind = match cx.scope.get(&var.name).cloned() {
                Some(Kind::Node(mut have)) => {
                    have.extend(labels);
                    Kind::Node(have)
                }
                Some(_) => {
                    cx.errs.push(Diagnostic::new(
                        "E215",
                        var.span,
                        format!("`{}` is not a node, so no path can end at it", var.name),
                    ));
                    return;
                }
                None => Kind::Node(labels),
            };
            cx.props(&kind, &n.props);
            cx.scope.insert(var.name.clone(), kind);
        };
        end(self, &r.from);
        end(self, &r.to);

        let outer: HashSet<String> = self.scope.keys().cloned().collect();
        let was = std::mem::replace(&mut self.in_repeat, true);
        for clause in &r.body {
            match clause {
                Clause::Hop(h) => {
                    if outer.contains(&h.from.name) && !h.chain {
                        self.errs.push(
                            Diagnostic::new(
                                "E202",
                                h.from.span,
                                format!("`{}` is already defined outside `repeat`", h.from.name),
                            )
                            .hint("the names inside `repeat` are its own: each stands for one node per repetition"),
                        );
                    }
                    self.hop(h);
                }
                Clause::Where { expr, .. } => self.expr_here(expr, false),
                _ => {}
            }
        }
        self.in_repeat = was;
        // Outside the brackets each inner name is a list, one per repetition.
        for (name, kind) in self.scope.iter_mut() {
            if !outer.contains(name) {
                *kind = Kind::Value;
            }
        }
        if let Some(path) = &r.path {
            self.bind(path, Kind::Value);
        }
    }

    /// `group by` adds nothing: `select` already groups by each value in it
    /// that is not an aggregate. Written out, it has to say the same.
    fn group_by(&mut self, p: &Projection, keys: &[Expr], span: Span) {
        if p.star {
            return;
        }
        let aggregate = |e: &Expr| {
            e.any(&|e| {
                matches!(&e.kind, ExprKind::Call { name, .. }
                    if AGGREGATES.contains(&name.name.to_lowercase().as_str()))
            })
        };
        let plain: Vec<(String, Option<&str>)> = p
            .items
            .iter()
            .filter(|item| !aggregate(&item.expr))
            .map(|item| {
                (
                    crate::print::expr_text(&item.expr),
                    item.alias.as_ref().map(|a| a.name.as_str()),
                )
            })
            .collect();
        let grouped = plain
            .iter()
            .map(|(text, _)| format!("`{text}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let keys: Vec<(String, Span)> = keys
            .iter()
            .map(|k| (crate::print::expr_text(k), k.span))
            .collect();
        for (key, at) in &keys {
            if !plain
                .iter()
                .any(|(text, alias)| text == key || *alias == Some(key.as_str()))
            {
                self.errs.push(
                    Diagnostic::new(
                        "E224",
                        *at,
                        format!("`group by {key}`, but `{key}` is not a value in `select`"),
                    )
                    .hint(if plain.is_empty() {
                        format!("`select` has only aggregates, so there is one group; to group by `{key}`, add it to `select`")
                    } else {
                        format!("rows are grouped by the values in `select` that are not aggregates (here {grouped}); to group by `{key}`, select it")
                    }),
                );
            }
        }
        for (text, alias) in &plain {
            if !keys
                .iter()
                .any(|(key, _)| key == text || Some(key.as_str()) == *alias)
            {
                self.errs.push(
                    Diagnostic::new(
                        "E224",
                        span,
                        format!("`group by` leaves out `{text}`, which `select` also groups by"),
                    )
                    .hint(format!(
                        "rows are grouped by every value in `select` that is not an aggregate ({grouped}); list them all, or drop `group by`"
                    )),
                );
            }
        }
    }

    fn set_items(&mut self, items: &[SetItem]) {
        for item in items {
            match item {
                SetItem::Prop { var, prop, value } => {
                    let kind = self.lookup(var);
                    if let Some(kind) = &kind {
                        self.prop_known(kind, prop);
                    }
                    self.expr_here(value, false);
                    if let Some(kind) = &kind {
                        self.assignable(kind, prop, value);
                    }
                }
                SetItem::Update { var, value } | SetItem::Replace { var, value } => {
                    self.lookup(var);
                    self.expr_here(value, false);
                }
                SetItem::Labels { var, labels } => {
                    let (added, _) = self.known_labels(labels);
                    if let Some(mut have) = self.node_labels(var, "it cannot take a label") {
                        have.extend(added);
                        self.scope.insert(var.name.clone(), Kind::Node(have));
                    }
                }
            }
        }
    }

    fn project(&mut self, p: &Projection, is_keep: bool) {
        let mut next = if p.star {
            self.scope.clone()
        } else {
            Scope::new()
        };
        for item in &p.items {
            self.expr_here(&item.expr, true);

            let carried = match &item.expr.kind {
                ExprKind::Var(v) => Some(v),
                _ => None,
            };
            let name = match (&item.alias, carried) {
                (Some(alias), _) => alias.name.clone(),
                (None, Some(var)) => var.clone(),
                (None, None) if is_keep || self.strict_return => {
                    self.errs.push(
                        Diagnostic::new("E213", item.expr.span, "this value needs a name")
                            .hint(match &item.expr.kind {
                                ExprKind::Prop(_, prop) => format!(
                                    "add `as {0}` after it, and use `{0}` from here on; after a `select`, only the selected names exist",
                                    prop.name
                                ),
                                _ => "add `as some_name` after it".to_string(),
                            }),
                    );
                    continue;
                }
                // Cypher names an unnamed map projection after its variable,
                // so `return p {.name}, p` is two columns called `p`.
                (None, None) if matches!(item.expr.kind, ExprKind::MapProjection { .. }) => {
                    match &item.expr.kind {
                        ExprKind::MapProjection { var, .. } => var.name.clone(),
                        _ => continue,
                    }
                }
                // Any other unnamed return column is fine, it just cannot
                // be referred to later.
                (None, None) => continue,
            };
            let kind = carried
                .and_then(|v| self.scope.get(v).cloned())
                .unwrap_or(Kind::Value);
            let span = item.alias.as_ref().map_or(item.expr.span, |a| a.span);
            if next.insert(name.clone(), kind).is_some() {
                self.errs.push(
                    Diagnostic::new("E214", span, format!("two columns are both named `{name}`"))
                        .hint("rename one with `as`"),
                );
            }
        }

        let mut sort_scope = std::mem::take(&mut self.scope);
        sort_scope.extend(next.clone());
        self.sort_scope = sort_scope;
        self.scope = next;
    }

    /// Checks an expression against the variables currently in scope.
    fn expr_here(&mut self, expr: &Expr, aggregates_ok: bool) {
        let scope = std::mem::take(&mut self.scope);
        self.expr(expr, &scope, aggregates_ok);
        self.scope = scope;
    }

    fn expr(&mut self, expr: &Expr, scope: &Scope, agg: bool) {
        match &expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::Null
            | ExprKind::Param(_) => {}
            ExprKind::Var(name) => {
                if !scope.contains_key(name) {
                    self.errs.push(
                        Diagnostic::new("E201", expr.span, format!("`{name}` is not defined"))
                            .maybe_hint(
                                self.bare_property(name, scope)
                                    .or_else(|| suggest(name, scope.keys().map(String::as_str))),
                            ),
                    );
                }
            }
            ExprKind::Prop(base, prop) => {
                self.expr(base, scope, agg);
                if let ExprKind::Var(var) = &base.kind
                    && let Some(kind) = scope.get(var)
                {
                    if matches!(kind, Kind::Rels(_)) {
                        self.errs.push(
                            Diagnostic::new(
                                "E215",
                                expr.span,
                                format!(
                                    "`{var}` is a list of relationships, one per step, so it has no `{}` of its own",
                                    prop.name
                                ),
                            )
                            .hint(format!(
                                "test every step: `all(r.{0} ... for r in {var})`, or collect them: `[r.{0} for r in {var}]`",
                                prop.name
                            )),
                        );
                    }
                    self.prop_known(kind, prop);
                }
            }
            ExprKind::Call { name, args, .. } => {
                for arg in args {
                    self.expr(arg, scope, agg);
                }
                let lower = name.name.to_lowercase();
                let extra = self.schema.map_or(&[][..], |s| &s.functions[..]);
                if !name.name.contains('.')
                    && !FUNCTIONS.iter().any(|f| f.to_lowercase() == lower)
                    && !extra.iter().any(|f| f.to_lowercase() == lower)
                {
                    let known = FUNCTIONS
                        .iter()
                        .copied()
                        .chain(extra.iter().map(String::as_str));
                    let hint = crate::diag::closest(&name.name, known)
                        .map(|c| format!("did you mean `{c}`?"))
                        .unwrap_or_else(|| {
                            "use a Cypher built-in, a namespaced function such as `apoc.text.join`, or list it under \"functions\" in the schema".to_string()
                        });
                    self.errs.push(
                        Diagnostic::new(
                            "E221",
                            name.span,
                            format!("unknown function `{}`", name.name),
                        )
                        .hint(hint),
                    );
                }
                if !agg && AGGREGATES.contains(&lower.as_str()) {
                    self.errs.push(
                        Diagnostic::new(
                            "E212",
                            expr.span,
                            format!("`{}` cannot be used here", name.name),
                        )
                        .hint(format!(
                            "compute it first: `select ..., {}(...) as n`, then use `n`",
                            name.name
                        )),
                    );
                }
            }
            ExprKind::List(items) => {
                for item in items {
                    self.expr(item, scope, agg);
                }
            }
            ExprKind::Map(entries) => {
                for (_, value) in entries {
                    self.expr(value, scope, agg);
                }
            }
            ExprKind::Index(base, index) => {
                self.expr(base, scope, agg);
                self.expr(index, scope, agg);
            }
            ExprKind::Slice(base, lo, hi) => {
                self.expr(base, scope, agg);
                for bound in [lo, hi].into_iter().flatten() {
                    self.expr(bound, scope, agg);
                }
            }
            ExprKind::Unary(op, inner) => {
                self.expr(inner, scope, agg);
                let ty = self.ty(inner, scope);
                let (ok, word, want) = match op {
                    UnOp::Not => (ty.is(Ty::Bool), "not", "true/false"),
                    UnOp::Neg => (ty.number_or_unknown(), "-", "a number"),
                };
                if !ok {
                    self.errs.push(Diagnostic::new(
                        "E220",
                        expr.span,
                        format!("`{word}` needs {want}, but this is {}", ty.describe()),
                    ));
                }
            }
            ExprKind::Binary(op, lhs, rhs) => {
                self.expr(lhs, scope, agg);
                self.expr(rhs, scope, agg);
                let (a, b) = (self.ty(lhs, scope), self.ty(rhs, scope));
                let ok = match op {
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        a.fits(b)
                    }
                    BinOp::Contains | BinOp::StartsWith | BinOp::EndsWith | BinOp::Matches => {
                        a.is(Ty::Str) && b.is(Ty::Str)
                    }
                    BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => {
                        a.number_or_unknown() && b.number_or_unknown()
                    }
                    BinOp::And | BinOp::Or | BinOp::Xor => a.is(Ty::Bool) && b.is(Ty::Bool),
                    BinOp::In => b.is(Ty::List),
                    // `+` also joins strings and lists.
                    BinOp::Add => true,
                };
                if !ok {
                    // Name the property whose schema type decided this.
                    let from_schema = [lhs, rhs].into_iter().find_map(|side| match &side.kind {
                        ExprKind::Prop(_, prop) if self.ty(side, scope) != Ty::Unknown => {
                            Some(format!(
                                "the schema says `{}` is {}",
                                prop.name,
                                self.ty(side, scope).describe()
                            ))
                        }
                        _ => None,
                    });
                    self.errs.push(
                        Diagnostic::new(
                            "E220",
                            expr.span,
                            format!(
                                "`{}` cannot be used between {} and {}",
                                op_word(*op),
                                a.describe(),
                                b.describe()
                            ),
                        )
                        .maybe_hint(from_schema),
                    );
                }
            }
            ExprKind::IsNull { expr: inner, .. } => self.expr(inner, scope, agg),
            ExprKind::HasLabel {
                expr: inner,
                labels,
                ..
            } => {
                self.expr(inner, scope, agg);
                let is_rel = matches!(
                    &inner.kind,
                    ExprKind::Var(v) if matches!(scope.get(v), Some(Kind::Rel(_)))
                );
                if is_rel {
                    self.rel_tests.insert(expr.span.start);
                }
                for label in labels {
                    if is_rel {
                        self.type_known(label);
                    } else {
                        self.label_known(label);
                    }
                }
            }
            ExprKind::Case {
                subject,
                arms,
                default,
            } => {
                for e in subject.iter().chain(default) {
                    self.expr(e, scope, agg);
                }
                for (when, then) in arms {
                    self.expr(when, scope, agg);
                    self.expr(then, scope, agg);
                }
            }
            ExprKind::ListComp {
                var,
                list,
                pred,
                value,
            } => {
                self.expr(list, scope, agg);
                let mut inner = scope.clone();
                inner.insert(var.name.clone(), item_kind(list, scope));
                for e in pred.iter().chain(value) {
                    self.expr(e, &inner, agg);
                }
            }
            ExprKind::Quantifier {
                var, list, pred, ..
            } => {
                self.expr(list, scope, agg);
                let mut inner = scope.clone();
                inner.insert(var.name.clone(), item_kind(list, scope));
                self.expr(pred, &inner, agg);
            }
            ExprKind::Subquery { kind, clauses } => {
                // The pattern sees the outer variables; what it binds stays
                // inside.
                let saved = std::mem::replace(&mut self.scope, scope.clone());
                let saved_sort = std::mem::take(&mut self.sort_scope);
                let saved_phase = std::mem::replace(&mut self.phase, Phase::Open);
                let saved_strict = std::mem::replace(&mut self.strict_return, false);
                let (ret, _) = self.run(clauses);
                let one_value = matches!(ret, Some(p) if p.items.len() == 1 && !p.star);
                if *kind == SubqueryKind::Collect && !one_value {
                    self.errs.push(
                        Diagnostic::new(
                            "E101",
                            expr.span,
                            "`collect(...)` must end with `select` of exactly one value",
                        )
                        .hint("for example `collect(join p ACTED_IN m select m.title)`"),
                    );
                }
                self.scope = saved;
                self.sort_scope = saved_sort;
                self.phase = saved_phase;
                self.strict_return = saved_strict;
            }
            ExprKind::MapProjection { var, items } => {
                let kind = scope.get(&var.name).cloned();
                if kind.is_none() {
                    self.errs.push(
                        Diagnostic::new("E201", var.span, format!("`{}` is not defined", var.name))
                            .maybe_hint(suggest(&var.name, scope.keys().map(String::as_str))),
                    );
                }
                for item in items {
                    match item {
                        ProjectionItem::Prop(prop) => {
                            if let Some(kind) = &kind {
                                self.prop_known(kind, prop);
                            }
                        }
                        ProjectionItem::All => {}
                        ProjectionItem::Pair(_, value) => self.expr(value, scope, agg),
                        ProjectionItem::Var(v) => {
                            if !scope.contains_key(&v.name) {
                                self.errs.push(
                                    Diagnostic::new(
                                        "E201",
                                        v.span,
                                        format!("`{}` is not defined", v.name),
                                    )
                                    .hint(format!(
                                        "for a property write `.{0}`; for a computed entry write `{0}: value`",
                                        v.name
                                    )),
                                );
                            }
                        }
                    }
                }
            }
            ExprKind::Reduce {
                acc,
                init,
                var,
                list,
                body,
            } => {
                self.expr(init, scope, agg);
                self.expr(list, scope, agg);
                let mut inner = scope.clone();
                inner.insert(acc.name.clone(), Kind::Value);
                inner.insert(var.name.clone(), item_kind(list, scope));
                self.expr(body, &inner, agg);
            }
        }
    }

    /// The schema's type for a property of this kind of thing.
    fn prop_ty(&self, kind: &Kind, prop: &str) -> Ty {
        let Some(schema) = self.schema else {
            return Ty::Unknown;
        };
        let text = match kind {
            Kind::Node(labels) => labels
                .iter()
                .filter_map(|l| schema.nodes.get(l))
                .find_map(|props| props.get(prop)),
            Kind::Rel(types) => schema
                .edges
                .iter()
                .filter(|e| types.contains(&e.ty))
                .find_map(|e| e.props.get(prop)),
            Kind::Rels(_) | Kind::Value => None,
        };
        text.map_or(Ty::Unknown, |t| Ty::parse(t))
    }

    /// Best-effort static type of an expression; `Unknown` whenever unsure.
    fn ty(&self, expr: &Expr, scope: &Scope) -> Ty {
        match &expr.kind {
            ExprKind::Int(_) => Ty::Int,
            ExprKind::Float(_) => Ty::Float,
            ExprKind::Str(_) => Ty::Str,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::List(_) | ExprKind::ListComp { .. } | ExprKind::Slice(..) => Ty::List,
            ExprKind::Map(_) | ExprKind::MapProjection { .. } => Ty::Map,
            ExprKind::Prop(base, prop) => match &base.kind {
                ExprKind::Var(var) => scope
                    .get(var)
                    .map_or(Ty::Unknown, |kind| self.prop_ty(kind, &prop.name)),
                _ => Ty::Unknown,
            },
            ExprKind::Unary(UnOp::Not, _)
            | ExprKind::IsNull { .. }
            | ExprKind::HasLabel { .. }
            | ExprKind::Quantifier { .. } => Ty::Bool,
            ExprKind::Unary(UnOp::Neg, inner) => match self.ty(inner, scope) {
                ty if ty.numeric() => ty,
                _ => Ty::Unknown,
            },
            ExprKind::Binary(op, lhs, rhs) => {
                let (a, b) = (self.ty(lhs, scope), self.ty(rhs, scope));
                match op {
                    BinOp::Add if a == Ty::Str && b == Ty::Str => Ty::Str,
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Mod
                        if a.numeric() && b.numeric() =>
                    {
                        if a == Ty::Float || b == Ty::Float {
                            Ty::Float
                        } else {
                            Ty::Int
                        }
                    }
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Mod | BinOp::Div => Ty::Unknown,
                    BinOp::Pow => Ty::Float,
                    _ => Ty::Bool,
                }
            }
            ExprKind::Subquery { kind, .. } => match kind {
                SubqueryKind::Exists => Ty::Bool,
                SubqueryKind::Count => Ty::Int,
                SubqueryKind::Collect => Ty::List,
            },
            ExprKind::Call { name, .. } => match name.name.to_lowercase().as_str() {
                "count" | "size" | "length" | "tointeger" | "id" => Ty::Int,
                "tostring" | "toupper" | "tolower" | "trim" | "ltrim" | "rtrim" | "replace"
                | "substring" | "left" | "right" | "type" | "upper" | "lower" => Ty::Str,
                "tofloat" | "rand" | "sqrt" => Ty::Float,
                "toboolean" | "isempty" => Ty::Bool,
                "collect" | "labels" | "keys" | "nodes" | "relationships" | "range" | "split"
                | "tail" => Ty::List,
                _ => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    /// Reports a value written to a property whose schema type it cannot be.
    fn assignable(&mut self, kind: &Kind, prop: &Ident, value: &Expr) {
        let want = self.prop_ty(kind, &prop.name);
        let have = self.ty(value, &self.scope);
        if !want.fits(have) {
            self.errs.push(Diagnostic::new(
                "E220",
                value.span,
                format!(
                    "`{}` is {} in the schema, but this value is {}",
                    prop.name,
                    want.describe(),
                    have.describe()
                ),
            ));
        }
    }
}

/// What is known of a procedure: fewest and most arguments, and each
/// field it yields with its type.
type Signature<'a> = (usize, usize, Vec<(&'a str, &'a str)>);

/// What one item of a list is, where that is known: the relationships of a
/// variable-length join are relationships of its types.
fn item_kind(list: &Expr, scope: &Scope) -> Kind {
    // What cannot be told apart from a list of nodes is allowed to be one:
    // `each m in ring` then `join m PLACED o`. A node of no known label
    // has no checks on its properties, so nothing is claimed about it.
    let maybe_node = Kind::Node(Vec::new());
    match &list.kind {
        ExprKind::Var(name) => match scope.get(name) {
            Some(Kind::Rels(types)) => Kind::Rel(types.clone()),
            _ => maybe_node,
        },
        ExprKind::Call { name, .. } if name.name == "nodes" => maybe_node,
        ExprKind::Call { name, .. } if name.name == "relationships" => Kind::Rel(Vec::new()),
        ExprKind::Param(_)
        | ExprKind::Prop(..)
        | ExprKind::Index(..)
        | ExprKind::Slice(..)
        | ExprKind::Binary(BinOp::Add, ..) => maybe_node,
        ExprKind::List(items)
            if !items.is_empty()
                && items.iter().all(|item| {
                    matches!(&item.kind, ExprKind::Var(v) if matches!(scope.get(v), Some(Kind::Node(_))))
                }) =>
        {
            maybe_node
        }
        _ => Kind::Value,
    }
}

/// Neo4j's own procedures: name, fewest and most arguments, fields yielded.
const PROCEDURES: &[(&str, usize, usize, &[&str])] = &[
    ("db.labels", 0, 0, &["label"]),
    ("db.relationshipTypes", 0, 0, &["relationshipType"]),
    ("db.propertyKeys", 0, 0, &["propertyKey"]),
    ("db.schema.visualization", 0, 0, &["nodes", "relationships"]),
    (
        "db.schema.nodeTypeProperties",
        0,
        0,
        &[
            "nodeType",
            "nodeLabels",
            "propertyName",
            "propertyTypes",
            "mandatory",
        ],
    ),
    (
        "db.schema.relTypeProperties",
        0,
        0,
        &["relType", "propertyName", "propertyTypes", "mandatory"],
    ),
    ("db.index.fulltext.queryNodes", 2, 3, &["node", "score"]),
    (
        "db.index.fulltext.queryRelationships",
        2,
        3,
        &["relationship", "score"],
    ),
    ("db.index.vector.queryNodes", 3, 3, &["node", "score"]),
    (
        "db.index.vector.queryRelationships",
        3,
        3,
        &["relationship", "score"],
    ),
    ("db.awaitIndexes", 0, 1, &[]),
    ("db.awaitIndex", 1, 2, &[]),
    ("db.info", 0, 0, &["id", "name", "creationDate"]),
    ("db.ping", 0, 0, &["success"]),
    ("db.stats.retrieve", 1, 2, &["section", "data"]),
    ("dbms.components", 0, 0, &["name", "versions", "edition"]),
    ("dbms.info", 0, 0, &["id", "name", "creationDate"]),
    (
        "dbms.listConfig",
        0,
        1,
        &[
            "name",
            "description",
            "value",
            "dynamic",
            "defaultValue",
            "startupValue",
            "explicitlySet",
            "validValues",
        ],
    ),
    (
        "dbms.showCurrentUser",
        0,
        0,
        &["username", "roles", "flags"],
    ),
    ("tx.getMetaData", 0, 0, &["metadata"]),
    ("tx.setMetaData", 1, 1, &[]),
];

/// The schema edges a hop could follow: those of its types, or all of them
/// for the any-type hop `_`.
fn hop_edges<'s>(schema: &'s Schema, h: &Hop) -> Vec<&'s crate::schema::Edge> {
    schema
        .edges
        .iter()
        .filter(|e| h.any_type() || h.types.iter().any(|t| t.name == e.ty))
        .collect()
}

/// Whether a node with these known labels (none = unknown) can be `have`.
fn fits(want: &[String], have: &str) -> bool {
    want.is_empty() || want.iter().any(|w| w == have)
}

fn end_text(labels: &[String]) -> String {
    if labels.is_empty() {
        "any node".to_string()
    } else {
        format!("`{}`", labels.join(" & "))
    }
}
