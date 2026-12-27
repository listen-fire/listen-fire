//! Which code a parked run can still run, read from the program it is pinned
//! to and the state it parked with: the statements definitely past, and what
//! the rest of the run may still execute.
//!
//! The run's position is walked from the outermost body inward, a level per
//! body. A level is entered once while every step down to it is a plain
//! statement, an `if` arm, a write's refusal handler or a call: the statements before the one the run is
//! in have run and will not run again, unless something that can still run
//! re-enters the code they are in. So are an `if`'s conditions and the arms
//! it did not take, where the run is in one of its arms: the `if` ran once
//! and chose. A walk round, a collection op's member or
//! a combinator's arm is entered again, so everything from it inward can
//! still run, and the descent stops there.
//!
//! Wherever this cannot follow the state or the program with certainty (a
//! frame it does not know, a code place that resolves to nothing, a callee it
//! cannot find), it says everything can still run: saying "can still run"
//! about code that cannot only refuses more runs, never fewer.
//!
//! Names are read as words: every word written in code that can still run,
//! wherever it stands (a call, an argument, a field, a string's text), counts
//! as naming it, and so does every whole string of the tree and every
//! backtick quoted span (a quoted name holds characters a word cannot). That
//! reads more names than the code has, never fewer.

use std::collections::{BTreeMap, BTreeSet};

use movement_parser::ast::{Program, Statement};
use serde_json::Value as Json;

use crate::js::Js;
use crate::park::{at, id_of, items, pairs, parse_address, text};

/// A place in the text: the start of a statement, a function declaration, a
/// listen's block or a closure literal, as the parser's span has it. `file`
/// is a library's path as the state's `libraries` name it; none for the root.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub file: Option<String>,
    pub at: (u32, u32),
}

/// What a parked run can still run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StillRuns {
    /// Code the run can never execute again.
    pub past: Vec<Place>,
    /// Where the code each `past` place starts ends, as the parser's span
    /// has it: what lies between is that code.
    pub past_ends: BTreeMap<Place, (u32, u32)>,
    /// Each closure the state holds that is written inside a `past` statement.
    pub live_closures: Vec<Place>,
    /// Every name code that can still run refers to.
    pub names: BTreeSet<String>,
    /// Every `fire` statement in code that can still run.
    pub fires: Vec<Place>,
}

/// Every library the run linked, by its path, parsed.
pub type Libraries = BTreeMap<String, Program>;

/// A parked run: the function it runs (as the run was asked for it) and the
/// state it parked with, as the host stores it.
pub struct Parked<'s> {
    pub function: Option<&'s str>,
    pub state: &'s Json,
}

pub fn still_runs(root: &Program, libraries: &Libraries, parked: &Parked<'_>) -> StillRuns {
    let text = Text::new(root, libraries);
    analyse(&text, parked).unwrap_or_else(|| everything(&text))
}

/// The root (`None`) or a library, by its path.
type FileKey = Option<String>;

/// A function declaration: its file and its index among the file's statements.
type Function = (FileKey, usize);

/// A place in one file's tree: a JSON Pointer from the program.
type Region = (FileKey, String);

/// The pinned text: each file parsed, and its tree, which code places and
/// the walks below read.
struct Text<'p> {
    files: BTreeMap<FileKey, (&'p Program, crate::program::File)>,
    /// Each file's file imports, collected once: every name the check of a
    /// wake resolves looks among them.
    imports: BTreeMap<FileKey, Vec<FileImport>>,
}

/// A file import: the local name, the name in the library, and the
/// library's path.
type FileImport = (String, String, String);

impl<'p> Text<'p> {
    fn new(root: &'p Program, libraries: &'p Libraries) -> Text<'p> {
        let file = |program: &'p Program| {
            let tree = serde_json::to_value(program).expect("an AST is always JSON");
            (program, crate::program::File { program: program.clone(), tree, stamps: BTreeMap::new(), hash: std::rc::Rc::from("") })
        };
        let mut files = BTreeMap::new();
        files.insert(None, file(root));
        for (path, program) in libraries {
            files.insert(Some(path.clone()), file(program));
        }
        let imports = files
            .iter()
            .map(|(key, (_, parsed))| {
                let mut imports = Vec::new();
                file_imports(&parsed.tree, &mut imports);
                (key.clone(), imports)
            })
            .collect();
        Text { files, imports }
    }

    fn statements(&self, file: &FileKey) -> &'p [Statement] {
        self.files.get(file).map_or(&[], |(program, _)| program.statements.as_slice())
    }

    fn node(&self, file: &FileKey, path: &str) -> Option<Json> {
        crate::program::node_at(&self.files.get(file)?.1, path)
    }

    fn functions_named(&self, file: &FileKey, name: &str) -> Vec<Function> {
        let statements = self.statements(file).iter().enumerate();
        statements.filter(|(_, s)| matches!(s, Statement::Movement(m) if m.name == name)).map(|(index, _)| (file.clone(), index)).collect()
    }

    /// The functions `local` names in `file` through its file imports.
    fn imported(&self, file: &FileKey, local: &str, folded: bool) -> Vec<Function> {
        let Some(imports) = self.imports.get(file) else { return Vec::new() };
        let matches = |written: &str| if folded { crate::js::to_lower_case(written) == crate::js::to_lower_case(local) } else { written == local };
        let found = imports.iter().filter(|(written, _, _)| matches(written));
        found.flat_map(|(_, name, path)| self.functions_named(&Some(path.clone()), name)).collect()
    }

    /// What a name written in `file` can call: its own function of that
    /// name, or the one an import of it binds.
    fn resolve(&self, file: &FileKey, name: &str) -> Vec<Function> {
        let mut found = self.functions_named(file, name);
        found.extend(self.imported(file, name, false));
        found
    }

    /// The function the run runs, picked as the run picks it: by its name
    /// in the root, then case folded, then through the root's imports; with
    /// none named, the root's only function.
    fn entry(&self, wanted: Option<&str>) -> Option<Function> {
        let movements: Vec<(usize, &str)> = self.statements(&None).iter().enumerate().filter_map(|(index, s)| if let Statement::Movement(m) = s { Some((index, m.name.as_str())) } else { None }).collect();
        let only = |found: Vec<Function>| (found.len() == 1).then(|| found.into_iter().next()).flatten();
        match wanted.filter(|w| !w.is_empty()) {
            Some(wanted) => {
                let folded = crate::js::to_lower_case(wanted);
                movements
                    .iter()
                    .find(|(_, name)| *name == wanted)
                    .or_else(|| movements.iter().find(|(_, name)| crate::js::to_lower_case(name) == folded))
                    .map(|(index, _)| (None, *index))
                    .or_else(|| only(self.imported(&None, wanted, false)))
                    .or_else(|| only(self.imported(&None, wanted, true)))
            }
            None if movements.len() == 1 => Some((None, movements[0].0)),
            None => None,
        }
    }
}

/// Every file import in a file's tree, nested ones included: the local
/// name, the name in the library, and the library's path.
fn file_imports(node: &Json, out: &mut Vec<FileImport>) {
    match node {
        Json::Object(object) => {
            if object.get("kind").and_then(Json::as_str) == Some("import") {
                let path = object.get("source").filter(|s| s.get("kind").and_then(Json::as_str) == Some("file")).and_then(|s| s.get("path")).and_then(Json::as_str);
                for imported in object.get("names").and_then(Json::as_array).into_iter().flatten() {
                    let (Some(path), Some(name)) = (path, imported.get("name").and_then(Json::as_str)) else { continue };
                    let local = imported.get("alias").and_then(Json::as_str).unwrap_or(name);
                    out.push((local.to_string(), name.to_string(), path.to_string()));
                }
                return;
            }
            object.values().for_each(|child| file_imports(child, out));
        }
        Json::Array(list) => list.iter().for_each(|child| file_imports(child, out)),
        _ => {}
    }
}

