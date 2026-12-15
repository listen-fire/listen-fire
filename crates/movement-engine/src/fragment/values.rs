//! The caller's values as the arguments a fired run binds: one saved
//! descriptor per parameter of the wrapper, judged as a fire's are.

use serde_json::Value as Json;

use crate::embed::Data;
use crate::fire::{FireRefusal, FireTarget, fire_fits};

use super::wrapper::WRAPPER;
use super::{FragmentRefusal, FragmentScope, FragmentValue};

/// One descriptor per name of `scope`, in its order, from `values`.
/// `wrapper`: the generated program's text, as the caller's texts are written.
pub(crate) fn descriptors(scope: &FragmentScope, values: &[(String, FragmentValue)], wrapper: &str) -> Result<Vec<Json>, FragmentRefusal> {
    let mut descriptors = Vec::with_capacity(scope.names.len());
    for (name, _) in &scope.names {
        let mut given = values.iter().filter(|(given, _)| given == name);
        let Some((_, value)) = given.next() else { return Err(FragmentRefusal::MissingValue(name.clone())) };
        if given.next().is_some() {
            return Err(FragmentRefusal::UnsupportedValue { name: name.clone(), why: "it is given more than one value".into() });
        }
        descriptors.push(descriptor(name, value)?);
    }
    if let Some((name, _)) = values.iter().find(|(name, _)| !scope.names.iter().any(|(named, _)| named == name)) {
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

/// The `value` descriptor a fire writes for a plain value.
fn descriptor(name: &str, value: &FragmentValue) -> Result<Json, FragmentRefusal> {
    match value {
        FragmentValue::Data(data) => {
            if let Some(why) = not_plain(data) {
                return Err(FragmentRefusal::UnsupportedValue { name: name.to_string(), why: why.into() });
            }
            let plain = crate::env::decode(&data.to_wire()).map_err(|why| FragmentRefusal::UnsupportedValue { name: name.to_string(), why })?;
            Ok(crate::env::encode_plain(&crate::env::object_of(vec![("kind", crate::js::Js::str("value")), ("value", plain)])))
        }
    }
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
