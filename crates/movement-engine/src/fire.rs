//! `fire Name(arguments)`: a run asks its host to start a new run of a top
//! level function (`Run::fire`), and whether the arguments it computed fit
//! the function it names, as that function's file reads now (`fire_fits`).
//!
//! The firing run does not wait for the run it starts. The host answers
//! with that run, or refuses: the firing run is at its host's cap, or the
//! function no longer takes the arguments.
//!
//! The firing run was written against an older text of the function's
//! file; the run it starts runs on the current one. So before the runner
//! creates that run it asks `fire_fits`, and a function that is
//! gone, or whose parameters have changed under the arguments, refuses the
//! fire with a message for the author rather than starting a run that
//! misreads them.
//!
//! The arguments are saved descriptors (docs/contracts/park-state.md), one
//! per parameter in the order the function declares them, on the eval wire
//! as a park state is: what a run started from them rehydrates
//! (crate::run's `args`).

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use movement_parser::ast::{ALIAS_CHAIN_LIMIT, AliasChainTooLong, FireStatement, ImportSource, MovementParam, ParamTypeRef, Program, RValue, Statement, TypeRef, UnionTypeRef, ValueType, ValueTypeKey, follow_aliases};
use movement_checker::families::arg_fit::{RecordMisfit, function_params_answered, record_arg_fit};
use movement_checker::families::imports::ProgramLink;
use movement_checker::types::field::{Ty, held_record, strip_absent};
use movement_checker::types::position::{Instance, InstanceRef, PlaneType, Position, describe_position, display_name_of};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::util::form::form_of_text;
use serde_json::Value as Json;

use crate::bindings::{Binding, Scope};
use crate::host::{self, runs::{Fired, Refusal}};
use crate::js::Js;
use crate::run::{Address, Failure, Run, Stop};
use crate::trace::TraceEntry;
use crate::listen_landing::{DeclaredPayload, FileScope, PayloadScope, ValueKind, json_kind};
use crate::park::{at, items, pairs, text};

impl Run<'_> {
    /// `fire Name(arguments)`: the arguments evaluated as a call evaluates
    /// them, each written for the new run to stand on alone, and the host
    /// asked to start that run; this one does not wait for it and binds
    /// nothing. A rehearsal asks nothing: it runs on its own text, which the
    /// checker has already held the arguments to. `path` is the statement's.
    pub(crate) async fn fire(&self, fire: &FireStatement, scope: &Rc<Scope>, at: &Address, path: &str) -> Result<(), Stop> {
        let call = &fire.call;
        let Some(Binding::Movement(target)) = scope.resolve(&call.callee) else {
            return Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("'{}' is not a function a fire can start — the checker should have caught this", call.callee),
            )));
        };
        if !self.input.dry_run && !self.serves("runs.fire") {
            return Err(Stop::Thrown(Failure::engine(
                "MOVENG_FIRE_UNSERVED",
                format!("`fire {}(…)` asks the host to start a run, and this host starts none (it serves no runs.fire)", target.name),
            )));
        }
        let (declaration, _) = self.declaration(&target)?;
        let evaluated = self.argument_bindings(call, &declaration, &target.file, scope, at, &format!("{path}/call")).await?;
        let mut arguments = crate::call::in_declared_order(&declaration, &evaluated)?;
        // An optional last parameter nothing was given for stays unsent: the
        // started run binds it absent as this call does.
        if declaration.params.last().is_some_and(|last| last.optional && !evaluated.iter().any(|(name, _)| *name == last.name)) {
            arguments.pop();
        }
        let function = target.name.clone();
        let run = if self.input.dry_run {
            None
        } else {
            let args = arguments
                .iter()
                .map(|(_, binding)| crate::park::serialize_standing_alone(self, binding).map(|descriptor| crate::env::encode_plain(&descriptor)))
                .collect::<Result<Vec<_>, _>>()
                .map_err(Stop::Thrown)?;
            let callee = host::runs::Callee {
                file: match &target.file {
                    crate::program::DeclaringFile::Root => None,
                    crate::program::DeclaringFile::Library(path) => Some(path.as_str()),
                },
                function: &function,
                // A file's own functions are bound in its scope as declared
                // in it; any other file's, only by an import.
                imported: target.file != scope.written_in(),
            };
            let answer = self.ask(host::runs::fire(self.segment(), &callee, args, &at.encode())).await.map_err(Stop::Thrown)?;
            match host::runs::fire_answer(answer.as_ref()) {
                Some(Fired::Started(run)) => Some(run),
                Some(Fired::Refused { refusal, message }) => {
                    let code = match refusal {
                        Refusal::Cap => "MOVENG_FIRE_CAP",
                        Refusal::Missing => "MOVENG_FIRE_MISSING",
                        Refusal::Misfit => "MOVENG_FIRE_MISFIT",
                    };
                    return Err(Stop::Thrown(Failure::engine(code, message)));
                }
                None => {
                    let got = answer.as_ref().map_or(Js::Undefined, crate::env::js_of_json);
                    return Err(Stop::Thrown(Failure::host_answer("runs.fire", "{ run } or { refused: \"cap\" | \"missing\" | \"misfit\", message }", &got)));
                }
            }
        };
        self.record_with(|recorder| TraceEntry::Fired {
            function,
            run,
            arguments: recorder.args(&arguments).map(|named| named.into_iter().map(|(_, value)| value).collect()),
        });
        Ok(())
    }
}

/// Why a fire does not start its run; the text is the message for the
/// author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FireRefusal {
    /// The function is not there to fire: gone, no longer exported to the
    /// file that fired it, or in a file that does not parse.
    Missing(String),
    /// The function is there, and the arguments do not fit its parameters.
    Misfit(String),
}

/// The function a fire names, in the file that declares it.
pub struct FireTarget<'a> {
    /// The current text of the file that declares the function.
    pub source: &'a str,
    pub function: &'a str,
    /// The fire came from another file, which reaches only what is exported.
    pub exported: bool,
}

/// Whether `args` (one saved descriptor per parameter, in order) fit the
/// top level function `target` names, as its file declares it now.
pub fn fire_fits(target: &FireTarget, catalog: &CatalogSnapshot, args: &[Json]) -> Result<(), FireRefusal> {
    let name = target.function;
    // The text from outside, in the form the parser reads, as a library's is.
    let text = form_of_text(target.source);
    let program = movement_parser::stmt::parse_program(&text, false).map_err(|e| FireRefusal::Missing(format!("{name}'s file does not parse: {}", e.message)))?;
    let declared = |handler: bool| {
        program.statements.iter().find_map(|s| match s {
            Statement::Movement(m) if m.name == name && m.listen_handler == handler => Some(m),
            _ => None,
        })
    };
    let Some(function) = declared(false) else {
        return Err(FireRefusal::Missing(match declared(true) {
            Some(_) => format!("there is no function {name} in its file (a listen's own block is fired only by that listen)"),
            None => format!("there is no function {name} in its file"),
        }));
    };
    if target.exported && function.exported != Some(true) {
        return Err(FireRefusal::Missing(format!("{name} is no longer exported from its file")));
    }
    if !crate::call::arity_fits(&function.params, args.len()) {
        return Err(FireRefusal::Misfit(format!("{name} takes {} arguments, and {} arrived", crate::call::takes(&function.params), args.len())));
    }
    let link = movement_checker::families::imports::link_imports(&program, catalog);
    // What a record argument stands for is the checker's to say: the
    // parameters as it types them where they are declared, which a call's
    // arguments are held to; and a node's fields, as the same check typed them.
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
    let (checked, answer) = function_params_answered(&program, catalog, options, name);
    let types = crate::program::join_check(crate::program::File::of_parse(&text, program.clone()), &answer.to_json());
    let file = DeclaringFile::of(&program, &link, catalog, types);
    let Some(checked) = checked else {
        return Err(FireRefusal::Misfit(format!("{name}'s parameters cannot be judged: the checker finds no function {name} in its file")));
    };
    for ((param, checked), arg) in function.params.iter().zip(&checked).zip(args) {
        let at = format!("{name}'s parameter `{}`", param.name);
        if let Some(problem) = judge_parameter(&file, param, &checked.plane, arg, &at) {
            return Err(FireRefusal::Misfit(problem));
        }
    }
    Ok(())
}

/// `checked`: the parameter as the checker types it.
fn judge_parameter(file: &DeclaringFile<'_>, param: &MovementParam, checked: &PlaneType, arg: &Json, at: &str) -> Option<String> {
    // The checker refuses an untyped parameter on a function a fire can name.
    let Some(declared) = &param.type_ else {
        return Some(format!("{at} has no type to judge what arrived by"));
    };
    let Ok(descriptor) = crate::env::decode(arg) else {
        return Some(format!("{at} arrived in a form this engine cannot read"));
    };
    file.wanted(declared, Checked::of(checked)).misfit(&Arrived::of_binding(&descriptor), at, file.catalog)
}

/// The file that declares the function, as its parameters' types read in
/// it: its nodes and option sets, the nodes it imports from the project's
/// other files as the checker links them, and the systems its connections
/// connect.
struct DeclaringFile<'p> {
    program: &'p Program,
    scope: FileScope<'p>,
    link: &'p ProgramLink,
    /// Each file the link reached, by its path.
    scopes: HashMap<String, FileScope<'p>>,
    catalog: &'p CatalogSnapshot,
    /// An import's alias to the name it imports (adapters, credentials).
    originals: HashMap<String, String>,
    /// The aliases `wanted_name` is inside, first to last: a bound where the
    /// checker did not refuse an alias that names itself.
    aliases_followed: std::cell::RefCell<Vec<String>>,
    /// The check of the file, joined to it: what a node's fields are read
    /// by. Err, why the check's answer does not join.
    types: Result<crate::program::Checked, String>,
}

