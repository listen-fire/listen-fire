//! How a program is started by a scripted host: which function it runs and
//! what it is handed. A function with no parameter is run as it is. One whose
//! parameter is a record of a connected system is handed the arrival of such a
//! record; one that declares a node, that node's fields as the payload; one
//! that takes values, values of those types as arguments. Each value is filled
//! by a rule from its declared type (`world::fill`), so two runs and two builds
//! are handed the same bytes. A function whose parameters the rules cannot fill
//! is left out, with the reason.

use std::collections::BTreeMap;

use movement_parser::ast::{MovementDeclaration, ParamTypeRef, RValue, Statement, TypeRef, ValueType};
use serde_json::{Value as Json, json};

use crate::world::{self, World};

pub struct Entry {
    pub movement: String,
    pub args: Vec<Json>,
    /// The trigger's event, on the segment wire; none for a run started from arguments.
    pub event: Json,
}

/// What `entries` found: the runs, and why each function it left out was.
pub struct Fitted {
    pub entries: Vec<Entry>,
    pub left_out: Vec<(String, String)>,
}

struct Connection {
    adapter: String,
    credential: String,
}

fn wire(value: &Json) -> Json {
    movement_engine::env::encode_plain(&movement_engine::env::js_of_json(value))
}

/// A value handed to a function started from arguments: the descriptor a fire's argument is.
fn argument(value: &Json) -> Json {
    wire(&json!({ "kind": "value", "value": value }))
}

/// The edge names a written hop list walks, in order (`-[a:Channels WHERE …]->-[:Messages]->`).
fn edges_of(hops: &str) -> Vec<String> {
    let mut edges = Vec::new();
    let mut rest = hops;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']') else { break };
        let inner = &rest[open + 1..open + close];
        let head = inner.split(" WHERE").next().unwrap_or(inner).split(" ORDER").next().unwrap_or(inner).split(" LIMIT").next().unwrap_or(inner);
        edges.push(head.rsplit(':').next().unwrap_or(head).trim().to_string());
        rest = &rest[open + close + 1..];
    }
    edges
}

const SCALARS: &[&str] = &["text", "number", "boolean", "bool", "date", "datetime", "json"];

/// A value of the written type, or why it cannot be filled.
fn value_of(ty: &ValueType, name: &str) -> Result<Json, String> {
    match ty {
        ValueType::Name { name: scalar, .. } if SCALARS.contains(&scalar.as_str()) => Ok(world::fill(&json!(if scalar == "bool" { "boolean" } else { scalar.as_str() }), name, 0)),
        ValueType::Name { name: other, .. } => Err(format!("a parameter of the type `{other}`")),
        ValueType::List { of, .. } => Ok(json!([value_of(of, name)?])),
        ValueType::Record { keys, .. } => {
            let mut record = serde_json::Map::new();
            for key in keys {
                record.insert(key.name.clone(), value_of(&key.type_, &key.name)?);
            }
            Ok(Json::Object(record))
        }
        ValueType::Nullable { of, .. } | ValueType::Branded { of, .. } => value_of(of, name),
        ValueType::Choices { options, .. } => options.first().map(|o| json!(o)).ok_or_else(|| "a parameter of no choices".to_string()),
        ValueType::Closure { .. } => Err("a parameter that is a function".into()),
        ValueType::RecordOf { .. } => Err("a parameter that is a record held as a value".into()),
    }
}

struct Source<'a> {
    world: World<'a>,
    connections: BTreeMap<String, Connection>,
    shapes: BTreeMap<String, Vec<(String, String)>>,
}

