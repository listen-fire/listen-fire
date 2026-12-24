//! A record's stamp: the type its module says the record is. From 0.18.2 a
//! type's key in the catalog is its module's own id, and its name is only
//! what it shows, so the stamp is read as a key. This is the one place the
//! engine turns a stamp into the type it names; the stamp itself is still
//! what goes back to the module. A host that reads a stamp itself (the tool's
//! listen router, its waits and its write ledger) reads it here too, so the
//! two hosts and the engine read a stamp alike.

use movement_parser::catalog::types::InstanceSchema;

use crate::run::Failure;

/// What a stamp names in a schema. A reader matches all three: one that
/// read a name two types show as no type would decide by a guess, so
/// `Ambiguous` has no way to become `NoType` but an arm written out.
pub enum Stamped<'s> {
    /// The type keyed by the stamp, else the one type that shows it.
    Key(&'s str),
    /// No type is keyed by it or shows it: each reader reads it as it did
    /// before 0.18.2.
    NoType,
    /// Two or more types show it. Every reader stops with its one message.
    Ambiguous(Ambiguous<'s>),
}

/// A stamp that is the name two or more types show.
pub struct Ambiguous<'s> {
    stamp: String,
    keys: Vec<&'s str>,
}

impl<'s> Ambiguous<'s> {
    /// The key of each type that shows the stamp.
    pub fn keys(&self) -> &[&'s str] {
        &self.keys
    }

    /// The one message every reader stops with.
    pub fn message(&self) -> String {
        let stamp = &self.stamp;
        format!(
            "a record's type is '{stamp}', the name of {} types its connection holds ({}), and the name alone cannot say which, so this run stopped rather than read the record as either. A run parked before 0.18.2, and a module not yet released for 0.18.2, name a type by its name: resume the run where only one type shows that name, or update the module so it gives each record its type's id",
            self.keys.len(),
            self.keys.iter().map(|key| format!("'{key}'")).collect::<Vec<_>>().join(" and ")
        )
    }

    pub(crate) fn failure(&self) -> Failure {
        Failure::engine("MOVENG_RUNTIME", self.message())
    }
}

/// What `stamp` names in `schema`: the type keyed by it, else the one type
/// that shows it as its name.
pub fn stamped<'s>(schema: &'s InstanceSchema, stamp: &str) -> Stamped<'s> {
    if let Some((key, _)) = schema.positions.0.get_key_value(stamp) {
        return Stamped::Key(key);
    }
    // Deprecated in 0.18.2, retired under the next compatibility key: a run
    // parked before 0.18.2 holds a type by its name, and a module not yet
    // released for 0.18.2 stamps its records with names. This is the only
    // place a name is read as a type's identity.
    let showing: Vec<&str> = schema.positions.0.iter().filter(|(_, position)| position.display_name.as_deref() == Some(stamp)).map(|(key, _)| key.as_str()).collect();
    match showing.as_slice() {
        [] => Stamped::NoType,
        [key] => Stamped::Key(key),
        keys => Stamped::Ambiguous(Ambiguous { stamp: stamp.to_string(), keys: keys.to_vec() }),
    }
}

/// The key `stamp` names, a stamp no type is keyed by or shows read as
/// written; a stamp two types show stops the run.
pub(crate) fn stamp_key(schema: Option<&InstanceSchema>, stamp: &str) -> Result<String, Failure> {
    let Some(schema) = schema else { return Ok(stamp.to_string()) };
    match stamped(schema, stamp) {
        Stamped::Key(key) => Ok(key.to_string()),
        Stamped::NoType => Ok(stamp.to_string()),
        Stamped::Ambiguous(ambiguous) => Err(ambiguous.failure()),
    }
}
