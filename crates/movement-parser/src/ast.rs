//! The statement-layer AST, mirroring packages/movement-lang/parser/ast.ts
//! field for field and `kind` for `kind`. Serialised through
//! `to_sorted_json`, so declaration order is irrelevant; absent optionals are
//! omitted, never null, because the TypeScript side tests them with
//! `=== undefined` (and `declared?: undefined` tells the two extraction node
//! forms apart).
//!
//! A struct that is a member of a union AND appears on its own elsewhere
//! (`CallStatement`, `ShapeDeclaration`, the other statements) carries its
//! own `kind` tag, because the TypeScript object is the same one in both
//! places; the unions over such structs are then untagged.
//!
//! Every `Loc` is 1-based, its column counted in UTF-16 units.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loc {
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: Loc,
    pub end: Loc,
}

/// A value-expression position, captured verbatim. `eager` asks the
/// serialiser to mark it so the eager export can find every slot afterwards
/// (a `DurationLiteral` has the same two fields and must not be mistaken
/// for one).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExprSlot {
    pub raw: String,
    pub span: Span,
    #[serde(rename = "__slot", default, skip_serializing_if = "std::ops::Not::not")]
    pub eager: bool,
}

impl ExprSlot {
    /// A slot that is not the statement parse's: a piece of another slot's
    /// text, or a slot built by the engine.
    pub fn plain(raw: String, span: Span) -> Self {
        ExprSlot { raw, span, eager: false }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeRef {
    pub graph: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hops_raw: Option<String>,
    /// A field's type borrowed by path, `<crm-[:Company]->.Stage>` or off a
    /// walk, `<crm-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->.Amount>`,
    /// or off a record type a name is, with no hop (`<Ops.Name>`): the
    /// field read off the records the address lands on. Only a typed
    /// variable's and a named type's type is written so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<BorrowedField>,
    /// `<number | null>`: the value may be absent. Set only on a parameter,
    /// a return and a typed variable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nullable: Option<bool>,
    pub span: Span,
}

/// The field a borrowed type names, beside where the address it is read
/// off is written.
#[derive(Debug, Clone, PartialEq)]
pub struct BorrowedField {
    pub name: String,
    /// The address alone (`crm-[:Company]->`, no brackets and no field): a
    /// record type in its own right, whose one walk is kept and said there,
    /// and which a fix of the address replaces without touching the field.
    pub record: Span,
}

/// The tree's `field` is the field's name, as the TypeScript `TypeRef`
/// reads it; the address's span is the checker's alone.
impl Serialize for BorrowedField {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PathRoot {
    Name { name: String },
    Expression { expr: ExprSlot },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathHead {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<PathRoot>,
    pub hops_raw: String,
    /// Where `hops_raw` starts in the file: a place inside the hops is
    /// exact on any line. Not serialised: the span and the text are the
    /// head's interface.
    #[serde(skip)]
    pub hops_at: Loc,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Program {
    pub statements: Vec<Statement>,
    /// Every old spelling the program is written in, with its rewrite
    /// (crate::surface). Empty — and absent from the JSON — for a program in
    /// the current surface.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spelling: Vec<crate::surface::SpellingFinding>,
}

/// Read back by its `kind` (a parked state carries code as this tree): the
/// statement structs tag themselves on the way out only, so an untagged
/// read would take the first struct whose fields fit.
///
/// One list declares each variant with its `kind`; the enum, `kind()` and the
/// reading by `kind` are all generated from it, so a variant cannot be added
/// without its tag being readable.
macro_rules! statements {
    ($($variant:ident($ty:ident) = $kind:literal;)*) => {
        #[derive(Debug, Clone, PartialEq, Serialize)]
        #[serde(untagged)]
        pub enum Statement {
            $($variant($ty),)*
        }

        impl Statement {
            /// The `kind` tag the statement is written with.
            pub fn kind(&self) -> &'static str {
                match self {
                    $(Statement::$variant(_) => $kind,)*
                }
            }

            /// Where the statement is written.
            pub fn span(&self) -> Span {
                match self {
                    $(Statement::$variant(s) => s.span,)*
                }
            }
        }

    };
}

statements! {
    Import(ImportStatement) = "import";
    Assign(AssignStatement) = "assign";
    Shape(ShapeDeclaration) = "shape";
    Type(TypeDeclaration) = "type";
    Movement(MovementDeclaration) = "movement";
    Listen(ListenDeclaration) = "listen";
    Write(WriteStatement) = "write";
    Match(MatchStatement) = "match";
    Call(CallStatement) = "call";
    Fire(FireStatement) = "fire";
    Block(BlockStatement) = "block";
    Link(LinkStatement) = "link";
    Unlink(UnlinkStatement) = "unlink";
    Delete(DeleteStatement) = "delete";
    Refresh(RefreshStatement) = "refresh";
    If(IfStatement) = "if";
    Await(AwaitStatement) = "await";
    Combinator(CombinatorStatement) = "combinator";
    Collection(CollectionStatement) = "collection";
    Return(ReturnStatement) = "return";
    Error(ErrorStatement) = "error";
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "return")]
pub struct ReturnStatement {
    pub value: RValue,
    pub span: Span,
    /// A concise closure body that is one call (`(f) => f()`):
    /// TypeScript's `() => g()`, which hands back what `g`
    /// returns, and nothing when `g` returns nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub concise: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ImportSource {
    Builtin { namespace: String },
    File { path: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportedName {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "import")]
pub struct ImportStatement {
    pub names: Vec<ImportedName>,
    pub source: ImportSource,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "assign")]
pub struct AssignStatement {
    pub name: String,
    /// `s: <Thesis> = …`: the type the variable declares, written as a
    /// parameter's is. The value is held to it, and the name has it.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<ParamTypeRef>,
    pub value: RValue,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RValue {
    Construct { construct: ConstructionCall },
    Call { call: CallStatement },
    Write { write: WriteExpression },
    Match { r#match: MatchExpression },
    Link { link: LinkExpression },
    Extract { extract: ExtractExpression },
    ExtractCall {
        #[serde(rename = "extractCall")]
        extract_call: ExtractCallExpression,
    },
    Block { block: TraversalBlock },
    Await { r#await: AwaitExpression },
    Combinator { combinator: CombinatorExpression },
    Collection { collection: CollectionOpExpression },
    Members { members: MembersExpression },
    InlineBlock {
        #[serde(rename = "inlineBlock")]
        inline_block: InlineBlockExpression,
    },
    Callback { callback: CallbackExpression },
    Closure { closure: ClosureExpression },
    Node { node: NodeLiteral },
    Lazy { lazy: LazyTraversal },
    Expr { expr: ExprSlot },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LazyTraversal {
    pub head: PathHead,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mapping: Option<NodeLiteral>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConstructionCall {
    /// The adapter: a name an import binds, or, written with `connect`, the
    /// adapter's own key (a package tag `` `@lf/x` `` is read as `x`).
    pub callee: String,
    pub args: Vec<NamedArg>,
    pub span: Span,
    /// Written `connect x using c`, where `x` and `c` need no import; false
    /// for the older construction `x(credentials: c)`, which is refused.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub connect: bool,
    /// Written `connect #x`: `x` is a module of the project's own (a local
    /// command, file or server, an embedding host's adapter), named by its
    /// key; without `#` the name is a package's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedArg {
    pub name: String,
    pub value: ExprSlot,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_type: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WriteTarget {
    Linked {
        path: PathHead,
        #[serde(rename = "explicitType", skip_serializing_if = "Option::is_none")]
        explicit_type: Option<String>,
        span: Span,
    },
    Tuple {
        paths: Vec<PathHead>,
        #[serde(rename = "explicitType", skip_serializing_if = "Option::is_none")]
        explicit_type: Option<String>,
        span: Span,
    },
    /// `write a { … }`, `write m.k { … }`: the record a name or a member
    /// path holds, updated in place.
    Position {
        root: PathRoot,
        span: Span,
    },
}

impl WriteTarget {
    pub fn span(&self) -> Span {
        match self {
            WriteTarget::Linked { span, .. } | WriteTarget::Tuple { span, .. } | WriteTarget::Position { span, .. } => {
                *span
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteExpression {
    pub target: WriteTarget,
    pub unique_by: Vec<UniqueClause>,
    pub fields: Vec<FieldEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spreads: Option<Vec<WriteSpread>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bind: Option<BindClause>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<RefusalHandler>,
    pub span: Span,
}

/// `else (why) { … }` after a write: what runs when the system refused it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefusalHandler {
    pub name: String,
    pub name_span: Span,
    pub body: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BindClause {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "write")]
pub struct WriteStatement {
    pub write: WriteExpression,
    pub span: Span,
}

/// A `WriteTarget` that is not a position — `match`'s, and a link body's.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchExpression {
    pub target: WriteTarget,
    pub unique_by: Vec<UniqueClause>,
    pub fields: Vec<FieldEntry>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "match")]
pub struct MatchStatement {
    pub r#match: MatchExpression,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FieldWriteMode {
    #[serde(rename = "fill")]
    Fill,
    #[serde(rename = "append")]
    Append,
    #[serde(rename = "append-missing")]
    AppendMissing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldEntry {
    pub name: String,
    pub value: ExprSlot,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantics: Option<FieldWriteMode>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WriteSpread {
    /// The spread record's bound name, or a member path as written (`path`
    /// then says what it reads).
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<SpreadPath>,
    /// Only ever `fill`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantics: Option<FieldWriteMode>,
    pub span: Span,
}

/// `...m.k`: the bound name, then the keys read off it, in order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpreadPath {
    pub root: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UniqueClause {
    pub predicate: ExprSlot,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NodeLiteral {
    pub entries: Vec<NodeEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<GraphForm>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spreads: Option<Vec<MapSpread>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GraphForm {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<NamedSpan>,
}

/// `{ name, span }` — a name and where it was written.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NamedSpan {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeSequencing {
    Arrival,
    Document,
    Chronological,
}

impl EdgeSequencing {
    pub fn word(self) -> &'static str {
        match self {
            EdgeSequencing::Arrival => "arrival",
            EdgeSequencing::Document => "document",
            EdgeSequencing::Chronological => "chronological",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum NodeEntry {
    Value {
        name: String,
        value: ExprSlot,
        span: Span,
    },
    Nodes {
        name: String,
        nodes: Vec<NodeLiteral>,
        span: Span,
    },
    Declared {
        name: String,
        #[serde(rename = "type")]
        type_: TypeRef,
        #[serde(skip_serializing_if = "Option::is_none")]
        sequenced: Option<EdgeSequencing>,
        span: Span,
    },
    Traversal {
        name: String,
        head: PathHead,
        lazy: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        mapping: Option<NodeLiteral>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapSpread {
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<SpreadPath>,
    pub after: usize,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TraversalBlock {
    pub head: PathHead,
    pub body: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "block")]
pub struct BlockStatement {
    pub block: TraversalBlock,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum LinkTarget {
    Handle {
        name: String,
    },
    Match {
        r#match: Box<MatchExpression>,
        #[serde(rename = "impliedIdentity")]
        implied_identity: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LinkExpression {
    pub from: String,
    pub edge: String,
    pub to: LinkTarget,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "link")]
pub struct LinkStatement {
    pub link: LinkExpression,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "unlink")]
pub struct UnlinkStatement {
    pub from: String,
    pub edge: String,
    pub to: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "delete")]
pub struct DeleteStatement {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "refresh", rename_all = "camelCase")]
pub struct RefreshStatement {
    pub name: String,
    pub name_span: Span,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IfArm {
    pub condition: ExprSlot,
    pub body: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ElseArm {
    pub body: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "if", rename_all = "camelCase")]
pub struct IfStatement {
    pub arms: Vec<IfArm>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub else_arm: Option<ElseArm>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DurationLiteral {
    pub raw: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AwaitExpression {
    pub source: AwaitSource,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AwaitSource {
    /// `await <head>-[:Edge]->`: one record off a listenable edge, the first
    /// already there in the edge's order or else the first to arrive.
    /// `arrivals_only` (`await new …`): only one that arrives after the head
    /// record entered the run.
    Traversal {
        head: PathHead,
        span: Span,
        #[serde(rename = "arrivalsOnly", skip_serializing_if = "std::ops::Not::not")]
        arrivals_only: bool,
    },
    Combinator {
        combinator: CombinatorExpression,
        span: Span,
    },
    Sleep {
        duration: DurationLiteral,
        span: Span,
    },
    Until {
        condition: UntilCondition,
        #[serde(skip_serializing_if = "Option::is_none")]
        every: Option<DurationLiteral>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum UntilCondition {
    Closure { closure: ClosureExpression },
    Expr { expr: ExprSlot },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "await")]
pub struct AwaitStatement {
    pub r#await: AwaitExpression,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CombinatorKind {
    Race,
    Parallel,
    /// The join, which replaced `parallel`.
    All,
}

impl CombinatorKind {
    pub fn word(self) -> &'static str {
        match self {
            CombinatorKind::Race => "race",
            CombinatorKind::Parallel => "parallel",
            CombinatorKind::All => "all",
        }
    }
}

/// `kind` here is data (which combinator), not a union tag.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CombinatorExpression {
    pub kind: CombinatorKind,
    pub arms: CombinatorArms,
    /// `all(f, g, { concurrency: 2 })` — the settings record, written last: MAP's `concurrency` and `onError`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<ExprSlot>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CombinatorArms {
    Literal { arms: Vec<ArmExpression>, span: Span },
    /// `race(q, () => { … })` — the arms are the call's arguments, as written down as a bracket's.
    Arguments { arms: Vec<ArmExpression>, span: Span },
    Dynamic { expr: ExprSlot, span: Span },
}

impl CombinatorArms {
    /// The arms written down — in a bracket, or as the call's arguments. A
    /// collection built at run time has none to name.
    pub fn written(&self) -> &[ArmExpression] {
        match self {
            CombinatorArms::Literal { arms, .. } | CombinatorArms::Arguments { arms, .. } => arms,
            CombinatorArms::Dynamic { .. } => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ArmExpression {
    Closure { closure: ClosureExpression, span: Span },
    Ref { name: String, span: Span },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CollectionOpExpression {
    pub op: CollectionOp,
    pub source: ExprSlot,
    /// `List.map2`'s second list, `Number.range`'s end; `None` for every
    /// other op.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second: Option<ExprSlot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init: Option<ExprSlot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<ExprSlot>,
    pub r#fn: ArmExpression,
    /// A typed sort's comparison (`Number.sort(xs, f)` compares what `f`
    /// answers as numbers); `None` for `sort` and every other op.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compare: Option<crate::lowering::expression::SortCompare>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CollectionOp {
    Map,
    Filter,
    Reduce,
    Groupby,
    Keyby,
    /// `sort(xs, (x) => key, { order })`: the members
    /// ordered by what the function answers for each. The tree calls it
    /// `SORTBY`, a name no version reads as written (crate::surface::table).
    Sort,
    /// `List.indexMap(xs, (x, i) => …, settings?)`.
    IndexMap,
    /// `List.indexFold(xs, (carried, x, i) => …, start)`.
    IndexFold,
    /// `List.map2(a, b, (x, y) => …, settings?)`.
    Map2,
    /// `List.mapFold(xs, (carried, x) => [carried, y], start)`.
    MapFold,
    /// `List.reduceRight(xs, (carried, x) => …, start)`.
    ReduceRight,
    /// `List.foldUntil(xs, (carried, x) => { value, done }, start)`.
    FoldUntil,
    /// `List.scan(xs, (carried, x) => …, start)`.
    Scan,
    /// `List.takeWhile(xs, (x) => test)`.
    TakeWhile,
    /// `List.dropWhile(xs, (x) => test)`.
    DropWhile,
    /// `List.splitWhile(xs, (x) => test)`.
    SplitWhile,
    /// `List.chunk(xs, (x) => key)`.
    Chunk,
    /// `List.flatMap(xs, (x) => list, settings?)`.
    FlatMap,
    /// `Number.range(from, to, (carried, n) => …, start)`.
    Range,
}

/// One argument an op hands its function, in the order the function takes
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handed {
    /// What the members before carried, or the start.
    Carried,
    /// The member (`Number.range`'s whole number).
    Member,
    /// The member's position, counted from 0.
    Position,
    /// `List.map2`'s member of the second list at the same position.
    Second,
}

impl CollectionOp {
    /// What the op hands its function for each member, in order.
    pub fn handed(self) -> &'static [Handed] {
        use Handed::*;
        match self {
            CollectionOp::Map
            | CollectionOp::Filter
            | CollectionOp::Groupby
            | CollectionOp::Keyby
            | CollectionOp::Sort
            | CollectionOp::TakeWhile
            | CollectionOp::DropWhile
            | CollectionOp::SplitWhile
            | CollectionOp::Chunk
            | CollectionOp::FlatMap => &[Member],
            CollectionOp::IndexMap => &[Member, Position],
            CollectionOp::Map2 => &[Member, Second],
            CollectionOp::Reduce | CollectionOp::MapFold | CollectionOp::ReduceRight | CollectionOp::FoldUntil | CollectionOp::Scan | CollectionOp::Range => {
                &[Carried, Member]
            }
            CollectionOp::IndexFold => &[Carried, Member, Position],
        }
    }

    /// Whether the op starts from a value (`reduce`'s may be left out).
    pub fn carries(self) -> bool {
        self.handed().contains(&Handed::Carried)
    }

    /// Whether the op takes `map`'s settings, after its function.
    pub fn takes_settings(self) -> bool {
        matches!(self, CollectionOp::Map | CollectionOp::Filter | CollectionOp::Sort | CollectionOp::IndexMap | CollectionOp::Map2 | CollectionOp::FlatMap)
    }

    /// Whether a member's answer can stop the op, so it calls its function
    /// on no member after that one.
    pub fn stops(self) -> bool {
        matches!(self, CollectionOp::TakeWhile | CollectionOp::DropWhile | CollectionOp::SplitWhile | CollectionOp::FoldUntil)
    }

    /// Whether the op reads a second value before its function: `List.map2`'s
    /// second list, `Number.range`'s end.
    pub fn takes_second(self) -> bool {
        matches!(self, CollectionOp::Map2 | CollectionOp::Range)
    }

    /// The argument counts a call of the op may have.
    pub fn arguments(self) -> &'static [usize] {
        match self {
            CollectionOp::Range => &[4],
            CollectionOp::Map2 => &[3, 4],
            CollectionOp::Reduce => &[2, 3],
            op if op.takes_settings() => &[2, 3],
            op if op.carries() => &[3],
            _ => &[2],
        }
    }

    /// The op a built-in's name as the tree holds it names (`INDEXMAP`), for
    /// the ops that take a function and read members one by one, added from
    /// Gleam's `list`; the older ops are read by name where they are called.
    pub fn added(canonical: &str) -> Option<CollectionOp> {
        ADDED_OPS.iter().find(|(name, _)| *name == canonical).map(|(_, op)| *op)
    }

    /// The tree's name of an op `added` reads.
    pub fn added_name(self) -> Option<&'static str> {
        ADDED_OPS.iter().find(|(_, op)| *op == self).map(|(name, _)| *name)
    }
}

/// The tree's names of the ops added from Gleam's `list`, compared exactly:
/// no program writes them.
pub const ADDED_OPS: &[(&str, CollectionOp)] = &[
    ("INDEXMAP", CollectionOp::IndexMap),
    ("INDEXFOLD", CollectionOp::IndexFold),
    ("MAP2", CollectionOp::Map2),
    ("MAPFOLD", CollectionOp::MapFold),
    ("REDUCERIGHT", CollectionOp::ReduceRight),
    ("FOLDUNTIL", CollectionOp::FoldUntil),
    ("SCAN", CollectionOp::Scan),
    ("TAKEWHILE", CollectionOp::TakeWhile),
    ("DROPWHILE", CollectionOp::DropWhile),
    ("SPLITWHILE", CollectionOp::SplitWhile),
    ("CHUNK", CollectionOp::Chunk),
    ("FLATMAP", CollectionOp::FlatMap),
    ("RANGE", CollectionOp::Range),
];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembersExpression {
    #[serde(rename = "type")]
    pub type_: String,
    pub span: Span,
    pub type_span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "combinator")]
pub struct CombinatorStatement {
    pub combinator: CombinatorExpression,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "collection")]
pub struct CollectionStatement {
    pub collection: CollectionOpExpression,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosureExpression {
    pub params: Vec<MovementParam>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_type: Option<ParamTypeRef>,
    pub body: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineBlockExpression {
    pub body: Vec<Statement>,
    pub binding: String,
    pub binding_span: Span,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallbackExpression {
    pub subject: CallbackSubject,
    pub config: Vec<NamedArg>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_span: Option<Span>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CallbackSubject {
    Inline {
        closure: ClosureExpression,
        span: Span,
    },
    Named {
        movement: String,
        args: Vec<CallArg>,
        #[serde(rename = "nameSpan")]
        name_span: Span,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "error")]
pub struct ErrorStatement {
    pub message: ExprSlot,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CallArg {
    Expr {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        expr: ExprSlot,
    },
    Write {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        write: WriteExpression,
    },
    Node {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        node: NodeLiteral,
    },
    Call {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        call: CallStatement,
    },
    Closure {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        closure: ClosureExpression,
        span: Span,
    },
    Type {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "type")]
        type_: String,
        span: Span,
    },
}

impl CallArg {
    pub fn name(&self) -> Option<&str> {
        match self {
            CallArg::Expr { name, .. }
            | CallArg::Write { name, .. }
            | CallArg::Node { name, .. }
            | CallArg::Call { name, .. }
            | CallArg::Closure { name, .. }
            | CallArg::Type { name, .. } => name.as_deref(),
        }
    }

    /// Where the argument's value is written.
    pub fn span(&self) -> Span {
        match self {
            CallArg::Expr { expr, .. } => expr.span,
            CallArg::Write { write, .. } => write.span,
            CallArg::Node { node, .. } => node.span,
            CallArg::Call { call, .. } => call.span,
            CallArg::Closure { span, .. } | CallArg::Type { span, .. } => *span,
        }
    }

    /// The same argument, passed under `parameter`.
    pub fn named(self, parameter: &str) -> CallArg {
        let name = Some(parameter.to_string());
        match self {
            CallArg::Expr { expr, .. } => CallArg::Expr { name, expr },
            CallArg::Write { write, .. } => CallArg::Write { name, write },
            CallArg::Node { node, .. } => CallArg::Node { name, node },
            CallArg::Call { call, .. } => CallArg::Call { name, call },
            CallArg::Closure { closure, span, .. } => CallArg::Closure { name, closure, span },
            CallArg::Type { type_, span, .. } => CallArg::Type { name, type_, span },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "call")]
pub struct CallStatement {
    pub callee: String,
    pub args: Vec<CallArg>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<ExprSlot>,
    pub span: Span,
}

/// `fire Name(args)` — starts a new run of a function and carries on.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "fire")]
pub struct FireStatement {
    pub call: CallStatement,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "shape")]
pub struct ShapeDeclaration {
    pub name: String,
    pub root: ShapeNode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extends: Option<NamedSpan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported: Option<bool>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShapeField {
    pub name: String,
    #[serde(rename = "type")]
    pub type_: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nullable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<ExprSlot>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShapeNode {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<ExprSlot>,
    pub fields: Vec<ShapeField>,
    pub children: Vec<ShapeNode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequenced: Option<EdgeSequencing>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "type")]
pub struct TypeDeclaration {
    pub name: String,
    /// `type Thesis = <"A" | "B">`: the written text choices. Empty where
    /// the declaration names any other type, held in `type_`.
    pub options: Vec<String>,
    /// `type Score = <number | null>`: a name for any declared type.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<ParamTypeRef>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MovementParam {
    pub name: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<ParamTypeRef>,
    /// `name?: <T>`: the caller may leave the last parameter out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    pub span: Span,
}

/// A written value type: TypeScript's `ValueTypeMember`, which `ValueTypeRef`
/// (the `list` and `record` arms) is a part of.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ValueType {
    Name { name: String, span: Span },
    List { of: Box<ValueType>, span: Span },
    Record { keys: Vec<ValueTypeKey>, span: Span },
    /// `<(c: <Company>) => <text>>` — a closure type,
    /// TypeScript's function type. Every parameter is typed.
    Closure { params: Vec<MovementParam>, returns: Box<ParamTypeRef>, span: Span },
    /// `text & Brand<"claim:email/address">` — `of` narrowed by each brand,
    /// TypeScript's intersection. A brand is a name, compared and never parsed.
    Branded { of: Box<ValueType>, brands: Vec<String>, span: Span },
    /// `{ a: number } | null`, `(number | null)[]`: `of`, or absent.
    Nullable { of: Box<ValueType>, span: Span },
    /// `"Seed" | "Series A"`: one of the written text choices.
    Choices { options: Vec<String>, span: Span },
    /// `crm-[:Company]->` in `<crm-[:Company]->[]>`, `Co | Note` in
    /// `<(Co | Note)[]>`: a record type held as a value. Absence is the
    /// `Nullable` around it, never the union's own.
    #[serde(rename = "recordOf")]
    RecordOf { of: RecordTypeRef, span: Span },
}

/// A record type written as a member of a value type: one address, or a
/// union of record types.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum RecordTypeRef {
    One(TypeRef),
    Union(UnionTypeRef),
}

impl From<&RecordTypeRef> for ParamTypeRef {
    fn from(record: &RecordTypeRef) -> Self {
        match record {
            RecordTypeRef::One(reference) => ParamTypeRef::Name(reference.clone()),
            RecordTypeRef::Union(union) => ParamTypeRef::Union(union.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ValueTypeKey {
    pub name: String,
    #[serde(rename = "type")]
    pub type_: ValueType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optional: Option<bool>,
    pub span: Span,
}

/// `<crm-[:Memo]-> | crm-[:Remark]->>` — a value that is one of several
/// records: TypeScript's `Memo | Remark`. At least two members, each a
/// record type written as a parameter's is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "union")]
pub struct UnionTypeRef {
    pub members: Vec<TypeRef>,
    /// `<crm-[:Memo]-> | crm-[:Remark]-> | null>`: the value may be absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nullable: Option<bool>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ParamTypeRef {
    Name(TypeRef),
    Value(ValueType),
    Union(UnionTypeRef),
}

impl ParamTypeRef {
    /// The one bare name this type is written as (`<Deal>`), and none for a
    /// path, an address, a field, `| null` or any other type: what an alias
    /// of a declared node is written as.
    pub fn plain_name(&self) -> Option<&str> {
        match self {
            ParamTypeRef::Name(named) if named.position.is_none() && named.hops_raw.is_none() && named.field.is_none() && named.nullable != Some(true) => Some(&named.graph),
            _ => None,
        }
    }
}

/// How many aliases a name may pass through (`type A = <B>`, `type B = <C>`,
/// …) before the chain is refused: the one bound the checker and the engine
/// both hold to.
pub const ALIAS_CHAIN_LIMIT: usize = 16;

/// The chain from `first` passes through more aliases than `ALIAS_CHAIN_LIMIT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasChainTooLong;

impl AliasChainTooLong {
    pub fn message(first: &str) -> String {
        format!("The chain of aliases from '{first}' is too long: a name may pass through at most {ALIAS_CHAIN_LIMIT} aliases (type A = <B>, type B = <C>, …) — name the type it ends at directly")
    }
}

/// Follows `start` through the aliases `named` finds (`named(at)` is what
/// the alias `at` is written as, none where `at` is no alias) to the first
/// name that is no alias, or refuses a chain past `ALIAS_CHAIN_LIMIT`. An
/// alias that names itself is refused where it is declared, so it ends here
/// by the bound alone.
pub fn follow_aliases<T>(start: T, mut named: impl FnMut(&T) -> Option<T>) -> Result<T, AliasChainTooLong> {
    let mut at = start;
    for _ in 0..ALIAS_CHAIN_LIMIT {
        match named(&at) {
            Some(next) => at = next,
            None => return Ok(at),
        }
    }
    match named(&at) {
        None => Ok(at),
        Some(_) => Err(AliasChainTooLong),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "movement", rename_all = "camelCase")]
pub struct MovementDeclaration {
    pub name: String,
    pub params: Vec<MovementParam>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_type: Option<ParamTypeRef>,
    pub body: Vec<Statement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported: Option<bool>,
    /// The block a listen declares and fires (`listen to x-[s:E]-> fire
    /// Name { … }`), lowered to this function: its one parameter is what
    /// lands, and nothing but that listen fires it. Its span is the listen's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub listen_handler: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename = "listen")]
pub struct ListenDeclaration {
    pub instance: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub construct: Option<ConstructionCall>,
    pub config: Vec<NamedArg>,
    /// `listen to x-[:E]-> fire f`: the traversal the listen is on, its root
    /// `instance`. Absent for the settings form (`listen to x { … }`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathHead>,
    /// `listen to hooks-[:Requests]-><Payment> fire f`: the node the
    /// traversal's untyped landing is, as the listen states it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub landing: Option<TypeRef>,
    pub movement: String,
    /// The listen declares its handler, a block after `fire Name`:
    /// `movement` names the function the parser lowered the block to, the
    /// statement after this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inline: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExtractExpression {
    pub from: Vec<ExprSlot>,
    pub stages: Vec<ExtractStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExtractStage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub through: Option<Vec<PluginCall>>,
    pub fields: Vec<ExtractField>,
    pub children: Vec<ExtractNode>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExtractField {
    pub name: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nullable: Option<bool>,
    pub description: ExprSlot,
    pub span: Span,
}

/// Told apart by `declared`: absent on the inline form.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ExtractNode {
    // Read back in this order: the declared form is the one with `declared`,
    // and an inline one's fields fit it otherwise.
    Declared(DeclaredExtractNode),
    Inline(InlineExtractNode),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InlineExtractNode {
    pub name: String,
    pub description: ExprSlot,
    pub stages: Vec<ExtractStage>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeclaredExtractNode {
    pub name: String,
    pub declared: DeclaredType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<ExprSlot>,
    pub stages: Vec<ExtractStage>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeclaredType {
    #[serde(rename = "type")]
    pub type_: String,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtractCallFinds {
    Each,
    One,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExtractCallExpression {
    pub finds: ExtractCallFinds,
    pub content: ExprSlot,
    pub shape: ExtractCallShape,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<ExprSlot>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ExtractCallShape {
    Named { name: String, span: Span },
    Inline { declaration: Box<ShapeDeclaration>, span: Span },
    Computed { expr: ExprSlot, span: Span },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginCall {
    pub plugin: String,
    pub args: Vec<NamedArg>,
    /// The arguments written by position, the options record among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positional: Vec<ExprSlot>,
    pub span: Span,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_span_is_each_variants_own() {
        let program = crate::stmt::parse_program("x = 1\nif (x == 1) {\n  y = 2\n}\n", false).unwrap();
        assert_eq!(program.statements[0].span().start, Loc { line: 1, col: 1 });
        assert_eq!(program.statements[1].span().start, Loc { line: 2, col: 1 });
    }
}
