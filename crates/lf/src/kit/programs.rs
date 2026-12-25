//! The programs the kit runs: one it writes from the module's own description,
//! reading every collection and following every link, and the author's write
//! programs from the module's folder.
//!
//! The read program reads every record of each collection, every page of it,
//! but reads fields and follows links only of the first few records of each
//! list: a field read off a record can be a call to the module, and reading
//! every field and link of every record would pass the engine's limit on
//! module calls in a run. It returns, for each collection, how many records it
//! read and those first few records, with their fields and links. That stays
//! small, so the run's 64 KiB cut on a returned value never reaches it. A run
//! that read a different number of records, or other values in the first few,
//! differs from the clean run; a wrong value in a later record does not show.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use movement_checker::types::position::shown_name;
use movement_engine::stamp::{Stamped, stamped};
use movement_parser::catalog::types::{InstanceSchema, read_catalog};

use crate::json::Js;

use super::facts::{DeclaredDelivery, Deliveries, ReadFilter};
use super::tool::CREDENTIAL;

pub const READ_FUNCTION: &str = "kit_reads";
pub const NESTED_READ_FUNCTION: &str = "kit_reads_nested";

/// Both programs the kit writes to read: the first, and the second one that is run only for links the first left landing nothing.
pub fn is_read_program(function: &str) -> bool {
    function == READ_FUNCTION || function == NESTED_READ_FUNCTION
}

/// How many links the read program follows away from a collection's record.
const MOST_HOPS: usize = 3;

/// How many records of each list the read program follows links from.
pub const LINKS_FOLLOWED_FROM: usize = 3;

/// The refusal kinds a module declares, by the record type a write of it may be refused on: its description's schema, which keys each type by the module's own id.
#[derive(Default)]
pub struct Refusals {
    schema: Option<InstanceSchema>,
}

/// What a module's description says of a refusal it answered a write with.
#[derive(Debug, PartialEq)]
pub enum Declaration {
    Declared,
    /// Not declared, for the type shown by this name.
    Undeclared { shown: String },
    /// The stamp is a name two types show, so which type it is cannot be said: the engine's message.
    Ambiguous(String),
}

impl Refusals {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn of_schema(schema: InstanceSchema) -> Self {
        Refusals { schema: Some(schema) }
    }

    /// Whether the module declares a refusal of `kind` for the type `stamp` names, the stamp read as the engine reads one.
    pub fn declares(&self, stamp: &str, kind: &str) -> Declaration {
        let Some(schema) = &self.schema else { return Declaration::Undeclared { shown: stamp.to_string() } };
        let key = match stamped(schema, stamp) {
            Stamped::Key(key) => key,
            Stamped::NoType => stamp,
            Stamped::Ambiguous(ambiguous) => return Declaration::Ambiguous(ambiguous.message()),
        };
        let declared = schema.refusals.as_ref().and_then(|refusals| refusals.get(key)).is_some_and(|refusals| refusals.iter().any(|refusal| refusal.kind == kind));
        if declared { Declaration::Declared } else { Declaration::Undeclared { shown: shown_name(schema, key).to_string() } }
    }

    /// What a record stamped `stamp` is known by: the stamp, and, read as the engine reads one, its type's key and the name that type shows. `modules show` names a writable type by the name it shows and the catalog by its key, so a plan made from either finds it. A stamp two types show is only itself.
    pub fn spellings_of_stamp(&self, stamp: &str) -> Vec<String> {
        let mut spellings = vec![stamp.to_string()];
        if let Some(schema) = &self.schema
            && let Stamped::Key(key) = stamped(schema, stamp)
        {
            spellings.extend([key.to_string(), shown_name(schema, key).to_string()]);
        }
        spellings
    }

    pub fn is_empty(&self) -> bool {
        self.schema.as_ref().and_then(|schema| schema.refusals.as_ref()).is_none_or(|refusals| refusals.0.values().all(Vec::is_empty))
    }
}

pub struct ReadPlan {
    pub collections: Vec<CollectionRead>,
    /// The record types a program can create.
    pub writable: Vec<String>,
    /// Links of record types the read program cannot follow.
    pub unfollowed: Vec<Unfollowed>,
    pub refusals: Refusals,
    /// `lf.kit.where`: every walk onto one of these record types is narrowed by its fields, in both read programs.
    pub filters: Vec<ReadFilter>,
}

impl ReadPlan {
    /// Every record type a walk of the read program lands on.
    fn types_read(&self) -> std::collections::BTreeSet<&str> {
        fn walk<'a>(record: &'a RecordRead, out: &mut std::collections::BTreeSet<&'a str>) {
            out.insert(&record.type_name);
            for link in &record.links {
                out.insert(&link.target);
                if let Some(expanded) = &link.expanded {
                    walk(expanded, out);
                }
            }
        }
        let mut read = std::collections::BTreeSet::new();
        self.collections.iter().for_each(|collection| walk(&collection.record, &mut read));
        read
    }
}

/// `plan`, its reads narrowed by `filters`; a filter for a type no walk lands on is refused by name, since it would narrow nothing.
pub fn filtered(plan: ReadPlan, filters: &[ReadFilter]) -> Result<ReadPlan, String> {
    let read = plan.types_read();
    if let Some(unread) = filters.iter().find(|filter| !read.contains(filter.type_name.as_str())) {
        let read: Vec<&str> = read.into_iter().collect();
        return Err(format!("lf.kit.where names {}, which no walk of the kit's read program lands on (it reads: {}): name a record type a collection or a link leads to", unread.type_name, read.join(", ")));
    }
    Ok(ReadPlan { filters: filters.to_vec(), ..plan })
}

/// `Cell == "A1"`, or with `record` given, `r.Cell == "A1"`: the fields of a filter as a hop's WHERE names them, all of them to hold.
pub fn condition(filter: &ReadFilter, record: Option<&str>) -> String {
    let literal = |value: &serde_json::Value| match value {
        // Inside a walk the words are CAPS.
        serde_json::Value::Bool(true) => "TRUE".to_string(),
        serde_json::Value::Bool(false) => "FALSE".to_string(),
        other => other.to_string(),
    };
    let of = record.map(|record| format!("{record}.")).unwrap_or_default();
    filter.fields.iter().map(|(field, value)| format!("{of}{} == {}", name(field), literal(value))).collect::<Vec<_>>().join(" AND ")
}

