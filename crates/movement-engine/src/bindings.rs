//! What a name in a run is bound to (expression.ts's `Binding`, the kinds
//! this engine runs so far), the lexical scopes that hold them, and the
//! source position the event seeds.

use std::cell::RefCell;
use std::rc::Rc;

use movement_parser::catalog::types::InstanceSchema;

use crate::env::ValueBinding;
use crate::eval::Names;
use crate::js::{Js, JsObject};

#[derive(Debug, Clone)]
pub enum Binding {
    /// A value with its trail (`kind: 'value'`).
    Value(ValueBinding),
    /// The movement's parameter: the triggering event (`kind: 'event'`).
    Event,
    /// A constructed adapter instance (`kind: 'instance'`).
    Instance(Rc<InstanceBinding>),
    /// An import that is not an instance until constructed (`kind: 'opaque'`).
    /// A credential import is marked: it is never a value in any sense, so no
    /// read short-cuts past the refusal every other read gets.
    Opaque { credential: bool },
    /// A movement a file declares (`kind: 'movement'`): the root's, or one
    /// a library exports, which runs in its library's own scope.
    Movement(Rc<MovementRef>),
    /// A node declaration bound to a name (`kind: 'shape'`).
    Shape(Rc<ShapeBinding>),
    /// A plugin the file imports, by its name as registered (`kind:
    /// 'plugin'`).
    Plugin(String),
    /// A write's result (`kind: 'handle'`): the record the write produced,
    /// the type it stands on, and the graph it lives in.
    Handle(Rc<Handle>),
    /// A node the run built (`kind: 'nodePosition'`): a node or graph
    /// literal. Shared, as the TypeScript's object is: two places holding it
    /// hold one node.
    Node(Rc<RefCell<Node>>),
    /// A record a traversal landed on (`kind: 'sourcePosition'`): a block
    /// head's hop alias, one landing per iteration (crate::traverse).
    Landed(Rc<Landed>),
    /// What an extraction yielded (crate::extract): its root (`kind:
    /// 'extractRoot'`, `root`) or one of its entities a block head landed on
    /// (`kind: 'extractPosition'`). `id` is the binding object's own
    /// identity: a walk wraps the same entity in a new one each time.
    Extracted { emission: Rc<crate::extract::emission::Emission>, root: bool, id: Identity },
    /// A bound block's returned records (`kind: 'positions'`, run.ts
    /// `blockValue`), or a list of records a value holds read as the records
    /// it holds (`heldBinding`).
    Positions(Vec<Binding>),
    /// A `race`'s or a `parallel`'s receipt (`kind: 'tuple'`): slot k is
    /// what arm k returned, a null value where it returned nothing.
    Tuple(Rc<Vec<Binding>>),
    /// A function written in place (`kind: 'closure'`): its body as the
    /// program holds it, the scope it was written in captured flat, and from
    /// version 3 the name its body may call it by.
    Closure(Rc<Closure>),
    /// An in-memory record of no graph (`kind: 'shapePosition'`): a write
    /// to a declared shape.
    ShapePosition(Rc<ShapePosition>),
    /// A file an extraction read (`kind: 'resource'`), its descriptor as a
    /// park holds it.
    Resource(Rc<Js>),
}

impl Binding {
    /// Whether a resume rebuilds this binding from the program rather than
    /// from the saved data, so no saved type of it can matter to the check.
    /// This list and the kinds a resume re-resolves from the program must
    /// agree (resume.rs: `rehydrate_into` keeps the live `event`,
    /// `instance`, `movement` and `shape`; `rehydrate` reads `shape`,
    /// `movement`, `opaque` and `fileClosure` back by their place in the
    /// program, and an instance from its saved name alone, typed `live`).
    pub fn made_again_by_resume(&self) -> bool {
        match self {
            Binding::Movement(_) | Binding::Instance(_) | Binding::Opaque { .. } | Binding::Plugin(_) => true,
            Binding::Shape(shape) => !shape.local,
            Binding::Closure(closure) => closure.file_name.is_some(),
            Binding::Value(_)
            | Binding::Event
            | Binding::Handle(_)
            | Binding::Node(_)
            | Binding::Landed(_)
            | Binding::Extracted { .. }
            | Binding::Positions(_)
            | Binding::Tuple(_)
            | Binding::ShapePosition(_)
            | Binding::Resource(_) => false,
        }
    }
}

/// A movement as a binding names it: its declared name, in the file that
/// declares it (run.ts keeps the declaration and its `fileEnv`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementRef {
    pub name: String,
    pub file: crate::program::DeclaringFile,
}