impl<'p> DeclaringFile<'p> {
    fn of(program: &'p Program, link: &'p ProgramLink, catalog: &'p CatalogSnapshot, types: Result<crate::program::Checked, String>) -> DeclaringFile<'p> {
        let mut originals = HashMap::new();
        for statement in &program.statements {
            if let Statement::Import(import) = statement
                && matches!(import.source, ImportSource::Builtin { .. })
            {
                for name in &import.names {
                    if let Some(alias) = &name.alias {
                        originals.insert(alias.clone(), name.name.clone());
                    }
                }
            }
        }
        let scopes = link.files.iter().map(|(path, linked)| (path.clone(), FileScope::of(&linked.program))).collect();
        DeclaringFile { program, scope: FileScope::of(program), link, scopes, catalog, originals, aliases_followed: Default::default(), types }
    }

    /// Why the node `name`, as `file` reads it (None: the declaring file),
    /// cannot be judged in full; None when it and every base it extends
    /// resolve. A base left unresolved would drop its fields from the
    /// judgement without a word.
    fn unresolved_node(&self, name: &str, file: Option<&str>, depth: usize) -> Option<String> {
        let (program, linked) = match file {
            None => (self.program, &self.link.imports),
            Some(path) => match self.link.files.get(path) {
                Some(library) => (&library.program, &library.imports),
                None => return Some(format!("\"{path}\" does not read")),
            },
        };
        let declared = program.statements.iter().find_map(|s| match s {
            Statement::Shape(shape) if shape.name == name => Some(shape),
            _ => None,
        });
        if let Some(shape) = declared {
            let base = &shape.extends.as_ref()?.name;
            if depth >= 16 {
                return Some(format!("extends `{base}` through a chain of bases that does not end"));
            }
            return self.unresolved_node(base, file, depth + 1).map(|reason| format!("extends `{base}`, which {reason}"));
        }
        match linked.get(name) {
            Some(export) if export.is_movement => Some(format!("{} imports from \"{}\", where it is a function", named(file), export.file)),
            Some(export) => self.unresolved_node(&export.name, Some(&export.file), depth + 1),
            None => Some(self.import_failure(name, file).unwrap_or_else(|| format!("{} does not declare", named(file)))),
        }
    }

    /// Why `file`'s import of `name` did not link, as the checker's linker
    /// would refuse it; None when `file` does not import `name`.
    fn import_failure(&self, name: &str, file: Option<&str>) -> Option<String> {
        let scope = match file {
            None => &self.scope,
            Some(path) => self.scopes.get(path)?,
        };
        let (path, original) = scope.imported(name)?;
        let from = format!("{} imports from \"{path}\"", named(file));
        let source = self.catalog.files.as_ref().and_then(|files| files.get(path));
        Some(match (source, self.link.files.get(path)) {
            (None, _) => format!("{from}, and there is no file \"{path}\""),
            (Some(source), None) => match movement_parser::stmt::parse_program(&form_of_text(&source.source), false) {
                Err(e) => format!("{from}, and \"{path}\" does not parse: {}", e.message),
                Ok(_) => format!("{from}, and \"{path}\" does not read"),
            },
            (Some(_), Some(library)) => {
                let declares = library.program.statements.iter().any(|s| match s {
                    Statement::Movement(m) => m.name == original && !m.listen_handler,
                    Statement::Shape(shape) => shape.name == original,
                    Statement::Type(declaration) => declaration.name == original,
                    Statement::Assign(assign) => assign.name == original,
                    _ => false,
                });
                match declares {
                    true => format!("{from}, and \"{path}\" does not export `{original}`"),
                    false => format!("{from}, and \"{path}\" does not declare `{original}`"),
                }
            }
        })
    }

    /// `checked`: the checker's type of what `declared` is written for.
    fn wanted(&self, declared: &ParamTypeRef, checked: Checked<'_>) -> Wanted {
        // `<text | null>`: no value fits, as for a record key left out.
        if let ParamTypeRef::Name(type_ref) = declared
            && type_ref.nullable == Some(true)
        {
            let present = ParamTypeRef::Name(TypeRef { nullable: None, ..type_ref.clone() });
            return Wanted::OrAbsent(Box::new(self.wanted(&present, checked.present())));
        }
        if let ParamTypeRef::Union(union) = declared
            && union.nullable == Some(true)
        {
            let present = ParamTypeRef::Union(UnionTypeRef { nullable: None, ..union.clone() });
            return Wanted::OrAbsent(Box::new(self.wanted(&present, checked.present())));
        }
        match declared {
            // A field borrowed from a system holds the value the checker
            // read its type as, never a record of the system it names.
            ParamTypeRef::Name(TypeRef { field: Some(field), .. }) => match checked.value() {
                Some(ty) => Wanted::Value(ValueKind::of_type(&ty.to_schema())),
                None => Wanted::Unjudged(format!("takes the type of the field `{}`, which the checker could not read", field.name)),
            },
            ParamTypeRef::Name(type_ref) if type_ref.hops_raw.is_some() => self.wanted_record(&[type_ref], checked.record().as_ref()),
            ParamTypeRef::Name(type_ref) => self.wanted_name(&type_ref.graph, checked),
            ParamTypeRef::Value(value) => self.wanted_value(value, checked.value()),
            // A record is held to the union whole, as the checker holds a
            // call's argument; a value, to the nodes among its members.
            ParamTypeRef::Union(union) => {
                let members = self.union_members(&union.members, 0);
                let records: Vec<&TypeRef> = members.iter().copied().filter(|member| member.hops_raw.is_some()).collect();
                let nodes = members.iter().filter(|member| member.hops_raw.is_none()).map(|member| self.wanted_name(&member.graph, Checked::Record(None)));
                let record = (!records.is_empty()).then(|| self.wanted_record(&records, checked.record().as_ref()));
                Wanted::AnyOf(record.into_iter().chain(nodes).collect())
            }
        }
    }

    /// A union's members, each alias read as its type written in place: a
    /// record by path, or another union's members (as the checker reads them).
    fn union_members<'u>(&'u self, members: &'u [TypeRef], depth: usize) -> Vec<&'u TypeRef> {
        let mut out = Vec::new();
        for member in members {
            let alias = |at: &TypeRef| self.scope.alias(&at.graph).filter(|_| at.hops_raw.is_none());
            // The checker refuses a chain past the bound, so one that gets here is read as far as it goes.
            let end = follow_aliases(member, |at| match alias(at) {
                Some(ParamTypeRef::Name(aliased)) => Some(aliased),
                _ => None,
            })
            .unwrap_or(member);
            match alias(end) {
                Some(ParamTypeRef::Union(aliased)) if aliased.nullable != Some(true) && depth < ALIAS_CHAIN_LIMIT => out.extend(self.union_members(&aliased.members, depth + 1)),
                _ => out.push(end),
            }
        }
        out
    }

    /// `checked`: the checker's type of the value, walked beside the
    /// written type, so each record a list or a key holds is judged as a
    /// record parameter is.
    fn wanted_value(&self, value: &ValueType, checked: Option<&Ty>) -> Wanted {
        match value {
            ValueType::Name { name, .. } => self.wanted_name(name, Checked::Value(checked)),
            ValueType::List { of, .. } => {
                let member = match checked.map(strip_absent) {
                    Some(Ty::List { of, .. }) => Some(&**of),
                    _ => None,
                };
                Wanted::List(Box::new(self.wanted_value(of, member)))
            }
            ValueType::Record { keys, .. } => {
                let shape = match checked.map(strip_absent) {
                    Some(Ty::Dict { shape: Some(shape), .. }) => Some(shape),
                    _ => None,
                };
                let key_type = |name: &str| shape.and_then(|shape| shape.0.get(name)).and_then(Option::as_ref).map(strip_absent);
                Wanted::Object(keys.iter().map(|key| self.wanted_key(key, key_type(&key.name))).collect())
            }
            ValueType::Closure { .. } => Wanted::Unjudged("takes a function, which no fire can hand to a new run".into()),
            // A brand narrows the type for the checker; the value is its base's.
            ValueType::Branded { of, .. } => self.wanted_value(
                of,
                match checked {
                    Some(Ty::Branded { of, .. }) => Some(&**of),
                    checked => checked,
                },
            ),
            ValueType::Nullable { of, .. } => Wanted::OrAbsent(Box::new(self.wanted_value(of, checked.map(strip_absent)))),
            ValueType::Choices { options, .. } => Wanted::Value(ValueKind::OneOf(options.clone())),
            ValueType::RecordOf { of, .. } => self.wanted(&ParamTypeRef::from(of), Checked::Value(checked)),
        }
    }

    fn wanted_key(&self, key: &ValueTypeKey, checked: Option<&Ty>) -> (String, bool, Wanted) {
        (key.name.clone(), key.optional == Some(true), self.wanted_value(&key.type_, checked))
    }

    /// A type named on its own: a scalar, a file, an option set or a node;
    /// `checked`, the name as the checker types it, so a record of a system
    /// may stand for a node.
    fn wanted_name(&self, written: &str, checked: Checked<'_>) -> Wanted {
        let name = written.trim().trim_matches('`');
        if let Some(aliased) = self.scope.alias(name) {
            let first = self.aliases_followed.borrow().first().cloned();
            if self.aliases_followed.borrow().len() >= ALIAS_CHAIN_LIMIT {
                return Wanted::Unjudged(format!("takes `{name}`: {}", AliasChainTooLong::message(first.as_deref().unwrap_or(name))));
            }
            self.aliases_followed.borrow_mut().push(name.to_string());
            let wanted = self.wanted(aliased, checked);
            self.aliases_followed.borrow_mut().pop();
            return wanted;
        }
        match name {
            "file" => Wanted::File,
            "text" | "date" | "datetime" | "number" | "boolean" | "json" => Wanted::Value(ValueKind::of(name, &HashMap::new())),
            _ => match self.scope.options(name) {
                Some(options) => Wanted::Value(ValueKind::OneOf(options.to_vec())),
                None => match self.unresolved_node(name, None, 0) {
                    Some(reason) => Wanted::Unjudged(format!("takes `{name}`, which {reason}")),
                    None => match &self.types {
                        Err(why) => Wanted::Unjudged(format!("takes `{name}`, whose fields cannot be typed: {why}")),
                        Ok(types) => match DeclaredPayload::of(name, &PayloadScope { scope: &self.scope, scopes: &self.scopes, types: Some(types) }) {
                            Ok(Some(node)) => Wanted::Node(node, checked.record()),
                            Ok(None) => Wanted::Unjudged(format!("takes `{name}`, which its file does not declare")),
                            Err(why) => Wanted::Unjudged(format!("takes `{name}`: {why}")),
                        },
                    },
                },
            },
        }
    }

    /// A record of one of `written`'s types, which the checker types as
    /// `checked`: each system it may be on, by the connection the declaring
    /// file names it with.
    fn wanted_record(&self, written: &[&TypeRef], checked: Option<&Position>) -> Wanted {
        let Some(param) = checked else {
            let unconnected = written.iter().find_map(|type_ref| self.system_of(&type_ref.graph).err().map(|reason| (type_ref, reason)));
            return Wanted::Unjudged(match unconnected {
                Some((type_ref, reason)) => format!("takes a record of `{}`, which {reason}", type_ref.graph),
                None => format!("takes {}, which the checker types as no record", written.iter().map(|t| format!("<{}{}>", t.graph, t.hops_raw.as_deref().unwrap_or(""))).collect::<Vec<_>>().join(" | ")),
            });
        };
        let mut systems: Vec<(InstanceRef, System)> = Vec::new();
        for instance in connected_instances(param) {
            match self.system_of(&instance.name) {
                Ok(system) => systems.push((instance, system)),
                Err(reason) => return Wanted::Unjudged(format!("takes a record of `{}`, which {reason}", instance.name)),
            }
        }
        Wanted::Record { param: param.clone(), systems }
    }

    /// The system the declaring file's connection `connection` connects, or
    /// why it connects none.
    fn system_of(&self, connection: &str) -> Result<System, String> {
        let constructed = self.program.statements.iter().find_map(|s| match s {
            Statement::Assign(assign) if assign.name == connection => match &assign.value {
                RValue::Construct { construct } => Some(construct),
                _ => None,
            },
            _ => None,
        });
        let original = |local: &str| self.originals.get(local).cloned().unwrap_or_else(|| local.to_string());
        match constructed {
            Some(construct) => {
                let instance = crate::run::instance_binding_of(self.catalog, connection, construct, &original);
                Ok(System::of(&instance.adapter_slug, instance.credential_name.as_deref(), &instance.construction_config))
            }
            None if movement_parser::version::RUN_HOST_UNITS.contains(&connection) => Ok(System::of(connection, None, &[])),
            // A file exports only its functions and nodes, so a connection
            // its file imports never links as one.
            None => Err(match self.link.imports.get(connection) {
                Some(export) => format!("its file imports from \"{}\", where it is a {}", export.file, if export.is_movement { "function" } else { "node" }),
                None => self.import_failure(connection, None).unwrap_or_else(|| "its file does not connect".into()),
            }),
        }
    }
}

/// The checker's type of what a written type is written for: a parameter
/// typed on the record plane, or a value's type, in which a list's member or
/// a key may hold a record.
#[derive(Clone, Copy)]
enum Checked<'c> {
    Record(Option<&'c Position>),
    Value(Option<&'c Ty>),
}

impl<'c> Checked<'c> {
    fn of(plane: &'c PlaneType) -> Checked<'c> {
        match plane.pos.as_deref() {
            Some(position) => Checked::Record(Some(position)),
            None => Checked::Value(plane.field.as_ref()),
        }
    }

    /// The record it is, if one.
    fn record(self) -> Option<Position> {
        match self {
            Checked::Record(position) => position.cloned(),
            Checked::Value(ty) => ty.and_then(held_record),
        }
    }

    fn value(self) -> Option<&'c Ty> {
        match self {
            Checked::Record(_) => None,
            Checked::Value(ty) => ty,
        }
    }

    /// What is left once `| null` is taken off.
    fn present(self) -> Checked<'c> {
        match self {
            Checked::Record(Some(Position::MaybeEmpty(of))) => Checked::Record(Some(of)),
            Checked::Record(position) => Checked::Record(position),
            Checked::Value(ty) => Checked::Value(ty.map(strip_absent)),
        }
    }
}

/// The connections a record the checker typed may be on, each once; a
/// declared node's own instance belongs to no system and is not one.
fn connected_instances(position: &Position) -> Vec<InstanceRef> {
    let mut found: Vec<InstanceRef> = Vec::new();
    let mut add = |instance: &InstanceRef| {
        if instance.declared.is_none() && !found.iter().any(|known| std::rc::Rc::ptr_eq(known, instance)) {
            found.push(instance.clone());
        }
    };
    match position {
        Position::Meta { instance } => add(instance),
        Position::Position(record) => add(&record.instance),
        Position::Union(union) => add(&union.instance),
        Position::Handle(handle) => add(&handle.instance),
        Position::MaybeEmpty(of) => connected_instances(of).iter().for_each(&mut add),
        Position::OneOf(members) => members.iter().flat_map(connected_instances).for_each(|instance| add(&instance)),
        Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => {}
    }
    found
}

/// A file as a message names it.
fn named(file: Option<&str>) -> String {
    match file {
        None => "its file".into(),
        Some(path) => format!("\"{path}\""),
    }
}

/// The system a connection connects: its adapter, its credential, and its
/// construction's other arguments (a rehearsal's `dry_run` aside), as one
/// run shares a read between two connections to it (crate::traverse
/// `instance_read`). Never the connection's name.
#[derive(Debug, PartialEq)]
struct System {
    adapter: String,
    credential: Option<String>,
    construction: BTreeMap<String, String>,
}

impl System {
    fn of(adapter: &str, credential: Option<&str>, construction: &[(String, String)]) -> System {
        System {
            adapter: adapter.to_string(),
            credential: credential.map(str::to_string),
            construction: construction.iter().filter(|(k, _)| k != "dry_run").map(|(k, v)| (k.clone(), crate::write::unquote_construction_arg(v))).collect(),
        }
    }

