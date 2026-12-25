//! The program a segment runs: the pinned source parsed by movement-parser,
//! joined with what the TypeScript checker found (the `check.program` host
//! call): its diagnostics, its import link, and its STAMPS.
//!
//! The checker mutates the program it checks — a write's spread gains the
//! fields it stands for (`WriteSpread.fields`), a graph's spread what it copies
//! (`MapSpread.copy`), a graph entry holding a record that it is a reference
//! (`NodeEntry.reference`) — and the engine reads all three. The answer carries each as
//! a stamp keyed by the node's AST path: a JSON Pointer (RFC 6901) from the
//! `Program` object through the keys and indices of the program's JSON as the
//! parser emits it (`/statements/2/body/0/write/spreads/1`), with `file`
//! naming the library file for a stamp outside the program run
//! (packages/movement-engine/services/movement_engine/program_check.ts writes them). A
//! re-parse of the pinned source is the same tree, so the pointer names the
//! same node; each is checked to land on a node of the stamped kind.
//!
//! What the file declares for the constructs that read it — its shapes, its
//! `type`s, the plugins it imports — is gathered once (`Declarations`); the
//! checker writes nothing on a declaration, so the parse is all there is.

use std::collections::BTreeMap;

use movement_checker::answer::HeldRecords;
use movement_parser::ast;
use movement_parser::catalog::types::{Composite, FieldType, Scalar};
use serde_json::{Value as Json, json};

/// The node at `path` in `file`'s tree. A call nested in an expression
/// has a place of its own, through the slot it is
/// written in: `<slot>/nested/<start>-<end>` is `{ value: <the right-hand
/// side the call reads as> }`, `start` and `end` its extent in the slot's
/// text (program_check.ts), re-read from the slot as the TypeScript read it
/// for the check (`parseNestedCall`).
pub fn node_at(file: &File, path: &str) -> Option<Json> {
    if path.is_empty() {
        return Some(file.tree.clone());
    }
    let mut tokens = path.strip_prefix('/')?.split('/');
    let mut node = std::borrow::Cow::Borrowed(&file.tree);
    while let Some(token) = tokens.next() {
        let step = token.replace("~1", "/").replace("~0", "~");
        if step == "nested" && let Some(slot) = slot_of(&node) {
            let (start, end) = tokens.next()?.split_once('-')?;
            let at = movement_parser::tree::At { start: start.parse().ok()?, end: end.parse().ok()? };
            let value = crate::nested::nested_call(&slot, at).ok()?;
            node = std::borrow::Cow::Owned(json!({ "value": serde_json::to_value(&value).expect("an AST is always JSON") }));
            continue;
        }
        node = match node {
            std::borrow::Cow::Borrowed(of) => std::borrow::Cow::Borrowed(step_into(of, &step)?),
            std::borrow::Cow::Owned(of) => std::borrow::Cow::Owned(step_into(&of, &step)?.clone()),
        };
    }
    Some(node.into_owned())
}

/// One pointer step into `node`.
fn step_into<'j>(node: &'j Json, step: &str) -> Option<&'j Json> {
    match node {
        Json::Object(object) => object.get(step),
        Json::Array(list) => list.get(step.parse::<usize>().ok()?),
        _ => None,
    }
}

/// The expression slot a node of the tree is, when it is one.
pub(crate) fn slot_of(node: &Json) -> Option<ast::ExprSlot> {
    let raw = node.get("raw")?.as_str()?;
    let span = node.get("span")?;
    let loc = |at: &Json| -> Option<ast::Loc> { Some(ast::Loc { line: at.get("line")?.as_u64()? as usize, col: at.get("col")?.as_u64()? as usize }) };
    Some(ast::ExprSlot {
        raw: raw.to_string(),
        span: ast::Span { start: loc(span.get("start")?)?, end: loc(span.get("end")?)? },
        eager: node.get("__slot").and_then(Json::as_bool).unwrap_or(false),
    })
}

/// One checker fact.
#[derive(Debug, Clone, PartialEq)]
pub enum Stamp {
    /// A write spread's fields (`WriteSpread.fields`).
    SpreadFields(Vec<String>),
    /// A graph spread's copy plan (`MapSpread.copy`), as data.
    Copy(Json),
    /// A graph entry whose value is a record: an edge holding it
    /// (`NodeEntry.reference`).
    Reference,
    /// A linked write's target off a record a hop's WHERE chose: the type it
    /// creates, which the record's own type cannot say.
    WrittenType(String),
    /// Where a record enters the run (a bound write, a bound read, a
    /// traversal block's head, a function's parameter) and the program
    /// awaits these edges off records of its type: the waits on them open
    /// from here, so an arrival before the `await` is reached still counts.
    OpensWaits(Vec<String>),
    /// A plain `await` on an edge that can also be listed: it takes the
    /// first match already there, so it reads the listing first.
    ListsFirst,
    /// A write field naming a node as the shape of what lands on an edge
    /// (`answerShapeFrom`): the node's fields, sent as the field's value.
    NodeSchema(Json),
    /// An `if` condition's `IS` tests: each test's type, as written in place
    /// (`IsType` as JSON), with the keys the check resolved it to. A type
    /// written as a walk is typed through selections only the check has.
    IsKeys(Vec<(Json, Vec<String>)>),
    /// A node's field or a type argument: the type the check resolved the
    /// type written there to (none: the check typed it as nothing, as for a
    /// connection whose schema it does not know). The run never resolves a
    /// written type itself: an alias of a borrowed field, or a walk, is
    /// typed through what only the check has.
    ResolvedType(Option<movement_parser::catalog::types::FieldType>),
}