/// `{kind: 'shape', declaration, fileEnv | library, local?}`: the
/// declaration and the file whose `type`s and names it reads; one declared
/// in a body (`local`) reads its words and its base in that body's scope,
/// none once a park has rebuilt it (the running file's then, as
/// serialize.ts's `localShape` rehydrates).
#[derive(Debug)]
pub struct ShapeBinding {
    pub declared: crate::program::DeclaredShape,
    pub local: bool,
    pub declared_in: Option<std::rc::Weak<Scope>>,
    /// A local declaration's place in the program: how a park names it.
    pub path: Option<String>,
}

impl ShapeBinding {
    pub fn of(declared: crate::program::DeclaredShape) -> Rc<ShapeBinding> {
        Rc::new(ShapeBinding { declared, local: false, declared_in: None, path: None })
    }

    /// The body scope a local declaration reads, while it stands.
    pub fn body_scope(&self) -> Option<Rc<Scope>> {
        self.declared_in.as_ref().and_then(std::rc::Weak::upgrade)
    }
}

/// `{kind: 'shapePosition', shape, node, fields, fieldProvenance}`.
#[derive(Debug)]
pub struct ShapePosition {
    pub shape: Js,
    pub node: Js,
    pub fields: Js,
    pub field_provenance: Js,
}

/// `{kind: 'closure', closure, captured, self?, scope?}`.
pub struct Closure {
    pub code: crate::flow::Code<movement_parser::ast::ClosureExpression>,
    pub captured: Rc<Scope>,
    pub self_name: Option<String>,
    /// A closure bound at a FILE's top level (the root program's or a
    /// library's), by the name it is declared by there: `captured` is then
    /// that file's own scope, held by REFERENCE as a JavaScript closure
    /// holds its module scope — so it sees every file-level binding, those
    /// declared after it too — and a park writes it by this name
    /// (`fileClosure`), finding it again in the re-parsed file, as it does a
    /// movement (expression.ts `file`).
    pub file_name: Option<String>,
    /// A closure written in a BODY (expression.ts `env`): `captured` is the
    /// scope it was written in, held by REFERENCE as a JavaScript closure
    /// holds its enclosing scope — it reads that scope as it stands when it
    /// runs — and a park writes the scope once, numbered, and the closure as
    /// its code and a link to it (`scope`). False for a snapshot: an
    /// in-place function a collection op or an `until` runs, a movement
    /// handed as a function, and a closure parked before scopes were
    /// numbered (its flat `captured`).
    pub by_reference: bool,
}

impl Closure {
    /// run.ts `closureScope`: the scope its body's scopes chain from — the
    /// scope it holds (a file's, a body's), live, or a fresh one built from
    /// its snapshot.
    pub fn call_root(&self) -> Rc<Scope> {
        if self.by_reference || self.file_name.is_some() { self.captured.clone() } else { self.captured.fresh_copy() }
    }
}

/// A file-level closure's scope holds the closure, and so may a body
/// closure's: they are named, not printed.
impl std::fmt::Debug for Closure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("Closure");
        out.field("code", &self.code).field("self_name", &self.self_name);
        match &self.file_name {
            Some(name) => out.field("file_name", name),
            None if self.by_reference => out.field("by_reference", &true),
            None => out.field("captured", &self.captured),
        };
        out.finish()
    }
}

/// The identity of a binding object the TypeScript engine makes where this
/// engine makes no `Rc` of its own: a clone is the same object, a new one is
/// not.
#[derive(Debug, Clone, Default)]
pub struct Identity(Rc<()>);

impl Identity {
    pub fn new() -> Identity {
        Identity::default()
    }
}