/// One body the run's position passes through, entered once, and the
/// statement in it the run is in.
struct Level<'p> {
    file: FileKey,
    /// The body's place in its file's tree.
    body: String,
    statements: &'p [Statement],
    index: usize,
    /// The name the statement calls the function in progress by, when it
    /// holds a call into one.
    call: Option<String>,
    /// When the statement is an `if` and the next level is the body of the
    /// arm the run took, that body's place: the `if` runs once, so its
    /// conditions and its other arms are behind the run as the statements
    /// before it are.
    taken: Option<String>,
}

/// Where the descent found the run to be.
struct Position<'p> {
    levels: Vec<Level<'p>>,
    /// Every function a level is in, once per level.
    holding: Vec<Function>,
    /// The callees of the calls in progress inside a body entered again,
    /// which the descent did not follow.
    deeper_callees: Vec<String>,
}

/// What a call frame's callee is.
enum Callee {
    Function(Function),
    /// A closure the state holds, or one bound at a file's top level: its
    /// body can still run whole, so the descent stops at it.
    Closure,
}

fn descend<'p>(text: &Text<'p>, entry: Function, state: &Js) -> Option<Position<'p>> {
    let address = parse_address(text_of(state, "address")?)?;
    let frames = items(at(state, "frames"));
    let mut next_frame = 0;
    let mut holding = vec![entry.clone()];
    let mut file = entry.0.clone();
    let mut body = format!("/statements/{}/body", entry.1);
    let mut statements = body_of(text, &entry)?;
    let mut levels = Vec::new();
    let mut step = 0;
    loop {
        let (kind, index) = *address.get(step)?;
        let statement = statements.get(index).filter(|_| kind == 's')?;
        let level = |call: Option<String>| Level { file: file.clone(), body: body.clone(), statements, index, call, taken: None };
        let Some(&(descent, child)) = address.get(step + 1) else {
            levels.push(level(None));
            break;
        };
        match descent {
            'c' => {
                let frame = frames.get(next_frame)?;
                next_frame += 1;
                match text_of(frame, "kind")? {
                    "call" if id_of(at(frame, "index")) == Some(child as u64) => {
                        let callee = text_of(frame, "callee")?.to_string();
                        match callee_of(text, &file, &callee, frame)? {
                            Callee::Function(function) => {
                                levels.push(level(Some(callee)));
                                statements = body_of(text, &function)?;
                                body = format!("/statements/{}/body", function.1);
                                file = function.0.clone();
                                holding.push(function);
                                step += 2;
                            }
                            Callee::Closure => {
                                levels.push(level(None));
                                break;
                            }
                        }
                    }
                    "member" => {
                        levels.push(level(None));
                        break;
                    }
                    _ => return None,
                }
            }
            'b' => match statement {
                Statement::If(written) => {
                    let (arm, path) = match written.arms.get(child) {
                        Some(arm) => (arm.body.as_slice(), format!("{body}/{index}/arms/{child}/body")),
                        None => (written.else_arm.as_ref()?.body.as_slice(), format!("{body}/{index}/elseArm/body")),
                    };
                    levels.push(Level { taken: Some(path.clone()), ..level(None) });
                    (statements, body) = (arm, path);
                    step += 2;
                }
                _ if crate::resume::combinator_of(statement, "").is_some() => {
                    levels.push(level(None));
                    break;
                }
                // A write's refusal handler, its one branch: entered once,
                // as an `if` arm is. Any other branch of a write is none.
                _ if child == 0
                    && let Some((handler, path)) = crate::resume::refusal_handler_of(statement, &format!("{body}/{index}")) =>
                {
                    levels.push(level(None));
                    (statements, body) = (handler.body.as_slice(), path);
                    step += 2;
                }
                _ => return None,
            },
            'i' => {
                levels.push(level(None));
                break;
            }
            _ => return None,
        }
    }
    let mut deeper_callees = Vec::new();
    for frame in &frames[next_frame.min(frames.len())..] {
        match text_of(frame, "kind")? {
            "call" => deeper_callees.extend(text_of(frame, "callee").map(String::from)),
            "member" | "arm" => {}
            _ => return None,
        }
    }
    Some(Position { levels, holding, deeper_callees })
}

/// Whether a statement executes once, in order, so that one the run is
/// past has run and will not run again. A declaration does not: entering a
/// body (a resume does it again) hoists a `node` for the whole body, and a
/// function or type names something code reads whenever it is reached.
fn runs_once(statement: &Statement) -> bool {
    match statement {
        Statement::Import(_) | Statement::Shape(_) | Statement::Type(_) | Statement::Movement(_) | Statement::Listen(_) => false,
        Statement::Assign(_)
        | Statement::Write(_)
        | Statement::Match(_)
        | Statement::Call(_)
        | Statement::Fire(_)
        | Statement::Block(_)
        | Statement::Link(_)
        | Statement::Unlink(_)
        | Statement::Delete(_)
        | Statement::Refresh(_)
        | Statement::If(_)
        | Statement::Await(_)
        | Statement::Combinator(_)
        | Statement::Collection(_)
        | Statement::Return(_)
        | Statement::Error(_) => true,
    }
}

fn body_of<'p>(text: &Text<'p>, function: &Function) -> Option<&'p [Statement]> {
    match text.statements(&function.0).get(function.1)? {
        Statement::Movement(declared) => Some(declared.body.as_slice()),
        _ => None,
    }
}

/// A call frame's callee, as the calling scope resolves it: a function or
/// closure its scopes hold by that name, else a function the calling file
/// declares or imports by it.
fn callee_of(text: &Text<'_>, file: &FileKey, callee: &str, frame: &Js) -> Option<Callee> {
    let chain = items(at(frame, "scopeChain"));
    let held = chain.iter().rev().find_map(|scope| pairs(at(scope, "bindings")).iter().find(|(name, _)| name == callee).map(|(_, binding)| binding.clone()));
    if let Some(binding) = held {
        return match text_of(&binding, "kind")? {
            "movement" => function_of(text, &binding).map(Callee::Function),
            "closure" | "fileClosure" => Some(Callee::Closure),
            _ => None,
        };
    }
    let found = text.resolve(file, callee);
    (found.len() == 1).then(|| found.into_iter().next().map(Callee::Function)).flatten()
}

/// The function a `movement` descriptor names: by its name, in its library
/// or the root.
fn function_of(text: &Text<'_>, descriptor: &Js) -> Option<Function> {
    let file = text_of(descriptor, "file").map(String::from);
    let found = text.functions_named(&file, text_of(descriptor, "name")?);
    (found.len() == 1).then(|| found.into_iter().next()).flatten()
}

fn text_of<'v>(value: &'v Js, key: &str) -> Option<&'v str> {
    text(at(value, key))
}

/// Code the state holds, which can still run whole.
#[derive(Default)]
struct Held {
    functions: Vec<Function>,
    /// Closures, run-time arms and kept walks, by their place.
    code: Vec<Region>,
}

/// Every piece of code the state names, wherever it is held: a closure (in
/// any scope, inside a value, in another closure's capture), a function held
/// as a value, a run-time arm. `None` for one that does not resolve.
fn held_code(text: &Text<'_>, value: &Js, held: &mut Held) -> Option<()> {
    match value {
        Js::Object(object) => {
            let place = |key: &str| text_of(value, key);
            match place("kind") {
                Some("closure") => held_place(text, place("closure")?, held)?,
                Some("arm") => held_place(text, place("body")?, held)?,
                Some("lazyWalk") => {
                    held_place(text, place("head")?, held)?;
                    if at(value, "mapping").is_some() {
                        held_place(text, place("mapping")?, held)?;
                    }
                }
                Some("movement") => held.functions.push(function_of(text, value)?),
                // A node declared in a body: its fields shape writes after a resume.
                Some("localShape") => held_place(text, place("declaration")?, held)?,
                _ => {}
            }
            object.entries().iter().try_for_each(|(name, child)| match (name.as_str(), child) {
                ("scopeChain", Js::Array(chain)) => chain.items().iter().enumerate().try_for_each(|(depth, scope)| if depth == 0 { file_scope_code(text, scope, held) } else { held_code(text, scope, held) }),
                _ => held_code(text, child, held),
            })
        }
        Js::Array(list) => list.items().iter().try_for_each(|child| held_code(text, child, held)),
        _ => Some(()),
    }
}

