//! A checker `Catalog` over a snapshot: service/snapshot.ts's
//! `fromCatalogSnapshot`, its lookups answered from the data as the
//! TypeScript answers them.

use super::helpers::{credential_arg_of, entry_position_key_of, unwrap_credential_arg};
use super::types::{AdapterSpec, CatalogSnapshot, Composite, CredentialSpec, FieldType, InstanceSchema, PluginSpec, PositionRef, SnapshotCredential};
use crate::util::js;

/// The snapshot versions this build reads (service/snapshot.ts
/// `SUPPORTED_CATALOG_SNAPSHOT_VERSIONS`).
pub const SUPPORTED_CATALOG_SNAPSHOT_VERSIONS: &[u32] = &[3];

impl CatalogSnapshot {
    /// The snapshot in `json`, refused when it does not read as one — a
    /// member the TypeScript does not declare included, a schema field
    /// typed with what only the checker's typing builds, and a field that
    /// holds a record of a type the snapshot does not describe.
    pub fn load(json: &str) -> Result<CatalogSnapshot, String> {
        let snapshot: CatalogSnapshot = super::types::read_catalog(json)?;
        snapshot.check_contract_version()?;
        snapshot.check_schema_types()?;
        snapshot.check_record_types()?;
        Ok(snapshot)
    }

    /// A snapshot written under a version this build cannot read is refused,
    /// never read as though it were the current one.
    fn check_contract_version(&self) -> Result<(), String> {
        match self.contract_version {
            None => Ok(()),
            Some(seen) if SUPPORTED_CATALOG_SNAPSHOT_VERSIONS.contains(&seen) => Ok(()),
            // Versions 1 and 2 carried the settings listen's keys and event
            // positions: read as 3 they would lose them without a word.
            Some(seen @ (1 | 2)) => Err(format!(
                "the catalog snapshot carries contract version {seen}, written before 0.13 retired the settings listen; this release reads version 3: rebuild the catalog with it"
            )),
            Some(seen) => Err(format!(
                "the catalog snapshot carries contract version {seen}, which this release does not read (supported: {})",
                SUPPORTED_CATALOG_SNAPSHOT_VERSIONS.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
            )),
        }
    }

    fn check_schema_types(&self) -> Result<(), String> {
        let refuse = |at: String| Err(format!("{at} is not a type an adapter surface declares"));
        for (name, adapter) in self.adapters.iter() {
            for (key, schema) in adapter.schemas.iter() {
                let fields = schema
                    .positions
                    .iter()
                    .flat_map(|(p, s)| s.properties.iter().map(move |(f, t)| (p, f, t)))
                    .chain(schema.writable_roots.iter().chain(schema.update_shapes.iter().flat_map(|u| u.iter())).flat_map(|(r, w)| {
                        w.fields.iter().chain(w.result_shape.iter()).map(move |(f, t)| (r, f, t))
                    }));
                for (at, field, type_) in fields {
                    if !type_.is_schema() {
                        return refuse(format!("adapters.{name}.schemas[{key:?}] {at}.{field}"));
                    }
                }
            }
        }
        Ok(())
    }

    /// A field that holds a record of a type the schema does not describe
    /// could be given any value: the checker has no members to hold it to.
    /// As TypeScript refuses a reference to a type nobody declared, the
    /// catalog is refused, as the catalog's other faults are, and told which
    /// module's type names what. A module's description is the usual source,
    /// so the remedy is its author's.
    fn check_record_types(&self) -> Result<(), String> {
        for (name, adapter) in self.adapters.iter() {
            let module = adapter.spec.package.as_deref().unwrap_or(name);
            for (key, schema) in adapter.schemas.iter() {
                let at = |what: &str, holder: &str| format!("adapters.{name}.schemas[{key:?}]: the module {module} describes {what} {}", shown_or_key(schema, holder));
                for (holder, position) in schema.positions.iter() {
                    for (field, type_) in position.properties.iter() {
                        missing_record_type(schema, type_).map_or(Ok(()), |missing| Err(missing.said(schema, &at("type", holder), field)))?;
                    }
                }
                let roots = schema.writable_roots.iter().chain(schema.create_shapes.iter().chain(schema.update_shapes.iter()).flat_map(|r| r.iter()));
                for (root, shape) in roots {
                    let holder = shape.position.as_deref().unwrap_or(root);
                    check_write_shape(schema, shape, &|missing, field| missing.said(schema, &at("the write of type", holder), field))?;
                }
            }
        }
        Ok(())
    }

    /// `adapter(name)`: the entry minus the snapshot's own members.
    pub fn adapter(&self, name: &str) -> Option<&AdapterSpec> {
        self.adapters.get(name).map(|a| &a.spec)
    }

    /// The key of the adapter a `connect` names: `#name` (`own`) a module of
    /// the project's own by its key; otherwise a package's name, the adapter
    /// installed from it. Both compared whole, never cut.
    pub fn adapter_connected<'s>(&'s self, written: &'s str, own: bool) -> Option<&'s str> {
        if own {
            return self.adapters.contains_key(written).then_some(written);
        }
        self.adapter_from_package(written)
    }