impl PartialEq for Identity {
    fn eq(&self, other: &Identity) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Binding {
    /// `a === b` of the two binding objects: a clone of a binding is the same
    /// object, as a name read twice is in the TypeScript engine.
    pub fn is(&self, other: &Binding) -> bool {
        if std::ptr::eq(self, other) {
            return true;
        }
        match (self, other) {
            (Binding::Event, Binding::Event) => true,
            (Binding::Instance(a), Binding::Instance(b)) => Rc::ptr_eq(a, b),
            (Binding::Handle(a), Binding::Handle(b)) => Rc::ptr_eq(a, b),
            (Binding::Node(a), Binding::Node(b)) => Rc::ptr_eq(a, b),
            (Binding::Landed(a), Binding::Landed(b)) => Rc::ptr_eq(a, b),
            (Binding::Extracted { id: a, .. }, Binding::Extracted { id: b, .. }) => a == b,
            (Binding::Tuple(a), Binding::Tuple(b)) => Rc::ptr_eq(a, b),
            (Binding::Closure(a), Binding::Closure(b)) => Rc::ptr_eq(a, b),
            (Binding::ShapePosition(a), Binding::ShapePosition(b)) => Rc::ptr_eq(a, b),
            (Binding::Resource(a), Binding::Resource(b)) => Rc::ptr_eq(a, b),
            // A block's returned records are one object only as the record
            // holding them is (the same allocation, above): two lists of the
            // same landings are two objects, as two `positions` bindings are.
            (Binding::Positions(_), Binding::Positions(_)) => false,
            _ => false,
        }
    }
}

/// `{kind: 'sourcePosition', position, edgeProperties?, read?}`.
#[derive(Debug)]
pub struct Landed {
    /// The position as the adapter (or the read wrapper's restamp) answered
    /// it, kept as that very object: it is what the next call is handed.
    /// `refresh` moves its inline data on, for every holder of the record
    /// (run.ts `applyRefreshToPosition` mutates the position in place).
    position: std::cell::RefCell<Js>,
    /// The walked edge's inline properties, when the adapter answered any.
    pub edge_properties: Option<Js>,
    /// The graph it was landed in, which its fields are read through.
    pub read: Rc<crate::traverse::Read>,
    /// The position as the read wrapper stamps it for a field read, made
    /// once: every read of the record names one object, so it crosses to the
    /// host once (a streamed landing is not restamped as it lands, and would
    /// otherwise be stamped afresh per read).
    surface: std::cell::RefCell<Option<Js>>,
    /// The waits opened on the record's edges since it entered the run, by
    /// edge (crate::waits).
    pub(crate) waits: RefCell<crate::waits::Waits>,
    /// The type the program reads the record as, where a walk reached it
    /// over edges that each land on one type: the catalog's, which a module
    /// may stamp otherwise. A walk off the record is counted by it, as the
    /// checker counts it.
    declared: RefCell<Option<String>>,
    /// The fields its module said it could not read (an arrival's
    /// `unknown`): a read of one is never filled to what its type promises
    /// (crate::traverse `as_declared`), so a program cannot write a guess
    /// back over the real value. A refresh whose answer carries one takes it
    /// off ([`Landed::read_again`]).
    unread: RefCell<Vec<String>>,
    /// The field values its module answered with it, beside its position
    /// (crate::carried): never saved in a park, dropped by a refresh, and
    /// shared with its copies, which a write through any of them voids.
    carried: RefCell<Option<Rc<crate::carried::Carried>>>,
}

impl Landed {
    pub fn new(position: Js, edge_properties: Option<Js>, read: Rc<crate::traverse::Read>) -> Landed {
        Landed {
            position: std::cell::RefCell::new(position),
            edge_properties,
            read,
            surface: std::cell::RefCell::new(None),
            waits: RefCell::default(),
            declared: RefCell::default(),
            unread: RefCell::default(),
            carried: RefCell::default(),
        }
    }

    /// The same record in the same graph, read as this one is (its type,
    /// what its module could not read and the values it came with), without
    /// the walked edge's properties or its waits: what a selection or a
    /// scoped read binds.
    pub(crate) fn same_record(&self) -> Landed {
        let landed = Landed::new(self.position(), None, self.read.clone()).unread(self.unread_fields());
        landed.declare(self.declared());
        landed.carry(self.carried.borrow().clone());
        landed
    }

    /// The values the record came with.
    pub(crate) fn carry(&self, carried: Option<Rc<crate::carried::Carried>>) {
        *self.carried.borrow_mut() = carried;
    }

    /// The value `field` came with, until the program writes through this
    /// handle or a copy of it.
    pub(crate) fn carried(&self, field: &str) -> Option<Js> {
        self.carried.borrow().as_ref()?.value(field)
    }

    /// A write through this handle, made or attempted: neither it nor a copy
    /// of it answers a read from the values the record came with again.
    pub(crate) fn void_carried(&self) {
        if let Some(carried) = self.carried.borrow().as_ref() {
            carried.void();
        }
    }

    /// The record with the fields its module said it could not read.
    pub(crate) fn unread(self, unread: Vec<String>) -> Landed {
        Landed { unread: RefCell::new(unread), ..self }
    }

    pub(crate) fn unread_fields(&self) -> Vec<String> {
        self.unread.borrow().clone()
    }

    pub(crate) fn could_not_read(&self, field: &str) -> bool {
        self.unread.borrow().iter().any(|name| name == field)
    }