    /// A saved instance identity (`InstanceIdentityDescriptor`).
    fn of_identity(identity: &Js) -> Option<System> {
        let adapter = text(at(identity, "adapterSlug"))?;
        let construction: Vec<(String, String)> = pairs(at(identity, "constructionConfig")).iter().filter_map(|(k, v)| Some((k.clone(), text(Some(v))?.to_string()))).collect();
        Some(System::of(adapter, text(at(identity, "credentialName")), &construction))
    }
}

/// What a parameter's declared type takes.
enum Wanted {
    Value(ValueKind),
    File,
    /// A node; the checker's typing of it, where the checker types the
    /// parameter, or a list's member or a key, as a record (a system's
    /// record then stands for it by its structure).
    Node(DeclaredPayload, Option<Position>),
    /// A record the checker types as `param`, on one of `systems`.
    Record { param: Position, systems: Vec<(InstanceRef, System)> },
    List(Box<Wanted>),
    /// Each key: its name, whether it may be left out, and what it takes.
    Object(Vec<(String, bool, Wanted)>),
    AnyOf(Vec<Wanted>),
    /// `<T | null>`: `T`, or no value.
    OrAbsent(Box<Wanted>),
    /// A type no argument can be judged to fit, and why.
    Unjudged(String),
}

impl Wanted {
    fn describe(&self) -> String {
        match self {
            Wanted::Value(kind) => kind.describe(),
            Wanted::File => "a file".into(),
            Wanted::Node(node, _) => format!("a {}", node.name),
            Wanted::Record { param, systems } => {
                let connections: Vec<String> = systems.iter().map(|(instance, _)| format!("`{}`", instance.name)).collect();
                format!("a {} record of {}", describe_position(param), connections.join(" or "))
            }
            Wanted::List(_) => "a list".into(),
            Wanted::Object(_) => "an object".into(),
            Wanted::AnyOf(members) => members.iter().map(Wanted::describe).collect::<Vec<_>>().join(" or "),
            Wanted::OrAbsent(of) => format!("{} or no value", of.describe()),
            Wanted::Unjudged(_) => "a value no fire can judge".into(),
        }
    }