/// One parsed file: its typed AST, the same tree as JSON (what AST paths
/// point into), the checker's stamps on it by path, and the name a recorded
/// trace gives its text (crate::recording `file_hash`).
#[derive(Debug, Clone)]
pub struct File {
    pub program: ast::Program,
    pub tree: Json,
    pub stamps: BTreeMap<String, Stamp>,
    pub hash: std::rc::Rc<str>,
}

/// A name the program (or a library) imports from a file, its declaration
/// an AST path into that file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub local: String,
    pub kind: String,
    pub name: String,
    pub file: String,
    pub declaration: String,
}

#[derive(Debug, Clone)]
pub struct Checked {
    pub root: File,
    /// The root's file imports.
    pub imports: Vec<Import>,
    /// Every library file the link resolved, by path, with its own imports.
    pub files: BTreeMap<String, (File, Vec<Import>)>,
    /// Every diagnostic: none blocks (the host ended the run for those).
    pub diagnostics: Vec<Json>,
    /// What the root file declares, and the shapes it imports.
    pub declarations: Declarations,
    /// Each place the check found a name declared, with the type it wrote
    /// for it (none: it wrote none); `None` when the answer lists no
    /// bindings (a host's check, which is not asked for them).
    pub bindings: Option<BTreeMap<DeclarationKey, Option<Json>>>,
    /// Each `resolvedType` stamp, by the file and the span of the type it
    /// was written for: what the run reads a node's field or a type
    /// argument as, found from the declaration it reads.
    resolved_types: BTreeMap<(DeclaringFile, SpanKey), Option<movement_parser::catalog::types::FieldType>>,
    /// The members of each record a `resolvedType` stamp's type holds, by
    /// the same key: what an extracted value of the field is held to.
    held_records: BTreeMap<(DeclaringFile, SpanKey), HeldRecords>,
}

/// A span as a key: its start's line and column, then its end's.
type SpanKey = (usize, usize, usize, usize);

fn span_key(span: ast::Span) -> SpanKey {
    (span.start.line, span.start.col, span.end.line, span.end.col)
}

/// `parseFieldTypeName`.
fn primitive(name: &str) -> Option<FieldType> {
    let scalar = match name {
        "text" => Scalar::Text,
        "number" => Scalar::Number,
        "boolean" => Scalar::Boolean,
        "date" => Scalar::Date,
        "datetime" => Scalar::Datetime,
        "file" => Scalar::File,
        "json" => Scalar::Json,
        _ => return None,
    };
    Some(FieldType::Scalar(scalar))
}

/// A declaration as the checker's answer keys it: the library it is in
/// (none for the program run), the line and column of its name, the name.
pub type DeclarationKey = (Option<String>, (usize, usize), String);

impl Checked {
    /// A file of the program, by who wrote it: the root, or a linked
    /// library.
    pub fn file(&self, file: &DeclaringFile) -> Option<&File> {
        match file {
            DeclaringFile::Root => Some(&self.root),
            DeclaringFile::Library(path) => self.files.get(path).map(|(file, _)| file),
        }
    }

    /// A file's own file imports.
    pub fn imports_of(&self, file: &DeclaringFile) -> &[Import] {
        match file {
            DeclaringFile::Root => &self.imports,
            DeclaringFile::Library(path) => self.files.get(path).map_or(&[], |(_, imports)| imports.as_slice()),
        }
    }

    /// The type a park saves beside `name`, declared at `declared`: the one
    /// it was saved with, or this check's for its declaration. `None` when
    /// neither is known: the check lists no such declaration, or lists none.
    pub fn saved_type(&self, name: &str, declared: &crate::bindings::Declared) -> Option<Option<Json>> {
        match &declared.written {
            crate::bindings::WrittenType::Saved(written) => Some(written.clone()),
            crate::bindings::WrittenType::Checked => {
                let file = match &declared.file {
                    DeclaringFile::Root => None,
                    DeclaringFile::Library(path) => Some(path.clone()),
                };
                self.bindings.as_ref()?.get(&(file, declared.at, name.to_string())).cloned()
            }
        }
    }

    /// Whether the check lists no declaration of `name` in any file, and
    /// lists its declarations at all: then no program code binds `name`.
    pub fn declares_no(&self, name: &str) -> bool {
        self.bindings.as_ref().is_some_and(|bindings| bindings.keys().all(|(_, _, declared)| declared != name))
    }

    /// The type the check resolved the type written at `span` in `file` to:
    /// a node's field, or a type argument. `None` when the check handed
    /// none: a host's own check of an earlier release.
    pub fn resolved_type(&self, file: &DeclaringFile, span: ast::Span) -> Option<Option<FieldType>> {
        self.resolved_types.get(&(file.clone(), span_key(span))).cloned()
    }

    /// The node `node`'s field as the check typed it in `file`, and whether
    /// it may be absent: what an extraction offers and a built graph is
    /// judged by. A check that hands none (a host's own check of an earlier
    /// release) leaves a primitive its own name; any other type only the
    /// check can resolve, so the reader stops rather than read it untyped.
    pub fn field_type(&self, file: &DeclaringFile, node: &str, field: &ast::ShapeField) -> Result<(Option<FieldType>, bool), String> {
        let resolved = match self.resolved_type(file, field.span) {
            Some(resolved) => resolved,
            None => Some(primitive(field.type_.trim()).ok_or_else(|| {
                format!(
                    "the field '{}' of '{node}' is typed <{}>, which only the check resolves, and the check handed the run no type for it — check the program again with this release",
                    field.name,
                    field.type_.trim()
                )
            })?),
        };
        Ok(match resolved {
            Some(FieldType::Composite(Composite::MaybeAbsent { of })) => (Some(*of), true),
            resolved => (resolved, field.nullable == Some(true)),
        })
    }