    /// A refresh read the record again: a field it could not read stays
    /// so unless the refreshed answer `carried` a value for it.
    pub(crate) fn read_again(&self, carried: impl Fn(&str) -> bool) {
        self.unread.borrow_mut().retain(|name| !carried(name));
    }

    /// The type the program reads the record as: the one a walk declared
    /// it ([`Landed::declare`]), else the type its own stamp names
    /// (crate::traverse `surface_type`, read by crate::stamp). A stamp two
    /// types show stops the run.
    pub(crate) fn read_as(&self) -> Result<Option<String>, crate::run::Failure> {
        if let Some(declared) = self.declared() {
            return Ok(Some(declared));
        }
        crate::traverse::surface_type(&self.position(), &self.read).map(|stamp| crate::stamp::stamp_key(self.read.graph.schema.as_ref(), &stamp)).transpose()
    }

    /// Where a walk reached the record as `declared` (None leaves it read
    /// by its stamp).
    pub(crate) fn declare(&self, declared: Option<String>) {
        if declared.is_some() {
            *self.declared.borrow_mut() = declared;
        }
    }

    pub(crate) fn declared(&self) -> Option<String> {
        self.declared.borrow().clone()
    }

    /// The type a walk declared the record as, where the catalog describes
    /// it as a record type: what its fields are read by. A union of members
    /// (a host's narrowing may name one) declares no fields of its own; each
    /// record's are its member's, by its stamp.
    pub(crate) fn declared_record(&self) -> Option<String> {
        let schema = self.read.graph.schema.as_ref()?;
        self.declared().filter(|declared| schema.positions.contains_key(declared))
    }

    /// The position as it stands now.
    pub fn position(&self) -> Js {
        self.position.borrow().clone()
    }

    /// The position `refresh` moved on: its stamped surface is made again
    /// at the next read, and no value it came with answers one.
    pub fn set_position(&self, position: Js) {
        *self.position.borrow_mut() = position;
        *self.surface.borrow_mut() = None;
        *self.carried.borrow_mut() = None;
    }

    /// The position as the read wrapper stamps it for a field read, made
    /// once per position.
    pub fn surface(&self, make: impl FnOnce(&Js) -> Js) -> Js {
        if let Some(surface) = self.surface.borrow().as_ref() {
            return surface.clone();
        }
        let made = make(&self.position());
        *self.surface.borrow_mut() = Some(made.clone());
        made
    }
}

/// `{kind: 'nodePosition', fields, fieldOrder, fieldProvenance, landedOn?,
/// edges}`, the edges all landed.
#[derive(Debug, Default)]
pub struct Node {
    /// As the JavaScript object holds them: in its key order.
    pub fields: crate::js::JsObject,
    pub field_order: Vec<String>,
    pub field_provenance: Vec<(String, crate::env::Trail)>,
    /// The edge of a graph this run built that the node landed on, the first
    /// one only (run.ts `setGraphEdge`): what makes it a record of the run's
    /// own graph, updatable in place.
    pub landed_on: Option<String>,
    pub edges: Vec<(String, Edge)>,
    /// What `-[f:_resources]->` walks off a record an extraction call found:
    /// the content that call read (a FILE resource per file, a TEXT one per
    /// text). Empty on every other node.
    pub resources: Vec<crate::js::Js>,
}

impl Node {
    /// The landings of the edge `name`, none when the node has no such edge
    /// (`nodeEdgeLandings`).
    pub fn landings(&self, name: &str) -> Vec<Binding> {
        self.edges.iter().find(|(n, _)| n == name).map(|(_, e)| e.landings.clone()).unwrap_or_default()
    }
}

/// `{kind: 'landed', landings, landingShape?}`: what the edge holds, in the
/// order it came to hold it (a write appends, a `link` appends), and, for a
/// declared edge, what a landing a write creates on it carries.
#[derive(Debug, Default, Clone)]
pub struct Edge {
    pub landings: Vec<Binding>,
    pub shape: Option<LandingShape>,
}

impl Edge {
    pub fn landed(landings: Vec<Binding>) -> Edge {
        Edge { landings, shape: None }
    }
}

/// `LocalLandingShape`: a declared node's field names in declaration order
/// and its nested nodes, each a shape of its own.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LandingShape {
    pub fields: Vec<String>,
    pub edges: Vec<(String, LandingShape)>,
}