pub struct CollectionRead {
    pub name: String,
    pub record: RecordRead,
}

#[derive(Clone)]
pub struct RecordRead {
    pub type_name: String,
    pub fields: Vec<String>,
    pub links: Vec<LinkRead>,
}

#[derive(Clone)]
pub struct LinkRead {
    pub name: String,
    pub target: String,
    /// `None` where the target type is read in full elsewhere in the plan.
    pub expanded: Option<RecordRead>,
}

pub struct Unfollowed {
    pub type_name: String,
    pub link: String,
    pub why: String,
}

pub struct WriteProgram {
    pub function: String,
    pub source: String,
}

pub struct ConnectLine<'a> {
    pub module: &'a str,
    /// Written after `using kit_test`, such as `{ base: "Ops" }`.
    pub with: Option<&'a str>,
}

struct TypeShape {
    fields: Vec<String>,
    /// Readable edges only: name and target.
    edges: Vec<(String, String)>,
}

struct Shapes {
    /// In the order the description lists them.
    order: Vec<String>,
    types: HashMap<String, TypeShape>,
    /// Readable collections only: name and target.
    collections: Vec<(String, String)>,
    writable: Vec<String>,
    /// Targets of collections and edges a program can listen to but not read: what a webhook or a poll delivers.
    listened: Vec<String>,
}

/// Can be listened to and cannot be read: what only a listen reaches.
fn only_listened(entry: &Js) -> bool {
    Js::is_false(entry.get("readable")) && Js::is_true(entry.get("listenable"))
}

/// From `modules show <module> --json`, for a module that describes its own types.
pub fn read_plan_of_module(show: &Js) -> Result<ReadPlan, String> {
    let source = show.get("schema").and_then(|s| s.get("source")).and_then(Js::as_str);
    if source != Some("module") {
        let why = show.get("schema").and_then(|s| s.get("why")).and_then(Js::as_str).map(|why| format!(": {why}")).unwrap_or_default();
        return Err(format!("the module's types were not read from the module (schema.source is {}){why}", source.unwrap_or("missing")));
    }
    let mut shapes = Shapes { order: vec![], types: HashMap::new(), collections: vec![], writable: vec![], listened: vec![] };
    for record in list(show, "records")? {
        let name = text(record, "name", "a record")?;
        let fields = list(record, "fields")?.iter().map(|f| text(f, "name", "a field")).collect::<Result<_, _>>()?;
        for edge in list(record, "edges")?.iter().filter(|e| only_listened(e)) {
            shapes.listened.push(text(edge, "target", "an edge")?);
        }
        let edges = list(record, "edges")?
            .iter()
            .filter(|e| !Js::is_false(e.get("readable")))
            .map(|e| Ok((text(e, "name", "an edge")?, text(e, "target", "an edge")?)))
            .collect::<Result<_, String>>()?;
        shapes.order.push(name.clone());
        shapes.types.insert(name, TypeShape { fields, edges });
    }
    for collection in list(show, "collections")?.iter().filter(|c| only_listened(c)) {
        shapes.listened.push(text(collection, "target", "a collection")?);
    }
    for collection in list(show, "collections")?.iter().filter(|c| !Js::is_false(c.get("readable"))) {
        shapes.collections.push((text(collection, "name", "a collection")?, text(collection, "target", "a collection")?));
    }
    for write in list(show, "writes")? {
        let target = text(write, "target", "a write")?;
        if !shapes.writable.contains(&target) {
            shapes.writable.push(target);
        }
    }
    Ok(plan_of(&shapes))
}

/// The one schema the kit's project describes the module's types in.
fn schema_of_catalog<'a>(snapshot: &'a Js, adapter: &str) -> Result<&'a Js, String> {
    let entry = snapshot.get("adapters").and_then(|a| a.get(adapter)).ok_or_else(|| format!("the catalog has no connection {adapter}"))?;
    let Some(Js::Obj(schemas)) = entry.get("schemas") else { return Err(format!("the catalog's {adapter} has no schemas")) };
    // The kit's project holds one credential and at most one connection argument, so any schema besides the credential's own is the one a pinned entry position (`{ base: "Ops" }`) was described in, and the programs read through it.
    let pinned: Vec<&Js> = schemas.iter().filter(|(key, _)| key.as_str() != CREDENTIAL).map(|(_, schema)| schema).collect();
    match (pinned.as_slice(), schemas.get(CREDENTIAL)) {
        ([one], _) => Ok(*one),
        ([], Some(schema)) => Ok(schema),
        ([], None) => Err(format!("the catalog's {adapter} has no schema for the credential {CREDENTIAL}")),
        (many, _) => Err(format!("the catalog's {adapter} describes {} connections besides the credential {CREDENTIAL}'s own; the kit expected at most one", many.len())),
    }
}

/// The refusal kinds the module declares, for every type its schema holds, read or only written: the declaration the engine judges a refusal against (`InstanceSchema.refusals`).
pub fn refusals_of_catalog(snapshot: &Js, adapter: &str) -> Result<Refusals, String> {
    let schema = read_catalog(&schema_of_catalog(snapshot, adapter)?.to_json())?;
    Ok(Refusals::of_schema(schema))
}

