//! The caller's values as the arguments a fired run binds: one saved
//! descriptor per parameter of the wrapper, judged as a fire's are.

use movement_parser::ast::Loc;
use movement_parser::util::form::form_of_text;
use serde_json::Value as Json;

use crate::bindings::{InstanceBinding, Position};
use crate::embed::Data;
use crate::env::{encode_plain, json_round_trip, object_of};
use crate::fire::{FireRefusal, FireTarget, fire_fits};
use crate::js::Js;

use super::wrapper::WRAPPER;
use super::{FragmentRecord, FragmentRefusal, FragmentScope, FragmentValue, ScopeConnection, ScopeName, parse_connect_at};

/// One descriptor per name of `scope`, in its order, from `values`.
/// `wrapper`: the generated program's text, as the caller's texts are written.
pub(crate) fn descriptors(scope: &FragmentScope, values: &[(String, FragmentValue)], wrapper: &str) -> Result<Vec<Json>, FragmentRefusal> {
    let connections = Connections::of(scope);
    let mut descriptors = Vec::with_capacity(scope.names.len());
    for ScopeName { name, .. } in &scope.names {
        let mut given = values.iter().filter(|(given, _)| given == name);
        let Some((_, value)) = given.next() else { return Err(FragmentRefusal::MissingValue(name.clone())) };
        if given.next().is_some() {
            return Err(FragmentRefusal::UnsupportedValue { name: name.clone(), why: "it is given more than one value".into() });
        }
        descriptors.push(argument_descriptor(value, &connections).map_err(|why| FragmentRefusal::UnsupportedValue { name: name.clone(), why })?);
    }
    if let Some((name, _)) = values.iter().find(|(name, _)| !scope.names.iter().any(|named| &named.name == name)) {
        return Err(FragmentRefusal::UnknownValue(name.clone()));
    }
    let target = FireTarget { source: wrapper, function: WRAPPER, exported: false };
    match fire_fits(&target, scope.catalog.snapshot(), &descriptors) {
        Ok(()) => Ok(descriptors),
        Err(FireRefusal::Misfit(message)) => Err(FragmentRefusal::ValueMisfit(message)),
        // The wrapper the check just read always declares the function.
        Err(FireRefusal::Missing(message)) => Err(FragmentRefusal::ValueMisfit(message)),
    }
}

/// The systems the scope's connections connect, by name, as the run binds
/// them. The connections open the generated program, before any import, so
/// no name in them is an alias.
pub(crate) struct Connections(Vec<(String, Result<InstanceBinding, String>)>);

impl Connections {
    pub(crate) fn of(scope: &FragmentScope) -> Connections {
        let snapshot = scope.catalog.snapshot();
        Connections(
            scope
                .connections
                .iter()
                .map(|ScopeConnection { name, text, .. }| {
                    // The run reads the program in the engine's text form, and so does this.
                    let instance = parse_connect_at(&form_of_text(text), Loc { line: 1, col: 1 })
                        .map(|construct| crate::run::instance_binding_of(snapshot, name, &construct, &|local| local.to_string()))
                        .map_err(|refusal| format!("the connection '{name}' does not read: {}", refusal.message));
                    (name.clone(), instance)
                })
                .collect(),
        )
    }

    pub(crate) fn instance(&self, name: &str) -> Result<&InstanceBinding, String> {
        match self.0.iter().find(|(named, _)| named == name) {
            Some((_, instance)) => instance.as_ref().map_err(String::clone),
            None => Err(format!("its record is of the connection '{name}', which the scope does not have")),
        }
    }
}

/// The descriptor a fire writes for `value`, or why it has none: a plain
/// value as `value`, a record as the `sourcePosition` a fire writes for
/// another run to stand on alone, a list holding one as `recordValue`.
pub(crate) fn argument_descriptor(value: &FragmentValue, connections: &Connections) -> Result<Json, String> {
    let descriptor = match (value, plain(value)) {
        (_, Some(data)) => object_of(vec![("kind", Js::str("value")), ("value", plain_js(&data)?)]),
        (FragmentValue::Record(record), None) => record_descriptor(record, connections)?,
        (FragmentValue::List(_) | FragmentValue::Data(_), None) => object_of(vec![("kind", Js::str("recordValue")), ("value", held(value, connections)?)]),
    };
    Ok(encode_plain(&descriptor))
}

/// `value` as data when it holds no record: a fire writes such a list as a value.
fn plain(value: &FragmentValue) -> Option<Data> {
    match value {
        FragmentValue::Data(data) => Some(data.clone()),
        FragmentValue::Record(_) => None,
        FragmentValue::List(items) => items.iter().map(plain).collect::<Option<Vec<_>>>().map(Data::List),
    }
}

fn plain_js(data: &Data) -> Result<Js, String> {
    if let Some(why) = not_plain(data) {
        return Err(why.into());
    }
    crate::env::decode(&data.to_wire())
}

/// A list's member as `serializeValue` writes it inside a `recordValue`.
fn held(value: &FragmentValue, connections: &Connections) -> Result<Js, String> {
    Ok(match value {
        FragmentValue::Record(record) => object_of(vec![("kind", Js::str("record")), ("binding", record_descriptor(record, connections)?)]),
        FragmentValue::List(items) => object_of(vec![("kind", Js::str("list")), ("of", Js::array(items.iter().map(|item| held(item, connections)).collect::<Result<_, _>>()?))]),
        FragmentValue::Data(data) => held_data(data)?,
    })
}

fn held_data(data: &Data) -> Result<Js, String> {
    Ok(match data {
        Data::List(items) => object_of(vec![("kind", Js::str("list")), ("of", Js::array(items.iter().map(held_data).collect::<Result<_, _>>()?))]),
        Data::Map(entries) => {
            let mut of = crate::js::JsObject::new();
            for (key, item) in entries {
                of.set(key.clone(), held_data(item)?);
            }
            object_of(vec![("kind", Js::str("map")), ("of", Js::object(of))])
        }
        Data::Null | Data::Bool(_) | Data::Number(_) | Data::Text(_) | Data::File(_) | Data::Record(_) => object_of(vec![("kind", Js::str("data")), ("value", json_round_trip(&plain_js(data)?))]),
    })
}

fn record_descriptor(record: &FragmentRecord, connections: &Connections) -> Result<Js, String> {
    let instance = connections.instance(&record.connection)?;
    let fields = plain_js(&Data::Map(record.fields.clone()))?;
    let position = Position::stable(&instance.adapter_slug, Some(record.record_type.clone()), record.id.clone(), fields).to_js();
    Ok(object_of(vec![
        ("kind", Js::str("sourcePosition")),
        ("position", json_round_trip(&position)),
        ("read", object_of(vec![("instanceName", Js::str(instance.name.clone())), ("instance", crate::park::identity(instance))])),
    ]))
}

/// A piece run has no file table and no event, so neither is a value it can be given.
fn not_plain(data: &Data) -> Option<&'static str> {
    match data {
        Data::Null | Data::Bool(_) | Data::Number(_) | Data::Text(_) => None,
        Data::List(items) => items.iter().find_map(not_plain),
        Data::Map(entries) => entries.iter().find_map(|(_, value)| not_plain(value)),
        Data::File(_) => Some("a piece run has no files"),
        Data::Record(_) => Some("a piece run has no event"),
    }
}