/// The scope a chain starts from, which binds each function its file
/// declares by that name: code calls such a function only by naming it, so
/// the binding holds nothing. Anywhere else a function bound by its own name
/// is held.
fn file_scope_code(text: &Text<'_>, scope: &Js, held: &mut Held) -> Option<()> {
    let Js::Object(object) = scope else { return held_code(text, scope, held) };
    let declares = |name: &str, child: &Js| text_of(child, "kind") == Some("movement") && text_of(child, "name") == Some(name);
    object.entries().iter().try_for_each(|(key, child)| match (key.as_str(), child) {
        ("bindings", Js::Object(bindings)) => bindings.entries().iter().filter(|(name, binding)| !declares(name, binding)).try_for_each(|(_, binding)| held_code(text, binding, held)),
        _ => held_code(text, child, held),
    })
}

/// A code place (`/statements/2/body/0/value/closure`, `@lib~1x/…`): a
/// movement read as a value is its function, anything else a region.
fn held_place(text: &Text<'_>, place: &str, held: &mut Held) -> Option<()> {
    let (declaring, path) = crate::program::file_of_path(place);
    let file = match declaring {
        crate::program::DeclaringFile::Root => None,
        crate::program::DeclaringFile::Library(path) => Some(path),
    };
    let node = text.node(&file, path)?;
    let declaration = path.strip_prefix("/statements/").and_then(|index| index.parse::<usize>().ok());
    match declaration {
        Some(index) if node.get("kind").and_then(Json::as_str) == Some("movement") => held.functions.push((file, index)),
        _ => {
            start_of(&node)?;
            held.code.push((file, path.to_string()));
        }
    }
    Some(())
}

/// Where a node of the tree starts, as its span has it.
fn start_of(node: &Json) -> Option<(u32, u32)> {
    span_point(node, "start")
}

fn span_point(node: &Json, which: &str) -> Option<(u32, u32)> {
    let point = node.get("span")?.get(which)?;
    let number = |key: &str| u32::try_from(point.get(key)?.as_u64()?).ok();
    Some((number("line")?, number("col")?))
}

/// What a walk over code that can still run finds.
#[derive(Default)]
struct Found {
    /// Each word, and whether it is written inside a closure.
    words: Vec<(String, bool)>,
    fires: Vec<Place>,
}

/// Walks `node` (at `path` in `file`), every word it writes into `found`,
/// leaving out the regions in `skip`, the import statements (which bind a
/// name and run nothing), a `fire`'s target and the function a `listen`
/// fires.
fn walk(node: &Json, path: &str, file: &FileKey, closure: bool, skip: &BTreeSet<String>, found: &mut Found) {
    if skip.contains(path) {
        return;
    }
    match node {
        Json::String(written) => words(written, closure, found),
        Json::Array(list) => {
            for (index, child) in list.iter().enumerate() {
                walk(child, &format!("{path}/{index}"), file, closure, skip, found);
            }
        }
        Json::Object(object) => {
            let kind = object.get("kind").and_then(Json::as_str);
            if kind == Some("import") {
                return;
            }
            // An expression slot: its text, as written.
            if let (Some(Json::String(raw)), Some(_)) = (object.get("raw"), object.get("span")) {
                return words(raw, closure || raw.contains("=>"), found);
            }
            if kind == Some("fire") {
                if let Some(at) = start_of(node) {
                    found.fires.push(Place { file: file.clone(), at });
                }
                if let Some(args) = object.get("call").and_then(|call| call.get("args")) {
                    walk(args, &format!("{path}/call/args"), file, closure, skip, found);
                }
                return;
            }
            let closure = closure || (object.contains_key("params") && object.contains_key("body"));
            // A call written with positional arguments keeps its whole text
            // too, which says again what its callee and arguments say.
            let call = matches!(object.get("callee"), Some(Json::String(_))) && matches!(object.get("args"), Some(Json::Array(_)));
            for (key, child) in object {
                let repeated = key == "kind" || key == "span" || (call && key == "expression") || (kind == Some("listen") && key == "movement");
                if !repeated {
                    walk(child, &format!("{path}/{}", key.replace('~', "~0").replace('/', "~1")), file, closure || key == "closure", skip, found);
                }
            }
        }
        _ => {}
    }
}

/// Every word `written` may name something by: its pieces between
/// characters a plain name cannot hold, the whole string (the tree keeps a
/// backtick quoted name whole, as its declaration stores it), and each
/// backtick quoted span in raw text, read from every backtick as if it opened
/// one, so a backtick inside a string literal cannot hide the span after it.
/// A name written twice gives its word twice (the call in progress is told
/// apart from another call of its function by being the only one).
fn words(written: &str, closure: bool, found: &mut Found) {
    let pieces = written.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|word| word.chars().next().is_some_and(|c| !c.is_ascii_digit()));
    let mut words: Vec<String> = pieces.map(String::from).collect();
    if !written.is_empty() && words != [written] {
        words.push(written.to_string());
    }
    let units: Vec<u16> = written.encode_utf16().collect();
    for (at, _) in units.iter().enumerate().filter(|(_, unit)| **unit == u16::from(b'`')) {
        words.extend(movement_parser::scan::scan_backtick_name_within(&units, at, units.len()).map(|(name, _)| name));
    }
    found.words.extend(words.into_iter().map(|word| (word, closure)));
}

/// `path` is `region`, or inside it.
fn within(path: &str, region: &str) -> bool {
    path == region || path.strip_prefix(region).is_some_and(|rest| rest.starts_with('/'))
}