/// From `catalog --json`, for a module whose types come from the connected account.
/// `adapter` is the connection's key under `adapters`.
pub fn read_plan_of_catalog(snapshot: &Js, adapter: &str) -> Result<ReadPlan, String> {
    let schema = schema_of_catalog(snapshot, adapter)?;
    let mut shapes = Shapes { order: vec![], types: HashMap::new(), collections: vec![], writable: vec![], listened: vec![] };
    if let Some(Js::Obj(positions)) = schema.get("positions") {
        for (name, position) in positions {
            let fields = match position.get("properties") {
                Some(Js::Obj(properties)) => properties.keys().cloned().collect(),
                _ => vec![],
            };
            if let Some(Js::Obj(edges)) = position.get("edges") {
                for (_, edge) in edges.iter().filter(|(_, e)| only_listened(e)) {
                    shapes.listened.push(text(edge, "target", "an edge")?);
                }
            }
            let edges = match position.get("edges") {
                Some(Js::Obj(edges)) => edges
                    .iter()
                    .filter(|(_, e)| !Js::is_false(e.get("readable")))
                    .map(|(edge, e)| Ok((edge.clone(), text(e, "target", "an edge")?)))
                    .collect::<Result<_, String>>()?,
                _ => vec![],
            };
            shapes.order.push(name.clone());
            shapes.types.insert(name.clone(), TypeShape { fields, edges });
        }
    }
    if let Some(Js::Obj(collections)) = schema.get("collections") {
        for (_, collection) in collections.iter().filter(|(_, c)| only_listened(c)) {
            shapes.listened.push(text(collection, "target", "a collection")?);
        }
        for (name, collection) in collections.iter().filter(|(_, c)| !Js::is_false(c.get("readable"))) {
            shapes.collections.push((name.clone(), text(collection, "target", "a collection")?));
        }
    }
    if let Some(Js::Obj(roots)) = schema.get("writableRoots") {
        shapes.writable = roots.keys().cloned().collect();
    }
    Ok(ReadPlan { refusals: refusals_of_catalog(snapshot, adapter)?, ..plan_of(&shapes) })
}

fn list<'a>(value: &'a Js, key: &str) -> Result<&'a [Js], String> {
    value.get(key).and_then(Js::as_array).ok_or_else(|| format!("the module's description has no list {key}"))
}

fn text(value: &Js, key: &str, what: &str) -> Result<String, String> {
    value.get(key).and_then(Js::as_str).map(str::to_string).ok_or_else(|| format!("{what} in the module's description has no {key}"))
}

#[derive(PartialEq)]
enum Expander {
    Collection(String),
    Link { from: String, link: String },
}

/// Breadth first from every collection: each type is read in full where it is
/// first reached, and its links followed there, up to `MOST_HOPS` away.
fn plan_of(shapes: &Shapes) -> ReadPlan {
    let mut reached: HashMap<&str, (Expander, usize)> = HashMap::new();
    let mut queue = VecDeque::new();
    for (name, target) in &shapes.collections {
        if !reached.contains_key(target.as_str()) {
            reached.insert(target, (Expander::Collection(name.clone()), 0));
            queue.push_back(target.as_str());
        }
    }
    while let Some(type_name) = queue.pop_front() {
        let hops = reached[type_name].1;
        let Some(shape) = shapes.types.get(type_name).filter(|_| hops < MOST_HOPS) else { continue };
        for (link, target) in &shape.edges {
            if !reached.contains_key(target.as_str()) {
                reached.insert(target, (Expander::Link { from: type_name.to_string(), link: link.clone() }, hops + 1));
                queue.push_back(target.as_str());
            }
        }
    }

    let read = |type_name: &str, hops: usize| record_read(shapes, &reached, type_name, hops);
    let collections = shapes
        .collections
        .iter()
        .map(|(name, target)| {
            let first = reached.get(target.as_str()).is_some_and(|(by, _)| *by == Expander::Collection(name.clone()));
            let record = if first { read(target, 0) } else { RecordRead { links: vec![], ..read(target, MOST_HOPS) } };
            CollectionRead { name: name.clone(), record }
        })
        .collect();
    // The kit does not exercise listening, so a type only a listen reaches has no link a program could be asked to follow.
    let listened = reachable_from(shapes, shapes.listened.iter().map(String::as_str));
    let mut unfollowed = Vec::new();
    for type_name in &shapes.order {
        let why = match reached.get(type_name.as_str()) {
            None if listened.contains(type_name.as_str()) => continue,
            None => format!("no collection reaches {type_name}"),
            Some((_, hops)) if *hops >= MOST_HOPS => format!("{type_name} is more than {MOST_HOPS} links from every collection"),
            Some(_) => continue,
        };
        for (link, _) in &shapes.types[type_name].edges {
            unfollowed.push(Unfollowed { type_name: type_name.clone(), link: link.clone(), why: why.clone() });
        }
    }
    ReadPlan { collections, writable: shapes.writable.clone(), unfollowed, refusals: Refusals::new(), filters: Vec::new() }
}

/// Every type reached from `starts` along readable edges, the starts included.
fn reachable_from<'a>(shapes: &'a Shapes, starts: impl Iterator<Item = &'a str>) -> std::collections::HashSet<&'a str> {
    let mut seen: std::collections::HashSet<&str> = starts.collect();
    let mut queue: VecDeque<&str> = seen.iter().copied().collect();
    while let Some(type_name) = queue.pop_front() {
        for (_, target) in shapes.types.get(type_name).map(|shape| shape.edges.as_slice()).unwrap_or_default() {
            if seen.insert(target.as_str()) {
                queue.push_back(target.as_str());
            }
        }
    }
    seen
}

fn record_read(shapes: &Shapes, reached: &HashMap<&str, (Expander, usize)>, type_name: &str, hops: usize) -> RecordRead {
    let Some(shape) = shapes.types.get(type_name) else { return RecordRead { type_name: type_name.to_string(), fields: vec![], links: vec![] } };
    let links = if hops >= MOST_HOPS {
        vec![]
    } else {
        shape
            .edges
            .iter()
            .map(|(link, target)| {
                let expands_here = reached.get(target.as_str()).is_some_and(|(by, _)| matches!(by, Expander::Link { from, link: via } if from == type_name && via == link));
                LinkRead { name: link.clone(), target: target.clone(), expanded: expands_here.then(|| record_read(shapes, reached, target, hops + 1)) }
            })
            .collect()
    };
    // A link is what coverage looks for, so a field of the same name gives way to it.
    let fields = shape.fields.iter().filter(|field| !links.iter().any(|l: &LinkRead| &l.name == *field)).cloned().collect();
    RecordRead { type_name: type_name.to_string(), fields, links }
}

/// The second, small read program: for each link of a record type that landed nothing in the first run, that link alone, on the few records of that type a link from another walked type reaches (a link only nested records have: a root entry has no parent).
pub struct NestedRead {
    pub collections: Vec<CollectionRead>,
    /// The links it reads, as (record type, link).
    pub reads: Vec<(String, String)>,
    /// The first read's, so a walk onto a filtered type is narrowed in the second read too.
    pub filters: Vec<ReadFilter>,
}

