//! Syntax tree for a Trail query.

use crate::diag::Span;

#[derive(Debug, Clone, PartialEq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

/// One or more parts joined by `union`.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub clauses: Vec<Clause>,
    /// How this part joins the one before it: `union all` keeps duplicates.
    pub union_all: bool,
    /// Where the part ends, for "something is missing" errors.
    pub end: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Clause {
    Find(Find),
    Hop(Hop),
    Where {
        expr: Expr,
        span: Span,
    },
    Keep(Projection),
    Return(Projection),
    Sort {
        keys: Vec<SortKey>,
        span: Span,
    },
    Skip {
        expr: Expr,
        span: Span,
    },
    Limit {
        expr: Expr,
        span: Span,
    },
    Each {
        var: Ident,
        list: Expr,
        span: Span,
    },
    Call(Call),
    Create(NodeSpec),
    Link(Link),
    Merge(Merge),
    Set {
        items: Vec<SetItem>,
        span: Span,
    },
    Remove {
        items: Vec<RemoveItem>,
        span: Span,
    },
    Delete {
        detach: bool,
        exprs: Vec<Expr>,
        span: Span,
    },
    Sub(Sub),
    Foreach(Foreach),
    Load(Load),
    Admin(Admin),
    /// `group by a, b`: optional, and only ever a statement of what the
    /// `select` before it already groups by.
    GroupBy {
        exprs: Vec<Expr>,
        span: Span,
    },
    /// `having cond`: a filter on the rows of the final `select`.
    Having {
        expr: Expr,
        span: Span,
    },
    Repeat(Repeat),
    Group(Group),
}

impl Clause {
    pub fn span(&self) -> Span {
        match self {
            Clause::Find(f) => f.span,
            Clause::Hop(h) => h.span,
            Clause::Keep(p) | Clause::Return(p) => p.span,
            Clause::Call(c) => c.span,
            Clause::Create(n) => n.span,
            Clause::Link(l) => l.span,
            Clause::Merge(m) => m.span,
            Clause::Sub(x) => x.span,
            Clause::Foreach(x) => x.span,
            Clause::Load(x) => x.span,
            Clause::Admin(x) => x.span,
            Clause::Repeat(x) => x.span,
            Clause::Group(x) => x.span,
            Clause::GroupBy { span, .. } | Clause::Having { span, .. } => *span,
            Clause::Where { span, .. }
            | Clause::Sort { span, .. }
            | Clause::Skip { span, .. }
            | Clause::Limit { span, .. }
            | Clause::Each { span, .. }
            | Clause::Set { span, .. }
            | Clause::Remove { span, .. }
            | Clause::Delete { span, .. } => *span,
        }
    }