/// `{kind: 'handle', handle: WriteRecord, targetType, graph: {kind: 'instance', instance}}`.
///
/// The record it names is held in a cell: `write org { … }`
/// moves the handle `org` on to the updated record in place (run.ts
/// `recordWrite`'s `into`), and every scope holding it reads the update.
/// The record before its write (`-[:@old]->`) is held beside it: the
/// TypeScript keeps it on the write record, which one handle alone holds.
#[derive(Debug)]
pub struct Handle {
    state: RefCell<HandleState>,
    pub target_type: String,
    pub graph: Rc<InstanceBinding>,
    /// The waits opened on the written record's edges, by edge
    /// (crate::waits): an in-place write moves the handle on, never its waits.
    pub(crate) waits: RefCell<crate::waits::Waits>,
}

#[derive(Debug)]
struct HandleState {
    record: Rc<crate::write::WriteRecord>,
    old: Old,
}

/// What `-[:@old]->` lands on from a handle (expression.ts `WriteRecord.old`,
/// version 4 on).
#[derive(Debug, Clone)]
pub enum Old {
    /// The write created the record (or the version is before 4): nothing.
    Nothing,
    /// A rehearsed write that found a record: nothing changed, so the
    /// record before is the handle itself (`old === binding`).
    Itself,
    /// A snapshot of the record as the write found it, or the handle as it
    /// stood before an in-place write (its own `old` keeping the chain).
    Was(Rc<Handle>),
}

impl Handle {
    pub fn new(record: Rc<crate::write::WriteRecord>, old: Old, target_type: String, graph: Rc<InstanceBinding>) -> Handle {
        Handle { state: RefCell::new(HandleState { record, old }), target_type, graph, waits: RefCell::default() }
    }

    /// The write record the handle names now.
    pub fn record(&self) -> Rc<crate::write::WriteRecord> {
        self.state.borrow().record.clone()
    }

    pub fn old(&self) -> Old {
        self.state.borrow().old.clone()
    }

    /// `binding.handle = record`: the handle moves on to a new record, with
    /// the record before it.
    pub fn move_to(&self, record: Rc<crate::write::WriteRecord>, old: Old) {
        *self.state.borrow_mut() = HandleState { record, old };
    }

    /// `oldEdgeLandings`: where `-[:@old]->` lands from the handle `this`.
    pub fn old_landings(this: &Rc<Handle>) -> Vec<Binding> {
        match this.old() {
            Old::Nothing => Vec::new(),
            Old::Itself => vec![Binding::Handle(this.clone())],
            Old::Was(old) => vec![Binding::Handle(old)],
        }
    }

    /// `snapshotOfHandle`: the record the handle names as it stands now, a
    /// distinct position (`snapshot: true`), its value bags copied, its own
    /// `old` kept so the chain walks (a handle that was its own `old` stays
    /// its own in the snapshot).
    pub fn snapshot(&self) -> Rc<Handle> {
        let record = self.record();
        let mut object = match &record.object {
            Js::Object(object) => JsObject::clone_of(object),
            _ => JsObject::new(),
        };
        for bag in ["writtenValues", "resultData"] {
            if let Some(Js::Object(values)) = object.get(bag).cloned() {
                object.set(bag.into(), Js::object(JsObject::clone_of(&values)));
            }
        }
        object.set("snapshot".into(), Js::Bool(true));
        Rc::new(Handle::new(Rc::new(crate::write::WriteRecord { object: Js::object(object) }), self.old(), self.target_type.clone(), self.graph.clone()))
    }
}

/// `{kind: 'instance', name, adapterSlug, credentialName?, constructionConfig?, schema}`.
#[derive(Debug, Clone)]
pub struct InstanceBinding {
    pub name: String,
    pub adapter_slug: String,
    pub credential_name: Option<String>,
    pub construction_config: Vec<(String, String)>,
    pub schema: Option<InstanceSchema>,
}

/// Where the program's text declares a binding, as the checker keys it (the
/// file, the line and column of the declaring name, the name), and what a
/// park saves as its type.
#[derive(Debug, Clone, PartialEq)]
pub struct Declared {
    pub file: crate::program::DeclaringFile,
    pub at: (usize, usize),
    pub written: WrittenType,
}

/// The type a park saves beside a held value.
#[derive(Debug, Clone, PartialEq)]
pub enum WrittenType {
    /// The one this stretch's check gives the declaration.
    Checked,
    /// The one an earlier park saved it with (none: the checker wrote none),
    /// kept whatever this stretch's check says.
    Saved(Option<serde_json::Value>),
}

impl Declared {
    /// Declared at `at` in `file`, typed by this stretch's check.
    pub fn at(file: crate::program::DeclaringFile, at: movement_parser::ast::Loc) -> Declared {
        Declared { file, at: (at.line, at.col), written: WrittenType::Checked }
    }
}