impl NestedRead {
    pub fn describe(&self) -> String {
        let links: Vec<String> = self.reads.iter().map(|(type_name, link)| format!("{link} of {type_name}")).collect();
        format!("second read, for links that only nested records have: {}", links.join(", "))
    }
}

/// A link of `from` the second read goes through to reach records of `target`, and the links of `target` it reads there.
struct Via {
    from: String,
    link: String,
    target: String,
    wanted: Vec<LinkRead>,
}

/// `unlanded` is every (record type, link) the first run followed and found no value for. A type no other walked link reaches gets no second read for its links.
pub fn nested_read(plan: &ReadPlan, unlanded: &std::collections::BTreeSet<(String, String)>) -> Option<NestedRead> {
    fn nodes<'a>(record: &'a RecordRead, out: &mut Vec<&'a RecordRead>) {
        out.push(record);
        for expanded in record.links.iter().filter_map(|link| link.expanded.as_ref()) {
            nodes(expanded, out);
        }
    }
    let mut walked = Vec::new();
    for collection in &plan.collections {
        nodes(&collection.record, &mut walked);
    }
    let mut vias = Vec::new();
    let types: std::collections::BTreeSet<&String> = unlanded.iter().map(|(type_name, _)| type_name).collect();
    for target in types {
        let wanted: Vec<LinkRead> = unlanded
            .iter()
            .filter(|(type_name, _)| type_name == target)
            .filter_map(|(_, link)| walked.iter().filter(|node| &node.type_name == target).flat_map(|node| &node.links).find(|l| &l.name == link))
            .map(|link| LinkRead { expanded: None, ..link.clone() })
            .collect();
        let reached_through = walked.iter().find_map(|node| node.links.iter().find(|link| &link.target == target && !unlanded.contains(&(node.type_name.clone(), link.name.clone()))).map(|link| (node.type_name.clone(), link.name.clone())));
        if let (Some((from, link)), false) = (reached_through, wanted.is_empty()) {
            vias.push(Via { from, link, target: target.clone(), wanted });
        }
    }
    let collections: Vec<CollectionRead> = plan.collections.iter().filter_map(|c| narrowed(&c.record, &vias).map(|record| CollectionRead { name: c.name.clone(), record })).collect();
    let reads: Vec<(String, String)> = vias.iter().flat_map(|via| via.wanted.iter().map(|link| (via.target.clone(), link.name.clone()))).collect();
    (!collections.is_empty()).then_some(NestedRead { collections, reads, filters: plan.filters.clone() })
}

/// `record` cut down to the links that lead to a `Via`, with no fields; where a link is a via, the records it lands on read only the wanted links.
fn narrowed(record: &RecordRead, vias: &[Via]) -> Option<RecordRead> {
    let links: Vec<LinkRead> = record
        .links
        .iter()
        .filter_map(|link| {
            let via = vias.iter().find(|via| via.from == record.type_name && via.link == link.name);
            let deeper = link.expanded.as_ref().and_then(|expanded| narrowed(expanded, vias));
            let expanded = match via {
                Some(via) => {
                    let mut landed = deeper.unwrap_or_else(|| RecordRead { type_name: via.target.clone(), fields: vec![], links: vec![] });
                    for wanted in &via.wanted {
                        if !landed.links.iter().any(|l| l.name == wanted.name) {
                            landed.links.push(wanted.clone());
                        }
                    }
                    landed
                }
                None => deeper?,
            };
            Some(LinkRead { expanded: Some(expanded), ..link.clone() })
        })
        .collect();
    (!links.is_empty()).then(|| RecordRead { type_name: record.type_name.clone(), fields: vec![], links })
}

/// A name as a program writes it: backticked unless it is a plain word the language leaves free.
fn name(text: &str) -> String {
    let plain = text.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !movement_parser::lexer::KEYWORDS.contains(&text.to_ascii_uppercase().as_str());
    if plain { text.to_string() } else { format!("`{text}`") }
}

pub fn nested_read_program(nested: &NestedRead, connect: &ConnectLine<'_>) -> String {
    program_of(&nested.collections, NESTED_READ_FUNCTION, connect, &nested.filters)
}

pub fn read_program(plan: &ReadPlan, connect: &ConnectLine<'_>) -> String {
    program_of(&plan.collections, READ_FUNCTION, connect, &plan.filters)
}

fn program_of(collections: &[CollectionRead], function: &str, connect: &ConnectLine<'_>, filters: &[ReadFilter]) -> String {
    let with = connect.with.map(|with| format!(" {with}")).unwrap_or_default();
    let mut writer = Writer { out: format!("c = connect `{}` using {CREDENTIAL}{with}\n\nfunction {function}(run: <manual-[:Invocations]->>) {{\n", connect.module), named: 0, depth: 1, filters };
    let mut returned = Vec::new();
    for collection in collections {
        let records = writer.walked_to_records("c", &collection.name, &collection.record.type_name);
        let first = writer.followed(&records, Some(&collection.record));
        returned.push(format!("{}: {{ records: count({records}), first: {first} }}", name(&collection.name)));
    }
    let mut out = writer.out;
    out.push_str(&format!("  return {{ {} }}\n}}\n\nlisten to manual-[:Invocations]-> fire {function}\n", returned.join(", ")));
    out
}

/// A stand in for the read program, made only so the project connects as the read program will: the catalog describes a connection that pins an entry position (`{ base: "Ops" }`) only where a program makes one.
pub fn connection_program(connect: &ConnectLine<'_>) -> String {
    let with = connect.with.map(|with| format!(" {with}")).unwrap_or_default();
    format!("c = connect `{}` using {CREDENTIAL}{with}\n\nfunction {READ_FUNCTION}(run: <manual-[:Invocations]->>) {{\n  return true\n}}\n\nlisten to manual-[:Invocations]-> fire {READ_FUNCTION}\n", connect.module)
}

/// The read program as it is written: its text so far, how many names it has made, how deep in walks the next line goes, and the filters its walks take.
struct Writer<'f> {
    out: String,
    named: usize,
    depth: usize,
    filters: &'f [ReadFilter],
}