    /// Why `arrived` does not fit, as a sentence about `at`; None when it fits.
    fn misfit(&self, arrived: &Arrived, at: &str, catalog: &CatalogSnapshot) -> Option<String> {
        let mismatch = |what: String| Some(format!("{at} takes {}, and {what} arrived", self.describe()));
        match (self, arrived) {
            (Wanted::Unjudged(reason), _) => Some(format!("{at} {reason}")),
            (Wanted::AnyOf(members), _) if members.iter().any(|member| member.misfit(arrived, at, catalog).is_none()) => None,
            (Wanted::AnyOf(_), _) => mismatch(arrived.describe()),
            (Wanted::OrAbsent(_), Arrived::Data(Json::Null)) => None,
            // Any other value is judged as the type alone judges it.
            (Wanted::OrAbsent(of), _) => of.misfit(arrived, at, catalog),
            (_, Arrived::Data(Json::Null)) if !matches!(self, Wanted::Value(ValueKind::Any)) => mismatch("no value".into()),
            (Wanted::Value(kind), Arrived::Data(value)) if kind.fits(value) => None,
            (Wanted::Value(ValueKind::OneOf(_)), Arrived::Data(Json::String(option))) => mismatch(Json::String(option.clone()).to_string()),
            (Wanted::File, Arrived::File) => None,
            (Wanted::Node(node, _), Arrived::Data(value)) => {
                let misfits = node.misfits(value);
                (!misfits.is_empty()).then(|| format!("{at} takes a {}, and what arrived does not fit it: {}", node.name, misfits.join("; ")))
            }
            // A system's record stands for a node by its structure, as the
            // checker holds a call's argument to a declared node.
            (Wanted::Node(node, Some(param)), Arrived::Record { identity, record_type, .. }) => {
                let named = arrived.describe();
                let Some(record_type) = record_type else { return mismatch(format!("{named} that names no type")) };
                let Some(identity) = identity else { return mismatch(format!("{named} that names no system")) };
                let instance = match crate::resume::instance_of_identity(catalog, identity) {
                    Ok(instance) => instance,
                    Err(why) => return Some(format!("{at} takes a {}, and {named} arrived whose system cannot be read: {why}", node.name)),
                };
                let Some(schema) = instance.schema else { return Some(format!("{at} takes a {}, and {named} arrived of a system the catalog describes no schema for", node.name)) };
                let on = Rc::new(Instance { name: instance.name, schema: Rc::new(schema), declared: None, adapter: Some(instance.adapter_slug), address: None, held_from: Default::default() });
                let key = match key_on(&on, record_type) {
                    Ok(key) => key,
                    Err(why) => return Some(format!("{at} takes a {}, and {named} arrived: {why}", node.name)),
                };
                let named = format!("a {} record", display_name_of(&on, &key));
                let arrived = Position::record(on, key);
                match record_arg_fit(&arrived, param) {
                    Some(Ok(())) => None,
                    Some(Err(RecordMisfit::Declared { misfit, .. } | RecordMisfit::Shape(misfit))) => Some(format!("{at} takes a {}, and {named} arrived: {misfit}", node.name)),
                    Some(Err(RecordMisfit::Position)) => mismatch(named),
                    None => Some(format!("{at} takes a {}, and whether {named} stands for it cannot be judged", node.name)),
                }
            }
            (Wanted::Record { param, systems }, Arrived::Record { system, record_type, .. }) => {
                let named = arrived.describe();
                let Some(system) = system else { return mismatch(format!("{named} that names no system")) };
                let on: Vec<&InstanceRef> = systems.iter().filter(|(_, connected)| connected == system).map(|(instance, _)| instance).collect();
                if on.is_empty() {
                    return mismatch(format!("{named} of another system"));
                }
                let Some(record_type) = record_type else { return mismatch(format!("{named} that names no type")) };
                // The record is the system's, so the checker's own
                // connection to it stands for the one it was read through.
                let keys = match on.iter().map(|instance| key_on(instance, record_type)).collect::<Result<Vec<String>, String>>() {
                    Ok(keys) => keys,
                    Err(why) => return Some(format!("{at} takes {}, and {named} arrived: {why}", self.describe())),
                };
                let named = format!("a {} record", display_name_of(on[0], &keys[0]));
                let fits: Vec<Option<Result<(), RecordMisfit>>> = on.iter().zip(keys).map(|(instance, key)| record_arg_fit(&Position::record((*instance).clone(), key), param)).collect();
                if fits.iter().any(|fit| matches!(fit, Some(Ok(())))) {
                    None
                } else if fits.iter().any(Option::is_none) {
                    Some(format!("{at} takes {}, and whether {named} stands for it cannot be judged", self.describe()))
                } else {
                    mismatch(named)
                }
            }
            (Wanted::List(of), Arrived::Data(Json::Array(list))) => list.iter().enumerate().find_map(|(i, item)| of.misfit(&Arrived::Data(item.clone()), &inside(at, &format!("item {i}")), catalog)),
            (Wanted::List(of), Arrived::List(list)) => list.iter().enumerate().find_map(|(i, item)| of.misfit(item, &inside(at, &format!("item {i}")), catalog)),
            (Wanted::Object(keys), Arrived::Data(Json::Object(object))) => {
                let entries: Vec<(String, Arrived)> = object.iter().map(|(k, v)| (k.clone(), Arrived::Data(v.clone()))).collect();
                object_misfit(keys, &entries, at, catalog)
            }
            (Wanted::Object(keys), Arrived::Map(entries)) => object_misfit(keys, entries, at, catalog),
            _ => mismatch(arrived.describe()),
        }
    }
}

/// The key a record's stamp names on `instance`, read as every other reader
/// of a stamp reads it, since the checker's position for the parameter is
/// a key and a stamp may be the name a type shows; Err is the message a
/// stamp two types show stops with.
fn key_on(instance: &Instance, stamp: &str) -> Result<String, String> {
    match crate::stamp::stamped(&instance.schema, stamp) {
        crate::stamp::Stamped::Key(key) => Ok(key.to_string()),
        crate::stamp::Stamped::NoType => Ok(stamp.to_string()),
        crate::stamp::Stamped::Ambiguous(ambiguous) => Err(ambiguous.message()),
    }
}

/// `at` is the sentence's place so far; a nested one already ends in a comma.
fn inside(at: &str, place: &str) -> String {
    format!("{}, {place},", at.trim_end_matches(','))
}

fn object_misfit(keys: &[(String, bool, Wanted)], entries: &[(String, Arrived)], at: &str, catalog: &CatalogSnapshot) -> Option<String> {
    keys.iter().find_map(|(name, optional, wanted)| {
        let value = entries.iter().find(|(k, _)| k == name).map(|(_, v)| v);
        match value {
            None | Some(Arrived::Data(Json::Null)) if *optional => None,
            None => wanted.misfit(&Arrived::Data(Json::Null), &inside(at, &format!("key `{name}`")), catalog),
            Some(value) => wanted.misfit(value, &inside(at, &format!("key `{name}`")), catalog),
        }
    })
}

/// What a saved descriptor holds, as far as a type judges it.
enum Arrived {
    Data(Json),
    /// A record of a connected system; `system` None when the descriptor
    /// does not say which, and `identity` the saved identity it was read by.
    Record { system: Option<System>, identity: Option<Js>, record_type: Option<String> },
    File,
    List(Vec<Arrived>),
    Map(Vec<(String, Arrived)>),
    /// Anything a parameter never takes, as a misfit names it.
    Other(String),
}

impl Arrived {
    /// A `BindingDescriptor`.
    fn of_binding(descriptor: &Js) -> Arrived {
        let data = |value: Option<&Js>| Arrived::Data(value.map_or(Json::Null, crate::env::json_of_js));
        match text(at(descriptor, "kind")) {
            Some("value") => data(at(descriptor, "value")),
            Some("recordValue") => Arrived::of_value(at(descriptor, "value")),
            Some("sourcePosition") => Arrived::record(at(descriptor, "read").and_then(|read| at(read, "instance")), text(at(descriptor, "position").and_then(|p| at(p, "recordType")))),
            Some("handle") => Arrived::record(at(descriptor, "graph").and_then(|graph| at(graph, "instance")), text(at(descriptor, "targetType"))),
            // A node's own fields are data: what a node type judges.
            Some("nodePosition" | "shapePosition") => data(at(descriptor, "fields")),
            Some("extractRoot" | "extractPosition") => data(at(descriptor, "emission").and_then(|e| at(e, "fields"))),
            Some(kind) => Arrived::Other(format!("a {kind}")),
            None => Arrived::Other("a descriptor of no kind".into()),
        }
    }

    fn record(identity: Option<&Js>, record_type: Option<&str>) -> Arrived {
        Arrived::Record { system: identity.and_then(System::of_identity), identity: identity.cloned(), record_type: record_type.map(str::to_string) }
    }

    /// A `ValueDescriptor`: a `recordValue`'s value, member by member.
    fn of_value(descriptor: Option<&Js>) -> Arrived {
        let Some(descriptor) = descriptor else { return Arrived::Data(Json::Null) };
        match text(at(descriptor, "kind")) {
            Some("data") => Arrived::Data(at(descriptor, "value").map_or(Json::Null, crate::env::json_of_js)),
            Some("record") => at(descriptor, "binding").map_or(Arrived::Other("a record of no kind".into()), Arrived::of_binding),
            Some("file") => Arrived::File,
            Some("list") => Arrived::List(items(at(descriptor, "of")).iter().map(|item| Arrived::of_value(Some(item))).collect()),
            Some("map") => Arrived::Map(pairs(at(descriptor, "of")).iter().map(|(k, v)| (k.clone(), Arrived::of_value(Some(v)))).collect()),
            Some(kind) => Arrived::Other(format!("a {kind}")),
            None => Arrived::Other("a value of no kind".into()),
        }
    }