    /// The keyword a writer would recognise the clause by.
    pub fn keyword(&self) -> &'static str {
        match self {
            Clause::Find(_) => "from",
            Clause::Hop(_) => "join",
            Clause::Where { .. } => "where",
            Clause::Keep(_) | Clause::Return(_) => "select",
            Clause::Sort { .. } => "order by",
            Clause::Skip { .. } => "offset",
            Clause::GroupBy { .. } => "group by",
            Clause::Having { .. } => "having",
            Clause::Repeat(_) => "repeat",
            Clause::Group(g) if g.optional => "left join",
            Clause::Group(_) => "join",
            Clause::Limit { .. } => "limit",
            Clause::Each { .. } => "each",
            Clause::Call(_) => "call",
            Clause::Create(_) => "create",
            Clause::Link(_) => "link",
            Clause::Merge(_) => "merge",
            Clause::Set { .. } => "set",
            Clause::Remove { .. } => "remove",
            Clause::Delete { .. } => "delete",
            Clause::Sub(_) => "sub",
            Clause::Foreach(_) => "foreach",
            Clause::Load(_) => "load csv",
            Clause::Admin(a) => a.kind.keyword(),
        }
    }

    pub fn is_write(&self) -> bool {
        matches!(
            self,
            Clause::Create(_)
                | Clause::Link(_)
                | Clause::Merge(_)
                | Clause::Set { .. }
                | Clause::Remove { .. }
                | Clause::Delete { .. }
                | Clause::Foreach(_)
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Find {
    pub optional: bool,
    pub var: Ident,
    pub labels: Vec<Ident>,
    /// `from n: A | B`: any one of the labels, rather than all of them.
    pub any_label: bool,
    /// `from p: Person {name: "Ann"}`: property values the node must have.
    pub props: Props,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Out,
    In,
    Any,
}

/// `*`, `*2`, `*1..3`, `*2..`, `*..3`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub min: Option<u32>,
    pub max: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortest {
    No,
    One,
    All,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hop {
    pub optional: bool,
    pub shortest: Shortest,
    pub from: Ident,
    /// Labels written on the starting node: `hop d: Person DIRECTED m`.
    pub from_labels: Vec<Ident>,
    pub from_any_label: bool,
    pub from_props: Props,
    /// A further step of the pattern the previous `join` began:
    /// `join a R b S c` is two hops matched as one pattern. `from` repeats
    /// the previous target, or is `_` when that was anonymous.
    pub chain: bool,
    /// `None` means "work it out from the schema".
    pub dir: Option<Dir>,
    pub types: Vec<Ident>,
    pub rel_var: Option<Ident>,
    pub range: Option<Range>,
    /// `None` is the anonymous target `_`.
    pub to: Option<Ident>,
    pub to_labels: Vec<Ident>,
    pub to_any_label: bool,
    pub to_props: Props,
    /// Name for the whole path walked.
    pub path: Option<Ident>,
    /// `join PARENT_OF(parent=a, child=b)`: the schema's names for the two
    /// ends, in the order `from` and `to` were written. The direction then
    /// comes from the names, not from the order.
    pub roles: Option<(Ident, Ident)>,
    pub span: Span,
}

impl Hop {
    /// `hop a out _ b`: a relationship of any type.
    pub fn any_type(&self) -> bool {
        matches!(self.types.as_slice(), [only] if only.name == "_")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Projection {
    pub distinct: bool,
    /// Leading `*`: everything in scope.
    pub star: bool,
    pub items: Vec<Item>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub expr: Expr,
    pub alias: Option<Ident>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SortKey {
    pub expr: Expr,
    pub desc: bool,
    /// `nulls first` (true) or `nulls last` (false), when stated.
    pub nulls_first: Option<bool>,
}

/// `repeat a to b *1..3 ( join x KNOWS y where y.age > x.age )`: the
/// pattern in brackets, walked end to end the stated number of times.
#[derive(Debug, Clone, PartialEq)]
pub struct Repeat {
    pub optional: bool,
    pub from: NodeSpec,
    pub to: NodeSpec,
    pub range: Range,
    /// `join` clauses forming one chain, then at most one `where`.
    pub body: Vec<Clause>,
    pub path: Option<Ident>,
    pub span: Span,
}

/// `join ( from a: A  join a R b  join c S b  where ... )`: several patterns
/// matched as one, so that `left join ( ... )` is all of them or none, and
/// no relationship is used twice among them.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub optional: bool,
    /// `from`, `join` and `repeat` clauses, then any `where`.
    pub body: Vec<Clause>,
    pub span: Span,
}

/// `sub ( ... )`: a nested query run once per incoming row.
#[derive(Debug, Clone, PartialEq)]
pub struct Sub {
    pub parts: Vec<Part>,
    /// `batch` / `batch 1000`: commit in separate transactions.
    pub batch: Option<Option<u32>>,
    pub span: Span,
}

/// `foreach x in list do ( <write clauses> )`
#[derive(Debug, Clone, PartialEq)]
pub struct Foreach {
    pub var: Ident,
    pub list: Expr,
    pub body: Vec<Clause>,
    pub span: Span,
}

/// `load csv "file:///x.csv" as row`
#[derive(Debug, Clone, PartialEq)]
pub struct Load {
    pub url: Expr,
    pub var: Ident,
    pub headers: bool,
    pub separator: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Constraint {
    Unique,
    Required,
    Key,
}

/// What an index or constraint is on: a label, or (`link`) a relationship type.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexTarget {
    pub is_rel: bool,
    pub name: Ident,
    pub props: Vec<Ident>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AdminKind {
    CreateIndex {
        name: Option<Ident>,
        target: IndexTarget,
    },
    CreateConstraint {
        name: Option<Ident>,
        target: IndexTarget,
        kind: Constraint,
    },
    DropIndex(Ident),
    DropConstraint(Ident),
    ShowIndexes,
    ShowConstraints,
}

impl AdminKind {
    pub fn keyword(&self) -> &'static str {
        match self {
            AdminKind::CreateIndex { .. } => "create index",
            AdminKind::CreateConstraint { .. } => "create constraint",
            AdminKind::DropIndex(_) => "drop index",
            AdminKind::DropConstraint(_) => "drop constraint",
            AdminKind::ShowIndexes => "show indexes",
            AdminKind::ShowConstraints => "show constraints",
        }
    }
}

/// A schema command. Always a whole query on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Admin {
    pub kind: AdminKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubqueryKind {
    Exists,
    Count,
    Collect,
}

/// One entry of a map projection `p {.name, .*, key: value, other}`.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectionItem {
    Prop(Ident),
    All,
    Pair(Ident, Expr),
    Var(Ident),
}

/// `call db.labels() yield label as l`
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// Dotted procedure name.
    pub name: Ident,
    pub args: Vec<Expr>,
    pub yields: Vec<(Ident, Option<Ident>)>,
    /// `yield *`: every field, for a call that is the whole query.
    pub yield_all: bool,
    pub span: Span,
}

pub type Props = Vec<(Ident, Expr)>;

/// A node to create or merge: `p: Person {name: "x"}`
#[derive(Debug, Clone, PartialEq)]
pub struct NodeSpec {
    /// `None` is the anonymous `_`.
    pub var: Option<Ident>,
    pub labels: Vec<Ident>,
    pub props: Props,
    pub span: Span,
}

/// A relationship to create or merge, from `from` to `to` unless
/// `reversed`. An end written with a label or properties is a node created
/// along with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// A further step of the pattern the previous `link` began:
    /// `link a R b S c`. `from` then repeats the previous end.
    pub chain: bool,
    /// `link a R b in S c`: this step points back, from `to` to `from`.
    /// Only a chained step can be; a single `link a in R b` is stored as
    /// `link b R a`.
    pub reversed: bool,
    pub from: NodeSpec,
    pub ty: Ident,
    pub rel_var: Option<Ident>,
    pub to: NodeSpec,
    pub props: Props,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum MergeTarget {
    Node(NodeSpec),
    Link(Link),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Merge {
    pub target: MergeTarget,
    /// Further steps of a merged chain: `merge link a R b S c`.
    pub rest: Vec<Link>,
    pub on_create: Vec<SetItem>,
    pub on_match: Vec<SetItem>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SetItem {
    /// `x.prop = value`
    Prop {
        var: Ident,
        prop: Ident,
        value: Expr,
    },
    /// `x += {map}`: add or overwrite the listed properties
    Update { var: Ident, value: Expr },
    /// `x = {map}`: replace all properties
    Replace { var: Ident, value: Expr },
    /// `x: Label`
    Labels { var: Ident, labels: Vec<Ident> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoveItem {
    Prop { var: Ident, prop: Ident },
    Labels { var: Ident, labels: Vec<Ident> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int(String),
    Float(String),
    Str(String),
    Bool(bool),
    Null,
    Param(String),
    Var(String),
    Prop(Box<Expr>, Ident),
    Call {
        /// May be dotted: `apoc.text.join`.
        name: Ident,
        distinct: bool,
        /// `count(*)`
        star: bool,
        args: Vec<Expr>,
    },
    List(Vec<Expr>),
    Map(Props),
    Index(Box<Expr>, Box<Expr>),
    Slice(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    IsNull {
        expr: Box<Expr>,
        negated: bool,
    },
    /// `p is Person`
    HasLabel {
        expr: Box<Expr>,
        labels: Vec<Ident>,
        negated: bool,
    },
    Case {
        subject: Option<Box<Expr>>,
        arms: Vec<(Expr, Expr)>,
        default: Option<Box<Expr>>,
    },
    /// `[x in list where pred | value]`
    ListComp {
        var: Ident,
        list: Box<Expr>,
        pred: Option<Box<Expr>>,
        value: Option<Box<Expr>>,
    },
    /// `any(x in list where pred)`; also `all`, `none`, `single`
    Quantifier {
        kind: String,
        var: Ident,
        list: Box<Expr>,
        pred: Box<Expr>,
    },
    /// `exists(hop ...)`, `count(hop ...)` or `collect(hop ... return x)`
    Subquery {
        kind: SubqueryKind,
        clauses: Vec<Clause>,
    },
    /// `p {.name, .born}`
    MapProjection {
        var: Ident,
        items: Vec<ProjectionItem>,
    },
    /// `reduce(total = 0, x in xs | total + x)`
    Reduce {
        acc: Ident,
        init: Box<Expr>,
        var: Ident,
        list: Box<Expr>,
        body: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Not,
    Neg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Or,
    Xor,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Contains,
    StartsWith,
    EndsWith,
    Matches,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

impl Clause {
    /// The expressions written directly in this clause, for the clauses
    /// that read. Nested clauses (`sub`, `foreach`, `repeat`) are left out.
    pub fn exprs_mut(&mut self) -> Vec<&mut Expr> {
        fn props(list: &mut Props) -> impl Iterator<Item = &mut Expr> {
            list.iter_mut().map(|(_, value)| value)
        }
        match self {
            Clause::Find(f) => props(&mut f.props).collect(),
            Clause::Hop(h) => props(&mut h.from_props)
                .chain(props(&mut h.to_props))
                .collect(),
            Clause::Where { expr, .. }
            | Clause::Having { expr, .. }
            | Clause::Skip { expr, .. }
            | Clause::Limit { expr, .. } => vec![expr],
            Clause::Keep(p) | Clause::Return(p) => {
                p.items.iter_mut().map(|item| &mut item.expr).collect()
            }
            Clause::GroupBy { exprs, .. } | Clause::Delete { exprs, .. } => {
                exprs.iter_mut().collect()
            }
            Clause::Sort { keys, .. } => keys.iter_mut().map(|k| &mut k.expr).collect(),
            Clause::Each { list, .. } => vec![list],
            Clause::Call(c) => c.args.iter_mut().collect(),
            Clause::Create(n) => props(&mut n.props).collect(),
            Clause::Set { items, .. } => items
                .iter_mut()
                .filter_map(|item| match item {
                    SetItem::Prop { value, .. }
                    | SetItem::Update { value, .. }
                    | SetItem::Replace { value, .. } => Some(value),
                    SetItem::Labels { .. } => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

impl NodeSpec {
    /// Written with a label or properties: a node of its own, not a
    /// reference to one bound earlier.
    pub fn declared(&self) -> bool {
        !self.labels.is_empty() || !self.props.is_empty()
    }
}

impl Expr {
    pub fn var(name: &str, span: Span) -> Expr {
        Expr {
            kind: ExprKind::Var(name.to_string()),
            span,
        }
    }

    /// The expressions directly inside this one. Subqueries are opaque.
    pub fn children_mut(&mut self) -> Vec<&mut Expr> {
        match &mut self.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::Null
            | ExprKind::Param(_)
            | ExprKind::Var(_)
            | ExprKind::Subquery { .. } => Vec::new(),
            ExprKind::Prop(base, _) => vec![base],
            ExprKind::Call { args, .. } => args.iter_mut().collect(),
            ExprKind::List(items) => items.iter_mut().collect(),
            ExprKind::Map(entries) => entries.iter_mut().map(|(_, v)| v).collect(),
            ExprKind::Index(a, b) => vec![a, b],
            ExprKind::Slice(base, lo, hi) => {
                let mut out: Vec<&mut Expr> = vec![base];
                out.extend(lo.as_deref_mut());
                out.extend(hi.as_deref_mut());
                out
            }
            ExprKind::Unary(_, inner) => vec![inner],
            ExprKind::Binary(_, a, b) => vec![a, b],
            ExprKind::IsNull { expr, .. } | ExprKind::HasLabel { expr, .. } => vec![expr],
            ExprKind::Case {
                subject,
                arms,
                default,
            } => {
                let mut out: Vec<&mut Expr> = Vec::new();
                out.extend(subject.as_deref_mut());
                for (when, then) in arms {
                    out.push(when);
                    out.push(then);
                }
                out.extend(default.as_deref_mut());
                out
            }
            ExprKind::ListComp {
                list, pred, value, ..
            } => {
                let mut out: Vec<&mut Expr> = vec![list];
                out.extend(pred.as_deref_mut());
                out.extend(value.as_deref_mut());
                out
            }
            ExprKind::Quantifier { list, pred, .. } => vec![list, pred],
            ExprKind::MapProjection { items, .. } => items
                .iter_mut()
                .filter_map(|item| match item {
                    ProjectionItem::Pair(_, value) => Some(value),
                    _ => None,
                })
                .collect(),
            ExprKind::Reduce {
                init, list, body, ..
            } => vec![init, list, body],
        }
    }

    /// Calls `f` on this expression and everything inside it, outermost
    /// first. `f` returns false to leave an expression's insides alone.
    pub fn walk_mut(&mut self, f: &mut impl FnMut(&mut Expr) -> bool) {
        if f(self) {
            for child in self.children_mut() {
                child.walk_mut(f);
            }
        }
    }

    /// Whether `test` holds for this expression or any inside it.
    pub fn any(&self, test: &impl Fn(&Expr) -> bool) -> bool {
        let mut hit = false;
        self.clone().walk_mut(&mut |e| {
            hit |= test(e);
            !hit
        });
        hit
    }
}