impl Writer<'_> {
    fn next(&mut self, prefix: &str) -> String {
        self.named += 1;
        format!("{prefix}{}", self.named)
    }

    /// `<list> = <from>-[r:<edge>]-> { return r }`: every record the walk lands on, or those a declared filter of `target` asks for; the list's name.
    fn walked_to_records(&mut self, from: &str, edge: &str, target: &str) -> String {
        let (list, r) = (self.next("l"), self.next("r"));
        let indent = "  ".repeat(self.depth);
        let narrowed = self.filters.iter().find(|filter| filter.type_name == target).map(|filter| format!(" WHERE {}", condition(filter, Some(&r)))).unwrap_or_default();
        self.out.push_str(&format!("{indent}{list} = {from}-[{r}:{}{narrowed}]-> {{\n{indent}  return {r}\n{indent}}}\n", name(edge)));
        list
    }

    /// The first `LINKS_FOLLOWED_FROM` records of `list`, in the order they came, each with its fields and its links followed; the name of the list of their values.
    fn followed(&mut self, list: &str, record: Option<&RecordRead>) -> String {
        let indent = "  ".repeat(self.depth);
        let (kept, values, any, so_far, r) = (self.next("k"), self.next("v"), self.next("r"), self.next("k"), self.next("r"));
        // `reduce` is refused over a walk in no order; a sort by one key for all keeps the order they came in and gives the list the order `reduce` needs. `sort` with a key is `Number.sort` since 0.17.
        self.out.push_str(&format!("{indent}{kept} = reduce(Number.sort({list}, ({any}) => 0), ({so_far}, {any}) => count({so_far}) < {LINKS_FOLLOWED_FROM} ? [...{so_far}, {any}] : {so_far}, [])\n"));
        self.out.push_str(&format!("{indent}{values} = map({kept}, ({r}) => {{\n"));
        let mut links = Vec::new();
        self.depth += 1;
        for link in record.map(|record| record.links.as_slice()).unwrap_or_default() {
            let landed = self.walked_to_records(&r, &link.name, &link.target);
            links.push((link.name.as_str(), self.followed(&landed, link.expanded.as_ref())));
        }
        self.depth -= 1;
        let value = match record {
            Some(record) => value_of(&record.fields, &r, &links),
            None => "true".to_string(),
        };
        self.out.push_str(&format!("{indent}  return {value}\n{indent}}})\n"));
        values
    }
}

/// `{ Field: r.Field, Link: <its list> }`, or `true` when there is nothing to name.
fn value_of(fields: &[String], r: &str, links: &[(&str, String)]) -> String {
    let members: Vec<String> = fields.iter().map(|field| format!("{}: {r}.{}", name(field), name(field))).chain(links.iter().map(|(link, list)| format!("{}: {list}", name(link)))).collect();
    if members.is_empty() { "true".to_string() } else { format!("{{ {} }}", members.join(", ")) }
}

/// How the kit starts a program's run.
#[derive(Debug, PartialEq)]
pub enum Start<'a> {
    /// `listen-fire run <function>`: a listen on manual fires it.
    Manual,
    /// `listen-fire run --webhook <external>`: the delivery the module declares for it, taken as production takes one.
    Delivery { external: &'a str, delivery: &'a DeclaredDelivery },
}

/// A program the module declares a delivery for is started by that delivery; every other program by hand.
/// `external` is the module's connection as the catalog names it, which `run --webhook` addresses; the kit has none for a module it does not test as an adapter.
pub fn start_of<'a>(program: &str, deliveries: &'a Deliveries, external: Option<&'a str>) -> Result<Start<'a>, String> {
    match (deliveries.of(program), external) {
        (None, _) => Ok(Start::Manual),
        (Some(delivery), Some(external)) => Ok(Start::Delivery { external, delivery }),
        (Some(_), None) => Err(format!("lf.kit.deliveries names {program}, and the kit tests this module by its functions, which no delivery starts")),
    }
}