fn analyse(text: &Text<'_>, parked: &Parked<'_>) -> Option<StillRuns> {
    let state = crate::env::decode(parked.state).ok()?;
    let entry = text.entry(parked.function)?;
    let position = descend(text, entry, &state)?;
    let mut held = Held::default();
    held_code(text, &state, &mut held)?;

    let mut names = BTreeSet::new();
    let mut fires = BTreeSet::new();
    // Words that make a function able to run, by the file they are written in.
    let mut naming: Vec<(FileKey, String)> = Vec::new();
    let mut take = |file: &FileKey, found: Found, exempt: Option<&str>, naming: &mut Vec<(FileKey, String)>| {
        let in_progress = exempt.and_then(|callee| {
            let hits: Vec<usize> = found.words.iter().enumerate().filter(|(_, (word, _))| word == callee).map(|(index, _)| index).collect();
            match hits.as_slice() {
                [only] if !found.words[*only].1 => Some(*only),
                _ => None,
            }
        });
        for (index, (word, _)) in found.words.into_iter().enumerate() {
            if Some(index) != in_progress {
                naming.push((file.clone(), word.clone()));
            }
            names.insert(word);
        }
        fires.extend(found.fires);
    };

    // A level's own walk reads the body the next level is in, so the one
    // around it leaves that body out.
    let mut skip: BTreeMap<FileKey, BTreeSet<String>> = BTreeMap::new();
    for level in position.levels.iter().skip(1) {
        skip.entry(level.file.clone()).or_default().insert(level.body.clone());
    }
    let no_skip = BTreeSet::new();
    let skip_of = |file: &FileKey| skip.get(file).unwrap_or(&no_skip);

    // File level statements run again on every resume; a function's
    // declaration is not itself execution.
    for (file, (program, parsed)) in &text.files {
        for (index, statement) in program.statements.iter().enumerate() {
            if !matches!(statement, Statement::Movement(_)) {
                let path = format!("/statements/{index}");
                let mut found = Found::default();
                walk(&parsed.tree["statements"][index], &path, file, false, skip_of(file), &mut found);
                take(file, found, None, &mut naming);
            }
        }
    }
    for level in &position.levels {
        for (index, statement) in level.statements.iter().enumerate() {
            if index < level.index && runs_once(statement) {
                continue;
            }
            if index == level.index
                && let Some(untaken) = untaken_arms(level, statement)
            {
                // Only the taken arm's body runs on, and the next level walks
                // it; of the untaken arms' statements, those that do not run
                // once are read as the statements before the `if` are.
                for (path, statements) in untaken {
                    for (at, _) in statements.iter().enumerate().filter(|(_, statement)| !runs_once(statement)) {
                        let path = format!("{path}/{at}");
                        let mut found = Found::default();
                        walk(&text.node(&level.file, &path)?, &path, &level.file, false, skip_of(&level.file), &mut found);
                        take(&level.file, found, None, &mut naming);
                    }
                }
                continue;
            }
            let path = format!("{}/{index}", level.body);
            let node = text.node(&level.file, &path)?;
            let mut found = Found::default();
            walk(&node, &path, &level.file, false, skip_of(&level.file), &mut found);
            let exempt = level.call.as_deref().filter(|_| index == level.index);
            take(&level.file, found, exempt, &mut naming);
        }
    }

    let mut able: BTreeSet<Function> = BTreeSet::new();
    let mut queue: Vec<Function> = Vec::new();
    let mark = |function: Function, able: &mut BTreeSet<Function>, queue: &mut Vec<Function>| {
        if able.insert(function.clone()) {
            queue.push(function);
        }
    };
    for function in &held.functions {
        mark(function.clone(), &mut able, &mut queue);
    }
    for (index, function) in position.holding.iter().enumerate() {
        if position.holding[..index].contains(function) {
            mark(function.clone(), &mut able, &mut queue);
        }
    }
    for callee in &position.deeper_callees {
        for file in text.files.keys() {
            naming.push((file.clone(), callee.clone()));
        }
    }
    for (file, path) in &held.code {
        let mut found = Found::default();
        walk(&text.node(file, path)?, path, file, true, &no_skip, &mut found);
        take(file, found, None, &mut naming);
    }
    loop {
        for (file, word) in naming.drain(..) {
            for function in text.resolve(&file, &word) {
                mark(function, &mut able, &mut queue);
            }
        }
        let Some((file, index)) = queue.pop() else { break };
        let path = format!("/statements/{index}");
        let mut found = Found::default();
        walk(&text.node(&file, &path)?, &path, &file, false, &no_skip, &mut found);
        take(&file, found, None, &mut naming);
    }

    // Code that can still run whole: a function able to run, and the code
    // the state holds.
    let whole: Vec<Region> = able.iter().map(|(file, index)| (file.clone(), format!("/statements/{index}"))).chain(held.code.iter().cloned()).collect();
    let runs_whole = |file: &FileKey, path: &str| whole.iter().any(|(in_file, region)| in_file == file && within(path, region));

    let mut past: Vec<Region> = Vec::new();
    for level in &position.levels {
        let before = level.statements[..level.index].iter().enumerate().map(|(index, statement)| (format!("{}/{index}", level.body), statement));
        let untaken = level.statements.get(level.index).and_then(|statement| untaken_arms(level, statement)).into_iter().flatten();
        let untaken = untaken.flat_map(|(path, statements)| statements.iter().enumerate().map(move |(at, statement)| (format!("{path}/{at}"), statement)));
        for (path, statement) in before.chain(untaken) {
            if runs_once(statement) && !runs_whole(&level.file, &path) {
                past.push((level.file.clone(), path));
            }
        }
    }
    for (file, (program, _)) in &text.files {
        for (index, statement) in program.statements.iter().enumerate() {
            let function = (file.clone(), index);
            if matches!(statement, Statement::Movement(_)) && !able.contains(&function) && !position.holding.contains(&function) {
                past.push((file.clone(), format!("/statements/{index}")));
            }
        }
    }
    let place = |(file, path): &Region| -> Option<Place> { Some(Place { file: file.clone(), at: start_of(&text.node(file, path)?)? }) };
    let live_closures = held.code.iter().filter(|(file, path)| past.iter().any(|(in_file, region)| in_file == file && path != region && within(path, region)));
    let live_closures: BTreeSet<Place> = live_closures.map(place).collect::<Option<_>>()?;
    // Two regions that start at one place (a listen's block has its
    // listen's span) end at the later of their ends.
    let mut past_ends: BTreeMap<Place, (u32, u32)> = BTreeMap::new();
    for region in &past {
        let end = span_point(&text.node(&region.0, &region.1)?, "end")?;
        let kept = past_ends.entry(place(region)?).or_insert(end);
        *kept = (*kept).max(end);
    }
    let past: BTreeSet<Place> = past.iter().map(place).collect::<Option<_>>()?;
    Some(StillRuns { past: past.into_iter().collect(), past_ends, live_closures: live_closures.into_iter().collect(), names, fires: fires.into_iter().collect() })
}

/// The arms of the `if` a level is in, other than the one the run took
/// (the next level's body), each by its body's place and its statements;
/// `None` unless the level was entered through exactly one of its arms.
fn untaken_arms<'p>(level: &Level<'p>, statement: &'p Statement) -> Option<Vec<(String, &'p [Statement])>> {
    let (Statement::If(written), Some(taken)) = (statement, level.taken.as_deref()) else { return None };
    let at = format!("{}/{}", level.body, level.index);
    let arms = written.arms.iter().enumerate().map(|(index, arm)| (format!("{at}/arms/{index}/body"), arm.body.as_slice()));
    let otherwise = written.else_arm.iter().map(|arm| (format!("{at}/elseArm/body"), arm.body.as_slice()));
    let (taken, untaken): (Vec<_>, Vec<_>) = arms.chain(otherwise).partition(|(path, _)| path == taken);
    (taken.len() == 1).then_some(untaken)
}