    fn describe(&self) -> String {
        match self {
            Arrived::Data(Json::Null) => "no value".into(),
            Arrived::Data(value) => json_kind(value).into(),
            Arrived::Record { record_type: Some(record_type), .. } => format!("a {record_type} record"),
            Arrived::Record { record_type: None, .. } => "a record".into(),
            Arrived::File => "a file".into(),
            Arrived::List(_) => "a list".into(),
            Arrived::Map(_) => "an object".into(),
            Arrived::Other(what) => what.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use serde_json::json;

    use super::*;
    use crate::bindings::{Binding, InstanceBinding, Landed, Position};
    use crate::env::{self, ValueBinding};
    use crate::js::Js;

    const CATALOG: &str = r#"{
      "adapters": { "chat": {
        "constructionArgs": [{ "kind": "credential", "name": "credentials", "required": true }],
        "schemas": { "": {
          "positions": {
            "Company": { "properties": { "Name": "text" }, "edges": { "Deals": { "target": "Deal" } } },
            "Deal": { "properties": { "Name": "text" }, "edges": {} },
            "Channel": { "properties": { "Topic": "text" }, "edges": {} }
          },
          "unions": { "Party": ["Company", "Deal"] },
          "collections": { "Channels": { "target": "Channel" }, "Companies": { "target": "Company" }, "Parties": { "target": "Party" } },
          "writableRoots": {}
        } }
      } },
      "credentials": { "team": { "adapters": ["chat"] }, "other": { "adapters": ["chat"] } },
      "plugins": {}
    }"#;

    fn catalog() -> CatalogSnapshot {
        catalog_with(&[])
    }

    /// The catalog with the project's files, by path, as the host holds them;
    /// `chat`'s one schema is what each credential reaches.
    fn catalog_with(files: &[(&str, &str)]) -> CatalogSnapshot {
        let mut catalog: Json = serde_json::from_str(CATALOG).unwrap();
        let schema = catalog["adapters"]["chat"]["schemas"][""].clone();
        catalog["adapters"]["chat"]["schemas"] = json!({ "team": schema, "other": schema });
        catalog["files"] = files.iter().map(|(path, source)| (path.to_string(), json!({ "source": source }))).collect::<serde_json::Map<_, _>>().into();
        CatalogSnapshot::load(&catalog.to_string()).unwrap()
    }

    fn fits_with(files: &[(&str, &str)], source: &str, function: &str, args: &[Json]) -> Result<(), FireRefusal> {
        fire_fits(&FireTarget { source, function, exported: false }, &catalog_with(files), args)
    }

    fn object(pairs: Json) -> Json {
        value(env::decode(&json!(["o", pairs])).unwrap())
    }

    const TYPES: &str = "type Stage = <\"A\" | \"B\">\nexport node Charge {\n  id: <text>\n}\nexport node Payment extends Charge {\n  amount: <number>\n  stage: <Stage>\n}\n";

    /// A descriptor as a park writes it: the engine's own serialiser, so
    /// these cases cannot drift from the saved form.
    fn saved(binding: Binding) -> Json {
        crate::run::with_bare_run("", |run| env::encode_plain(&crate::park::serialize_alone(run, &binding).unwrap()))
    }

    fn value(value: Js) -> Json {
        saved(Binding::Value(ValueBinding { value, trail: None, many: false }))
    }

    /// A `record_type` record read off `chat` through the credential
    /// `credential`, by a connection the firing file calls `connection`.
    fn record(connection: &str, credential: &str, record_type: &str) -> Json {
        let graph = Rc::new(InstanceBinding {
            name: connection.into(),
            adapter_slug: "chat".into(),
            credential_name: Some(credential.into()),
            construction_config: Vec::new(),
            schema: None,
        });
        let read = Rc::new(crate::traverse::Read {
            instance: crate::host::Instance { id: "i1".into(), methods: Rc::new(Vec::new()) },
            adapter_type: "chat".into(),
            graph,
            start_surface_type: None,
            incoming: false,
            edge_properties: false,
            streams: false,
            raw: false,
        });
        let position = Position::stable("chat", Some(record_type.into()), "r1".into(), Js::Undefined).to_js();
        saved(Binding::Landed(Rc::new(Landed::new(position, None, read))))
    }

    fn fits(source: &str, function: &str, args: &[Json]) -> Result<(), FireRefusal> {
        fire_fits(&FireTarget { source, function, exported: false }, &catalog(), args)
    }

    fn misfit(result: Result<(), FireRefusal>) -> String {
        match result {
            Err(FireRefusal::Misfit(message)) => message,
            other => panic!("not a misfit: {other:?}"),
        }
    }

    fn missing(result: Result<(), FireRefusal>) -> String {
        match result {
            Err(FireRefusal::Missing(message)) => message,
            other => panic!("not missing: {other:?}"),
        }
    }

    const CHAT: &str = "import { chat } from adapters\nimport { team } from credentials\n";

    #[test]
    fn a_function_that_is_gone_is_missing() {
        let message = missing(fits("function Other(a: <text>) {\n}\n", "Decide", &[value(Js::str("x"))]));
        assert_eq!(message, "there is no function Decide in its file");
    }

    #[test]
    fn a_listen_block_is_missing() {
        let source = format!("{CHAT}c = connect chat using team\nlisten to c-[:Company]-> fire Decide {{\n}}\n");
        let message = missing(fits(&source, "Decide", &[record("c", "team", "Company")]));
        assert_eq!(message, "there is no function Decide in its file (a listen's own block is fired only by that listen)");
    }

    #[test]
    fn a_text_that_does_not_parse_is_missing() {
        let message = missing(fits("function (", "Decide", &[]));
        assert!(message.starts_with("Decide's file does not parse: "), "{message}");
    }

    #[test]
    fn too_few_arguments_misfit() {
        let message = misfit(fits("function Decide(a: <text>, b: <text>) {\n}\n", "Decide", &[value(Js::str("x"))]));
        assert_eq!(message, "Decide takes 2 arguments, and 1 arrived");
    }

    #[test]
    fn text_fits_text() {
        assert_eq!(fits("function Decide(a: <text>) {\n}\n", "Decide", &[value(Js::str("x"))]), Ok(()));
    }

    #[test]
    fn text_does_not_fit_number() {
        let message = misfit(fits("function Decide(n: <number>) {\n}\n", "Decide", &[value(Js::str("x"))]));
        assert_eq!(message, "Decide's parameter `n` takes a number, and text arrived");
    }

    #[test]
    fn an_option_outside_the_declared_set_misfits() {
        let source = "type Stage = <\"A\" | \"B\">\nfunction Decide(s: <Stage>) {\n}\n";
        assert_eq!(fits(source, "Decide", &[value(Js::str("A"))]), Ok(()));
        let message = misfit(fits(source, "Decide", &[value(Js::str("Qualified"))]));
        assert_eq!(message, "Decide's parameter `s` takes one of \"A\", \"B\", and \"Qualified\" arrived");
    }

    #[test]
    fn a_choice_holding_a_quote_is_matched_by_the_value_and_named_as_a_literal() {
        let source = "type Nails = <\"6\\\" nails\" | \"B\">\nfunction Decide(s: <Nails>) {\n}\n";
        assert_eq!(fits(source, "Decide", &[value(Js::str("6\" nails"))]), Ok(()));
        let message = misfit(fits(source, "Decide", &[value(Js::str("6\" bolts"))]));
        assert_eq!(message, "Decide's parameter `s` takes one of \"6\\\" nails\", \"B\", and \"6\\\" bolts\" arrived");
    }

    #[test]
    fn an_absent_value_misfits_a_required_parameter() {
        let message = misfit(fits("function Decide(a: <text>) {\n}\n", "Decide", &[value(Js::Null)]));
        assert_eq!(message, "Decide's parameter `a` takes text, and no value arrived");
    }

    /// `<text | null>`: an absent value fits a parameter that may be absent,
    /// as it does a record key that may be left out; any other value is
    /// still judged against the type.
    #[test]
    fn an_absent_value_fits_a_parameter_that_may_be_absent() {
        let source = "type Stage = <\"A\" | \"B\">\nfunction Decide(a: <text | null>, s: <Stage | null>) {\n}\n";
        assert_eq!(fits(source, "Decide", &[value(Js::Null), value(Js::Null)]), Ok(()));
        assert_eq!(fits(source, "Decide", &[value(Js::str("x")), value(Js::str("A"))]), Ok(()));
        let message = misfit(fits(source, "Decide", &[value(Js::str("x")), value(Js::str("Qualified"))]));
        assert_eq!(message, "Decide's parameter `s` takes one of \"A\", \"B\", and \"Qualified\" arrived");
        let declared = format!("{CHAT}crm = connect chat using team\nfunction Decide(c: <crm-[:Company]-> | null>) {{\n}}\n");
        assert_eq!(fits(&declared, "Decide", &[value(Js::Null)]), Ok(()));
        assert_eq!(fits(&declared, "Decide", &[record("crm", "team", "Company")]), Ok(()));
        let message = misfit(fits(&declared, "Decide", &[record("crm", "team", "Deal")]));
        assert_eq!(message, "Decide's parameter `c` takes a Company record of `crm`, and a Deal record arrived");
    }

    /// `<(number | null)[]>`: a list whose members may be absent takes a
    /// `null` member, written in place or through an alias; `<number[]>`
    /// does not, as the checker refuses it (0.17.1).
    #[test]
    fn a_list_whose_members_may_be_absent_takes_a_null_member() {
        let list = || value(Js::array(vec![Js::Number(1.0), Js::Null, Js::Number(3.0)]));
        let source = "type Score = <number | null>\ntype NL = <Score[]>\nfunction Sum(a: <(number | null)[]>, b: <NL>, c: <(Score)[]>) {\n}\nfunction Strict(a: <number[]>) {\n}\n";
        assert_eq!(fits(source, "Sum", &[list(), list(), list()]), Ok(()));
        let message = misfit(fits(source, "Strict", &[list()]));
        assert_eq!(message, "Strict's parameter `a`, item 1, takes a number, and no value arrived");
        let wrong = value(Js::array(vec![Js::str("x")]));
        assert!(fits(source, "Sum", &[wrong, list(), list()]).is_err());
    }

    /// A node's field typed by an alias is judged as the type written in
    /// place there: `<Score>` as `<number | null>`, `<T>` as `<Stage>`.
    #[test]
    fn a_node_field_typed_by_an_alias_is_judged_as_its_type_in_place() {
        let in_place = "type Stage = <\"A\" | \"B\">\nnode D {\n  s: <number | null>\n  t: <Stage>\n}\nfunction Decide(d: <D>) {\n}\n";
        let aliased = "type Stage = <\"A\" | \"B\">\ntype Score = <number | null>\ntype T = <Stage>\nnode D {\n  s: <Score>\n  t: <T>\n}\nfunction Decide(d: <D>) {\n}\n";
        for (arrived, fit) in [(json!([["s", 3], ["t", "A"]]), true), (json!([["t", "B"]]), true), (json!([["s", "3"], ["t", "A"]]), false), (json!([["s", 3], ["t", "Q"]]), false)] {
            let [place, alias] = [in_place, aliased].map(|source| fits(source, "Decide", &[object(arrived.clone())]));
            assert_eq!(place.is_ok(), fit, "{arrived}: {place:?}");
            assert_eq!(format!("{alias:?}"), format!("{place:?}"), "{arrived}");
        }
    }

    /// A union's member written as an alias of a record type is judged as
    /// the record type written in place.
    #[test]
    fn a_union_member_written_as_an_alias_is_the_record_in_place() {
        let source = |member: &str| format!("{CHAT}crm = connect chat using team\ntype Co = <crm-[:Company]->>\ntype Co2 = <Co>\nfunction Decide(c: <{member} | crm-[:Channel]->>) {{\n}}\n");
        for arrived in ["Company", "Channel", "Deal"] {
            let place = fits(&source("crm-[:Company]->"), "Decide", &[record("crm", "team", arrived)]);
            assert_eq!(place.is_ok(), arrived != "Deal", "{arrived}: {place:?}");
            for alias in ["Co", "Co2"] {
                assert_eq!(format!("{:?}", fits(&source(alias), "Decide", &[record("crm", "team", arrived)])), format!("{place:?}"), "{alias} {arrived}");
            }
        }
    }

    #[test]
    fn a_record_fits_its_own_type_and_no_other() {
        let source = format!("{CHAT}crm = connect chat using team\nfunction Decide(c: <crm-[:Company]->>) {{\n}}\n");
        assert_eq!(fits(&source, "Decide", &[record("crm", "team", "Company")]), Ok(()));
        let message = misfit(fits(&source, "Decide", &[record("crm", "team", "Deal")]));
        assert_eq!(message, "Decide's parameter `c` takes a Company record of `crm`, and a Deal record arrived");
    }

    #[test]
    fn a_record_fits_another_files_connection_to_the_same_system() {
        let library = format!("{CHAT}c = connect chat using team\nexport function Decide(company: <c-[:Company]->>) {{\n}}\n");
        let fired = |connection: &str, credential: &str| fire_fits(&FireTarget { source: &library, function: "Decide", exported: true }, &catalog(), &[record(connection, credential, "Company")]);
        assert_eq!(fired("crm", "team"), Ok(()), "the caller's `crm` and the library's `c` connect one system");
        let message = misfit(fired("c", "other"));
        assert_eq!(message, "Decide's parameter `company` takes a Company record of `c`, and a Company record of another system arrived");
    }

    #[test]
    fn a_function_no_longer_exported_is_missing_from_outside() {
        let source = "function Decide(a: <text>) {\n}\n";
        let from = |exported: bool| fire_fits(&FireTarget { source, function: "Decide", exported }, &catalog(), &[value(Js::str("x"))]);
        assert_eq!(missing(from(true)), "Decide is no longer exported from its file");
        assert_eq!(from(false), Ok(()));
    }

    #[test]
    fn a_node_list_and_object_are_judged_by_what_they_hold() {
        let source = "node Payment {\n  id: <text>\n  amount: <number>\n}\nfunction Decide(p: <Payment>, tags: <text[]>, o: <{ n: number, note?: text }>) {\n}\n";
        let payment = || value(env::decode(&json!(["o", [["id", "p1"], ["amount", 3]]])).unwrap());
        let tags = |items: Json| value(env::decode(&json!(["l", items])).unwrap());
        let object = || value(env::decode(&json!(["o", [["n", 1]]])).unwrap());
        assert_eq!(fits(source, "Decide", &[payment(), tags(json!(["a", "b"])), object()]), Ok(()));
        let message = misfit(fits(source, "Decide", &[value(env::decode(&json!(["o", [["id", "p1"]]])).unwrap()), tags(json!(["a"])), object()]));
        assert_eq!(message, "Decide's parameter `p` takes a Payment, and what arrived does not fit it: `amount` is missing (a number)");
        let message = misfit(fits(source, "Decide", &[payment(), tags(json!(["a", 2])), object()]));
        assert_eq!(message, "Decide's parameter `tags`, item 1, takes text, and a number arrived");
        let message = misfit(fits(source, "Decide", &[payment(), tags(json!([])), value(env::decode(&json!(["o", [["note", "x"]]])).unwrap())]));
        assert_eq!(message, "Decide's parameter `o`, key `n`, takes a number, and no value arrived");
    }

    /// `chat` as a module released for 0.18.2 describes it: each type keyed
    /// by the module's own id, which is not the name it shows.
    const KEYED: &str = r#"{
      "adapters": { "chat": {
        "constructionArgs": [{ "kind": "credential", "name": "credentials", "required": true }],
        "schemas": { "team": {
          "positions": {
            "cmp": { "displayName": "Company", "properties": { "Name": "text" }, "edges": {} },
            "dl": { "displayName": "Deal", "properties": { "Name": "text" }, "edges": {} }
          },
          "collections": { "Companies": { "target": "cmp" }, "Deals": { "target": "dl" } },
          "writableRoots": {}
        } }
      } },
      "credentials": { "team": { "adapters": ["chat"] } },
      "plugins": {}
    }"#;