/// Each `<name>.mvt` in `folder`, in name order; its function is `<name>`. No folder is no programs.
pub fn write_programs(folder: &Path) -> Result<Vec<WriteProgram>, String> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("cannot read {}: {e}", folder.display())),
    };
    let mut programs = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| format!("cannot read {}: {e}", folder.display()))?.path();
        let Some(function) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".mvt")) else { continue };
        if is_read_program(function) {
            return Err(format!("{} is named as the kit's own read program; rename it", path.display()));
        }
        let source = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        programs.push(WriteProgram { function: function.to_string(), source });
    }
    programs.sort_by(|a, b| a.function.cmp(&b.function));
    Ok(programs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::facts::Content;

    fn show(json: &str) -> Js {
        Js::parse(json.as_bytes()).unwrap()
    }

    const DEALS: &str = r#"{"module":"@lf/crm","schema":{"source":"module"},
        "collections":[{"name":"Deals","target":"Deal","readable":true,"listenable":false}],
        "records":[
          {"name":"Deal","fields":[{"name":"Title","type":"text"}],"pinned":[],"edges":[
            {"name":"Person","target":"Person","readable":true,"listenable":false},
            {"name":"Organization","target":"Organization","readable":true,"listenable":false}]},
          {"name":"Person","fields":[{"name":"Full Name","type":"text"}],"pinned":[],"edges":[
            {"name":"Organization","target":"Organization","readable":true,"listenable":false}]},
          {"name":"Organization","fields":[{"name":"Name","type":"text"}],"pinned":[],"edges":[]},
          {"name":"Note","fields":[{"name":"Text","type":"text"}],"pinned":[],"edges":[
            {"name":"Deal","target":"Deal","readable":true,"listenable":false}]}],
        "writes":[{"along":"the connection's Deals","target":"Deal","fields":[]}]}"#;

    #[test]
    fn a_plan_follows_each_link_once_breadth_first() {
        let plan = read_plan_of_module(&show(DEALS)).unwrap();
        assert_eq!(plan.collections.len(), 1);
        let deal = &plan.collections[0].record;
        assert_eq!(deal.type_name, "Deal");
        let [person, organization] = &deal.links[..] else { panic!("Deal has two links") };
        assert_eq!(organization.expanded.as_ref().map(|r| r.fields.clone()), Some(vec!["Name".to_string()]));
        let person = person.expanded.as_ref().expect("Person read under Deal");
        assert_eq!(person.links[0].name, "Organization");
        assert!(person.links[0].expanded.is_none(), "Organization is read in full under Deal, not again under Person");
        assert_eq!(plan.writable, vec!["Deal".to_string()]);
        let unfollowed: Vec<String> = plan.unfollowed.iter().map(|u| format!("{} {}: {}", u.type_name, u.link, u.why)).collect();
        assert_eq!(unfollowed, vec!["Note Deal: no collection reaches Note".to_string()]);
    }

    const FOLDERS: &str = r#"{"schema":{"source":"module"},
        "collections":[{"name":"Files","target":"File","readable":true},{"name":"Folders","target":"Folder","readable":true}],
        "records":[
          {"name":"File","fields":[{"name":"Name","type":"text"}],"edges":[{"name":"Parent","target":"Folder","readable":true}]},
          {"name":"Folder","fields":[{"name":"Name","type":"text"}],"edges":[
            {"name":"Files","target":"File","readable":true},
            {"name":"Folders","target":"Folder","readable":true},
            {"name":"Parent","target":"Folder","readable":true}]}],
        "writes":[]}"#;

    fn unlanded(links: &[(&str, &str)]) -> std::collections::BTreeSet<(String, String)> {
        links.iter().map(|(type_name, link)| (type_name.to_string(), link.to_string())).collect()
    }

    #[test]
    fn the_first_read_does_not_reread_a_type_it_reads_elsewhere() {
        let plan = read_plan_of_module(&show(FOLDERS)).unwrap();
        let folder = &plan.collections[1].record;
        let files = folder.links.iter().find(|l| l.name == "Files").unwrap();
        assert!(files.expanded.is_none(), "File is read in full under its own collection");
    }

    #[test]
    fn the_second_read_reaches_records_one_level_down_and_reads_only_the_link_that_landed_nothing() {
        let plan = read_plan_of_module(&show(FOLDERS)).unwrap();
        let nested = nested_read(&plan, &unlanded(&[("File", "Parent")])).expect("Folder has a link to File");
        assert_eq!(nested.reads, vec![("File".to_string(), "Parent".to_string())]);
        assert_eq!(nested.describe(), "second read, for links that only nested records have: Parent of File");
        let [folders] = &nested.collections[..] else { panic!("only the collection that reaches File is read") };
        assert_eq!(folders.name, "Folders");
        assert!(folders.record.fields.is_empty());
        let [files] = &folders.record.links[..] else { panic!("only the link to File is followed") };
        assert_eq!(files.name, "Files");
        let file = files.expanded.as_ref().unwrap();
        assert!(file.fields.is_empty());
        let [parent] = &file.links[..] else { panic!("only Parent of File is read") };
        assert_eq!((parent.name.as_str(), parent.expanded.is_none()), ("Parent", true));
        let program = nested_read_program(&nested, &ConnectLine { module: "@lf/files", with: None });
        assert!(program.contains(&format!("function {NESTED_READ_FUNCTION}(")), "{program}");
        assert!(program.contains("c-[r2:Folders]->") && program.contains(":Files]->"), "{program}");
        assert!(program.contains(":Parent]->") && !program.contains("Name"), "{program}");
        assert!(program.contains("count(k") && program.contains("< 3"), "at most 3 records are followed: {program}");
        assert!(program.contains(&format!("fire {NESTED_READ_FUNCTION}")), "{program}");
    }

    #[test]
    fn a_graph_where_every_link_landed_has_no_second_read() {
        let plan = read_plan_of_module(&show(FOLDERS)).unwrap();
        assert!(nested_read(&plan, &unlanded(&[])).is_none());
    }

    #[test]
    fn a_type_no_walked_type_links_to_has_no_second_read() {
        let plan = read_plan_of_module(&show(DEALS)).unwrap();
        assert!(nested_read(&plan, &unlanded(&[("Deal", "Person")])).is_none(), "only Note links to Deal, and no collection reaches Note");
    }

    #[test]
    fn names_with_spaces_are_quoted() {
        let plan = read_plan_of_module(&show(DEALS)).unwrap();
        let program = read_program(&plan, &ConnectLine { module: "@lf/crm", with: Some("{ base: \"Ops\" }") });
        assert!(program.contains("r.`Full Name`") || program.contains(".`Full Name`"), "{program}");
        assert!(program.contains("`Full Name`: r"), "{program}");
        assert!(program.starts_with("c = connect `@lf/crm` using kit_test { base: \"Ops\" }\n"), "{program}");
        assert!(program.contains("function kit_reads(run: <manual-[:Invocations]->>)"), "{program}");
        assert!(program.contains("return { Deals: { records: count(l1), first: v4 } }"), "{program}");
    }

    #[test]
    fn the_read_program_counts_every_record_and_reads_the_first_few_of_each_list() {
        let plan = read_plan_of_module(&show(DEALS)).unwrap();
        let program = read_program(&plan, &ConnectLine { module: "@lf/crm", with: None });
        let expected = "  l1 = c-[r2:Deals]-> {
    return r2
  }
  k3 = reduce(Number.sort(l1, (r5) => 0), (k6, r5) => count(k6) < 3 ? [...k6, r5] : k6, [])
  v4 = map(k3, (r7) => {
    l8 = r7-[r9:Person]-> {
      return r9
    }
    k10 = reduce(Number.sort(l8, (r12) => 0), (k13, r12) => count(k13) < 3 ? [...k13, r12] : k13, [])
    v11 = map(k10, (r14) => {
      l15 = r14-[r16:Organization]-> {
        return r16
      }
      k17 = reduce(Number.sort(l15, (r19) => 0), (k20, r19) => count(k20) < 3 ? [...k20, r19] : k20, [])
      v18 = map(k17, (r21) => {
        return true
      })
      return { `Full Name`: r14.`Full Name`, Organization: v18 }
    })
    l22 = r7-[r23:Organization]-> {
      return r23
    }
    k24 = reduce(Number.sort(l22, (r26) => 0), (k27, r26) => count(k27) < 3 ? [...k27, r26] : k27, [])
    v25 = map(k24, (r28) => {
      return { Name: r28.Name }
    })
    return { Title: r7.Title, Person: v11, Organization: v25 }
  })
  return { Deals: { records: count(l1), first: v4 } }