/// What a park knows of where a held name was declared.
#[derive(Debug, Clone, PartialEq)]
pub enum Held {
    /// Nothing: a park that holds it says nothing of held types.
    Unknown,
    At(Declared),
    /// A file's own binding of a kind a resume makes again from the program,
    /// not from saved data (`Binding::made_again_by_resume`), copied into a
    /// flat scope: it needs no declaration. A file's plain value is not
    /// one: its copy is saved and read back, and carries its declaration.
    MadeAgain,
}

impl From<Option<Declared>> for Held {
    fn from(declared: Option<Declared>) -> Held {
        declared.map_or(Held::Unknown, Held::At)
    }
}

/// One name a scope binds, with where it was declared when the engine knows.
#[derive(Debug, Clone)]
struct Slot {
    name: String,
    binding: Binding,
    held: Held,
}

/// A scope's bindings, let go of on enough stack: a closure holds the scope it
/// captured, so scopes can chain as deep as the calls that made them.
#[derive(Debug, Default)]
struct Bindings(RefCell<Vec<Slot>>);

impl std::ops::Deref for Bindings {
    type Target = RefCell<Vec<Slot>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for Bindings {
    fn drop(&mut self) {
        let held = self.0.take();
        crate::deep::walking(|| drop(held));
    }
}

/// One lexical scope: its own bindings and the scope it sits in. Declaring
/// into a scope a child already reads is what a body does (a statement
/// after an `if` arm declares into the scope the arm forked from).
#[derive(Debug, Default)]
pub struct Scope {
    /// In the order declared, as a `Map` keeps them (a park writes them so).
    bindings: Bindings,
    parent: Option<Rc<Scope>>,
    /// A file's own scope (run.ts's `fileTypes` registry keys on it): the
    /// `type`s, shapes and words of the code that runs under it are that
    /// file's. A scope rooted anywhere else (a closure's capture, a scope a
    /// park rebuilt) reads the running file's, as `typesIn` falls back.
    file_env: Option<crate::program::DeclaringFile>,
    /// The file the code running in this scope is written in, nearest
    /// first: a file's scope, and a closure's call over its capture (the
    /// closure's code says where it is written). What its slots' AST paths
    /// are read in.
    written_in: Option<crate::program::DeclaringFile>,
    /// A scope the engine opens around one expression (its nested calls'
    /// scratch), holding only names no program can spell.
    expression: bool,
}

impl Scope {
    pub fn root() -> Rc<Scope> {
        Rc::new(Scope::default())
    }

    /// A scope of its own for code written in `file` (a capture rebuilt).
    pub fn root_written_in(file: crate::program::DeclaringFile) -> Rc<Scope> {
        Rc::new(Scope { written_in: Some(file), ..Scope::default() })
    }

    /// A file's own scope.
    pub fn of_file(file: crate::program::DeclaringFile) -> Rc<Scope> {
        Rc::new(Scope { file_env: Some(file.clone()), written_in: Some(file), ..Scope::default() })
    }

    pub fn child(self: &Rc<Self>) -> Rc<Scope> {
        Rc::new(Scope { parent: Some(self.clone()), ..Scope::default() })
    }

    /// A child the engine opens around one expression (`expression`).
    pub fn expression_child(self: &Rc<Self>) -> Rc<Scope> {
        Rc::new(Scope { parent: Some(self.clone()), expression: true, ..Scope::default() })
    }

    /// run.ts `writtenScope`: the scope code here is written in, with the
    /// scopes the engine opened around the expression stepped out of. A
    /// function written in place inside an expression holds THIS scope: a
    /// park names a member's scopes from its statement's, which a resume
    /// rebuilds, while an expression's scopes exist only for one evaluation.
    pub fn written_scope(self: &Rc<Self>) -> Rc<Scope> {
        let mut scope = self.clone();
        while scope.expression {
            let Some(outer) = scope.parent.clone() else { break };
            scope = outer;
        }
        scope
    }

    /// A child for code written in `file` (a closure's body over its capture).
    pub fn child_written_in(self: &Rc<Self>, file: crate::program::DeclaringFile) -> Rc<Scope> {
        Rc::new(Scope { parent: Some(self.clone()), written_in: Some(file), ..Scope::default() })
    }

    /// `typesIn`: the file this scope's chain is rooted in, or the running
    /// (root) file's where the chain is rooted in no file's scope.
    pub fn file_env(&self) -> crate::program::DeclaringFile {
        match &self.parent {
            Some(parent) => parent.file_env(),
            None => self.file_env.clone().unwrap_or(crate::program::DeclaringFile::Root),
        }
    }