    /// The key of the adapter installed from `package`.
    pub fn adapter_from_package(&self, package: &str) -> Option<&str> {
        self.adapters.iter().find(|(_, a)| a.spec.package.as_deref() == Some(package)).map(|(key, _)| key.as_str())
    }

    /// The keys of the adapters whose `replaces` names `name`, compared whole,
    /// in the catalog's order.
    pub fn adapters_replacing(&self, name: &str) -> Vec<&str> {
        self.adapters.iter().filter(|(_, a)| a.spec.replaces.iter().flatten().any(|replaced| replaced == name)).map(|(key, _)| key.as_str()).collect()
    }

    /// `credential(name)`, the legacy single-adapter form normalised.
    pub fn credential(&self, name: &str) -> Option<CredentialSpec> {
        Some(match self.credentials.get(name)? {
            SnapshotCredential::Adapters(spec) => spec.clone(),
            SnapshotCredential::Adapter(legacy) => CredentialSpec { adapters: vec![legacy.adapter.clone()], credential: None },
        })
    }

    /// `credentialNames()`: `Object.keys` of the credentials.
    pub fn credential_names(&self) -> Vec<&str> {
        self.credentials.keys().map(String::as_str).collect()
    }

    pub fn plugin(&self, name: &str) -> Option<&PluginSpec> {
        match crate::catalog::packages::find_plugin(&self.plugins, name) {
            crate::catalog::packages::FoundPlugin::One { spec, .. } => Some(spec),
            _ => None,
        }
    }

    /// `models?()`: absent when the snapshot carries none, which leaves a
    /// model unchecked.
    pub fn models(&self) -> Option<&[String]> {
        self.models.as_deref()
    }

    /// `constructionArgOptions({adapter, credentialName, arg})`.
    pub fn construction_arg_options(&self, adapter: &str, credential_name: Option<&str>, arg: &str) -> Option<&[String]> {
        let options = self.adapters.get(adapter)?.construction_arg_options.as_ref()?;
        options.get(credential_name.unwrap_or(""))?.get(arg).map(Vec::as_slice)
    }

    /// `instantiate(adapter, args)`: the schema of the instance a
    /// construction call builds. The credential argument picks the schema;
    /// the entry position its position arguments pin picks among that
    /// credential's, falling back to the unpositioned one when the
    /// positioned one is missing. No schema for the credential named is no
    /// schema — never another credential's.
    pub fn instantiate(&self, adapter_name: &str, args: &Args) -> Option<&InstanceSchema> {
        let adapter = self.adapters.get(adapter_name)?;
        let position_key = entry_position_key_of(&adapter.spec, Some(args));
        let looked_up = |credential: Option<&str>, key: String| {
            note_schema_read(SchemaRead { adapter: adapter_name.to_string(), connection: credential.unwrap_or("").to_string(), schema: key.clone() });
            adapter.schemas.get(&key)
        };
        let at = |credential: Option<&str>| {
            looked_up(credential, instance_schema_key(credential, Some(&position_key))).or_else(|| looked_up(credential, instance_schema_key(credential, None)))
        };
        let credential_arg = credential_arg_of(&adapter.spec);
        if credential_arg.is_none()
            && let Some(direct) = at(None)
        {
            return Some(direct);
        }
        let arg_name = credential_arg.map_or("credentials", |a| a.name.as_str());
        // A credential the adapter can do without, not given: the
        // credential-free instance (listen-fire's email, which receives with none).
        let Some(raw) = args.get(arg_name).map(|raw| js::trim(raw)) else {
            return if credential_arg.is_some_and(|a| !a.required) { at(None) } else { None };
        };
        let credential = unwrap_credential_arg(&raw).unwrap_or(raw);
        if credential.is_empty() {
            return None;
        }
        at(Some(&credential))
    }
}

/// What a record field names that its schema does not describe.
enum MissingRecordType<'s> {
    Type(&'s str),
    Union(&'s str),
    UnionMember { union: &'s str, member: &'s str },
}

/// What the module's author does about a type it holds but never describes.
const LIST_THE_TYPE: &str =
    "its author lists the type among the module's entry points (marked not readable where no program reads it), so it is described; a catalog built by hand describes it among its types";

/// What the field is declared as where nothing could describe the record:
/// said after describing it, which is what to do wherever it can be.
const OR_ANY_VALUE: &str = "where the system itself does not define what the record holds, the field is declared as any value instead (`json`), and a program reads it untyped";

impl MissingRecordType<'_> {
    /// A missing type has no name it shows, as nothing describes it: it is
    /// named by its key. A union is shown by the name the catalog gives it.
    fn said(&self, schema: &InstanceSchema, at: &str, field: &str) -> String {
        let union_shown = |union: &str| schema.union_display_names.as_ref().and_then(|names| names.get(union)).map_or_else(|| union.to_string(), Clone::clone);
        match self {
            MissingRecordType::Type(missing) => {
                format!("{at}, whose field {field} holds a record of type {missing}, which the catalog does not describe: {LIST_THE_TYPE}; {OR_ANY_VALUE}")
            }
            MissingRecordType::Union(missing) => {
                format!("{at}, whose field {field} holds a record of the union {}, which the catalog does not describe: describe the union; {OR_ANY_VALUE}", union_shown(missing))
            }
            MissingRecordType::UnionMember { union, member } => format!(
                "{at}, whose field {field} holds a record of the union {}, whose member {member} the catalog does not describe: {LIST_THE_TYPE}; {OR_ANY_VALUE}",
                union_shown(union)
            ),
        }
    }
}