    /// A record stamped by its type's key fits, and so does one stamped by
    /// the name its type shows: a run parked before 0.18.2 holds that, and
    /// the tool's manual unit stamps each invocation so.
    #[test]
    fn a_record_stamped_by_its_key_or_the_name_its_type_shows_fits_a_parameter_typed_by_its_collection() {
        let source = format!("{CHAT}crm = connect chat using team\nfunction Decide(c: <crm-[:Companies]->>) {{\n}}\n");
        let keyed = CatalogSnapshot::load(KEYED).unwrap();
        let fired = |stamp: &str| fire_fits(&FireTarget { source: &source, function: "Decide", exported: false }, &keyed, &[record("crm", "team", stamp)]);
        assert_eq!(fired("cmp"), Ok(()), "stamped by its key");
        assert_eq!(fired("Company"), Ok(()), "stamped by the name its type shows");
        assert_eq!(misfit(fired("dl")), "Decide's parameter `c` takes a Company record of `crm`, and a Deal record arrived");
    }

    #[test]
    fn a_descriptor_of_an_unexpected_kind_misfits_and_never_panics() {
        let source = "function Decide(a: <text>) {\n}\n";
        assert_eq!(misfit(fits(source, "Decide", &[json!({ "kind": "value" })])), "Decide's parameter `a` arrived in a form this engine cannot read");
        assert_eq!(misfit(fits(source, "Decide", &[json!(["o", [["kind", "closure"]]])])), "Decide's parameter `a` takes text, and a closure arrived");
        assert_eq!(misfit(fits(source, "Decide", &[json!(7)])), "Decide's parameter `a` takes text, and a descriptor of no kind arrived");
    }

    #[test]
    fn a_node_imported_from_another_file_is_judged_by_its_fields_and_its_base() {
        let source = "import { Payment } from \"types\"\nfunction Decide(p: <Payment>) {\n}\n";
        let files = [("types", TYPES)];
        assert_eq!(fits_with(&files, source, "Decide", &[object(json!([["id", "p1"], ["amount", 3], ["stage", "A"]]))]), Ok(()));
        let message = misfit(fits_with(&files, source, "Decide", &[object(json!([["id", 7], ["amount", "3"], ["stage", "A"]]))]));
        assert_eq!(message, "Decide's parameter `p` takes a Payment, and what arrived does not fit it: `id` is a number, not text; `amount` is text, not a number");
    }