    /// Whether this is a file's own top-level scope (run.ts `isFileScope`):
    /// found again in the re-parsed program, never written by a park.
    pub fn is_file_scope(&self) -> bool {
        self.file_env.is_some()
    }

    /// The file whose own scope this is, when it is one.
    pub fn own_file(&self) -> Option<&crate::program::DeclaringFile> {
        self.file_env.as_ref()
    }

    /// The scope this one is nested in — none for a file's own scope.
    pub fn outer(&self) -> Option<&Rc<Scope>> {
        self.parent.as_ref()
    }

    /// The file the code running here is written in (`written_in`).
    pub fn written_in(&self) -> crate::program::DeclaringFile {
        match (&self.written_in, &self.parent) {
            (Some(file), _) => file.clone(),
            (None, Some(parent)) => parent.written_in(),
            (None, None) => crate::program::DeclaringFile::Root,
        }
    }

    /// `Map.set`: a name already declared here keeps its place. Where the
    /// program declared it is unknown until `mark_declared` says.
    pub fn declare(&self, name: impl Into<String>, binding: Binding) {
        self.declare_at(name, binding, None);
    }

    /// `declare`, with where the program's text declared it.
    pub fn declare_at(&self, name: impl Into<String>, binding: Binding, declared: Option<Declared>) {
        self.declare_held(name, binding, declared.into());
    }

    /// `declare`, with what a park knows of where it was declared.
    pub fn declare_held(&self, name: impl Into<String>, binding: Binding, held: Held) {
        let name = name.into();
        let mut bindings = self.bindings.borrow_mut();
        match bindings.iter_mut().find(|slot| slot.name == name) {
            Some(slot) => {
                slot.binding = binding;
                slot.held = held;
            }
            None => bindings.push(Slot { name, binding, held }),
        }
    }

    /// The name this scope itself binds was declared at `declared`.
    pub fn mark_declared(&self, name: &str, declared: Declared) {
        if let Some(slot) = self.bindings.borrow_mut().iter_mut().find(|slot| slot.name == name) {
            slot.held = Held::At(declared);
        }
    }

    /// A binding this scope itself holds, not one it sees from outside.
    pub fn resolve_own(&self, name: &str) -> Option<Binding> {
        self.bindings.borrow().iter().find(|slot| slot.name == name).map(|slot| slot.binding.clone())
    }

    pub fn resolve(&self, name: &str) -> Option<Binding> {
        if let Some(slot) = self.bindings.borrow().iter().find(|slot| slot.name == name) {
            return Some(slot.binding.clone());
        }
        self.parent.as_ref().and_then(|p| p.resolve(name))
    }

    /// Whether `resolve` finds a value, found without copying the binding.
    pub fn resolves_to_value(&self, name: &str) -> bool {
        if let Some(slot) = self.bindings.borrow().iter().find(|slot| slot.name == name) {
            return matches!(slot.binding, Binding::Value(_));
        }
        self.parent.as_ref().is_some_and(|p| p.resolves_to_value(name))
    }

    /// The name a call written inside an expression runs by. The lowering
    /// keeps such a call's name folded (`movement_parser::lowering::call_id`),
    /// so `scoreOf(d)` arrives as `scoreof`: the name in scope it folds from,
    /// the exact name first, else the nearest that folds to it.
    pub fn call_name(&self, id: &str) -> Option<String> {
        if self.resolve(id).is_some() {
            return Some(id.to_string());
        }
        self.folded(id)
    }

    fn folded(&self, id: &str) -> Option<String> {
        if let Some(slot) = self.bindings.borrow().iter().find(|slot| movement_parser::lowering::call_id(&slot.name) == id) {
            return Some(slot.name.clone());
        }
        self.parent.as_ref().and_then(|p| p.folded(id))
    }

    /// What a call written inside an expression names (`call_name`).
    pub fn resolve_call(&self, id: &str) -> Option<Binding> {
        self.call_name(id).and_then(|name| self.resolve(&name))
    }

    /// This scope's own bindings, in declaration order.
    pub fn own_bindings(&self) -> Vec<(String, Binding)> {
        self.bindings.borrow().iter().map(|slot| (slot.name.clone(), slot.binding.clone())).collect()
    }

    /// This scope's own bindings, in declaration order, each with what a
    /// park knows of where it was declared.
    pub fn own_declared(&self) -> Vec<(String, Binding, Held)> {
        self.bindings.borrow().iter().map(|slot| (slot.name.clone(), slot.binding.clone(), slot.held.clone())).collect()
    }