    /// The members of each record a node's field `field` holds, as the check
    /// typed it in `file`: what an extraction holds the model's answer to.
    /// None held where the check handed none.
    pub fn held_records(&self, file: &DeclaringFile, field: &ast::ShapeField) -> HeldRecords {
        self.held_records.get(&(file.clone(), span_key(field.span))).cloned().unwrap_or_default()
    }

    /// The stamp at an engine AST path.
    pub fn stamp(&self, path: &str) -> Option<Stamp> {
        let (file, rest) = file_of_path(path);
        self.file(&file)?.stamps.get(rest).cloned()
    }

    /// The code a park names by its engine AST path (crate::code).
    pub(crate) fn code(&self, path: &str) -> Option<crate::code::CodeAt> {
        let (file, rest) = file_of_path(path);
        let file = self.file(&file)?;
        crate::code::code_at(&file.program, rest)
    }
}

/// An AST path as the engine carries it: the root file's paths as the
/// checker writes them (`/statements/2/body`), a library's after its path,
/// pointer-escaped, behind an `@` (`@lib~1deals/statements/1/body`), so a
/// path names its file wherever it travels.
pub fn in_file(file: &DeclaringFile, path: &str) -> String {
    match file {
        DeclaringFile::Root => path.to_string(),
        DeclaringFile::Library(name) => format!("@{}{path}", name.replace('~', "~0").replace('/', "~1")),
    }
}

/// The file an engine AST path names (`in_file`), and the path within it.
pub fn file_of_path(path: &str) -> (DeclaringFile, &str) {
    let Some(rest) = path.strip_prefix('@') else { return (DeclaringFile::Root, path) };
    let end = rest.find('/').unwrap_or(rest.len());
    (DeclaringFile::Library(rest[..end].replace("~1", "/").replace("~0", "~")), &rest[end..])
}

/// The file that wrote a declaration: the scope its words are evaluated in,
/// the `type`s its fields read and the names its `extends` resolves against
/// (run.ts keeps a shape binding's `fileEnv` or `library` for the same).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeclaringFile {
    Root,
    /// A linked library, by its path.
    Library(String),
}

/// `node <Name> { … }` as written, and the file that wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct DeclaredShape {
    pub declaration: ast::ShapeDeclaration,
    pub file: DeclaringFile,
}

/// What one file declares for the constructs that read it, each by the name
/// the file binds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileDeclarations {
    /// `node <Name> { … }`: the file's own, and those it imports from a file.
    pub shapes: BTreeMap<String, DeclaredShape>,
    /// `type <Name> = <"a" | "b">`: its options, in order.
    pub types: BTreeMap<String, Vec<String>>,
    /// `type Co = <c-[:Companies]->>`: what each other alias names.
    pub aliases: BTreeMap<String, ast::ParamTypeRef>,
}

/// The declarations a program's constructs read: a graph's or an
/// extraction's shape, a field's declared type, a plugin's registered name
/// (its spec is the catalog snapshot's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Declarations {
    pub root: FileDeclarations,
    /// `import { … } from plugins`: the local name, the plugin as registered.
    pub plugins: BTreeMap<String, String>,
    /// Each linked library's, by path: where a library declaration's base
    /// and `type`s are found (run.ts `libraryShape`, `typesOfLibrary`).
    pub libraries: BTreeMap<String, FileDeclarations>,
}

impl Declarations {
    /// The declarations visible in `file`.
    pub fn of_file(&self, file: &DeclaringFile) -> Option<&FileDeclarations> {
        match file {
            DeclaringFile::Root => Some(&self.root),
            DeclaringFile::Library(path) => self.libraries.get(path),
        }
    }

    fn of(program: &ast::Program, imports: &[Import], files: &BTreeMap<String, (File, Vec<Import>)>) -> Result<Declarations, String> {
        let mut declarations = Declarations { root: file_declarations(program, &DeclaringFile::Root, imports, files)?, ..Declarations::default() };
        for statement in &program.statements {
            if let ast::Statement::Import(import) = statement
                && matches!(&import.source, ast::ImportSource::Builtin { namespace } if namespace == "plugins")
            {
                for name in &import.names {
                    declarations.plugins.insert(name.alias.clone().unwrap_or_else(|| name.name.clone()), name.name.clone());
                }
            }
        }
        for (path, (file, imports)) in files {
            declarations.libraries.insert(path.clone(), file_declarations(&file.program, &DeclaringFile::Library(path.clone()), imports, files)?);
        }
        Ok(declarations)
    }
}