    #[test]
    fn an_option_set_another_file_declares_judges_the_field_of_its_node() {
        let source = "import { Payment } from \"types\"\nfunction Decide(p: <Payment>) {\n}\n";
        let message = misfit(fits_with(&[("types", TYPES)], source, "Decide", &[object(json!([["id", "p1"], ["amount", 3], ["stage", "Q"]]))]));
        assert_eq!(message, "Decide's parameter `p` takes a Payment, and what arrived does not fit it: `stage` is text, not one of \"A\", \"B\"");
    }

    #[test]
    fn an_aliased_import_resolves_to_the_name_its_file_declares() {
        let source = "import { Payment as Paid } from \"types\"\nfunction Decide(p: <Paid>) {\n}\n";
        let files = [("types", TYPES)];
        assert_eq!(fits_with(&files, source, "Decide", &[object(json!([["id", "p1"], ["amount", 3], ["stage", "B"]]))]), Ok(()));
        let message = misfit(fits_with(&files, source, "Decide", &[object(json!([["id", "p1"], ["stage", "B"]]))]));
        assert_eq!(message, "Decide's parameter `p` takes a Paid, and what arrived does not fit it: `amount` is missing (a number)");
    }

    #[test]
    fn a_node_extending_a_base_imported_from_another_file_judges_the_bases_fields() {
        let source = "import { Charge } from \"types\"\nnode Refund extends Charge {\n  reason: <text>\n}\nfunction Decide(r: <Refund>) {\n}\n";
        let files = [("types", TYPES)];
        assert_eq!(fits_with(&files, source, "Decide", &[object(json!([["id", "c1"], ["reason", "late"]]))]), Ok(()));
        let message = misfit(fits_with(&files, source, "Decide", &[object(json!([["id", 7], ["reason", "late"]]))]));
        assert_eq!(message, "Decide's parameter `r` takes a Refund, and what arrived does not fit it: `id` is a number, not text");
    }

    #[test]
    fn an_import_from_a_file_that_is_not_there_misfits_naming_the_file() {
        let payment = object(json!([["id", "p1"], ["amount", 3], ["stage", "A"]]));
        let message = misfit(fits_with(&[], "import { Payment } from \"types\"\nfunction Decide(p: <Payment>) {\n}\n", "Decide", &[payment]));
        assert_eq!(message, "Decide's parameter `p` takes `Payment`, which its file imports from \"types\", and there is no file \"types\"");
        let source = "import { Charge } from \"types\"\nnode Refund extends Charge {\n  reason: <text>\n}\nfunction Decide(r: <Refund>) {\n}\n";
        let message = misfit(fits(source, "Decide", &[object(json!([["id", "c1"], ["reason", "late"]]))]));
        assert_eq!(message, "Decide's parameter `r` takes `Refund`, which extends `Charge`, which its file imports from \"types\", and there is no file \"types\"");
    }

    #[test]
    fn an_import_from_a_file_that_does_not_parse_misfits() {
        let source = "import { Payment } from \"types\"\nfunction Decide(p: <Payment>) {\n}\n";
        let message = misfit(fits_with(&[("types", "node {")], source, "Decide", &[object(json!([["id", "p1"]]))]));
        assert!(message.starts_with("Decide's parameter `p` takes `Payment`, which its file imports from \"types\", and \"types\" does not parse: "), "{message}");
    }

    #[test]
    fn a_name_the_other_file_does_not_export_misfits() {
        // A file exports only its functions and nodes: an option set or a
        // connection is never another file's to import.
        let files = [("types", TYPES)];
        let message = misfit(fits_with(&files, "import { Stage } from \"types\"\nfunction Decide(s: <Stage>) {\n}\n", "Decide", &[value(Js::str("A"))]));
        assert_eq!(message, "Decide's parameter `s` takes `Stage`, which its file imports from \"types\", and \"types\" does not export `Stage`");
        let message = misfit(fits_with(&files, "import { Gone } from \"types\"\nfunction Decide(g: <Gone>) {\n}\n", "Decide", &[object(json!([]))]));
        assert_eq!(message, "Decide's parameter `g` takes `Gone`, which its file imports from \"types\", and \"types\" does not declare `Gone`");
    }

    #[test]
    fn a_record_of_a_connection_another_file_makes_misfits() {
        let library = format!("{CHAT}crm = connect chat using team\nexport node Marker {{\n  id: <text>\n}}\n");
        let source = "import { crm } from \"lib\"\nfunction Decide(c: <crm-[:Company]->>) {\n}\n";
        let message = misfit(fits_with(&[("lib", &library)], source, "Decide", &[record("crm", "team", "Company")]));
        assert_eq!(message, "Decide's parameter `c` takes a record of `crm`, which its file imports from \"lib\", and \"lib\" does not export `crm`");
    }

    #[test]
    fn a_record_fits_a_parameter_named_by_its_collection() {
        let source = format!("{CHAT}c = connect chat using team\nfunction Decide(ch: <c-[:Channels]->>) {{\n}}\n");
        assert_eq!(fits(&source, "Decide", &[record("c", "team", "Channel")]), Ok(()));
        let message = misfit(fits(&source, "Decide", &[record("c", "team", "Company")]));
        assert_eq!(message, "Decide's parameter `ch` takes a Channel record of `c`, and a Company record arrived");
    }

    #[test]
    fn a_record_fits_a_node_parameter_structurally() {
        let source = format!("{CHAT}c = connect chat using team\nnode Named {{\n  Name: <text>\n}}\nfunction Decide(n: <Named>) {{\n}}\n");
        assert_eq!(fits(&source, "Decide", &[record("c", "team", "Company")]), Ok(()));
        let message = misfit(fits(&source, "Decide", &[record("c", "team", "Channel")]));
        assert_eq!(message, "Decide's parameter `n` takes a Named, and a Channel record arrived: it has no `Name`");
    }

    #[test]
    fn a_variant_fits_a_union_parameter() {
        let source = format!("{CHAT}c = connect chat using team\nfunction Decide(p: <c-[:Parties]->>) {{\n}}\n");
        assert_eq!(fits(&source, "Decide", &[record("c", "team", "Company")]), Ok(()));
        assert_eq!(fits(&source, "Decide", &[record("c", "team", "Deal")]), Ok(()));
        let message = misfit(fits(&source, "Decide", &[record("c", "team", "Channel")]));
        assert_eq!(message, "Decide's parameter `p` takes a Party record of `c`, and a Channel record arrived");
        // Written as a union of records: a record fits where it fits one.
        let written = format!("{CHAT}c = connect chat using team\nfunction Decide(p: <c-[:Channels]-> | c-[:Companies]->>) {{\n}}\n");
        assert_eq!(fits(&written, "Decide", &[record("c", "team", "Channel")]), Ok(()));
        assert_eq!(fits(&written, "Decide", &[record("c", "team", "Company")]), Ok(()));
        assert!(misfit(fits(&written, "Decide", &[record("c", "team", "Deal")])).ends_with("and a Deal record arrived"));
    }

    /// A type written by a walk of two hops is the type the walk lands on,
    /// as the checker types it: a Deal fits, a Company does not.
    #[test]
    fn a_two_hop_parameter_type_is_judged_as_the_checker_judges_it() {
        let source = format!("{CHAT}c = connect chat using team\nfunction Decide(d: <c-[:Companies]->-[:Deals]->>) {{\n}}\n");
        let program = movement_parser::stmt::parse_program(&source, false).unwrap();
        let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::env_services::EnvZones };
        let refused = movement_checker::check_program(&program, &catalog(), options).into_iter().filter(|d| d.is_error()).map(|d| d.message).collect::<Vec<_>>();
        assert_eq!(refused, Vec::<String>::new());
        assert_eq!(fits(&source, "Decide", &[record("c", "team", "Deal")]), Ok(()));
        let message = misfit(fits(&source, "Decide", &[record("c", "team", "Company")]));
        assert_eq!(message, "Decide's parameter `d` takes a Deal record of `c`, and a Company record arrived");
    }

    /// The run's source, a Company of `c`, and a record read off it with a
    /// wait the run opened on its `Deals`.
    fn off_the_source(run: &crate::run::Run<'_>) -> Binding {
        let graph = Rc::new(InstanceBinding { name: "c".into(), adapter_slug: "chat".into(), credential_name: Some("team".into()), construction_config: Vec::new(), schema: None });
        let read = Rc::new(crate::traverse::Read {
            instance: crate::host::Instance { id: "i1".into(), methods: Rc::new(Vec::new()) },
            adapter_type: "chat".into(),
            graph,
            start_surface_type: None,
            incoming: false,
            edge_properties: false,
            streams: false,
            raw: false,
        });
        let position = Position::stable("chat", Some("Company".into()), "c1".into(), Js::Undefined);
        *run.source.borrow_mut() = Some(Rc::new(crate::run::Source {
            instance: read.instance.clone(),
            adapter_type: "chat".into(),
            instance_name: "c".into(),
            position: position.clone(),
            surface: Js::Undefined,
            read: read.clone(),
        }));
        let landed = Landed::new(position.to_js(), None, read);
        landed.waits.borrow_mut().insert("Deals".into(), "wait-1".into());
        Binding::Landed(Rc::new(landed))
    }