    /// `captureScope`: every binding the chain holds, flat, in a scope of
    /// its own — an inner binding over an outer one of its name, in the
    /// outer's place. A name a file's own scope holds is the file's own
    /// binding of it: of a kind a resume makes again from the program, it
    /// needs no declaration (`Held::MadeAgain`); a plain value is saved with
    /// the copy, and keeps the declaration the file level assignment gave
    /// it. A scope inside the file that binds the name again replaces it,
    /// and says where it did.
    pub fn capture(self: &Rc<Self>) -> Rc<Scope> {
        let captured = Rc::new(Scope { written_in: Some(self.written_in()), ..Scope::default() });
        for scope in self.chain_from_root() {
            let file_own = scope.is_file_scope();
            for (name, binding, held) in scope.own_declared() {
                let held = if file_own && binding.made_again_by_resume() { Held::MadeAgain } else { held };
                captured.declare_held(name, binding, held);
            }
        }
        captured
    }

    /// `capture`, for code written in `file` (a movement handed where a
    /// closure goes runs over its caller's scope).
    pub fn capture_written_in(self: &Rc<Self>, file: crate::program::DeclaringFile) -> Rc<Scope> {
        let captured = self.capture();
        Rc::new(Scope { bindings: Bindings(RefCell::new(captured.bindings.borrow().clone())), parent: None, file_env: None, written_in: Some(file), expression: false })
    }

    /// A fresh scope holding this one's own bindings (run.ts `closureScope`
    /// of a snapshot): each call of a function that holds a snapshot runs
    /// over a scope of its own, as the TypeScript builds one per call.
    pub fn fresh_copy(&self) -> Rc<Scope> {
        Rc::new(Scope { bindings: Bindings(RefCell::new(self.bindings.borrow().clone())), parent: self.parent.clone(), file_env: None, written_in: self.written_in.clone(), expression: self.expression })
    }

    /// The lexical chain, root first, this scope last (`chainFromRoot`).
    pub fn chain_from_root(self: &Rc<Self>) -> Vec<Rc<Scope>> {
        let mut chain = vec![self.clone()];
        while let Some(parent) = chain.last().and_then(|s| s.parent.clone()) {
            chain.push(parent);
        }
        chain.reverse();
        chain
    }
}

impl Names for Scope {
    fn value(&self, name: &str) -> Option<ValueBinding> {
        match self.resolve(name)? {
            Binding::Value(value) => Some(value),
            _ => None,
        }
    }

    fn binding(&self, name: &str) -> Option<Binding> {
        self.resolve(name)
    }

    fn binds_value(&self, name: &str) -> bool {
        self.resolves_to_value(name)
    }

    fn is_event(&self, name: &str) -> bool {
        matches!(self.resolve(name), Some(Binding::Event))
    }

    /// `binding.kind !== 'value'`, but never a credential: its null test reads
    /// it, and is refused as every other read of it is.
    fn binds_non_value(&self, name: &str) -> bool {
        self.resolve(name).is_some_and(|binding| !matches!(binding, Binding::Value(_) | Binding::Opaque { credential: true }))
    }
}

/// translation_graph/types.ts's `Position`: `{adapterType, recordType,
/// identity: {kind: 'stable', recordId, data} | {kind: 'unstable', data}}`.
/// `data` is always there, `undefined` when nothing was carried, as
/// `makeStablePosition` / `makeUnstablePosition` write it.
#[derive(Debug, Clone)]
pub struct Position {
    pub adapter_type: String,
    pub record_type: Option<String>,
    pub record_id: Option<String>,
    pub data: Js,
}

impl Position {
    pub fn stable(adapter_type: &str, record_type: Option<String>, record_id: String, data: Js) -> Position {
        Position { adapter_type: adapter_type.to_string(), record_type, record_id: Some(record_id), data }
    }

    pub fn unstable(adapter_type: &str, record_type: Option<String>, data: Js) -> Position {
        Position { adapter_type: adapter_type.to_string(), record_type, record_id: None, data }
    }

    pub fn is_stable(&self) -> bool {
        self.record_id.is_some()
    }

    /// The position as the JavaScript object the adapter receives.
    pub fn to_js(&self) -> Js {
        let mut identity = JsObject::new();
        identity.set("kind".into(), Js::str(if self.is_stable() { "stable" } else { "unstable" }));
        if let Some(id) = &self.record_id {
            identity.set("recordId".into(), Js::str(id.clone()));
        }
        identity.set("data".into(), self.data.clone());
        let mut position = JsObject::new();
        position.set("adapterType".into(), Js::str(self.adapter_type.clone()));
        position.set("recordType".into(), self.record_type.clone().map_or(Js::Null, Js::str));
        position.set("identity".into(), Js::object(identity));
        Js::object(position)
    }
}
