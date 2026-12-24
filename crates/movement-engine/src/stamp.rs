//! A record's stamp: the type its module says the record is. From 0.18.2 a
//! type's key in the catalog is its module's own id, and its name is only
//! what it shows, so the stamp is read as a key. This is the one place the
//! engine turns a stamp into the type it names; the stamp itself is still
//! what goes back to the module.

use movement_parser::catalog::types::InstanceSchema;

use crate::run::Failure;

/// The key of the type `stamp` names in `schema`: the type keyed by it, else
/// the one type that shows it as its name. None where no type is either,
/// which leaves the caller reading the stamp as it did before.
pub(crate) fn stamp_position<'s>(schema: &'s InstanceSchema, stamp: &str) -> Result<Option<&'s str>, Failure> {
    if let Some((key, _)) = schema.positions.0.get_key_value(stamp) {
        return Ok(Some(key));
    }
    // Deprecated in 0.18.2, retired under the next compatibility key: a run
    // parked before 0.18.2 holds a type by its name, and a module not yet
    // released for 0.18.2 stamps its records with names. This is the only
    // place a name is read as a type's identity.
    let showing: Vec<&str> = schema.positions.0.iter().filter(|(_, position)| position.display_name.as_deref() == Some(stamp)).map(|(key, _)| key.as_str()).collect();
    match showing.as_slice() {
        [] => Ok(None),
        [key] => Ok(Some(key)),
        keys => Err(Failure::engine(
            "MOVENG_RUNTIME",
            format!(
                "a record's type is '{stamp}', the name of {} types its connection holds ({}), and the name alone cannot say which, so this run stopped rather than read the record as either. A run parked before 0.18.2, and a module not yet released for 0.18.2, name a type by its name: resume the run where only one type shows that name, or update the module so it gives each record its type's id",
                keys.len(),
                keys.iter().map(|key| format!("'{key}'")).collect::<Vec<_>>().join(" and ")
            ),
        )),
    }
}

/// `stamp_key` for a reader that cannot stop the run: a stamp two types show
/// is read as written, which finds no type, as it did before 0.18.2. A
/// write, an `IS` test, a read off a handle and the start of a walk stop the
/// run instead.
pub(crate) fn stamp_key_or_as_written(schema: Option<&InstanceSchema>, stamp: &str) -> String {
    stamp_key(schema, stamp).unwrap_or_else(|_| stamp.to_string())
}

/// `stamp_position`, where a stamp no type is keyed by or shows is read as
/// written.
pub(crate) fn stamp_key(schema: Option<&InstanceSchema>, stamp: &str) -> Result<String, Failure> {
    Ok(match schema {
        Some(schema) => stamp_position(schema, stamp)?.unwrap_or(stamp).to_string(),
        None => stamp.to_string(),
    })
}