/// Everything can still run: every name and every `fire` the text writes.
fn everything(text: &Text<'_>) -> StillRuns {
    let mut found = Found::default();
    for (file, (_, parsed)) in &text.files {
        walk(&parsed.tree, "", file, false, &BTreeSet::new(), &mut found);
    }
    StillRuns { past: Vec::new(), past_ends: BTreeMap::new(), live_closures: Vec::new(), names: found.words.into_iter().map(|(word, _)| word).collect(), fires: found.fires.into_iter().collect::<BTreeSet<_>>().into_iter().collect() }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    use serde_json::json;

    use super::*;
    use crate::embed::{
        AdapterCall, AdapterInstance, AdapterReply, AdapterRequest, Adapters, BranchExport, Catalog, Data, Event, HostFuture, Hosts, Outcome, RunInput, Store, TimerPark,
        ready,
    };

    const CATALOG: &str = r#"{"adapters":{"email":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"message":{"properties":{"subject":"text"},"edges":{}}},"collections":{"message":{"target":"message","readable":false,"listenable":true,"delivery":"connection"}}}}}},"credentials":{},"plugins":{}}"#;

    const HEAD: &str = "import { email } from adapters\ninbox = connect email\n";
    const LISTEN: &str = "listen to inbox-[:message]-> fire m\n";

    struct Inbox;

    impl Adapters for Inbox {
        fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
            ready(Ok(AdapterInstance { id: "i1".into(), methods: Vec::new() }))
        }
        fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
            ready(Ok(match call.method.as_str() {
                "getFieldValue" => AdapterReply::ok(Data::text("Hi")),
                _ => AdapterReply::nothing(),
            }))
        }
    }

    /// Timer parks, kept; a join's bookkeeping, answered.
    #[derive(Default)]
    struct Keep {
        timers: Vec<TimerPark>,
        sources: Vec<String>,
    }

    impl Store for Keep {
        fn keeps_parks(&self) -> bool {
            true
        }
        fn commit_timer_park(&mut self, park: TimerPark) -> HostFuture<()> {
            self.timers.push(park);
            ready(Ok(()))
        }
        fn record_join(&mut self, _frame: &str, _parked_children: i64) -> HostFuture<()> {
            ready(Ok(()))
        }
        fn persist_branch_export(&mut self, _frame: &str, _export: BranchExport) -> HostFuture<()> {
            ready(Ok(()))
        }
        fn collect_branch_exports(&mut self, _frame: &str) -> HostFuture<Vec<BranchExport>> {
            ready(Ok(Vec::new()))
        }
        fn save_source(&mut self, source: &str) -> HostFuture<String> {
            self.sources.push(source.to_string());
            ready(Ok((self.sources.len() - 1).to_string()))
        }
        fn load_source(&mut self, hash: &str) -> HostFuture<Option<String>> {
            ready(Ok(hash.parse::<usize>().ok().and_then(|index| self.sources.get(index).cloned())))
        }
    }

    /// Hosts that answer from memory finish a run on its first poll.
    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        match future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(out) => out,
            Poll::Pending => panic!("the run waited on something no host here brings"),
        }
    }

    /// A program run until it parks on its first timer: the root, its
    /// libraries parsed, and the state of that park.
    struct Run {
        root: Program,
        libraries: Libraries,
        state: Json,
        address: String,
    }

    impl Run {
        fn still_runs(&self) -> StillRuns {
            still_runs(&self.root, &self.libraries, &Parked { function: Some("m"), state: &self.state })
        }
    }

    fn parked(source: &str, libraries: &[(&str, &str)]) -> Run {
        parked_at(source, libraries, None)
    }

    /// The park at `address`, where a run parks more than one leaf.
    fn parked_at(source: &str, libraries: &[(&str, &str)], address: Option<&str>) -> Run {
        let files: serde_json::Map<String, Json> = libraries.iter().map(|(path, text)| (path.to_string(), json!({ "source": text }))).collect();
        let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
        catalog["files"] = Json::Object(files);
        let catalog = Catalog::from_json(&catalog.to_string()).unwrap();
        let problems: Vec<_> = crate::embed::check(source, &catalog, movement_parser::version::LANGUAGE_VERSION)
            .into_iter()
            .filter(|p| p.severity == crate::embed::Severity::Error)
            .collect();
        assert!(problems.is_empty(), "{problems:?}");
        let event = Event::new("email", Data::map([("subject", Data::text("Hi"))]));
        let input = RunInput::new(source, event, "2026-03-12T12:00:00.000Z").function("m").catalog(catalog);
        let mut keep = Keep::default();
        let outcome = block_on(crate::embed::run(&mut Hosts::new().adapters(&mut Inbox).store(&mut keep), &input)).unwrap();
        assert!(matches!(outcome, Outcome::Parked(_)), "{outcome:?}");
        let park = keep.timers.into_iter().find(|park| address.is_none_or(|address| park.address == address)).expect("a timer park");
        Run {
            root: crate::program::parse(source).unwrap().program,
            libraries: libraries.iter().map(|(path, text)| (path.to_string(), crate::program::parse(text).unwrap().program)).collect(),
            state: park.state.0,
            address: park.address,
        }
    }

    /// The program parsed, with a state written by hand: for shapes a real
    /// park here cannot produce.
    fn written(source: &str, state: Json) -> Run {
        Run { root: crate::program::parse(source).unwrap().program, libraries: Libraries::new(), state: wire(state), address: String::new() }
    }

    /// A plain value as the wire writes it.
    fn wire(value: Json) -> Json {
        match value {
            Json::Array(items) => json!(["l", items.into_iter().map(wire).collect::<Vec<_>>()]),
            Json::Object(map) => json!(["o", map.into_iter().map(|(k, v)| json!([k, wire(v)])).collect::<Vec<_>>()]),
            scalar => scalar,
        }
    }

    fn root(line: u32, col: u32) -> Place {
        Place { file: None, at: (line, col) }
    }

    fn in_library(path: &str, line: u32, col: u32) -> Place {
        Place { file: Some(path.into()), at: (line, col) }
    }

    fn program(body: &str) -> String {
        format!("{HEAD}{body}{LISTEN}")
    }

    // Line 3 is the first line after the two of `HEAD`.

    #[test]
    fn statements_before_the_wait_are_past() {
        let run = parked(&program("function m(msg: <inbox-[:message]->>) {\n  a = 1\n  b = 2\n  await sleep(1h)\n  c = a + b\n}\n"), &[]);
        assert_eq!(run.address, "s2");
        assert_eq!(run.still_runs().past, vec![root(4, 3), root(5, 3)]);
    }

    #[test]
    fn the_waiting_statement_and_later_ones_are_not() {
        let still = parked(&program("function m(msg: <inbox-[:message]->>) {\n  a = 1\n  await sleep(1h)\n  c = a\n}\n"), &[]).still_runs();
        assert!(!still.past.contains(&root(5, 3)) && !still.past.contains(&root(6, 3)), "{:?}", still.past);
        assert!(still.names.contains("a") && still.names.contains("c"), "{:?}", still.names);
    }

    #[test]
    fn a_helper_called_only_before_the_wait_is_past() {
        let run = parked(&program("function helper(x: <number>) {\n  return x\n}\nfunction m(msg: <inbox-[:message]->>) {\n  a = helper(1)\n  await sleep(1h)\n  c = a\n}\n"), &[]);
        assert_eq!(run.still_runs().past, vec![root(3, 1), root(7, 3)]);
    }

    #[test]
    fn a_helper_called_after_the_wait_is_not() {
        let run = parked(&program("function helper(x: <number>) {\n  return x\n}\nfunction m(msg: <inbox-[:message]->>) {\n  a = 1\n  await sleep(1h)\n  c = helper(a)\n}\n"), &[]);
        assert_eq!(run.still_runs().past, vec![root(7, 3)]);
    }

    const WAITS: &str = "function waits(x: <number>) {\n  y = x\n  await sleep(1h)\n  return y\n}\n";

    #[test]
    fn a_wait_inside_a_called_function_makes_the_callers_earlier_statements_past() {
        let run = parked(&program(&format!("{WAITS}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  b = waits(a)\n  c = b\n}}\n")), &[]);
        assert_eq!(run.address, "s1.c0.s1");
        let past = run.still_runs().past;
        assert!(past.contains(&root(9, 3)), "{past:?}");
        assert!(!past.contains(&root(10, 3)) && !past.contains(&root(3, 1)), "{past:?}");
    }

    #[test]
    fn the_call_in_progress_does_not_keep_its_function_alive() {
        let run = parked(&program(&format!("{WAITS}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  b = waits(a)\n  c = b\n}}\n")), &[]);
        assert_eq!(run.still_runs().past, vec![root(4, 3), root(9, 3)]);
    }

    #[test]
    fn a_function_called_twice_in_one_statement_stays_alive() {
        // The checker refuses a call that may wait inside an expression, so
        // the state is a real park's, read against the text naming it twice.
        let mut run = parked(&program(&format!("{WAITS}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  b = waits(a)\n  c = b\n}}\n")), &[]);
        run.root = crate::program::parse(&program(&format!("{WAITS}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  b = waits(a) + waits(2)\n  c = b\n}}\n"))).unwrap().program;
        assert_eq!(run.still_runs().past, vec![root(9, 3)]);
    }

    #[test]
    fn a_recursive_function_is_never_past() {
        let source = program("function down(n: <number>): <number> {\n  k = n\n  if (n > 0) {\n    return down(n - 1)\n  }\n  await sleep(1h)\n  return k\n}\nfunction m(msg: <inbox-[:message]->>) {\n  a = 1\n  r = down(1)\n}\n");
        let run = parked(&source, &[]);
        assert_eq!(run.address, "s1.c0.s1.b0.s0.c0.s2");
        assert_eq!(run.still_runs().past, vec![root(12, 3)]);
    }

    #[test]
    fn a_walk_block_is_never_past_but_the_statements_before_the_walk_are() {
        let source = program("function m(msg: <inbox-[:message]->>) {\n  a = 1\n  inbox-[n:message]-> {\n    b = n\n    await sleep(1h)\n  }\n}\n");
        let state = json!({ "version": 4, "address": "s1.i0.s1", "bindingName": null, "scopeChain": [{ "bindings": {} }, { "bindings": {} }, { "bindings": {} }] });
        let still = written(&source, state).still_runs();
        assert_eq!(still.past, vec![root(4, 3)]);
    }

    #[test]
    fn a_collection_member_body_is_never_past() {
        let run = parked(&program("function m(msg: <inbox-[:message]->>) {\n  a = 1\n  r = map([1, 2], (x) => {\n    y = x\n    await sleep(1h)\n    return y\n  })\n}\n"), &[]);
        assert!(run.address.starts_with("s1.c0.i"), "{}", run.address);
        assert_eq!(run.still_runs().past, vec![root(4, 3)]);
    }

    #[test]
    fn a_race_arm_is_never_past_but_the_statements_before_the_race_are() {
        let run = parked_at(&program("function m(msg: <inbox-[:message]->>) {\n  a = 1\n  r = race(() => {\n    y = 1\n    await sleep(1h)\n  }, () => {\n    await sleep(2h)\n  })\n}\n"), &[], Some("s1.b0.s1"));
        assert_eq!(run.address, "s1.b0.s1");
        assert_eq!(run.still_runs().past, vec![root(4, 3)]);
    }

    #[test]
    fn a_held_closure_is_live_inside_a_past_statement() {
        let run = parked(&program("function m(msg: <inbox-[:message]->>) {\n  f = (x: <number>) => {\n    return x\n  }\n  await sleep(1h)\n  b = f(1)\n}\n"), &[]);
        let still = run.still_runs();
        assert_eq!(still.past, vec![root(4, 3)]);
        assert_eq!(still.live_closures, vec![root(4, 7)]);
    }

    #[test]
    fn a_fire_target_is_not_kept_alive_by_the_fire() {
        let run = parked(&program("function other(msg: <inbox-[:message]->>) {\n  z = 1\n}\nfunction m(msg: <inbox-[:message]->>) {\n  await sleep(1h)\n  fire other(msg)\n}\n"), &[]);
        let still = run.still_runs();
        assert_eq!(still.past, vec![root(3, 1)]);
        assert!(still.names.contains("msg") && !still.names.contains("other"), "{:?}", still.names);
    }

    #[test]
    fn the_function_a_listen_fires_is_not_kept_alive_by_the_listen() {
        let source = format!("{HEAD}function n(msg: <inbox-[:message]->>) {{\n  z = 1\n}}\nfunction m(msg: <inbox-[:message]->>) {{\n  await sleep(1h)\n}}\nlisten to inbox-[:message]-> fire n\n{LISTEN}");
        assert_eq!(parked(&source, &[]).still_runs().past, vec![root(3, 1)]);
    }

    const TOOLS: &str = "export function helper(x: <number>) {\n  return x\n}\n";

    #[test]
    fn a_library_function_passed_through_is_past() {
        let source = format!("{HEAD}import {{ helper }} from \"lib/tools\"\nfunction m(msg: <inbox-[:message]->>) {{\n  a = helper(1)\n  await sleep(1h)\n  c = a\n}}\n{LISTEN}");
        let past = parked(&source, &[("lib/tools", TOOLS)]).still_runs().past;
        assert_eq!(past, vec![root(5, 3), in_library("lib/tools", 1, 1)]);
    }

    #[test]
    fn a_library_function_named_later_is_not() {
        let source = format!("{HEAD}import {{ helper }} from \"lib/tools\"\nfunction m(msg: <inbox-[:message]->>) {{\n  a = 1\n  await sleep(1h)\n  c = helper(a)\n}}\n{LISTEN}");
        let past = parked(&source, &[("lib/tools", TOOLS)]).still_runs().past;
        assert_eq!(past, vec![root(5, 3)]);
    }

    /// Every name the wake resolves is looked up among its file's imports,
    /// collected once for the file: names a local function binds and a name
    /// the import binds are each found as before, and a function code ahead
    /// still reaches (here through `f3`, down to the import) is never past.
    #[test]
    fn many_names_and_one_import_resolve_as_written() {
        let locals: String = (0..12).map(|i| format!("function f{i}(x: <number>) {{\n  return {}\n}}\n", if i == 0 { "helper(x)".to_string() } else { format!("f{}(x)", i - 1) })).collect();
        let source = format!("{HEAD}import {{ helper }} from \"lib/tools\"\n{locals}function m(msg: <inbox-[:message]->>) {{\n  a = f11(1)\n  b = helper(a)\n  await sleep(1h)\n  c = f3(b)\n}}\n{LISTEN}");
        let mut past = parked(&source, &[("lib/tools", TOOLS)]).still_runs().past;
        past.sort();
        let mut expected: Vec<_> = (4..12).map(|i| root(4 + 3 * i, 1)).chain([root(41, 3), root(42, 3)]).collect();
        expected.sort();
        assert_eq!(past, expected);
    }

    #[test]
    fn an_if_arm_before_the_wait_is_past() {
        let source = program("function helper(x: <number>) {\n  return x\n}\nfunction m(msg: <inbox-[:message]->>) {\n  a = 1\n  if (a > 0) {\n    b = helper(a)\n  }\n  await sleep(1h)\n}\n");
        let past = parked(&source, &[]).still_runs().past;
        assert_eq!(past, vec![root(3, 1), root(7, 3), root(8, 3)]);
    }

    #[test]
    fn fires_lists_only_fires_that_can_still_run() {
        // The typed hosts here serve no `runs.fire`, so the state is a real
        // park's, read against the text with a fire before the wait too.
        let text = |first: &str| program(&format!("function other(msg: <inbox-[:message]->>) {{\n  z = 1\n}}\nfunction m(msg: <inbox-[:message]->>) {{\n  {first}\n  await sleep(1h)\n  fire other(msg)\n}}\n"));
        let mut run = parked(&text("a = 1"), &[]);
        run.root = crate::program::parse(&text("fire other(msg)")).unwrap().program;
        let still = run.still_runs();
        assert_eq!(still.fires, vec![root(9, 3)]);
        assert!(still.past.contains(&root(7, 3)), "{:?}", still.past);
    }

    #[test]
    fn a_wait_inside_a_called_closure_leaves_the_closure_whole() {
        let run = parked(&program("function m(msg: <inbox-[:message]->>) {\n  f = (x: <number>) => {\n    y = x\n    await sleep(1h)\n    return y\n  }\n  b = f(1)\n}\n"), &[]);
        assert_eq!(run.address, "s1.c0.s1");
        let still = run.still_runs();
        assert_eq!(still.past, vec![root(4, 3)]);
        assert_eq!(still.live_closures, vec![root(4, 7)]);
    }

    #[test]
    fn a_state_it_cannot_follow_leaves_everything_able_to_run() {
        let source = program("function helper(x: <number>) {\n  return x\n}\nfunction m(msg: <inbox-[:message]->>) {\n  a = helper(1)\n  b = 2\n}\n");
        let state = json!({ "version": 4, "address": "s1.c0.s0", "bindingName": null, "scopeChain": [], "frames": [{ "kind": "unknown", "index": 0 }] });
        let still = written(&source, state).still_runs();
        assert_eq!(still.past, vec![]);
        assert!(still.names.contains("helper") && still.names.contains("b"), "{:?}", still.names);
    }

    /// `m` writes `msg` and handles a refusal: a first statement in the
    /// handler (line 5), then the one the run parks in.
    const HANDLER: &str = "function m(msg: <inbox-[:message]->>) {\n  a = 1\n  write msg { subject: \"x\" } else (why) {\n    k = why.Kind\n    await sleep(1h)\n  }\n  b = 2\n}\n";

    #[test]
    fn a_wait_inside_a_refusal_handler_makes_the_handlers_earlier_statements_past() {
        let state = json!({ "version": 4, "address": "s1.b0.s1", "bindingName": null, "scopeChain": [] });
        let still = written(&program(HANDLER), state).still_runs();
        assert_eq!(still.past, vec![root(4, 3), root(6, 5)]);
        assert!(still.names.contains("b"), "{:?}", still.names);
    }

    #[test]
    fn a_write_has_no_branch_but_its_handler() {
        for (source, address) in [(program(HANDLER), "s1.b1.s0"), (program(&HANDLER.replace(" else (why) {\n    k = why.Kind\n    await sleep(1h)\n  }", "")), "s1.b0.s1")] {
            let state = json!({ "version": 4, "address": address, "bindingName": null, "scopeChain": [] });
            assert_eq!(written(&source, state).still_runs().past, vec![], "{address}: {source}");
        }
    }

    #[test]
    fn a_node_declared_in_a_body_before_the_wait_is_not_past() {
        // Entering the body (and every resume) hoists the declaration, and
        // the field shape it names writes after the resume.
        let run = parked(&program("function m(msg: <inbox-[:message]->>) {\n  node N {\n    body: <text>\n  }\n  a = 1\n  await sleep(1h)\n  w = write N { body: \"x\" }\n}\n"), &[]);
        let past = run.still_runs().past;
        assert_eq!(past, vec![root(7, 3)]);
    }

    #[test]
    fn a_function_declared_in_a_body_is_not_past() {
        // The engine refuses such a program today, so the state is written.
        let source = program("function m(msg: <inbox-[:message]->>) {\n  function inner(x: <number>) {\n    return x\n  }\n  a = 1\n  await sleep(1h)\n}\n");
        let state = json!({ "version": 4, "address": "s2", "bindingName": null, "scopeChain": [{ "bindings": {} }] });
        let past = written(&source, state).still_runs().past;
        assert_eq!(past, vec![root(7, 3)]);
    }

    #[test]
    fn a_closure_captured_by_a_held_closure_is_live() {
        let run = parked(&program("function m(msg: <inbox-[:message]->>) {\n  g = (x: <number>) => {\n    return x\n  }\n  f = (x: <number>) => {\n    return g(x)\n  }\n  await sleep(1h)\n  b = f(1)\n}\n"), &[]);
        let still = run.still_runs();
        assert_eq!(still.past, vec![root(4, 3), root(7, 3)]);
        assert_eq!(still.live_closures, vec![root(4, 7), root(7, 7)]);
    }

    #[test]
    fn a_function_imported_under_an_alias_is_never_past() {
        let source = format!("{HEAD}import {{ helper as h }} from \"lib/tools\"\nfunction m(msg: <inbox-[:message]->>) {{\n  a = h(1)\n  await sleep(1h)\n  c = a\n}}\n{LISTEN}");
        let past = parked(&source, &[("lib/tools", TOOLS)]).still_runs().past;
        assert_eq!(past, vec![root(5, 3)]);
    }

    #[test]
    fn a_run_that_starts_in_a_library_function_has_its_earlier_statements_past() {
        let source = format!("{HEAD}import {{ m }} from \"lib/m\"\n");
        let library = format!("{HEAD}export function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  await sleep(1h)\n  c = a\n}}\n");
        let past = parked(&source, &[("lib/m", &library)]).still_runs().past;
        assert_eq!(past, vec![in_library("lib/m", 4, 3)]);
    }

    #[test]
    fn a_wait_inside_an_if_inside_a_called_function_makes_the_earlier_statements_past() {
        let run = parked(&program("function waits(x: <number>) {\n  y = x\n  if (x > 0) {\n    z = 1\n    await sleep(1h)\n  }\n  return y\n}\nfunction m(msg: <inbox-[:message]->>) {\n  a = 1\n  b = waits(a)\n  c = b\n}\n"), &[]);
        assert_eq!(run.address, "s1.c0.s1.b0.s1");
        let past = run.still_runs().past;
        assert!(past.contains(&root(4, 3)) && past.contains(&root(6, 5)) && past.contains(&root(12, 3)), "{past:?}");
        assert!(!past.contains(&root(9, 3)) && !past.contains(&root(13, 3)), "{past:?}");
    }

    #[test]
    fn an_unknown_frame_after_the_descent_stops_means_everything_can_still_run() {
        let source = program("function m(msg: <inbox-[:message]->>) {\n  a = 1\n  inbox-[n:message]-> {\n    b = n\n    await sleep(1h)\n  }\n}\n");
        let state = json!({ "version": 4, "address": "s1.i0.s1", "bindingName": null, "scopeChain": [{ "bindings": {} }], "frames": [{ "kind": "unknown" }] });
        let still = written(&source, state).still_runs();
        assert_eq!(still.past, vec![]);
        assert!(still.names.contains("a") && still.names.contains("b"), "{:?}", still.names);
    }

    const LOG_LEAD: &str = "function `Log Lead`(x: <number>) {\n  return x\n}\n";

    #[test]
    fn a_backtick_named_function_called_after_the_wait_is_not_past() {
        let as_statement = parked(&program(&format!("{LOG_LEAD}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  await sleep(1h)\n  `Log Lead`(a)\n}}\n")), &[]);
        assert_eq!(as_statement.still_runs().past, vec![root(7, 3)]);
        let as_value = parked(&program(&format!("{LOG_LEAD}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  await sleep(1h)\n  c = `Log Lead`(a) + 1\n}}\n")), &[]);
        let still = as_value.still_runs();
        assert_eq!(still.past, vec![root(7, 3)]);
        assert!(still.names.contains("Log Lead"), "{:?}", still.names);
    }

    #[test]
    fn a_backtick_named_function_called_only_before_the_wait_is_past() {
        let run = parked(&program(&format!("{LOG_LEAD}function m(msg: <inbox-[:message]->>) {{\n  a = `Log Lead`(1)\n  await sleep(1h)\n  c = a\n}}\n")), &[]);
        assert_eq!(run.still_runs().past, vec![root(3, 1), root(7, 3)]);
    }

    #[test]
    fn a_backtick_name_with_an_escape_reads_as_the_declaration_stores_it() {
        let declared = "function `Log \\`Lead\\``(x: <number>) {\n  return x\n}\n";
        let run = parked(&program(&format!("{declared}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  await sleep(1h)\n  c = `Log \\`Lead\\``(a) + 1\n}}\n")), &[]);
        let still = run.still_runs();
        assert_eq!(still.past, vec![root(7, 3)]);
        assert!(still.names.contains("Log `Lead`"), "{:?}", still.names);
    }

    #[test]
    fn a_backtick_named_value_named_ahead_is_a_name() {
        let run = parked(&program("function m(msg: <inbox-[:message]->>) {\n  `my value` = 1\n  await sleep(1h)\n  c = `my value` + 1\n}\n"), &[]);
        assert!(run.still_runs().names.contains("my value"), "{:?}", run.still_runs().names);
    }

    #[test]
    fn fires_in_and_of_a_backtick_named_function_are_listed() {
        // As `fires_lists_only_fires_that_can_still_run`: a real park, read
        // against a text with the fires.
        let source = |after: &str| program(&format!("function other(msg: <inbox-[:message]->>) {{\n  z = 1\n}}\nfunction `Fire On`(msg: <inbox-[:message]->>) {{\n  fire other(msg)\n}}\nfunction m(msg: <inbox-[:message]->>) {{\n  a = 1\n  await sleep(1h)\n  {after}\n}}\n"));
        let mut run = parked(&source("c = a"), &[]);
        run.root = crate::program::parse(&source("c = `Fire On`(msg)")).unwrap().program;
        let still = run.still_runs();
        assert!(still.fires.contains(&root(7, 3)), "{:?}", still.fires);
        assert!(!still.past.contains(&root(6, 1)), "{:?}", still.past);
        run.root = crate::program::parse(&source("fire `Fire On`(msg)")).unwrap().program;
        assert!(run.still_runs().fires.contains(&root(12, 3)), "{:?}", run.still_runs().fires);
    }

    const OTHER: &str = "function other(msg: <inbox-[:message]->>) {\n  z = 1\n}\n";

    /// `if` (line 8) with the wait in its first arm; an `else if` (line 11)
    /// and an `else` (line 13), each holding a fire.
    const WAITS_IN_AN_ARM: &str = "  if (a > 0) {\n    await sleep(1h)\n    b = 1\n  } else if (a < -1) {\n    fire other(msg)\n  } else {\n    fire other(msg)\n  }\n";

    #[test]
    fn the_untaken_arms_of_the_if_the_run_waits_in_are_past() {
        let run = parked(&program(&format!("{OTHER}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n{WAITS_IN_AN_ARM}  c = a\n}}\n")), &[]);
        assert_eq!(run.address, "s1.b0.s0");
        let still = run.still_runs();
        assert_eq!(still.fires, vec![], "{still:?}");
        assert_eq!(still.past, vec![root(3, 1), root(7, 3), root(12, 5), root(14, 5)]);
        // The conditions ran before the wait and will not run again.
        assert!(still.names.contains("c") && still.names.contains("b"), "{:?}", still.names);
    }

    #[test]
    fn the_untaken_arms_of_both_levels_of_nested_ifs_are_past_and_the_statements_after_each_are_not() {
        let source = program("function m(msg: <inbox-[:message]->>) {\n  a = 1\n  if (a > 0) {\n    b = 2\n    if (b > 1) {\n      await sleep(1h)\n      c = 3\n    } else {\n      d = 4\n    }\n    e = 5\n  } else {\n    f = 6\n  }\n  g = 7\n}\n");
        let run = parked(&source, &[]);
        assert_eq!(run.address, "s1.b0.s1.b0.s0");
        let still = run.still_runs();
        // `a` and `b` ran before; `d` and `f` are in the arms not taken.
        // `c`, `e` and `g` follow the wait, each at its own level.
        assert_eq!(still.past, vec![root(4, 3), root(6, 5), root(11, 7), root(15, 5)], "{still:?}");
    }

    /// The wait is in the call the condition makes, so no arm has been
    /// chosen yet. The checker refuses a waiting call inside a condition, so
    /// no real park has this shape: the state is written by hand.
    #[test]
    fn a_wait_in_a_function_called_from_an_if_condition_leaves_both_arms_ahead() {
        let source = program(&format!("{OTHER}function ask(x: <number>): <boolean> {{\n  await sleep(1h)\n  return x > 0\n}}\nfunction m(msg: <inbox-[:message]->>) {{\n  a = 1\n  if (ask(a)) {{\n    fire other(msg)\n  }} else {{\n    fire other(msg)\n  }}\n  c = a\n}}\n"));
        let state = json!({
            "version": 4,
            "address": "s1.c0.s0",
            "bindingName": null,
            "frames": [{ "kind": "call", "index": 0, "callee": "ask" }],
            "scopeChain": [{ "bindings": {} }, { "bindings": {} }, { "bindings": {} }]
        });
        let still = written(&source, state).still_runs();
        assert_eq!(still.fires, vec![root(13, 5), root(15, 5)], "{still:?}");
        assert!(!still.past.iter().any(|place| place.at.0 >= 12), "nothing of either arm, nor after, is past: {:?}", still.past);
        assert!(still.past.contains(&root(11, 3)), "the statement before the `if` is: {:?}", still.past);
    }

    #[test]
    fn the_untaken_arms_of_an_if_inside_a_function_called_again_can_still_run() {
        let waits = format!("function waits(msg: <inbox-[:message]->>, a: <number>) {{\n{WAITS_IN_AN_ARM}}}\n");
        let run = parked(&program(&format!("{OTHER}{waits}function m(msg: <inbox-[:message]->>) {{\n  waits(msg, 1)\n  waits(msg, 2)\n}}\n")), &[]);
        assert_eq!(run.address, "s0.c0.s0.b0.s0");
        let still = run.still_runs();
        assert_eq!(still.fires, vec![root(11, 5), root(13, 5)], "{still:?}");
        assert_eq!(still.past, vec![root(3, 1)], "the fire's target only");
    }

    #[test]
    fn the_untaken_arms_of_an_if_inside_a_recursive_call_can_still_run() {
        let source = program(&format!("{OTHER}function down(msg: <inbox-[:message]->>, n: <number>): <number> {{\n  if (n > 0) {{\n    return down(msg, n - 1)\n  }} else {{\n    await sleep(1h)\n    fire other(msg)\n  }}\n  return n\n}}\nfunction m(msg: <inbox-[:message]->>) {{\n  r = down(msg, 1)\n}}\n"));
        let run = parked(&source, &[]);
        assert_eq!(run.address, "s0.c0.s0.b0.s0.c0.s0.b1.s0");
        let still = run.still_runs();
        assert!(!still.past.iter().any(|place| place.at.0 >= 6 && place.at.0 <= 14), "{:?}", still.past);
        assert_eq!(still.fires, vec![root(11, 5)]);
    }

    #[test]
    fn the_untaken_arms_of_an_if_inside_a_loop_body_can_still_run() {
        let body = WAITS_IN_AN_ARM.replace("\n  ", "\n      ").replacen("  if", "      if", 1);
        let run = parked(&program(&format!("{OTHER}function m(msg: <inbox-[:message]->>) {{\n  r = map([1, 2], (a) => {{\n{body}    return a\n  }})\n}}\n")), &[]);
        assert!(run.address.starts_with("s0.c0.i"), "{}", run.address);
        let still = run.still_runs();
        assert_eq!(still.fires.len(), 2, "{still:?}");
        assert!(!still.past.iter().any(|place| place.at.0 >= 8), "{:?}", still.past);
    }

    #[test]
    fn the_untaken_arms_of_an_if_inside_a_walk_body_can_still_run() {
        let body = WAITS_IN_AN_ARM.replace("\n  ", "\n    ").replacen("  if", "    if", 1);
        let source = program(&format!("{OTHER}function m(msg: <inbox-[:message]->>) {{\n  a = 1\n  inbox-[n:message]-> {{\n{body}  }}\n}}\n"));
        let state = json!({ "version": 4, "address": "s1.i0.s0.b0.s0", "bindingName": null, "scopeChain": [{ "bindings": {} }, { "bindings": {} }, { "bindings": {} }] });
        let still = written(&source, state).still_runs();
        assert_eq!(still.fires.len(), 2, "{still:?}");
        assert_eq!(still.past, vec![root(3, 1), root(7, 3)]);
    }

    #[test]
    fn a_function_held_under_its_own_name_outside_file_scope_counts_as_held() {
        let source = program("function helper(x: <number>) {\n  return x\n}\nfunction m(msg: <inbox-[:message]->>) {\n  a = 1\n  await sleep(1h)\n}\n");
        let held = json!({ "kind": "movement", "name": "helper" });
        let state = |chain: Json| json!({ "version": 4, "address": "s1", "bindingName": null, "scopeChain": chain });
        let in_file_scope = written(&source, state(json!([{ "bindings": { "helper": held.clone() } }]))).still_runs().past;
        assert_eq!(in_file_scope, vec![root(3, 1), root(7, 3)]);
        let in_a_body_scope = written(&source, state(json!([{ "bindings": {} }, { "bindings": { "helper": held } }]))).still_runs().past;
        assert_eq!(in_a_body_scope, vec![root(7, 3)]);
    }
}