/// One file's shapes and `type`s: what it imports, and its own declarations
/// over them (`libraryShape` looks at a library's own first; the checker
/// refuses a file that both declares and imports one name).
fn file_declarations(
    program: &ast::Program,
    file: &DeclaringFile,
    imports: &[Import],
    files: &BTreeMap<String, (File, Vec<Import>)>,
) -> Result<FileDeclarations, String> {
    let imported = |local: &str| -> Result<Option<DeclaredShape>, String> {
        let Some(import) = imports.iter().find(|i| i.kind == "shape" && i.local == local) else { return Ok(None) };
        let (linked, _) = files.get(&import.file).ok_or_else(|| format!("the shape \"{}\" is imported from the unlinked file \"{}\"", import.local, import.file))?;
        let declared = declaration_at(&linked.program, &import.declaration)
            .ok_or_else(|| format!("no shape declaration at {} in \"{}\"", import.declaration, import.file))?;
        Ok(Some(DeclaredShape { declaration: declared.clone(), file: DeclaringFile::Library(import.file.clone()) }))
    };
    let mut declarations = FileDeclarations::default();
    let mut own = BTreeMap::new();
    for statement in &program.statements {
        match statement {
            ast::Statement::Shape(shape) => {
                own.insert(shape.name.clone(), DeclaredShape { declaration: shape.clone(), file: file.clone() });
            }
            // An alias of another type is no closed set of texts.
            ast::Statement::Type(declared) => match &declared.type_ {
                Some(aliased) => _ = declarations.aliases.insert(declared.name.clone(), aliased.clone()),
                None => _ = declarations.types.insert(declared.name.clone(), declared.options.clone()),
            },
            _ => {}
        }
    }
    for import in imports.iter().filter(|i| i.kind == "shape") {
        if let Some(shape) = imported(&import.local)? {
            declarations.shapes.insert(import.local.clone(), shape);
        }
    }
    declarations.shapes.extend(own);
    // `type Dl = <Deal>`: the alias is the node itself, as the checker binds it.
    for alias in declarations.aliases.keys().cloned().collect::<Vec<_>>() {
        let end = ast::follow_aliases(alias.as_str(), |at| declarations.aliases.get(*at).and_then(ast::ParamTypeRef::plain_name));
        if let Some(shape) = end.ok().and_then(|end| declarations.shapes.get(end)).cloned() {
            declarations.shapes.insert(alias.clone(), shape);
        }
    }
    Ok(declarations)
}

/// The shape declaration a link's `/statements/<i>` names.
fn declaration_at<'p>(program: &'p ast::Program, path: &str) -> Option<&'p ast::ShapeDeclaration> {
    let index: usize = path.strip_prefix("/statements/")?.parse().ok()?;
    match program.statements.get(index)? {
        ast::Statement::Shape(shape) => Some(shape),
        _ => None,
    }
}

/// `parseProgram`: the typed AST and its JSON, or the parser's refusal as
/// `{message, loc}`. A host that keeps parses (`keep_parses`) is handed a
/// copy of the one it kept for the same text.
pub fn parse(source: &str) -> Result<File, Json> {
    if let Some(kept) = KEPT.with(|kept| kept.borrow_mut().take_copy(source)) {
        return Ok(kept);
    }
    let program = movement_parser::stmt::parse_program(source, false).map_err(|e| json!(e))?;
    let file = File::of_parse(source, program);
    KEPT.with(|kept| kept.borrow_mut().keep(source, &file));
    Ok(file)
}

impl File {
    /// `program` as a host parsed it from `text`, with no stamps: what the
    /// check of that same parse is joined to (`join_check`), when the host
    /// parses in a form of its own.
    pub fn of_parse(text: &str, program: ast::Program) -> File {
        let tree = serde_json::to_value(&program).expect("an AST is always JSON");
        File { program, tree, stamps: BTreeMap::new(), hash: crate::recording::file_hash(text).into() }
    }
}

/// Keep up to `capacity` parsed files on this thread, by their text, for a
/// host that runs the same files segment after segment (listen-fire, a process that
/// lives for many runs): a segment then starts from a copy of the parse,
/// which costs a fraction of parsing. Past the capacity the least recently
/// used is let go. 0, the default, keeps none.
pub fn keep_parses(capacity: usize) {
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        kept.capacity = capacity;
        while kept.files.len() > capacity {
            kept.let_go_least_recent();
        }
    });
}

thread_local! {
    static KEPT: std::cell::RefCell<Kept> = std::cell::RefCell::new(Kept::default());
}

/// The parses kept, each with when it was last used.
#[derive(Default)]
struct Kept {
    capacity: usize,
    files: std::collections::HashMap<String, (File, u64)>,
    clock: u64,
}

impl Kept {
    fn take_copy(&mut self, source: &str) -> Option<File> {
        self.clock += 1;
        let (file, used) = self.files.get_mut(source)?;
        *used = self.clock;
        Some(file.clone())
    }

    fn keep(&mut self, source: &str, file: &File) {
        if self.capacity == 0 {
            return;
        }
        if self.files.len() >= self.capacity {
            self.let_go_least_recent();
        }
        self.clock += 1;
        self.files.insert(source.to_string(), (file.clone(), self.clock));
    }

    fn let_go_least_recent(&mut self) {
        if let Some(oldest) = self.files.iter().min_by_key(|(_, (_, used))| *used).map(|(text, _)| text.clone()) {
            self.files.remove(&oldest);
        }
    }
}

/// The texts kept now, least recently used first.
#[cfg(test)]
fn kept_texts() -> Vec<String> {
    KEPT.with(|kept| {
        let kept = kept.borrow();
        let mut texts: Vec<(&String, u64)> = kept.files.iter().map(|(text, (_, used))| (text, *used)).collect();
        texts.sort_by_key(|(_, used)| *used);
        texts.into_iter().map(|(text, _)| text.clone()).collect()
    })
}