";
        assert!(program.contains(expected), "{program}");
    }

    fn filter(type_name: &str, fields: &[(&str, serde_json::Value)]) -> ReadFilter {
        ReadFilter { type_name: type_name.into(), fields: fields.iter().map(|(field, value)| (field.to_string(), value.clone())).collect() }
    }

    #[test]
    fn a_walk_onto_a_filtered_type_is_narrowed_by_its_fields_in_both_read_programs_and_no_other_walk_is() {
        let plan = filtered(read_plan_of_module(&show(DEALS)).unwrap(), &[filter("Organization", &[("Full Name", serde_json::json!("Acme \"Ltd\"")), ("Active", serde_json::json!(true)), ("Size", serde_json::json!(3))])]).unwrap();
        let program = read_program(&plan, &ConnectLine { module: "@lf/crm", with: None });
        assert!(program.contains(r#"l22 = r7-[r23:Organization WHERE r23.`Full Name` == "Acme \"Ltd\"" AND r23.Active == TRUE AND r23.Size == 3]-> {"#), "{program}");
        assert!(program.contains("l15 = r14-[r16:Organization WHERE r16."), "every walk onto Organization is narrowed, under Person too: {program}");
        assert!(program.contains("l1 = c-[r2:Deals]-> {") && program.contains("l8 = r7-[r9:Person]-> {"), "a walk onto another type is not: {program}");
        let nested = nested_read(&plan, &[("Person".to_string(), "Organization".to_string())].into_iter().collect()).expect("Deal links to Person");
        let second = nested_read_program(&nested, &ConnectLine { module: "@lf/crm", with: None });
        assert!(second.contains(":Organization WHERE ") && second.contains(".Size == 3]->"), "{second}");
        assert_eq!(condition(&plan.filters[0], None), r#"`Full Name` == "Acme \"Ltd\"" AND Active == TRUE AND Size == 3"#);
    }

    #[test]
    fn a_plan_without_filters_writes_its_walks_as_before() {
        let plain = read_program(&read_plan_of_module(&show(DEALS)).unwrap(), &ConnectLine { module: "@lf/crm", with: None });
        let with_none = read_program(&filtered(read_plan_of_module(&show(DEALS)).unwrap(), &[]).unwrap(), &ConnectLine { module: "@lf/crm", with: None });
        assert_eq!(plain, with_none);
        assert!(!plain.contains("WHERE"), "{plain}");
    }

    #[test]
    fn a_filter_for_a_type_no_walk_lands_on_is_refused_by_name() {
        let error = filtered(read_plan_of_module(&show(DEALS)).unwrap(), &[filter("Note", &[("Text", serde_json::json!("x"))])]).err().unwrap();
        assert_eq!(error, "lf.kit.where names Note, which no walk of the kit's read program lands on (it reads: Deal, Organization, Person): name a record type a collection or a link leads to");
        assert!(filtered(read_plan_of_module(&show(DEALS)).unwrap(), &[filter("Cell", &[("Cell", serde_json::json!("A1"))])]).err().unwrap().starts_with("lf.kit.where names Cell, which no walk"));
    }

    #[test]
    fn a_plan_stops_three_links_from_a_collection() {
        let chain = r#"{"schema":{"source":"module"},
            "collections":[{"name":"As","target":"A","readable":true}],
            "records":[
              {"name":"A","fields":[],"edges":[{"name":"B","target":"B","readable":true}]},
              {"name":"B","fields":[],"edges":[{"name":"C","target":"C","readable":true}]},
              {"name":"C","fields":[],"edges":[{"name":"D","target":"D","readable":true}]},
              {"name":"D","fields":[{"name":"X","type":"text"}],"edges":[{"name":"E","target":"E","readable":true}]},
              {"name":"E","fields":[],"edges":[]}],
            "writes":[]}"#;
        let plan = read_plan_of_module(&show(chain)).unwrap();
        let d = plan.collections[0].record.links[0].expanded.as_ref().unwrap().links[0].expanded.as_ref().unwrap().links[0].expanded.as_ref().unwrap();
        assert_eq!(d.type_name, "D");
        assert!(d.links.is_empty());
        assert_eq!(plan.unfollowed.iter().map(|u| u.why.as_str()).collect::<Vec<_>>(), vec!["D is more than 3 links from every collection"]);
    }

    #[test]
    fn a_type_only_listening_reaches_has_no_link_to_follow() {
        let doc = r#"{"schema":{"source":"module"},
            "collections":[{"name":"Things","target":"Thing","readable":true},{"name":"Change","target":"Change","readable":false,"listenable":true}],
            "records":[
              {"name":"Thing","fields":[],"edges":[]},
              {"name":"Change","fields":[],"edges":[{"name":"Record","target":"Row","readable":true}]},
              {"name":"Row","fields":[],"edges":[{"name":"Table","target":"Table","readable":true}]},
              {"name":"Table","fields":[],"edges":[]},
              {"name":"Note","fields":[],"edges":[{"name":"Thing","target":"Thing","readable":true}]}],
            "writes":[]}"#;
        let plan = read_plan_of_module(&show(doc)).unwrap();
        let unfollowed: Vec<String> = plan.unfollowed.iter().map(|u| format!("{} {}: {}", u.type_name, u.link, u.why)).collect();
        assert_eq!(unfollowed, vec!["Note Thing: no collection reaches Note".to_string()]);

        let snapshot = r#"{"adapters":{"at":{"package":"@lf/at","schemas":{"kit_test":{
            "positions":{"Thing":{"properties":{},"edges":{"Changes":{"target":"Change","readable":false,"listenable":true}}},"Change":{"properties":{},"edges":{"Record":{"target":"Thing"}}}},
            "collections":{"Things":{"target":"Thing"}},"writableRoots":{}}}}}}"#;
        assert!(read_plan_of_catalog(&show(snapshot), "at").unwrap().unfollowed.is_empty());
    }

    #[test]
    fn an_unreadable_collection_or_edge_is_left_out() {
        let doc = r#"{"schema":{"source":"module"},
            "collections":[{"name":"Things","target":"Thing","readable":true},{"name":"Events","target":"Thing","readable":false}],
            "records":[{"name":"Thing","fields":[],"edges":[{"name":"Changes","target":"Thing","readable":false}]}],
            "writes":[]}"#;
        let plan = read_plan_of_module(&show(doc)).unwrap();
        assert_eq!(plan.collections.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["Things"]);
        assert!(plan.collections[0].record.links.is_empty());
    }

    #[test]
    fn a_catalog_schema_makes_the_same_plan() {
        let snapshot = r#"{"adapters":{"crm":{"package":"@lf/crm","schemas":{"kit_test":{
            "positions":{"Deal":{"properties":{"Title":"text"},"edges":{"Person":{"target":"Person"}}},"Person":{"properties":{"Name":"text"},"edges":{}}},
            "collections":{"Deals":{"target":"Deal"},"Feed":{"target":"Deal","readable":false}},
            "writableRoots":{"Deal":{"fields":{},"resultShape":{}}}}}}}}"#;
        let plan = read_plan_of_catalog(&show(snapshot), "crm").unwrap();
        assert_eq!(plan.collections.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["Deals"]);
        assert_eq!(plan.collections[0].record.links[0].expanded.as_ref().unwrap().fields, vec!["Name".to_string()]);
        assert_eq!(plan.writable, vec!["Deal".to_string()]);
    }

    #[test]
    fn a_connection_that_pins_a_position_is_planned_from_that_positions_schema() {
        let snapshot = r#"{"adapters":{"airtable":{"package":"@lf/airtable","schemas":{
            "kit_test":{"positions":{"Base":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Bases":{"target":"Base"}},"writableRoots":{}},
            "kit_test::[[\"base\",\"Ops\"]]":{"positions":{"Companies":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Companies"}},"writableRoots":{"Companies":{"fields":{},"resultShape":{}}}}}}}}"#;
        let plan = read_plan_of_catalog(&show(snapshot), "airtable").unwrap();
        assert_eq!(plan.collections.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["Companies"]);
        assert_eq!(plan.writable, vec!["Companies".to_string()]);
    }

    #[test]
    fn an_account_typed_module_with_no_connect_argument_is_planned_as_before() {
        let snapshot = r#"{"adapters":{"crm":{"package":"@lf/crm","schemas":{
            "kit_test":{"positions":{"Deal":{"properties":{"Title":"text"},"edges":{}}},"collections":{"Deals":{"target":"Deal"}},"writableRoots":{"Deal":{"fields":{},"resultShape":{}}}}}}}}"#;
        let plan = read_plan_of_catalog(&show(snapshot), "crm").unwrap();
        assert_eq!(plan.collections.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["Deals"]);
        assert_eq!(plan.writable, vec!["Deal".to_string()]);
        let without_credential = r#"{"adapters":{"crm":{"package":"@lf/crm","schemas":{}}}}"#;
        assert_eq!(read_plan_of_catalog(&show(without_credential), "crm").err().unwrap(), "the catalog's crm has no schema for the credential kit_test");
    }

    #[test]
    fn refusals_are_read_for_a_type_that_is_only_written() {
        let snapshot = r#"{"adapters":{"deals":{"schemas":{"":{
            "positions":{"Deal":{"properties":{"Stage":"text"},"edges":{}}},
            "collections":{"Deals":{"target":"Deal"}},
            "writableRoots":{"Request":{"fields":{},"resultShape":{}}},
            "refusals":{"Deal":[{"kind":"LegalHold","fields":{}}],"Request":[{"kind":"Blocked","fields":{}}]}}}}}}"#;
        let refusals = refusals_of_catalog(&show(snapshot), "deals").unwrap();
        let declared = |stamp, kind| refusals.declares(stamp, kind) == Declaration::Declared;
        assert!(declared("Request", "Blocked") && !declared("Request", "LegalHold"));
        assert!(declared("Deal", "LegalHold") && !declared("Deal", "Blocked"));
        let none = r#"{"adapters":{"deals":{"schemas":{"":{"positions":{},"collections":{},"writableRoots":{}}}}}}"#;
        assert!(refusals_of_catalog(&show(none), "deals").unwrap().is_empty());
    }

    #[test]
    fn the_connection_program_connects_as_the_read_program_will() {
        let program = connection_program(&ConnectLine { module: "@lf/airtable", with: Some("{ base: \"Ops\" }") });
        assert!(program.starts_with("c = connect `@lf/airtable` using kit_test { base: \"Ops\" }\n"), "{program}");
        assert!(program.contains("function kit_reads(run: <manual-[:Invocations]->>)"), "{program}");
    }

    #[test]
    fn a_module_whose_types_were_not_read_says_why() {
        let error = read_plan_of_module(&show(r#"{"schema":{"source":"unread","why":"it did not start"}}"#)).err().unwrap();
        assert!(error.contains("unread") && error.contains("it did not start"), "{error}");
    }

    #[test]
    fn a_program_with_a_declared_delivery_is_started_by_it_and_one_without_by_hand() {
        let reply = DeclaredDelivery { program: "reply".into(), content: Content::Committed { body: "/m/kit-deliveries/reply.json".into(), headers: vec![] }, door_reads: false };
        let deliveries = Deliveries { webhook_secret: Some("s".into()), programs: vec![reply], refused: vec![] };
        assert_eq!(start_of("reply", &deliveries, Some("kit_inbox")), Ok(Start::Delivery { external: "kit_inbox", delivery: &deliveries.programs[0] }));
        assert_eq!(start_of("create_thing", &deliveries, Some("kit_inbox")), Ok(Start::Manual));
        assert_eq!(start_of(READ_FUNCTION, &deliveries, Some("kit_inbox")), Ok(Start::Manual));
        assert_eq!(start_of("create_thing", &deliveries, None), Ok(Start::Manual));
        assert_eq!(start_of("reply", &deliveries, None), Err("lf.kit.deliveries names reply, and the kit tests this module by its functions, which no delivery starts".to_string()));
    }

    #[test]
    fn a_write_programs_function_is_its_file_name() {
        let folder = std::env::temp_dir().join(format!("lf-kit-writes-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("make_person.mvt"), "// person\n").unwrap();
        std::fs::write(folder.join("create_deal.mvt"), "// deal\n").unwrap();
        std::fs::write(folder.join("notes.txt"), "not a program").unwrap();
        let programs = write_programs(&folder).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(programs.iter().map(|p| p.function.as_str()).collect::<Vec<_>>(), vec!["create_deal", "make_person"]);
        assert_eq!(programs[0].source, "// deal\n");
        assert!(write_programs(Path::new("/no/such/kit-writes")).unwrap().is_empty());
    }
}