fn shown_or_key<'s>(schema: &'s InstanceSchema, key: &'s str) -> &'s str {
    schema.positions.get(key).and_then(|p| p.display_name.as_deref()).unwrap_or(key)
}

fn check_write_shape(
    schema: &InstanceSchema,
    shape: &super::types::WritableRootSchema,
    refuse: &dyn Fn(MissingRecordType, &str) -> String,
) -> Result<(), String> {
    for (field, type_) in shape.fields.iter().chain(shape.result_shape.iter()) {
        missing_record_type(schema, type_).map_or(Ok(()), |missing| Err(refuse(missing, field)))?;
    }
    for variant in shape.discriminated.iter().flat_map(|d| d.variants.values()) {
        check_write_shape(schema, variant, refuse)?;
    }
    Ok(())
}

/// The first record type `type_` holds, at any depth, that `schema` does not
/// describe.
fn missing_record_type<'s>(schema: &'s InstanceSchema, type_: &'s FieldType) -> Option<MissingRecordType<'s>> {
    let FieldType::Composite(composite) = type_ else { return None };
    match composite {
        Composite::List { of, .. } | Composite::MaybeAbsent { of } | Composite::Branded { of, .. } => missing_record_type(schema, of),
        Composite::Dict { of, shape } => {
            shape.iter().flat_map(|s| s.values().flatten()).find_map(|t| missing_record_type(schema, t)).or_else(|| missing_record_type(schema, of))
        }
        Composite::Tuple { of, rest } => {
            of.iter().flatten().chain(rest.iter().filter_map(|r| r.of.as_deref())).find_map(|t| missing_record_type(schema, t))
        }
        Composite::Union { of } => of.iter().find_map(|t| missing_record_type(schema, t)),
        Composite::Record { position: Some(PositionRef::Position { position }) } => {
            (!schema.positions.contains_key(position)).then_some(MissingRecordType::Type(position))
        }
        Composite::Record { position: Some(PositionRef::Union { union }) } => {
            let Some(members) = schema.unions.as_ref().and_then(|u| u.get(union)) else {
                return Some(MissingRecordType::Union(union));
            };
            members
                .iter()
                .find(|member| !schema.positions.contains_key(member.as_str()))
                .map(|member| MissingRecordType::UnionMember { union, member })
        }
        Composite::Record { position: None | Some(PositionRef::Meta {}) } | Composite::Enum { .. } | Composite::Owned { .. } => None,
    }
}

/// A construction call's arguments, by name, as their source text.
pub type Args = super::types::JsMap<String>;

/// One connected system's description a check looked up: the adapter, the
/// connection (credential) it is reached by, empty for none, and the key of
/// the schema looked for, which may be absent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SchemaRead {
    pub adapter: String,
    pub connection: String,
    pub schema: String,
}

/// The descriptions a piece of work read (`noting_schema_reads`): those it
/// looked up, or every one, when it read them all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaReads {
    pub every: bool,
    pub read: std::collections::BTreeSet<SchemaRead>,
}

thread_local! {
    static NOTED_READS: std::cell::RefCell<Option<SchemaReads>> = const { std::cell::RefCell::new(None) };
}

/// `work`'s result, and each connected system's description it read. A
/// check's answer depends on no other, so a cache of it need not miss when
/// another changes.
pub fn noting_schema_reads<R>(work: impl FnOnce() -> R) -> (R, SchemaReads) {
    let outer = NOTED_READS.with(|noted| noted.borrow_mut().replace(SchemaReads::default()));
    let result = work();
    let reads = NOTED_READS.with(|noted| {
        let reads = noted.borrow_mut().take().unwrap_or_default();
        if let Some(mut outer) = outer {
            outer.every |= reads.every;
            outer.read.extend(reads.read.iter().cloned());
            *noted.borrow_mut() = Some(outer);
        }
        reads
    });
    (result, reads)
}

fn note_schema_read(read: SchemaRead) {
    NOTED_READS.with(|noted| {
        if let Some(reads) = noted.borrow_mut().as_mut() {
            reads.read.insert(read);
        }
    });
}

/// Noted by work that reads every connected system's description at once.
pub fn note_every_schema_read() {
    NOTED_READS.with(|noted| {
        if let Some(reads) = noted.borrow_mut().as_mut() {
            reads.every = true;
        }
    });
}

/// `instanceSchemaKey({credentialName, positionKey})`: the credential import
/// name, and `::` and the entry position when one is pinned.
pub fn instance_schema_key(credential_name: Option<&str>, position_key: Option<&str>) -> String {
    let credential = credential_name.unwrap_or("");
    match position_key {
        Some(position) if !position.is_empty() => format!("{credential}::{position}"),
        _ => credential.to_string(),
    }
}