/// The program joined with the check's answer: its link's files parsed, and
/// every stamp placed.
pub fn join_check(root: File, answer: &Json) -> Result<Checked, String> {
    let diagnostics = answer.get("diagnostics").and_then(Json::as_array).cloned().ok_or("the check answer has no diagnostics")?;
    // A `bindings` member that does not read is read as none: the run goes
    // on, and its parks say nothing of held types.
    let bindings = answer.get("bindings").and_then(bindings_of);
    let mut checked = Checked { root, imports: Vec::new(), files: BTreeMap::new(), diagnostics, declarations: Declarations::default(), bindings, resolved_types: BTreeMap::new(), held_records: BTreeMap::new() };
    if let Some(link) = answer.get("link") {
        checked.imports = imports_of(link.get("imports"))?;
        for file in link.get("files").and_then(Json::as_array).ok_or("the link has no files")? {
            let path = text(file, "path")?;
            let parsed = parse(&text(file, "source")?)
                .map_err(|e| format!("the library \"{path}\" does not parse as it did for the check: {e}"))?;
            checked.files.insert(path, (parsed, imports_of(file.get("imports"))?));
        }
    }
    for stamp in answer.get("stamps").and_then(Json::as_array).ok_or("the check answer has no stamps")? {
        let path = text(stamp, "path")?;
        let (declaring, file) = match stamp.get("file") {
            None => (DeclaringFile::Root, &mut checked.root),
            Some(Json::String(name)) => (
                DeclaringFile::Library(name.clone()),
                &mut checked.files.get_mut(name).ok_or_else(|| format!("a stamp names the unlinked file \"{name}\""))?.0,
            ),
            Some(other) => return Err(format!("a stamp's file is a path, not {other}")),
        };
        let node = node_at(file, &path).ok_or_else(|| format!("no node at {path}"))?;
        let Some(stamped) = stamp_of(&path, &node, stamp)? else { continue };
        if let Stamp::ResolvedType(resolved) = &stamped {
            let written = movement_checker::answer::written_type_span(&node).and_then(|span| serde_json::from_value::<ast::Span>(span.clone()).ok());
            let span = written.ok_or_else(|| format!("the type stamped at {path} is written nowhere"))?;
            if let Some(held) = stamp.get("heldRecords") {
                let held: HeldRecords = serde_json::from_value(held.clone()).map_err(|e| format!("the records stamped at {path}: {e}"))?;
                checked.held_records.insert((declaring.clone(), span_key(span)), held);
            }
            // Read by where the type is written, never by path: a parameter's
            // path may hold the edges its record opens waits on too.
            checked.resolved_types.insert((declaring, span_key(span)), resolved.clone());
            continue;
        }
        file.stamps.insert(path, stamped);
    }
    checked.declarations = Declarations::of(&checked.root.program, &checked.imports, &checked.files)?;
    Ok(checked)
}

/// The fact `stamp` settles on `node` (at `path`): exactly one, of a kind
/// that lands on a node like it, by the rules the check placed it by. None
/// for a fact only the host reads: the edges awaited off the records a
/// fired function's trigger carries, whose waits the host opens as it keeps
/// the delivery.
fn stamp_of(path: &str, node: &Json, stamp: &Json) -> Result<Option<Stamp>, String> {
    use movement_checker::answer::{
        is_awaited_traversal, is_condition, is_linked_target, is_map_spread, is_parameter, is_record_entry, is_value_entry, is_write_field_value, is_write_spread,
        is_written_type,
    };
    const FACTS: [&str; 10] = ["spreadFields", "copy", "reference", "writtenType", "opensWaits", "carriedAwaits", "listsFirst", "nodeSchema", "isKeys", "resolvedType"];
    #[derive(serde::Deserialize)]
    struct Tested {
        #[serde(rename = "type")]
        tested: Json,
        keys: Vec<String>,
    }
    let mut facts = FACTS.iter().filter_map(|fact| Some((*fact, stamp.get(*fact)?)));
    let stamped = match (facts.next(), facts.next()) {
        (Some(("spreadFields", fields)), None) if is_write_spread(node, path) => {
            Some(Stamp::SpreadFields(serde_json::from_value(fields.clone()).map_err(|e| format!("the fields stamped at {path}: {e}"))?))
        }
        (Some(("copy", copy)), None) if is_map_spread(node) => Some(Stamp::Copy(copy.clone())),
        (Some(("reference", Json::Bool(true))), None) if is_value_entry(node) => Some(Stamp::Reference),
        (Some(("writtenType", Json::String(written))), None) if is_linked_target(node) => Some(Stamp::WrittenType(written.clone())),
        (Some(("opensWaits", edges)), None) if is_record_entry(node, path) => {
            Some(Stamp::OpensWaits(serde_json::from_value(edges.clone()).map_err(|e| format!("the edges stamped at {path}: {e}"))?))
        }
        (Some(("carriedAwaits", Json::Object(_))), None) if is_parameter(node, path) => return Ok(None),
        (Some(("listsFirst", Json::Bool(true))), None) if is_awaited_traversal(node, path) => Some(Stamp::ListsFirst),
        (Some(("nodeSchema", schema @ Json::Object(_))), None) if is_write_field_value(node, path) => Some(Stamp::NodeSchema(schema.clone())),
        (Some(("isKeys", entries)), None) if is_condition(node, path) => {
            let entries: Vec<Tested> = serde_json::from_value(entries.clone()).map_err(|e| format!("the type tests stamped at {path}: {e}"))?;
            Some(Stamp::IsKeys(entries.into_iter().map(|entry| (entry.tested, entry.keys)).collect()))
        }
        (Some(("resolvedType", resolved)), None) if is_written_type(node, path) => {
            Some(Stamp::ResolvedType(serde_json::from_value(resolved.clone()).map_err(|e| format!("the type stamped at {path}: {e}"))?))
        }
        _ => None,
    };
    stamped.map(Some).ok_or_else(|| format!("the stamp at {path} does not fit the node there: {stamp}"))
}

/// The answer's `bindings`: `[{ file?, at: [line, col], name, type? }]`;
/// none when it does not read, or gives one declaration two types.
fn bindings_of(list: &Json) -> Option<BTreeMap<DeclarationKey, Option<Json>>> {
    #[derive(serde::Deserialize)]
    struct Entry {
        #[serde(default)]
        file: Option<String>,
        at: (usize, usize),
        name: String,
        #[serde(default, rename = "type")]
        written: Option<Json>,
    }
    let entries: Vec<Entry> = serde_json::from_value(list.clone()).ok()?;
    let mut read = BTreeMap::new();
    for entry in entries {
        let written = entry.written;
        if read.insert((entry.file, entry.at, entry.name), written.clone()).is_some_and(|earlier| earlier != written) {
            return None;
        }
    }
    Some(read)
}