impl Source<'_> {
    /// The arrival event of a record the parameter's address lands on.
    fn arrival(&self, address: &TypeRef) -> Result<Json, String> {
        // A system a program names with no `connect` (`manual`, `cron`) is its own connection.
        let own = Connection { adapter: address.graph.clone(), credential: String::new() };
        let connection = match self.connections.get(&address.graph) {
            Some(connection) => connection,
            None if self.world.has_adapter(&address.graph) => &own,
            None => return Err(format!("a parameter typed by `{}`, which names no connection", address.graph)),
        };
        let schema = self.world.schema(&connection.adapter, &connection.credential).ok_or_else(|| format!("no description of `{}` in the catalog", connection.adapter))?;
        let edges = edges_of(address.hops_raw.as_deref().unwrap_or_default());
        let mut at: Option<&str> = None;
        for edge in &edges {
            at = Some(self.world.edge_target(schema, at, edge).ok_or_else(|| format!("no edge `{edge}` in the description of `{}`", connection.adapter))?);
        }
        let record_type = at.ok_or_else(|| "a parameter typed by a connection with no hop".to_string())?;
        let fields = self.world.data(Some(schema), record_type, 0);
        let landing = json!({ "recordId": "event-1", "recordType": record_type, "fields": fields });
        let arrival = json!({ "adapterType": connection.adapter, "edge": edges.last(), "landing": landing });
        Ok(wire(&json!({ "pipelineInputId": "p", "adapterType": connection.adapter, "triggerType": "arrival", "arrival": arrival })))
    }

    fn payload(&self, node: &str) -> Option<Json> {
        let fields = self.shapes.get(node)?;
        Some(Json::Object(fields.iter().map(|(name, ty)| (name.clone(), world::fill(&json!(ty), name, 0))).collect()))
    }

    fn entry(&self, movement: &MovementDeclaration) -> Result<Entry, String> {
        let name = movement.name.clone();
        if movement.params.is_empty() {
            return Ok(Entry { movement: name, args: Vec::new(), event: Json::Null });
        }
        let first = &movement.params[0];
        if let (1, Some(ParamTypeRef::Name(address))) = (movement.params.len(), &first.type_) {
            if address.hops_raw.is_some() {
                return Ok(Entry { movement: name, args: Vec::new(), event: self.arrival(address)? });
            }
            if let Some(payload) = self.payload(&address.graph) {
                return Ok(Entry { movement: name, args: Vec::new(), event: wire(&json!({ "pipelineInputId": "p", "triggerType": "webhook", "payload": payload })) });
            }
            if SCALARS.contains(&address.graph.as_str()) {
                let value = value_of(&ValueType::Name { name: address.graph.clone(), span: address.span }, &first.name)?;
                return Ok(Entry { movement: name, args: vec![argument(&value)], event: Json::Null });
            }
            return Err(format!("a parameter typed by `{}`, which is no connection, node or value type", address.graph));
        }
        // One of several records the listen names: the arrival of the first.
        if let (1, Some(ParamTypeRef::Union(union))) = (movement.params.len(), &first.type_) {
            return Ok(Entry { movement: name, args: Vec::new(), event: self.arrival(&union.members[0])? });
        }
        let mut args = Vec::new();
        for param in &movement.params {
            match &param.type_ {
                Some(ParamTypeRef::Value(ty)) => args.push(argument(&value_of(ty, &param.name)?)),
                Some(ParamTypeRef::Name(address)) if SCALARS.contains(&address.graph.as_str()) && address.hops_raw.is_none() => {
                    args.push(argument(&value_of(&ValueType::Name { name: address.graph.clone(), span: address.span }, &param.name)?));
                }
                Some(ParamTypeRef::Name(_)) => return Err("several parameters, one a record or a node".into()),
                Some(ParamTypeRef::Union(_)) => return Err("a parameter that is one of several records".into()),
                None => return Err("an untyped parameter".into()),
            }
        }
        Ok(Entry { movement: name, args, event: Json::Null })
    }
}

/// The runs of `source` under `catalog`, one per function that can be filled.
pub fn entries(source: &str, catalog: &Json) -> Fitted {
    let Ok(root) = movement_engine::program::parse(source) else { return Fitted { entries: Vec::new(), left_out: Vec::new() } };
    let mut context = Source { world: World::over(catalog), connections: BTreeMap::new(), shapes: BTreeMap::new() };
    for statement in &root.program.statements {
        match statement {
            Statement::Assign(assign) => {
                if let RValue::Construct { construct } = &assign.value {
                    let credential = construct.args.iter().find(|a| a.name == "credentials").map(|a| a.value.raw.trim().to_string()).unwrap_or_default();
                    let adapter = context.world.credential_adapter(&credential).map_or_else(|| construct.callee.clone(), String::from);
                    let adapter = if catalog["adapters"].get(&construct.callee).is_some() { construct.callee.clone() } else { adapter };
                    context.connections.insert(assign.name.clone(), Connection { adapter, credential });
                }
            }
            Statement::Shape(shape) => {
                context.shapes.insert(shape.name.clone(), shape.root.fields.iter().map(|f| (f.name.clone(), f.type_.clone())).collect());
            }
            _ => {}
        }
    }
    let mut fitted = Fitted { entries: Vec::new(), left_out: Vec::new() };
    for statement in &root.program.statements {
        if let Statement::Movement(movement) = statement {
            match context.entry(movement) {
                Ok(entry) => fitted.entries.push(entry),
                Err(why) => fitted.left_out.push((movement.name.clone(), why)),
            }
        }
    }
    fitted
}