    /// A fire's argument is written so a new run can stand on it alone: the
    /// firing run's trigger, and a record read off the trigger's source,
    /// name the system they belong to (a park leaves that to the run it
    /// resumes), and neither carries the waits the firing run opened.
    #[test]
    fn a_fired_record_names_its_system_and_carries_none_of_the_firing_run_s_waits() {
        let source = format!("{CHAT}c = connect chat using team\nfunction Decide(c: <c-[:Company]->>) {{\n}}\n");
        crate::run::with_bare_run("", |run| {
            let landed = off_the_source(run);
            let plain = |js: Js| crate::env::json_of_js(&js);
            // A park is as it was: the source's record names no read, and keeps its waits.
            let parked = plain(crate::park::serialize_alone(run, &landed).unwrap());
            assert!(parked.get("read").is_none() && parked.get("waits").is_some(), "{parked}");
            for (binding, what) in [(landed, "a record off the source"), (Binding::Event, "the trigger")] {
                let sent = crate::park::serialize_standing_alone(run, &binding).unwrap();
                let json = plain(sent.clone());
                assert_eq!(json["kind"], json!("sourcePosition"), "{what}: {json}");
                assert_eq!(json["read"]["instance"], json!({ "name": "c", "adapterSlug": "chat", "credentialName": "team" }), "{what}: {json}");
                assert!(json.get("waits").is_none(), "{what}: {json}");
                assert_eq!(fits(&source, "Decide", &[env::encode_plain(&sent)]), Ok(()), "{what}");
            }
        });
    }

    /// A record held in a list crosses a fire as it does alone, and `<json>`
    /// takes no list of records (the checker holds `[c]` to it as a misfit).
    #[test]
    fn a_record_in_a_list_crosses_a_fire() {
        crate::run::with_bare_run("", |run| {
            let landed = off_the_source(run);
            let plain = |js: Js| crate::env::json_of_js(&js);
            let list = Binding::Value(ValueBinding { value: Js::array(vec![crate::record::held(landed)]), trail: None, many: false });
            let sent = crate::park::serialize_standing_alone(run, &list).unwrap();
            let json = plain(sent.clone());
            let member = &json["value"]["of"][0]["binding"];
            assert_eq!((&json["kind"], &member["kind"]), (&json!("recordValue"), &json!("sourcePosition")), "{json}");
            assert_eq!(member["read"]["instance"], json!({ "name": "c", "adapterSlug": "chat", "credentialName": "team" }), "{json}");
            assert!(member.get("waits").is_none(), "{json}");
            assert!(matches!(Arrived::of_binding(&sent), Arrived::List(items) if matches!(&items[..], [Arrived::Record { system: Some(_), record_type: Some(_), .. }])));
            let json_param = "function Decide(j: <json>) {\n}\n";
            assert_eq!(misfit(fits(json_param, "Decide", &[env::encode_plain(&sent)])), "Decide's parameter `j` takes any value, and a list arrived");
        });
    }

    fn sent_list(run: &crate::run::Run<'_>, items: Vec<Js>) -> Json {
        let list = Binding::Value(ValueBinding { value: Js::array(items), trail: None, many: false });
        env::encode_plain(&crate::park::serialize_standing_alone(run, &list).unwrap())
    }

    /// A list's member is judged as a record parameter is, by the checker's
    /// type of the member, through every way the list type is written.
    #[test]
    fn a_fired_list_of_records_fits_a_list_of_its_type() {
        let empty = value(Js::array(vec![]));
        crate::run::with_bare_run("", |run| {
            let sent = sent_list(run, vec![crate::record::held(off_the_source(run))]);
            let mut boxed = crate::js::JsObject::new();
            boxed.set("cs".into(), Js::array(vec![crate::record::held(off_the_source(run))]));
            let sent_boxed = env::encode_plain(&crate::park::serialize_standing_alone(run, &Binding::Value(ValueBinding { value: Js::object(boxed), trail: None, many: false })).unwrap());
            let head = format!("{CHAT}c = connect chat using team\ntype Co = <c-[:Company]->>\n");
            for param in ["<c-[:Company]->[]>", "<Co[]>", "<(c-[:Company]-> | null)[]>", "<(c-[:Company]-> | c-[:Deal]->)[]>", "<(Co | null)[]>", "<c-[:Company]->[][]>", "<{ cs: Co[] }>"] {
                let arg = match param {
                    "<{ cs: Co[] }>" => sent_boxed.clone(),
                    "<c-[:Company]->[][]>" => sent_list(run, vec![Js::array(vec![crate::record::held(off_the_source(run))])]),
                    _ => sent.clone(),
                };
                assert_eq!(fits(&format!("{head}function Decide(cs: {param}) {{\n}}\n"), "Decide", &[arg]), Ok(()), "{param}");
            }
            let message = misfit(fits(&format!("{head}function Decide(ds: <c-[:Deal]->[]>) {{\n}}\n"), "Decide", &[sent.clone()]));
            assert_eq!(message, "Decide's parameter `ds`, item 0, takes a Deal record of `c`, and a Company record arrived");
            let message = misfit(fits(&format!("{head}function Decide(b: <{{ cs: c-[:Deal]->[] }}>) {{\n}}\n"), "Decide", &[sent_boxed.clone()]));
            assert_eq!(message, "Decide's parameter `b`, key `cs`, item 0, takes a Deal record of `c`, and a Company record arrived");
            let message = misfit(fits(&format!("{head}function Decide(b: <{{ cs: c-[:Deal]->[] }}>) {{\n}}\n"), "Decide", &[sent_boxed.clone()]));
            assert!(message.ends_with("item 0, takes a Deal record of `c`, and a Company record arrived") && message.contains("key `cs`"), "{message}");
            assert_eq!(fits(&format!("{head}function Decide(cs: <c-[:Company]->[]>) {{\n}}\n"), "Decide", &[empty.clone()]), Ok(()));
            // An absent member fits only a list whose members may be absent.
            let with_null = sent_list(run, vec![crate::record::held(off_the_source(run)), Js::Null]);
            assert_eq!(fits(&format!("{head}function Decide(cs: <(c-[:Company]-> | null)[]>) {{\n}}\n"), "Decide", &[with_null.clone()]), Ok(()));
            let message = misfit(fits(&format!("{head}function Decide(cs: <c-[:Company]->[]>) {{\n}}\n"), "Decide", &[with_null]));
            assert_eq!(message, "Decide's parameter `cs`, item 1, takes a Company record of `c`, and no value arrived");
            // Data is no system's record.
            let message = misfit(fits(&format!("{head}function Decide(cs: <c-[:Company]->[]>) {{\n}}\n"), "Decide", &[value(Js::array(vec![Js::str("x")]))]));
            assert_eq!(message, "Decide's parameter `cs`, item 0, takes a Company record of `c`, and text arrived");
        });
    }

    /// A system's record stands for a declared node in a list by its
    /// structure, as it does for the node alone; a node's data by its fields.
    #[test]
    fn a_fired_list_of_records_fits_a_list_of_a_node_by_structure() {
        let source = format!("{CHAT}c = connect chat using team\nnode Named {{\n  Name: <text>\n}}\nfunction Decide(ns: <Named[]>) {{\n}}\n");
        crate::run::with_bare_run("", |run| {
            let sent = sent_list(run, vec![crate::record::held(off_the_source(run))]);
            assert_eq!(fits(&source, "Decide", &[sent]), Ok(()));
        });
        let channels = value(env::decode(&json!(["l", []])).unwrap());
        assert_eq!(fits(&source, "Decide", &[channels]), Ok(()));
        let named = |name: Json| value(Js::array(vec![env::decode(&json!(["o", [["Name", name]]])).unwrap()]));
        assert_eq!(fits(&source, "Decide", &[named(json!("a"))]), Ok(()));
        let message = misfit(fits(&source, "Decide", &[named(json!(7))]));
        assert_eq!(message, "Decide's parameter `ns`, item 0, takes a Named, and what arrived does not fit it: `Name` is a number, not text");
    }

    /// A library's list of a node another file declares is judged through
    /// the file that declares the node.
    #[test]
    fn a_fired_list_of_an_imported_node_fits() {
        let types = "export node Label {\n  Name: <text>\n}\n";
        let lib = "import { Label } from \"types\"\nexport function decide(ls: <Label[]>) {\n}\n";
        let labels = |name: Json| value(Js::array(vec![env::decode(&json!(["o", [["Name", name]]])).unwrap()]));
        assert_eq!(fits_with(&[("types", types)], lib, "decide", &[labels(json!("a"))]), Ok(()));
        let message = misfit(fits_with(&[("types", types)], lib, "decide", &[labels(json!(7))]));
        assert_eq!(message, "decide's parameter `ls`, item 0, takes a Label, and what arrived does not fit it: `Name` is a number, not text");
    }

    /// A list of two record shapes, as a program holding it in a name may
    /// hand it on, fits a declared list of records whose keys one shape has
    /// and the other adds to, as the checker takes it (TypeScript's rule):
    /// a key the parameter does not name is carried, never judged.
    #[test]
    fn a_list_of_two_record_shapes_fits_a_list_of_the_records_they_share() {
        let source = "function Decide(xs: <{ sku: text }[]>) {\n}\n";
        let xs = value(env::decode(&json!(["l", [["o", [["sku", "a"]]], ["o", [["sku", "b"], ["note", "x"]]]]])).unwrap());
        assert_eq!(fits(source, "Decide", &[xs]), Ok(()));
        let lacking = value(env::decode(&json!(["l", [["o", [["sku", "a"]]], ["o", [["note", "x"]]]]])).unwrap());
        assert!(fits(source, "Decide", &[lacking]).is_err());
    }
}