fn imports_of(list: Option<&Json>) -> Result<Vec<Import>, String> {
    list.and_then(Json::as_array)
        .ok_or("an import list is missing")?
        .iter()
        .map(|i| {
            Ok(Import {
                local: text(i, "local")?,
                kind: text(i, "kind")?,
                name: text(i, "name")?,
                file: text(i, "file")?,
                declaration: text(i, "declaration")?,
            })
        })
        .collect()
}

fn text(json: &Json, key: &str) -> Result<String, String> {
    json.get(key).and_then(Json::as_str).map(str::to_string).ok_or_else(|| format!("{json} has no `{key}`"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SOURCE: &str = "import { attio } from adapters\ncrm = connect attio\nfunction f(d: <Deal>) {\n  write crm-[:companies]-> { ...d }\n}\nfunction m(e: <crm>) {\n  x = 1\n}";

    #[test]
    fn a_call_nested_in_an_expression_has_a_place_of_its_own() {
        let source = "function m() {\n  x = first(map([1], (v) => {\n    g = graph { ...v }\n    return g\n  }))\n}";
        let root = parse(source).unwrap();
        let slot = "/statements/0/body/0/value/call/expression";
        let raw = root.tree.pointer(&format!("{slot}/raw")).and_then(Json::as_str).unwrap().to_string();
        let nested = format!("{slot}/nested/6-{}", raw.encode_utf16().count() - 1);
        assert_eq!(node_at(&root, &format!("{nested}/value/call/callee")), Some(json!("MAP")));
        let spread = format!("{nested}/value/call/args/1/closure/body/0/value/node/spreads/0");
        assert_eq!(node_at(&root, &format!("{spread}/source")), Some(json!("v")));
        // The checker's stamp on it lands there, and a park names the
        // closure by the same place.
        let answer = json!({ "diagnostics": [], "stamps": [{ "path": spread, "copy": { "kind": "map" } }] });
        let checked = join_check(root, &answer).unwrap();
        assert_eq!(checked.root.stamps.get(&spread), Some(&Stamp::Copy(json!({ "kind": "map" }))));
        assert!(matches!(checked.code(&format!("{nested}/value/call/args/1/closure")), Some(crate::code::CodeAt::Closure(_))));
        // An extent that is no call there is no node.
        assert_eq!(node_at(&checked.root, &format!("{slot}/nested/0-3/value")), None);
    }

    /// A `bindings` member that does not read is read as none: the run
    /// goes on, and its parks say nothing of held types.
    #[test]
    fn a_malformed_bindings_member_reads_as_none() {
        for bindings in [json!("nonsense"), json!([{ "at": "x", "name": "n" }]), json!([{ "at": [1, 2] }]), json!({ "n": 1 })] {
            let answer = json!({ "diagnostics": [], "stamps": [], "bindings": bindings });
            let checked = join_check(parse(SOURCE).unwrap(), &answer).unwrap_or_else(|e| panic!("{bindings}: {e}"));
            assert_eq!(checked.bindings, None, "{bindings}");
        }
        // Two types for one declaration is no answer for it either.
        let twice = json!([{ "at": [7, 3], "name": "x", "type": { "field": "number" } }, { "at": [7, 3], "name": "x", "type": { "field": "text" } }]);
        let checked = join_check(parse(SOURCE).unwrap(), &json!({ "diagnostics": [], "stamps": [], "bindings": twice })).unwrap();
        assert_eq!(checked.bindings, None);
        let read = json!([{ "at": [7, 3], "name": "x", "type": { "field": "number" } }]);
        let checked = join_check(parse(SOURCE).unwrap(), &json!({ "diagnostics": [], "stamps": [], "bindings": read })).unwrap();
        assert_eq!(checked.bindings.map(|b| b.len()), Some(1));
    }

    #[test]
    fn stamps_land_on_the_nodes_their_paths_name() {
        let root = parse(SOURCE).unwrap();
        assert_eq!(root.tree.pointer("/statements/2/body/0/write/spreads/0/source"), Some(&json!("d")));
        let answer = json!({
            "diagnostics": [{ "code": "MOV_X", "severity": "warning" }],
            "stamps": [{ "path": "/statements/2/body/0/write/spreads/0", "spreadFields": ["name", "stage"] }],
        });
        let checked = join_check(root, &answer).unwrap();
        assert_eq!(
            checked.root.stamps.get("/statements/2/body/0/write/spreads/0"),
            Some(&Stamp::SpreadFields(vec!["name".into(), "stage".into()]))
        );
        assert_eq!(checked.diagnostics.len(), 1);
    }

    #[test]
    fn a_reference_stamp_lands_on_a_graph_entry() {
        let source = "import { attio } from adapters\ncrm = connect attio\nfunction m(e: <crm>) {\n  if (1 == 1) {\n    g = graph { owner: e }\n  }\n}";
        let path = "/statements/2/body/0/arms/0/body/0/value/node/entries/0";
        let answer = json!({ "diagnostics": [], "stamps": [{ "path": path, "reference": true }] });
        let checked = join_check(parse(source).unwrap(), &answer).unwrap();
        assert_eq!(checked.root.stamps.get(path), Some(&Stamp::Reference));
        let spread = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/2/body/0/arms/0/body/0/value/node", "reference": true }] });
        assert!(join_check(parse(source).unwrap(), &spread).unwrap_err().contains("does not fit"));
    }

    #[test]
    fn a_written_type_stamp_lands_on_a_linked_write_target() {
        let target = "/statements/2/body/0/write/target";
        let answer = json!({ "diagnostics": [], "stamps": [{ "path": target, "writtenType": "Company" }] });
        let checked = join_check(parse(SOURCE).unwrap(), &answer).unwrap();
        assert_eq!(checked.root.stamps.get(target), Some(&Stamp::WrittenType("Company".into())));
        let on_a_spread = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/2/body/0/write/spreads/0", "writtenType": "Company" }] });
        assert!(join_check(parse(SOURCE).unwrap(), &on_a_spread).unwrap_err().contains("does not fit"));
    }

    #[test]
    fn opens_waits_and_lists_first_stamps_are_read() {
        let source = "import { chat } from adapters\nc = connect chat\nfunction f(m: <c-[:Channel]->>) {\n  msg = write m-[:Messages]-> { Text: \"hi\" }\n  i = await msg-[:Interactions]->\n  d = only(m-[:Deals]->)\n  m-[each:Deals]-> {\n    x = 1\n  }\n}";
        let entries = ["/statements/2/body/0/value/write", "/statements/2/body/2", "/statements/2/body/3/block/head", "/statements/2/params/0"];
        let awaited = "/statements/2/body/1/value/await/source";
        let mut stamps: Vec<Json> = entries.iter().map(|path| json!({ "path": path, "opensWaits": ["Interactions"] })).collect();
        stamps.push(json!({ "path": awaited, "listsFirst": true }));
        let checked = join_check(parse(source).unwrap(), &json!({ "diagnostics": [], "stamps": stamps })).unwrap();
        for path in entries {
            assert_eq!(checked.root.stamps.get(path), Some(&Stamp::OpensWaits(vec!["Interactions".into()])), "{path}");
        }
        assert_eq!(checked.root.stamps.get(awaited), Some(&Stamp::ListsFirst));
        // Each lands only on a node of its kind.
        let on_a_target = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/2/body/0/value/write/target", "opensWaits": ["Interactions"] }] });
        assert!(join_check(parse(source).unwrap(), &on_a_target).unwrap_err().contains("does not fit"));
        let on_a_write = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/2/body/0/value/write", "listsFirst": true }] });
        assert!(join_check(parse(source).unwrap(), &on_a_write).unwrap_err().contains("does not fit"));
        let two_facts = json!({ "diagnostics": [], "stamps": [{ "path": awaited, "listsFirst": true, "opensWaits": [] }] });
        assert!(join_check(parse(source).unwrap(), &two_facts).unwrap_err().contains("does not fit"));
    }

    #[test]
    fn a_carried_awaits_stamp_is_the_host_s_and_leaves_the_parameter_s_waits_as_they_are() {
        let source = "import { chat } from adapters\nc = connect chat\nfunction f(m: <c-[:Channel]->>) {\n  x = 1\n}";
        let param = "/statements/2/params/0";
        for order in [[0, 1], [1, 0]] {
            let facts = [json!({ "path": param, "opensWaits": ["Interactions"] }), json!({ "path": param, "carriedAwaits": { "Message": ["Replies"] } })];
            let stamps: Vec<Json> = order.iter().map(|i| facts[*i].clone()).collect();
            let checked = join_check(parse(source).unwrap(), &json!({ "diagnostics": [], "stamps": stamps })).unwrap();
            assert_eq!(checked.root.stamps.get(param), Some(&Stamp::OpensWaits(vec!["Interactions".into()])));
        }
        let off_a_parameter = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/2/body/0", "carriedAwaits": { "Message": ["Replies"] } }] });
        assert!(join_check(parse(source).unwrap(), &off_a_parameter).unwrap_err().contains("does not fit"));
    }

    #[test]
    fn a_node_schema_stamp_lands_on_a_write_field_s_value() {
        let source = "import { surveys } from adapters\ns = connect surveys\nnode Lunch {\n  Hungry: <boolean>\n}\nfunction go(b: <s-[:Board]->>) {\n  survey = write b-[:Surveys]-> { Name: \"t\", Questions: Lunch }\n}";
        let value = "/statements/3/body/0/value/write/fields/1/value";
        let schema = json!({ "fields": { "Hungry": "boolean" } });
        let checked = join_check(parse(source).unwrap(), &json!({ "diagnostics": [], "stamps": [{ "path": value, "nodeSchema": schema }] })).unwrap();
        assert_eq!(checked.root.stamps.get(value), Some(&Stamp::NodeSchema(schema.clone())));
        let on_the_line = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/3/body/0/value/write/fields/1", "nodeSchema": schema }] });
        assert!(join_check(parse(source).unwrap(), &on_the_line).unwrap_err().contains("does not fit"));
        let not_an_object = json!({ "diagnostics": [], "stamps": [{ "path": value, "nodeSchema": "Lunch" }] });
        assert!(join_check(parse(source).unwrap(), &not_an_object).unwrap_err().contains("does not fit"));
    }

    #[test]
    fn a_stamp_that_does_not_fit_is_refused() {
        let wrong_kind = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/2/body/0/write/spreads/0", "copy": {} }] });
        assert!(join_check(parse(SOURCE).unwrap(), &wrong_kind).unwrap_err().contains("does not fit"));
        let nowhere = json!({ "diagnostics": [], "stamps": [{ "path": "/statements/9", "spreadFields": [] }] });
        assert_eq!(join_check(parse(SOURCE).unwrap(), &nowhere).unwrap_err(), "no node at /statements/9");
        let unlinked = json!({ "diagnostics": [], "stamps": [{ "file": "lib", "path": "", "spreadFields": [] }] });
        assert!(join_check(parse(SOURCE).unwrap(), &unlinked).unwrap_err().contains("unlinked file"));
    }

    #[test]
    fn the_link_parses_its_files_and_keeps_declarations_as_paths() {
        let answer = json!({
            "diagnostics": [],
            "link": {
                "imports": [{ "local": "Deal", "kind": "shape", "name": "Deal", "file": "deals", "declaration": "/statements/0" }],
                "files": [{ "path": "deals", "source": "export node Deal {\n  name: <text>\n}", "imports": [], "exports": [] }],
            },
            "stamps": [],
        });
        let checked = join_check(parse(SOURCE).unwrap(), &answer).unwrap();
        assert_eq!(checked.imports[0].declaration, "/statements/0");
        let (deals, _) = &checked.files["deals"];
        assert_eq!(deals.tree.pointer("/statements/0/name"), Some(&json!("Deal")));
        // The imported shape is among the root's declarations, by its local
        // name, and knows the file that wrote it.
        let deal = &checked.declarations.root.shapes["Deal"];
        assert_eq!(deal.declaration.root.fields[0].name, "name");
        assert_eq!(deal.file, DeclaringFile::Library("deals".into()));
        assert_eq!(checked.declarations.libraries["deals"].shapes["Deal"].file, DeclaringFile::Library("deals".into()));
    }

    #[test]
    fn the_declarations_are_the_files_shapes_types_and_plugins_by_local_name() {
        let source = "import { attio } from adapters\nimport { fetch_url as fetch, research } from plugins\ncrm = connect attio\ntype Stage = <\"lead\" | \"won\">\nnode Lead: \"a lead\" {\n  name: <text> \"its name\"\n  stage: <Stage>\n  node founder: \"each founder\" { first: <text> }\n}\nfunction m(e: <crm>) {\n  x = 1\n}";
        let checked = join_check(parse(source).unwrap(), &json!({ "diagnostics": [], "stamps": [] })).unwrap();
        let declarations = &checked.declarations;
        assert_eq!(declarations.root.types["Stage"], ["lead", "won"]);
        assert_eq!(declarations.plugins.iter().map(|(l, p)| (l.as_str(), p.as_str())).collect::<Vec<_>>(), [("fetch", "fetch_url"), ("research", "research")]);
        let lead = &declarations.root.shapes["Lead"].declaration;
        assert_eq!(lead.root.fields.iter().map(|f| (f.name.as_str(), f.type_.as_str())).collect::<Vec<_>>(), [("name", "text"), ("stage", "Stage")]);
        assert_eq!(lead.root.children[0].name, "founder");
        let unlinked = json!({
            "diagnostics": [],
            "link": { "imports": [{ "local": "Deal", "kind": "shape", "name": "Deal", "file": "deals", "declaration": "/statements/0" }], "files": [] },
            "stamps": [],
        });
        assert!(join_check(parse(SOURCE).unwrap(), &unlinked).unwrap_err().contains("unlinked file"));
    }

    /// A park names code by its place in the file that wrote it, a
    /// library's behind its path; the checker's facts stay on the file.
    #[test]
    fn code_is_named_by_its_place_in_the_file_that_wrote_it() {
        let library = "export movement helper(d) {\n  f = (x) => {\n    write crm-[:companies]-> { ...x }\n  }\n}";
        let answer = json!({
            "diagnostics": [],
            "link": { "imports": [], "files": [{ "path": "lib/deals", "source": library, "imports": [], "exports": [] }] },
            "stamps": [{ "file": "lib/deals", "path": "/statements/0/body/0/value/closure/body/0/write/spreads/0", "spreadFields": ["name"] }],
        });
        let checked = join_check(parse(SOURCE).unwrap(), &answer).unwrap();
        let closure = in_file(&DeclaringFile::Library("lib/deals".into()), "/statements/0/body/0/value/closure");
        assert_eq!(closure, "@lib~1deals/statements/0/body/0/value/closure");
        let Some(crate::code::CodeAt::Closure(code)) = checked.code(&closure) else { panic!("no closure at {closure}") };
        assert_eq!(code.params[0].name, "x");
        assert_eq!(checked.stamp(&format!("{closure}/body/0/write/spreads/0")), Some(Stamp::SpreadFields(vec!["name".into()])));
        assert!(matches!(checked.code("@lib~1deals/statements/0"), Some(crate::code::CodeAt::Movement(_))));
        assert_eq!(checked.code("/statements/9"), None);
    }
    /// A host that keeps parses (listen-fire) is handed a copy of the one it kept for
    /// the same text, the least recently used let go past the capacity.
    #[test]
    fn a_kept_parse_is_the_parse_and_the_kept_are_bounded() {
        keep_parses(2);
        let texts = ["movement a() {\n}", "movement b() {\n}", "movement c() {\n}"];
        let fresh = parse(texts[0]).unwrap();
        assert_eq!(kept_texts(), [texts[0]]);
        let again = parse(texts[0]).unwrap();
        assert!(again.program == fresh.program && again.tree == fresh.tree, "the kept copy is the parse");
        parse(texts[1]).unwrap();
        parse(texts[0]).unwrap();
        parse(texts[2]).unwrap();
        assert_eq!(kept_texts(), [texts[0], texts[2]], "past two, the least recently used goes");
        assert!(parse("movement (").is_err(), "a refusal is refused again, never kept");
        assert_eq!(kept_texts().len(), 2);
        keep_parses(0);
        assert!(kept_texts().is_empty(), "keeping none lets every kept parse go");
        parse(texts[1]).unwrap();
        assert!(kept_texts().is_empty(), "and keeps nothing after");
    }
}
