//! An adapter's introspection (`listEntryPoints()` entries plus one
//! `describe(typeId)` descriptor per entry) projected into the checker's
//! `InstanceSchema`: a port of movement-engine's
//! `translation_graph/movement/schema_projection.ts`
//! `instanceSchemaFromDescriptors`, member for member and in the TypeScript's
//! key order (the catalog reads several maps in text order). The why of each
//! rule is in the TypeScript; the comments here say only where a JavaScript
//! semantic is reproduced on purpose.

use std::collections::{HashMap, HashSet};

use indexmap::{IndexMap, IndexSet};
use movement_checker::types::position::{TypeName, type_name_among};
use movement_parser::catalog::helpers::{union_display, union_key};
use movement_parser::util::js::cmp_utf16;
use movement_parser::catalog::types::{Composite, FieldType, JsMap, KeyOp, PositionSchema, RefusalSchema, Scalar, SettingsBecome};

use crate::json::{Js, Obj};
use crate::obj;

/// The reserved resources reference (`RESOURCES_REFERENCE_FIELD_ID`).
const RESOURCES_REFERENCE_FIELD_ID: &str = "_resources";

pub struct ProjectionInput<'a> {
    pub adapter_type: &'a str,
    pub entries: &'a [Js],
    pub reached: &'a [Js],
    /// Descriptor per entry typeId, in the order they were set.
    pub descriptors: &'a IndexMap<String, Js>,
    pub meta_descriptor: Option<&'a Js>,
    pub supports_in_place_update: bool,
    pub edges_carry_properties: bool,
    pub all_entries: Option<&'a [Js]>,
    pub lazily_walked: bool,
}

pub struct Projection {
    pub schema: Js,
    /// What the projection left out and why. The hosted product reports
    /// these; listen-fire discards them.
    pub notes: Vec<String>,
}

/// `String(value)` for a value used as an object key.
fn key(value: Option<&Js>) -> String {
    match value {
        None => "undefined".into(),
        Some(Js::Null) => "null".into(),
        Some(Js::Bool(b)) => b.to_string(),
        Some(Js::Num(n)) => n.to_string(),
        Some(Js::Str(s)) => s.clone(),
        Some(other) => other.to_json(),
    }
}

/// JavaScript truthiness.
fn truthy(value: Option<&Js>) -> bool {
    match value {
        None | Some(Js::Null) | Some(Js::Bool(false)) => false,
        Some(Js::Num(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Js::Str(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `a ?? b`.
fn nullish_or<'a>(a: Option<&'a Js>, b: Option<&'a Js>) -> Option<&'a Js> {
    match a {
        None | Some(Js::Null) => b,
        some => some,
    }
}

fn items(value: Option<&Js>) -> &[Js] {
    value.and_then(Js::as_array).unwrap_or(&[])
}

/// `referenceTargetTypeIds`: one target, or several de-duplicated in order.
pub fn reference_target_type_ids(reference: &Js) -> Vec<String> {
    match reference.get("targetTypeIds") {
        None => vec![key(reference.get("targetTypeId"))],
        Some(ids) => items(Some(ids)).iter().map(|i| key(Some(i))).collect::<IndexSet<_>>().into_iter().collect(),
    }
}

/// A union's members in the one order a listen over it plans its members
/// in, names itself by, and keeps and reads each member's heads by
/// (crate::resolve): by the names they show, as 0.18.1 placed them. Two
/// members showing one name were one type on 0.18.1, which so gave them no
/// order; their keys break the tie.
fn in_shown_order(type_ids: &[String], shown: impl Fn(&str) -> String) -> Vec<String> {
    let mut members: Vec<(String, &String)> = type_ids.iter().map(|id| (shown(id), id)).collect();
    members.sort_by(|(a_shown, a), (b_shown, b)| cmp_utf16(a_shown, b_shown).then_with(|| cmp_utf16(a, b)));
    members.into_iter().map(|(_, id)| id.clone()).collect()
}

fn is_artificial_edge(edge: &str) -> bool {
    edge.starts_with('@')
}

fn leave_out_artificial_edge(adapter_type: &str, edge: &str, notes: &mut Vec<String>) -> bool {
    if !is_artificial_edge(edge) {
        return false;
    }
    notes.push(format!(
        "{adapter_type}: the edge '{edge}' starts with '@', which is reserved for edges the engine makes (such as '@old') — it was left out; rename it in the source system to reach it"
    ));
    true
}

/// `fieldTypeFromDescriptor`: a field's type, or none for a reference (an
/// edge) or a kind with no projection. `owner` is the adapter, which owns
/// the scalars it names.
/// Where a field is projected: the adapter (an owned scalar's owner), and the
/// name a type id is known by in the schema (a record field's position, as a
/// reference's target is named).
pub struct Projecting<'a> {
    pub owner: &'a str,
    pub position_of: &'a dyn Fn(&str) -> String,
}

pub fn field_type_from_descriptor(field: &Js, at: &Projecting) -> Option<Js> {
    let owner = at.owner;
    let kind = field.get("kind").and_then(Js::as_str);
    let brands = field.get("brands");
    // A brand narrows a scalar a module vouches for; on any other kind (or
    // empty) the descriptor is malformed, and the field is left out with the
    // other fields the projection cannot type.
    if brands.is_some() && (!matches!(kind, Some("string" | "number")) || items(brands).is_empty()) {
        return None;
    }
    let scalar = match kind {
        Some("string") => {
            let known = items(field.get("knownValues"));
            if field.get("knownValues").is_some() && !known.is_empty() {
                let open = match field.get("knownValuePattern") {
                    Some(pattern) => obj! { "allowPattern" => pattern.clone() },
                    None => Obj::new(),
                };
                Js::from(obj! { "kind" => Js::str("enum"), "options" => Js::Arr(known.to_vec()), "open" => Js::from(open) })
            } else {
                Js::str("text")
            }
        }
        Some(kind @ ("number" | "boolean" | "date" | "file" | "json")) => Js::str(kind),
        Some("enum") => match field.get("enumValues") {
            None => Js::str("text"),
            Some(values) => Js::from(obj! { "kind" => Js::str("enum"), "options" => values.clone() }),
        },
        Some("owned") => {
            let owned = field.get("owned")?;
            let mut type_ = obj! { "kind" => Js::str("owned"), "name" => Js::str(owned.get("name").and_then(Js::as_str)?), "owner" => Js::str(owner) };
            for passed in ["allowPattern", "format"] {
                if let Some(value) = owned.get(passed) {
                    type_.insert(passed.into(), value.clone());
                }
            }
            Js::from(type_)
        }
        Some("record") => {
            let type_id = field.get("record")?.get("typeId").and_then(Js::as_str)?;
            let position = obj! { "kind" => Js::str("position"), "position" => Js::str((at.position_of)(type_id)) };
            Js::from(obj! { "kind" => Js::str("record"), "position" => Js::from(position) })
        }
        _ => return None,
    };
    let scalar = match brands {
        Some(brands) => Js::from(obj! { "kind" => Js::str("branded"), "of" => scalar, "brands" => brands.clone() }),
        None => scalar,
    };
    let type_ = if field.get("cardinality").and_then(Js::as_str) == Some("many") { Js::from(obj! { "kind" => Js::str("list"), "of" => scalar }) } else { scalar };
    Some(if Js::is_true(field.get("mayBeAbsent")) { Js::from(obj! { "kind" => Js::str("maybeAbsent"), "of" => type_ }) } else { type_ })
}

fn project_native_uniqueness(
    constraints: Option<&Js>,
    surface_field_by_internal_id: &HashMap<String, String>,
    edge_surface_by_field_id: &HashMap<String, String>,
    parent_edges: Option<&IndexSet<String>>,
    label: &str,
    notes: &mut Vec<String>,
) -> Vec<Vec<String>> {
    let mut projected = Vec::new();
    for branch in items(constraints.and_then(|c| c.get("any"))) {
        let all = items(branch.get("all"));
        if all.is_empty() {
            continue;
        }
        let mut group = Vec::new();
        let mut mappable = true;
        for entry in all {
            let field = key(entry.get("field"));
            if let Some(surface) = surface_field_by_internal_id.get(&field) {
                group.push(surface.clone());
            } else if let Some(edge) = edge_surface_by_field_id.get(&field) {
                group.push(edge.clone());
            } else if parent_edges.is_some_and(|p| p.contains(&field)) {
                group.push(field);
            } else {
                mappable = false;
                break;
            }
        }
        if mappable {
            projected.push(group);
        } else {
            let named = all.iter().map(|e| key(e.get("field"))).collect::<Vec<_>>().join(", ");
            notes.push(format!(
                "{label}: a native uniqueness rule references '{named}' — not all of it maps to surface names, so the rule is omitted from the declared nativeUniqueness"
            ));
        }
    }
    projected
}

fn project_fuzzy_resolution(declared: Option<&Js>, surface_field_by_internal_id: &HashMap<String, String>, label: &str, notes: &mut Vec<String>) -> Option<Js> {
    match declared {
        None | Some(Js::Bool(false)) => None,
        Some(Js::Bool(true)) => Some(Js::Bool(true)),
        Some(list) => {
            let mut fields: Vec<String> = Vec::new();
            for field_id in items(Some(list)) {
                let field_id = key(Some(field_id));
                match surface_field_by_internal_id.get(&field_id) {
                    None => notes.push(format!("{label}: fuzzy resolution names '{field_id}', which is not one of its fields — omitted")),
                    Some(surface) if !fields.contains(surface) => fields.push(surface.clone()),
                    Some(_) => {}
                }
            }
            (!fields.is_empty()).then(|| Js::strings(fields))
        }
    }
}

fn project_write_union(declaration: &Js, write_field_name_by_id: &HashMap<String, String>, label: &str, notes: &mut Vec<String>) -> Js {
    let variants = items(declaration.get("variants"))
        .iter()
        .map(|variant| {
            let variant_name = key(variant.get("name"));
            let mut fields = Vec::new();
            for field_id in items(variant.get("fields")) {
                let field_id = key(Some(field_id));
                match write_field_name_by_id.get(&field_id) {
                    Some(name) => fields.push(name.clone()),
                    None => notes.push(format!(
                        "{label}: write variant '{variant_name}' names field '{field_id}', which did not project onto the write surface — the variant is projected without it"
                    )),
                }
            }
            let mut out = Obj::new();
            if let Some(name) = variant.get("name") {
                out.insert("name".into(), name.clone());
            }
            out.insert("fields".into(), Js::strings(fields));
            Js::from(out)
        })
        .collect();
    Js::from(obj! { "variants" => Js::Arr(variants) })
}

/// `{ ...a, ...b }` over two objects.
fn spread(a: Option<&Js>, b: Option<&Js>) -> Js {
    let mut out = Obj::new();
    for source in [a, b].into_iter().flatten() {
        if let Js::Obj(map) = source {
            for (k, v) in map {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Js::from(out)
}

/// `mergeVariantShape`: the variant type's write shape merged onto the base's.
fn merge_variant_shape(base: &Obj, variant: Option<&Obj>) -> Obj {
    let mut rest = base.clone();
    rest.shift_remove("discriminated");
    let Some(variant) = variant else { return rest };
    let mut required: IndexSet<String> = IndexSet::new();
    for source in [base.get("requiredFields"), variant.get("requiredFields")] {
        for f in items(source) {
            required.insert(key(Some(f)));
        }
    }
    rest.insert("fields".into(), spread(base.get("fields"), variant.get("fields")));
    rest.insert("resultShape".into(), spread(base.get("resultShape"), variant.get("resultShape")));
    if !required.is_empty() {
        rest.insert("requiredFields".into(), Js::strings(required));
    }
    if base.get("edges").is_some() || variant.get("edges").is_some() {
        rest.insert("edges".into(), spread(base.get("edges"), variant.get("edges")));
    }
    if base.get("fieldDocs").is_some() || variant.get("fieldDocs").is_some() {
        rest.insert("fieldDocs".into(), spread(base.get("fieldDocs"), variant.get("fieldDocs")));
    }
    if base.get("fieldFunctions").is_some() || variant.get("fieldFunctions").is_some() {
        rest.insert("fieldFunctions".into(), spread(base.get("fieldFunctions"), variant.get("fieldFunctions")));
    }
    if let Some(write_union) = variant.get("writeUnion") {
        rest.insert("writeUnion".into(), write_union.clone());
    }
    rest
}

/// The flags an edge carries over from its reference: (reference member,
/// projected only when it is `true`).
const EDGE_TRUE_FLAGS: &[&str] = &["ephemeral"];

/// What a reference or a listenable entry says of its arrivals and of being
/// listed under a listen, passed through as declared, in this order.
const LISTENING: [&str; 12] = [
    "cursor",
    "identity",
    "version",
    "bounded",
    "boundedBy",
    "delivery",
    "pollEverySeconds",
    "carries",
    "scopedBy",
    "attributes",
    "addressed",
    "membersChange",
];

fn pass_listening(declared: &Js, onto: &mut Obj) {
    for passed in LISTENING {
        if let Some(value) = declared.get(passed) {
            onto.insert(passed.into(), value.clone());
        }
    }
}

pub fn instance_schema_from_descriptors(input: &ProjectionInput) -> Projection {
    let mut notes = Vec::new();
    let adapter_type = input.adapter_type;
    let meta_entries = input.all_entries.unwrap_or(input.entries);
    let all_entries: Vec<&Js> = meta_entries.iter().chain(input.reached).collect();
    let meta_edge_type_ids: HashSet<String> = meta_entries.iter().map(|e| key(e.get("typeId"))).collect();
    // Every type is keyed by the module's own id for it, and shows its
    // `displayName`: two tables of one name in one connection are two types,
    // and a program's written name is read to a key by the checker alone.
    let display_of = |type_id: &str| -> Option<String> {
        all_entries.iter().find(|e| key(e.get("typeId")) == type_id).map(|e| key(e.get("displayName")))
    };
    let target_ids_of = |reference: &Js| -> Vec<String> { reference_target_type_ids(reference).into_iter().collect::<IndexSet<_>>().into_iter().collect() };

    let mut edge_target_ids: IndexSet<String> = IndexSet::new();
    let mut incoming_edge_names: HashMap<String, IndexSet<String>> = HashMap::new();
    for descriptor in input.descriptors.values() {
        for reference in items(descriptor.get("references")) {
            for type_id in target_ids_of(reference) {
                edge_target_ids.insert(type_id.clone());
                incoming_edge_names.entry(type_id).or_default().insert(key(nullish_or(reference.get("name"), reference.get("fieldId"))));
            }
        }
    }

    let mut positions = Obj::new();
    let mut collections = Obj::new();
    let mut root_capabilities: IndexMap<String, Js> = IndexMap::new();
    for reference in items(input.meta_descriptor.and_then(|m| m.get("references"))) {
        if let Some(capability) = reference.get("capability") {
            root_capabilities.insert(key(nullish_or(reference.get("name"), reference.get("fieldId"))), capability.clone());
        }
    }
    let mut unions = Obj::new();
    let mut union_display_names = Obj::new();
    // Shapes by type key; `writableRoots`, `createShapes` and `updateShapes` name them and are
    // materialised at the end, since the TypeScript's registries alias the
    // shape objects a discriminated write later extends.
    let mut shape_by_name: IndexMap<String, Obj> = IndexMap::new();
    let mut writable_roots: Vec<String> = Vec::new();
    let mut refusals = Obj::new();
    let mut writable_targets: IndexSet<String> = IndexSet::new();
    let mut projected_ids: HashSet<String> = HashSet::new();
    // A type a record field holds is described, even one marked not
    // readable, so a value written to the field can be held to it. A
    // position gives it no collection: nothing walks to, lists or listens on
    // it that could not before.
    let held_ids: HashSet<String> = input
        .descriptors
        .values()
        .flat_map(|descriptor| items(descriptor.get("fields")))
        .filter(|field| field.get("kind").and_then(Js::as_str) == Some("record"))
        .filter_map(|field| field.get("record")?.get("typeId").and_then(Js::as_str))
        .map(str::to_string)
        .collect();
    let shown_as = |position: &mut Js, name: &str, type_id: &str| {
        if name != type_id && let Js::Obj(fields) = position {
            fields.insert("displayName".into(), Js::str(name));
        }
    };

    for entry in input.entries.iter().chain(input.reached) {
        let name = key(entry.get("displayName"));
        let type_id = key(entry.get("typeId"));
        // An entry listed twice is one type; two that differ under one id are
        // refused before a projection (`one_type_per_id`).
        if !projected_ids.insert(type_id.clone()) {
            continue;
        }

        let readable = truthy(entry.get("readable"));
        let listenable = Js::is_true(entry.get("listenable"));
        let named = readable || listenable || Js::is_true(entry.get("fires")) || edge_target_ids.contains(&type_id);
        let held_only = !named && held_ids.contains(&type_id);
        let positioned = named || held_only;
        if meta_edge_type_ids.contains(&type_id) && (readable || truthy(entry.get("writable")) || listenable) {
            let collection_name = nullish_or(entry.get("collectionName"), None).map(|c| key(Some(c))).unwrap_or_else(|| name.clone());
            if !leave_out_artificial_edge(adapter_type, &collection_name, &mut notes) {
                let mut collection = obj! { "target" => Js::str(&type_id) };
                // The root descriptor's word on the collection, else the
                // entry's own: a host that asks no root descriptor (listen-fire)
                // reads it there.
                if let Some(capability) = root_capabilities.get(&collection_name).or(entry.get("capability")) {
                    collection.insert("capability".into(), capability.clone());
                }
                if let Some(count) = entry.get("expectedRecords") {
                    collection.insert("expectedRecords".into(), count.clone());
                }
                if !readable {
                    collection.insert("readable".into(), Js::Bool(false));
                }
                if listenable {
                    collection.insert("listenable".into(), Js::Bool(true));
                }
                pass_listening(entry, &mut collection);
                // A type with no position a program names has nowhere else to
                // say what it is.
                if !named && let Some(description) = input.descriptors.get(&type_id).and_then(described).or_else(|| described(entry)) {
                    collection.insert("description".into(), Js::str(description));
                }
                collections.insert(collection_name, Js::from(collection));
            }
        }

        let Some(descriptor) = input.descriptors.get(&type_id) else {
            if positioned {
                let mut position = undescribed();
                shown_as(&mut position, &name, &type_id);
                if held_only && let Js::Obj(fields) = &mut position {
                    fields.insert("heldOnly".into(), Js::Bool(true));
                }
                positions.insert(type_id, position);
            }
            continue;
        };

        let mut properties = Obj::new();
        let mut property_capabilities = Obj::new();
        let mut writable_fields = Obj::new();
        let mut write_only_properties: Vec<String> = Vec::new();
        let mut ambiguous_properties: Vec<String> = Vec::new();
        let mut pinned_properties: Vec<String> = Vec::new();
        let mut required_fields: Vec<String> = Vec::new();
        let mut field_docs = Obj::new();
        let mut field_functions = Obj::new();
        let mut position_field_docs = Obj::new();
        let mut field_ids = Obj::new();
        let mut changed_fields = Obj::new();
        let mut write_field_name_by_id: HashMap<String, String> = HashMap::new();
        let mut dropped_field = false;
        let fields = items(descriptor.get("fields"));
        for field in fields {
            let position_of = |type_id: &str| type_id.to_string();
            let Some(type_) = field_type_from_descriptor(field, &Projecting { owner: adapter_type, position_of: &position_of }) else {
                if field.get("kind").and_then(Js::as_str) != Some("reference") {
                    dropped_field = true;
                }
                continue;
            };
            let field_name = key(field.get("displayName"));
            let description = described(field);
            // A later field of a name already read: reads resolve to the
            // first, and a write to the last, as the engine finds the field
            // it writes (the last of a display name wins).
            let repeated = properties.contains_key(&field_name) || write_only_properties.contains(&field_name);
            // The engine's required check fails a write where ANY field of the
            // name is required and missing, though it takes type, functions
            // and docs from the last.
            let mut was_required = false;
            if repeated {
                if !ambiguous_properties.contains(&field_name) {
                    ambiguous_properties.push(field_name.clone());
                }
                notes.push(format!("{adapter_type}: '{name}' has more than one field named '{field_name}' — reads resolve to the first, writes to the last"));
                writable_fields.shift_remove(&field_name);
                was_required = required_fields.contains(&field_name);
                required_fields.retain(|f| *f != field_name);
                field_docs.shift_remove(&field_name);
                field_functions.shift_remove(&field_name);
            } else if let Some(description) = &description {
                position_field_docs.insert(field_name.clone(), Js::str(description));
            }
            if Js::is_true(field.get("pinned")) && !repeated {
                pinned_properties.push(field_name.clone());
            }
            if repeated {
            } else if Js::is_false(field.get("readable")) {
                write_only_properties.push(field_name.clone());
            } else {
                properties.insert(field_name.clone(), type_.clone());
                if let Some(capability) = field.get("capability") {
                    property_capabilities.insert(field_name.clone(), capability.clone());
                }
                let field_id = key(field.get("fieldId"));
                if field_id != field_name {
                    field_ids.insert(field_name.clone(), Js::str(field_id));
                }
                if let Some(changed) = field.get("changedIn") {
                    changed_fields.insert(field_name.clone(), changed.clone());
                }
            }
            if truthy(field.get("writable")) {
                // `mayBeAbsent` is a read's promise (a record may not hold the
                // field); a write gives the field a value.
                let written = if Js::is_true(field.get("mayBeAbsent")) { type_.get("of").cloned().unwrap_or(type_) } else { type_ };
                writable_fields.insert(field_name.clone(), written);
                write_field_name_by_id.insert(key(field.get("fieldId")), field_name.clone());
                if Js::is_true(field.get("required")) || was_required {
                    required_fields.push(field_name.clone());
                }
                if let Some(description) = description {
                    field_docs.insert(field_name.clone(), Js::str(description));
                }
                let offered: Vec<String> = items(field.get("functions")).iter().map(|function| key(function.get("name"))).collect();
                if !offered.is_empty() {
                    field_functions.insert(field_name.clone(), Js::strings(&offered));
                }
            } else if was_required {
                // A later field of the name that cannot be written does not
                // lift the requirement an earlier one made: the engine counts
                // each field of the name on its own.
                required_fields.push(field_name.clone());
            }
        }

        let mut edges = Obj::new();
        let mut edge_surface_by_field_id: HashMap<String, String> = HashMap::new();
        let mut required_edges: Vec<Js> = Vec::new();
        for reference in items(descriptor.get("references")) {
            let edge = key(nullish_or(reference.get("name"), reference.get("fieldId")));
            if leave_out_artificial_edge(adapter_type, &edge, &mut notes) {
                continue;
            }
            let field_id = key(reference.get("fieldId"));
            let target_ids = target_ids_of(reference);
            let polymorphic = target_ids.len() > 1;
            let target = if polymorphic { Some(union_key(&target_ids)) } else { target_ids.first().cloned() };
            if polymorphic && let Some(target) = &target {
                unions.insert(target.clone(), Js::strings(in_shown_order(&target_ids, |id| display_of(id).unwrap_or_else(|| id.to_string()))));
                let target_names: Vec<String> = target_ids.iter().map(|id| display_of(id).unwrap_or_else(|| id.clone())).collect();
                union_display_names.insert(target.clone(), Js::str(union_display(&target_names)));
            }
            let unpublished: Vec<String> = reference_target_type_ids(reference).into_iter().filter(|t| display_of(t).is_none()).collect();
            if !unpublished.is_empty() && field_id != RESOURCES_REFERENCE_FIELD_ID && !input.lazily_walked {
                notes.push(format!(
                    "{adapter_type}: '{name}' reference '{edge}' targets {}, which listEntryPoints does not publish — the internal id will surface; publish the type or name it naturally",
                    unpublished.iter().map(|t| format!("'{t}'")).collect::<Vec<_>>().join(", ")
                ));
            }
            let replaces = match edges.get(&edge) {
                None => true,
                Some(existing) => Js::is_true(existing.get("resources")) && field_id != RESOURCES_REFERENCE_FIELD_ID,
            };
            if replaces {
                edges.insert(edge.clone(), Js::from(edge_schema(reference, target.as_deref(), polymorphic, &field_id)));
                if Js::is_true(reference.get("required")) {
                    let mut required = obj! { "edge" => Js::str(&edge) };
                    if let Some(target) = &target {
                        required.insert("from".into(), Js::str(target));
                    }
                    required_edges.push(Js::from(required));
                }
            }
            if Js::is_true(reference.get("writable")) {
                writable_targets.extend(target_ids.iter().cloned());
            }
            edge_surface_by_field_id.insert(field_id, edge);
        }

        if positioned {
            let mut position = obj! { "properties" => Js::from(properties.clone()), "edges" => Js::from(edges.clone()) };
            if !property_capabilities.is_empty() {
                position.insert("propertyCapabilities".into(), Js::from(property_capabilities));
            }
            if dropped_field {
                position.insert("openProperties".into(), Js::Bool(true));
            }
            if !write_only_properties.is_empty() {
                position.insert("writeOnlyProperties".into(), Js::strings(&write_only_properties));
            }
            if !ambiguous_properties.is_empty() {
                position.insert("ambiguousProperties".into(), Js::strings(&ambiguous_properties));
            }
            if !pinned_properties.is_empty() {
                position.insert("pinnedProperties".into(), Js::strings(&pinned_properties));
            }
            if Js::is_true(descriptor.get("deletable")) {
                position.insert("deletable".into(), Js::Bool(true));
            }
            if let Some(description) = described(descriptor).or_else(|| described(entry)) {
                position.insert("description".into(), Js::str(description));
            }
            if !position_field_docs.is_empty() {
                position.insert("fieldDocs".into(), Js::from(position_field_docs));
            }
            if !field_ids.is_empty() {
                position.insert("fieldIds".into(), Js::from(field_ids));
            }
            if !changed_fields.is_empty() {
                position.insert("changedFields".into(), Js::from(changed_fields));
            }
            if held_only {
                position.insert("heldOnly".into(), Js::Bool(true));
            }
            let mut position = Js::from(position);
            shown_as(&mut position, &name, &type_id);
            positions.insert(type_id.clone(), position);
        }

        // By the type's key, as a type only ever written has no position.
        let refused = refusals_of(descriptor);
        if !refused.is_empty() {
            refusals.insert(type_id.clone(), refusals_js(&refused));
        }

        if !writable_fields.is_empty() {
            let surface_field_by_internal_id: HashMap<String, String> = fields
                .iter()
                .filter(|f| properties.contains_key(&key(f.get("displayName"))))
                .map(|f| (key(f.get("fieldId")), key(f.get("displayName"))))
                .rev() // `new Map(pairs)`: a repeated id keeps the last pair's name
                .fold(HashMap::new(), |mut m, (k, v)| {
                    m.entry(k).or_insert(v);
                    m
                });
            let native_uniqueness = project_native_uniqueness(
                descriptor.get("uniquenessConstraints"),
                &surface_field_by_internal_id,
                &edge_surface_by_field_id,
                incoming_edge_names.get(&type_id),
                &name,
                &mut notes,
            );
            let mut fuzzy_names = write_field_name_by_id.clone();
            fuzzy_names.extend(surface_field_by_internal_id.iter().map(|(k, v)| (k.clone(), v.clone())));
            let fuzzy_resolution = project_fuzzy_resolution(descriptor.get("supportsFuzzyResolution"), &fuzzy_names, &name, &mut notes);
            let write_union = descriptor.get("writeUnion").map(|d| project_write_union(d, &write_field_name_by_id, &name, &mut notes));

            let mut result_shape = obj! { "externalId" => Js::str("text"), "url" => Js::str("text") };
            for (k, v) in properties.iter().chain(writable_fields.iter()) {
                result_shape.insert(k.clone(), v.clone());
            }
            let mut shape = obj! { "fields" => Js::from(writable_fields), "resultShape" => Js::from(result_shape) };
            if !native_uniqueness.is_empty() {
                shape.insert("nativeUniqueness".into(), Js::Arr(native_uniqueness.into_iter().map(Js::strings).collect()));
            }
            if !edges.is_empty() {
                shape.insert("edges".into(), Js::from(edges));
            }
            if !required_edges.is_empty() {
                shape.insert("requiredEdges".into(), Js::Arr(required_edges));
            }
            if !required_fields.is_empty() {
                shape.insert("requiredFields".into(), Js::strings(&required_fields));
            }
            if !field_docs.is_empty() {
                shape.insert("fieldDocs".into(), Js::from(field_docs));
            }
            if !field_functions.is_empty() {
                shape.insert("fieldFunctions".into(), Js::from(field_functions));
            }
            if let Some(fuzzy) = fuzzy_resolution {
                shape.insert("fuzzyResolution".into(), fuzzy);
            }
            if Js::is_false(descriptor.get("uniquenessAuthorable")) {
                shape.insert("uniquenessAuthorable".into(), Js::Bool(false));
            }
            if let Some(write_union) = write_union {
                shape.insert("writeUnion".into(), write_union);
            }
            // A type only written to has no position to carry the name.
            if name != type_id {
                shape.insert("displayName".into(), Js::str(&name));
            }
            shape_by_name.insert(type_id.clone(), shape);
            if truthy(entry.get("writable")) {
                writable_roots.push(type_id);
            }
        }
    }

    let entry_ids: HashSet<String> = all_entries.iter().map(|e| key(e.get("typeId"))).collect();
    for target in &edge_target_ids {
        if positions.contains_key(target) || entry_ids.contains(target) {
            continue;
        }
        positions.insert(target.clone(), undescribed());
    }

    let create_shapes: Vec<String> = writable_targets
        .iter()
        .filter(|t| !writable_roots.contains(t) && shape_by_name.contains_key(*t))
        .cloned()
        .collect();
    let update_shapes: Vec<String> = match input.supports_in_place_update {
        true => shape_by_name.keys().filter(|t| !writable_roots.contains(t) && !create_shapes.contains(t)).cloned().collect(),
        false => Vec::new(),
    };

    let described: Vec<(String, String)> =
        all_entries.iter().map(|e| (key(e.get("typeId")), key(e.get("displayName")))).filter(|(id, _)| input.descriptors.contains_key(id)).collect();
    let described_names: Vec<(&str, &str)> = described.iter().map(|(id, shown)| (id.as_str(), shown.as_str())).collect();
    for (type_id, descriptor) in input.descriptors {
        let Some(declaration) = descriptor.get("discriminatedWrite") else { continue };
        let name = display_of(type_id).unwrap_or_else(|| type_id.clone());
        let Some(base) = shape_by_name.get(type_id).cloned() else { continue };
        let mut variants = Obj::new();
        if let Some(Js::Obj(variant_types)) = declaration.get("variantTypes") {
            for (literal, variant_type) in variant_types {
                let written = key(Some(variant_type));
                // The contract names a variant's type as a program writes it,
                // by the name it shows; an entry's id is read as itself first.
                let variant_type_name = match described.iter().any(|(id, _)| *id == written) {
                    true => written.clone(),
                    false => match type_name_among(&written, &described_names) {
                        TypeName::Stands(type_key) => type_key,
                        TypeName::Ambiguous(ambiguous) => {
                            notes.push(format!(
                                "{adapter_type}: {name} declares write variant \"{literal}\" as type '{written}', which {} types show — the variant is omitted rather than built from one of them: name the variant's type by its id",
                                ambiguous.keys.len()
                            ));
                            continue;
                        }
                        TypeName::Unknown => {
                            notes.push(format!(
                                "{adapter_type}: {name} declares write variant \"{literal}\" as type '{written}', which was never described — the variant is omitted rather than collapsed onto the base shape, so a body naming that variant's own fields is rejected rather than silently accepted."
                            ));
                            continue;
                        }
                    },
                };
                let mut variant = merge_variant_shape(&base, shape_by_name.get(&variant_type_name));
                // The variant's handle stands on its type only where a program
                // may name it: a type only a record field holds gives the
                // write no position, as 0.18.1, which held no such type, gave none.
                let named = positions
                    .get(&variant_type_name)
                    .is_some_and(|position| movement_parser::catalog::types::read_catalog::<PositionSchema>(&position.to_json()).is_ok_and(|p| p.named_by_programs()));
                if named {
                    variant.insert("position".into(), Js::str(&variant_type_name));
                }
                variants.insert(literal.clone(), Js::from(variant));
            }
        }
        let mut discriminated = Obj::new();
        if let Some(discriminant) = declaration.get("discriminant") {
            discriminated.insert("discriminant".into(), discriminant.clone());
        }
        discriminated.insert("variants".into(), Js::from(variants));
        if let Some(shape) = shape_by_name.get_mut(type_id) {
            shape.insert("discriminated".into(), Js::from(discriminated));
        }
    }

    let published_collection_names: HashSet<String> = all_entries
        .iter()
        .filter(|e| Js::is_true(e.get("readable")) || Js::is_true(e.get("writable")) || Js::is_true(e.get("listenable")))
        .map(|e| key(nullish_or(e.get("collectionName"), e.get("displayName"))))
        .collect();
    for collection_name in root_capabilities.keys() {
        if !published_collection_names.contains(collection_name) {
            notes.push(format!(
                "{adapter_type}: the root descriptor declares a capability for '{collection_name}', which listEntryPoints publishes no collection under — the declaration is dropped; give the two the same name"
            ));
        }
    }
    let materialise = |names: &[String]| -> Obj {
        names.iter().filter_map(|n| shape_by_name.get(n).map(|s| (n.clone(), Js::from(s.clone())))).collect()
    };
    let mut schema = obj! { "positions" => Js::from(positions), "collections" => Js::from(collections) };
    if !unions.is_empty() {
        schema.insert("unions".into(), Js::from(unions));
        schema.insert("unionDisplayNames".into(), Js::from(union_display_names));
    }
    schema.insert("writableRoots".into(), Js::from(materialise(&writable_roots)));
    if !create_shapes.is_empty() {
        schema.insert("createShapes".into(), Js::from(materialise(&create_shapes)));
    }
    if !update_shapes.is_empty() {
        schema.insert("updateShapes".into(), Js::from(materialise(&update_shapes)));
    }
    if input.supports_in_place_update {
        schema.insert("supportsInPlaceUpdate".into(), Js::Bool(true));
    }
    if input.edges_carry_properties {
        schema.insert("edgesCarryProperties".into(), Js::Bool(true));
    }
    if !refusals.is_empty() {
        schema.insert("refusals".into(), Js::from(refusals));
    }
    Projection { schema: Js::from(schema), notes }
}

fn undescribed() -> Js {
    Js::from(obj! { "properties" => Js::from(Obj::new()), "edges" => Js::from(Obj::new()), "undescribed" => Js::Bool(true) })
}

/// How many records a reference's edge holds, in the catalog's words: a
/// module's `cardinality: 'one'` is one or none, and only `neverEmpty` beside
/// it makes it exactly one. `many`, or nothing said, projects nothing.
fn holds_of(reference: &Js) -> Option<&'static str> {
    match (reference.get("cardinality").and_then(Js::as_str), Js::is_true(reference.get("neverEmpty"))) {
        (Some("one"), true) => Some("one"),
        (Some("one"), false) => Some("oneOrZero"),
        _ => None,
    }
}

/// One reference's edge, its members in the TypeScript's order.
fn edge_schema(reference: &Js, target: Option<&str>, polymorphic: bool, field_id: &str) -> Obj {
    let mut edge = Obj::new();
    if let Some(target) = target {
        edge.insert("target".into(), Js::str(target));
    }
    let mut flag = |name: &str, when: bool, value: Js| {
        if when {
            edge.insert(name.into(), value);
        }
    };
    flag("polymorphic", polymorphic, Js::Bool(true));
    flag("required", Js::is_true(reference.get("required")), Js::Bool(true));
    if let Some(holds) = holds_of(reference) {
        flag("holds", true, Js::str(holds));
    }
    for passed in ["capability", "sequenced"] {
        if let Some(value) = reference.get(passed) {
            flag(passed, true, value.clone());
        }
    }
    for name in EDGE_TRUE_FLAGS {
        flag(name, Js::is_true(reference.get(name)), Js::Bool(true));
    }
    flag("readable", Js::is_false(reference.get("readable")), Js::Bool(false));
    flag("writable", Js::is_true(reference.get("writable")), Js::Bool(true));
    flag("linkable", Js::is_false(reference.get("linkable")), Js::Bool(false));
    for name in ["requiresLiveRecord", "subject", "listenable"] {
        flag(name, Js::is_true(reference.get(name)), Js::Bool(true));
    }
    for passed in LISTENING {
        if let Some(value) = reference.get(passed) {
            flag(passed, true, value.clone());
        }
    }
    for passed in ["genericOver", "literalsFrom", "answerShapeFrom"] {
        if let Some(value) = reference.get(passed) {
            flag(passed, true, value.clone());
        }
    }
    flag("resources", field_id == RESOURCES_REFERENCE_FIELD_ID, Js::Bool(true));
    if let Some(description) = described(reference) {
        edge.insert("description".into(), Js::str(description));
    }
    edge
}

/// The refusal of a reference that declares a key 0.13 retired, naming what
/// replaces it (engine-contracts `retiredReferenceKey` says the same).
pub fn retired_reference_key(reference: &Js) -> Option<String> {
    let retired = ["awaitable", "watchable", "resolvesEmpty"].into_iter().find(|retired| reference.get(retired).is_some())?;
    let name = reference_name(reference);
    let instead = if retired == "resolvesEmpty" {
        "a deleted record leaves the wait waiting on every edge, so there is nothing to declare: drop it"
    } else {
        "declare 'listenable: true' (and, optionally, 'identity': the landing's field that names an arrival)"
    };
    Some(format!("'{name}' declares '{retired}', retired in 0.13: {instead}"))
}

/// The refusal of a reference that says `neverEmpty` beside anything but
/// `cardinality: 'one'` (engine-contracts says the same in the same words).
pub fn never_empty_beside_many(reference: &Js) -> Option<String> {
    let cardinality = reference.get("cardinality").and_then(Js::as_str).unwrap_or("missing");
    if !Js::is_true(reference.get("neverEmpty")) || cardinality == "one" {
        return None;
    }
    let name = reference_name(reference);
    Some(format!(
        "'{name}' declares 'neverEmpty: true' beside cardinality '{cardinality}': an edge that holds many records is not never empty. Say cardinality 'one' to declare exactly one, or drop 'neverEmpty'"
    ))
}

/// A refusal field's type: text (a descriptor's `string`), number, boolean,
/// date or datetime, or a list of one. None for any other kind.
fn refusal_field_type(field: &Js) -> Option<FieldType> {
    let scalar = match field.get("kind").and_then(Js::as_str)? {
        "string" => Scalar::Text,
        "number" => Scalar::Number,
        "boolean" => Scalar::Boolean,
        "date" => Scalar::Date,
        "datetime" => Scalar::Datetime,
        _ => return None,
    };
    let scalar = FieldType::Scalar(scalar);
    Some(if field.get("cardinality").and_then(Js::as_str) == Some("many") { FieldType::Composite(Composite::List { of: Box::new(scalar), unordered: None }) } else { scalar })
}

/// A descriptor's refusals as the catalog holds them. A field of a kind a
/// refusal cannot carry is left out here, and refused by `refusal_refused`
/// before a projection is made of the descriptor.
pub fn refusals_of(descriptor: &Js) -> Vec<RefusalSchema> {
    items(descriptor.get("refusals"))
        .iter()
        .map(|refusal| RefusalSchema {
            kind: key(refusal.get("kind")),
            description: described(refusal),
            fields: match refusal.get("fields") {
                Some(Js::Obj(fields)) => fields.iter().filter_map(|(name, field)| Some((name.clone(), refusal_field_type(field)?))).collect(),
                _ => JsMap::default(),
            },
        })
        .collect()
}

fn refusals_js(refusals: &[RefusalSchema]) -> Js {
    Js::parse(&serde_json::to_vec(refusals).expect("a refusal serialises")).expect("a refusal's own JSON parses")
}

fn spell_refusal_field_type(type_: &FieldType) -> String {
    match type_ {
        FieldType::Scalar(scalar) => scalar.name().to_string(),
        FieldType::Composite(Composite::List { of, .. }) => format!("a list of {}", spell_refusal_field_type(of)),
        FieldType::Composite(_) => "a type a refusal cannot carry".to_string(),
    }
}

/// What a value is, in a fault's words: what was written, never a name for
/// its absence (engine-contracts `writtenAs` says the same).
fn written_as(value: Option<&Js>) -> String {
    match value {
        None => "nothing".into(),
        Some(Js::Null) => "null".into(),
        Some(Js::Bool(b)) => b.to_string(),
        Some(Js::Num(_)) => "a number".into(),
        Some(Js::Str(s)) => format!("'{s}'"),
        Some(Js::Arr(_)) => "a list".into(),
        Some(Js::Obj(_)) => "an object".into(),
    }
}

/// What a descriptor's `refusals` may not be, one text for each fault, every
/// fault reported (engine-contracts `refusalFaults` judges the same value in
/// the same words, held equal by refusal_descriptor.cases.json): anything but a
/// list of objects, a kind that is not text or is empty or declared twice, a
/// description or `fields` that is not what it should be, a field named `Kind`
/// or `Message` (every refusal already carries both), a field that is not
/// `{ kind, cardinality? }` of a kind and a cardinality a refusal can carry,
/// two kinds that give one field name two types (a handler that names both
/// reads the field as one type). An empty list declares nothing.
pub fn refusal_faults(type_id: &str, descriptor: &Js) -> Vec<String> {
    let mut faults = Vec::new();
    let refusals = match descriptor.get("refusals") {
        None => return faults,
        Some(Js::Arr(refusals)) => refusals,
        other => {
            faults.push(format!("'{type_id}' refusals is {}: declare a list of refusals, each {{ kind, fields }}", written_as(other)));
            return faults;
        }
    };
    let mut kinds: HashSet<&str> = HashSet::new();
    let mut type_of_field: HashMap<&str, (&str, String)> = HashMap::new();
    for refusal in refusals {
        if !matches!(refusal, Js::Obj(_)) {
            faults.push(format!("'{type_id}' declares a refusal that is {}: write each refusal as {{ kind, fields }}", written_as(Some(refusal))));
            continue;
        }
        let kind = match refusal.get("kind") {
            Some(Js::Str(kind)) if !kind.is_empty() => kind.as_str(),
            Some(Js::Str(_)) => {
                faults.push(format!("'{type_id}' declares a refusal with no kind: name each refusal by the kind a program handles it as"));
                continue;
            }
            other => {
                faults.push(format!("'{type_id}' declares a refusal whose kind is {}: name each refusal by the kind a program handles it as", written_as(other)));
                continue;
            }
        };
        let at = format!("'{type_id}' refusal '{kind}'");
        if !kinds.insert(kind) {
            faults.push(format!("{at} is declared twice: one kind, one meaning"));
            continue;
        }
        match refusal.get("description") {
            None | Some(Js::Str(_)) => {}
            other => faults.push(format!("{at} has a description that is {}: a description is text", written_as(other))),
        }
        let fields = match refusal.get("fields") {
            None => continue,
            Some(Js::Obj(fields)) => fields,
            other => {
                faults.push(format!("{at} has fields that are {}: name each field as {{ name: {{ kind }} }}", written_as(other)));
                continue;
            }
        };
        for (name, field) in fields {
            if name == "Kind" || name == "Message" {
                faults.push(format!("{at} has a field named '{name}': every refusal already carries a Kind and a Message, so name the field otherwise"));
                continue;
            }
            if !matches!(field, Js::Obj(_)) {
                faults.push(format!("{at} field '{name}' is {}: a refusal field is {{ kind, cardinality? }}", written_as(Some(field))));
                continue;
            }
            let type_ = refusal_field_type(field);
            if type_.is_none() {
                faults.push(format!(
                    "{at} field '{name}' is of kind {}: a refusal field is text (string), number, boolean, date or datetime, or a list of one of them",
                    written_as(field.get("kind"))
                ));
            }
            let cardinality_fault = match field.get("cardinality") {
                None => false,
                Some(Js::Str(c)) => c != "one" && c != "many",
                Some(_) => true,
            };
            if cardinality_fault {
                faults.push(format!("{at} field '{name}' has cardinality {}: a refusal field is 'one' or 'many'", written_as(field.get("cardinality"))));
            }
            let Some(type_) = type_.filter(|_| !cardinality_fault) else { continue };
            let spelled = spell_refusal_field_type(&type_);
            match type_of_field.get(name.as_str()) {
                None => {
                    type_of_field.insert(name, (kind, spelled));
                }
                Some((earlier, earlier_type)) if *earlier_type != spelled => faults.push(format!(
                    "'{type_id}' refusals '{earlier}' and '{kind}' both have a field '{name}', of {earlier_type} and of {spelled}: give the field one type, or name them apart"
                )),
                Some(_) => {}
            }
        }
    }
    faults
}

/// The refusal of a descriptor whose refusals may not be: `refusal_faults`, in one text.
pub fn refusal_refused(type_id: &str, descriptor: &Js) -> Option<String> {
    Some(refusal_faults(type_id, descriptor)).filter(|faults| !faults.is_empty()).map(|faults| faults.join("; "))
}

/// The keys 0.13 retired from an entry point (`fires`, `firesOn`) and from a
/// manifest (`subscribableEvents`, `defaultSubscribedEvents`, `listenConfig`,
/// `subscriptionScopeKeys`): each said what a settings listen could hear.
pub const RETIRED_ENTRY_KEYS: [&str; 2] = ["fires", "firesOn"];
pub const RETIRED_MANIFEST_KEYS: [&str; 4] = ["subscribableEvents", "defaultSubscribedEvents", "listenConfig", "subscriptionScopeKeys"];

/// The refusal of a module that lists two different types under one id:
/// the id is a type's one identity, so the connection could not say which
/// of the two a record stamped with it is. An entry listed twice alike is
/// one type.
pub fn one_type_per_id(entries: &[Js]) -> Option<String> {
    entries.iter().enumerate().find_map(|(at, entry)| {
        let type_id = entry.get("typeId").and_then(Js::as_str)?;
        let other = entries[..at].iter().find(|earlier| earlier.get("typeId").and_then(Js::as_str) == Some(type_id) && *earlier != entry)?;
        let (first, second) = (key(other.get("displayName")), key(entry.get("displayName")));
        let shown = if first == second { format!(", both shown '{first}'") } else { format!(" ('{first}' and '{second}')") };
        Some(format!("lists two different types under the id '{type_id}'{shown}: give each type its own id"))
    })
}

/// The refusal of an entry point (or, `name` its adapter, a manifest) that
/// declares a key 0.13 retired (engine-contracts `retiredEntryKey` says the
/// same).
pub fn retired_entry_key(name: &str, declared: &Js, keys: &[&str]) -> Option<String> {
    let retired = keys.iter().find(|retired| declared.get(retired).is_some())?;
    Some(format!("'{name}' declares '{retired}', retired in 0.13: declare a listenable edge (and the settings it replaces in 'listenSettingsBecome')"))
}

/// The refusal of a field of kind `owned` that names no scalar: it would
/// project as nothing, leaving its position open (engine-contracts
/// `unreadableOwnedField` says the same).
pub fn unreadable_owned_field(field: &Js) -> Option<String> {
    if field.get("kind").and_then(Js::as_str) != Some("owned") {
        return None;
    }
    let named = field.get("owned").and_then(|owned| owned.get("name")).and_then(Js::as_str).is_some_and(|name| !name.is_empty());
    (!named).then(|| format!("'{}' is of kind 'owned' but declares no 'owned.name': name the scalar its adapter parses", key(field.get("displayName"))))
}

/// The refusal of a field of kind `record` that names no type: it would
/// project as nothing (engine-contracts `unreadableRecordField` says the same).
pub fn unreadable_record_field(field: &Js) -> Option<String> {
    if field.get("kind").and_then(Js::as_str) != Some("record") {
        return None;
    }
    let named = field.get("record").and_then(|record| record.get("typeId")).and_then(Js::as_str).is_some_and(|id| !id.is_empty());
    (!named).then(|| format!("'{}' is of kind 'record' but declares no 'record.typeId': name the type of the record it holds", key(field.get("displayName"))))
}

/// The refusal of a reference whose `identity` or `version` names a field its
/// landing does not declare (engine-contracts `undeclaredArrivalField` says
/// the same). A landing nobody described is not judged: it declares nothing
/// either way.
pub fn undeclared_arrival_field(reference: &Js, descriptors: &IndexMap<String, Js>) -> Option<String> {
    arrival_field_refusal(&reference_name(reference), reference, &reference_target_type_ids(reference), descriptors)
}

/// How a refusal names a reference: its name, else its field id.
pub fn reference_name(reference: &Js) -> String {
    key(nullish_or(reference.get("name"), reference.get("fieldId")))
}

/// The refusal of `name`'s `identity` or `version`, read from `declared`,
/// naming a field none of its `landings` declares.
fn arrival_field_refusal(name: &str, declared: &Js, landings: &[String], descriptors: &IndexMap<String, Js>) -> Option<String> {
    ["identity", "version"].into_iter().find_map(|role| {
        let field = declared.get(role).and_then(Js::as_str)?;
        undeclared_landing_field(landings, descriptors, field, |field, landing, declared| {
            format!("'{name}' names '{field}' as its {role}, a field its landing '{landing}' does not declare (it declares: {declared})")
        })
    })
}

/// `refusal(field, landing, what it declares)` when one of `landings` that
/// somebody described has no field `field`.
fn undeclared_landing_field(
    landings: &[String],
    descriptors: &IndexMap<String, Js>,
    field: &str,
    refusal: impl Fn(&str, &str, &str) -> String,
) -> Option<String> {
    landings.iter().filter_map(|t| descriptors.get(t)).find_map(|landing| {
        let declared: Vec<&str> = items(landing.get("fields")).iter().filter_map(|f| f.get("displayName").and_then(Js::as_str)).collect();
        (!declared.contains(&field)).then(|| {
            let landing_name = landing.get("displayName").and_then(Js::as_str).unwrap_or_default();
            refusal(field, landing_name, &if declared.is_empty() { "nothing".to_string() } else { declared.join(", ") })
        })
    })
}

/// What declares how it is listened to: a reference of the type `owner`
/// (a type id), or an entry point, whose root collection hangs off the
/// instance itself.
pub enum Declarant<'a> {
    Reference { reference: &'a Js, owner: &'a str },
    Entry(&'a Js),
}

impl Declarant<'_> {
    fn declared(&self) -> &Js {
        match self {
            Declarant::Reference { reference, .. } => reference,
            Declarant::Entry(entry) => entry,
        }
    }

    /// The edge's name as a program writes it.
    fn name(&self) -> String {
        match self {
            Declarant::Reference { reference, .. } => reference_name(reference),
            Declarant::Entry(entry) => collection_name_of(entry),
        }
    }

    fn landings(&self) -> Vec<String> {
        match self {
            Declarant::Reference { reference, .. } => reference_target_type_ids(reference),
            Declarant::Entry(entry) => vec![key(entry.get("typeId"))],
        }
    }
}

fn collection_name_of(entry: &Js) -> String {
    key(nullish_or(entry.get("collectionName"), entry.get("displayName")))
}

/// Whether an entry point publishes a root collection.
fn is_collection(entry: &Js) -> bool {
    truthy(entry.get("readable")) || truthy(entry.get("writable")) || Js::is_true(entry.get("listenable"))
}

/// The refusal of what a reference or entry point declares about listening
/// to it that cannot mean what it says (engine-contracts `unreadableListening`
/// says the same): an unknown delivery, a polled edge with no interval, an
/// unbounded one with nothing to narrow it by, a field or hop named that is
/// not there, a `membersChange` that is neither pushed nor relisted on a
/// clock. Every number declared is a default lf.yaml overrides,
/// so the module must state it. A landing nobody described is not judged.
pub fn unreadable_listening(declarant: Declarant, entries: &[Js], descriptors: &IndexMap<String, Js>) -> Option<String> {
    let declared = declarant.declared();
    let name = declarant.name();
    let has = |key: &str| declared.get(key).is_some();
    if let Declarant::Entry(_) = declarant
        && let Some(refusal) = arrival_field_refusal(&name, declared, &declarant.landings(), descriptors)
    {
        return Some(refusal);
    }
    let delivery = declared.get("delivery");
    if let Some(delivery) = delivery
        && !matches!(delivery.as_str(), Some("connection" | "scope" | "polled"))
    {
        return Some(format!("'{name}' declares delivery {}, which is none of 'connection', 'scope' or 'polled'", delivery.to_json()));
    }
    if let Declarant::Entry(_) = declarant
        && delivery.and_then(Js::as_str) == Some("scope")
    {
        return Some(format!("'{name}' declares 'delivery: scope', and '{name}' is a root collection: nothing comes before it to scope a subscription by"));
    }
    if let Some(value) = declared.get("pollEverySeconds")
        && !whole_seconds(value)
    {
        return Some(format!("'{name}' declares 'pollEverySeconds: {}': expected a positive whole number of seconds", value.to_json()));
    }
    let polled = delivery.and_then(Js::as_str) == Some("polled");
    if polled && !has("pollEverySeconds") {
        return Some(format!("'{name}' declares 'delivery: polled' but no 'pollEverySeconds': state how often the module polls it"));
    }
    if !polled && has("pollEverySeconds") {
        return Some(format!("'{name}' declares 'pollEverySeconds' but not 'delivery: polled': only a polled edge is polled"));
    }
    let bounded_by = items(declared.get("boundedBy"));
    if Js::is_false(declared.get("bounded")) {
        if bounded_by.is_empty() {
            return Some(format!("'{name}' declares 'bounded: false' but no 'boundedBy': name the fields a listen narrows it by"));
        }
    } else if has("boundedBy") {
        return Some(format!("'{name}' declares 'boundedBy' but not 'bounded: false': only an unbounded edge is narrowed by it"));
    }
    for field in bounded_by {
        let field = key(Some(field));
        if let Some(refusal) = undeclared_landing_field(&declarant.landings(), descriptors, &field, |field, landing, declared| {
            format!("'{name}' names '{field}' in its boundedBy, a field its landing '{landing}' does not declare (it declares: {declared})")
        }) {
            return Some(refusal);
        }
    }
    if let Some(refusal) = unreadable_carries(&declarant, entries, descriptors) {
        return Some(refusal);
    }
    if let Some(refusal) = unreadable_scoped_by(&declarant, entries, descriptors) {
        return Some(refusal);
    }
    members_change_refusal(&name, declared)
}

/// A positive whole number of seconds.
fn whole_seconds(value: &Js) -> bool {
    matches!(value, Js::Num(n) if n.as_u64().is_some_and(|s| s > 0))
}

/// Why a hop's `membersChange` cannot say how a listen learns its members
/// changed (engine-contracts `membersChangeRefusal` says the same).
fn members_change_refusal(name: &str, declared: &Js) -> Option<String> {
    let change = declared.get("membersChange")?;
    if change.as_str() == Some("pushed") {
        return (!Js::is_true(declared.get("listenable"))).then(|| {
            format!("'{name}' declares 'membersChange: pushed' but not 'listenable: true': the module reports its members' changes as arrivals on '{name}' itself, so it must announce them")
        });
    }
    let relisted = match change {
        Js::Obj(members) if members.len() == 1 => members.get("relistEverySeconds"),
        _ => None,
    };
    match relisted {
        Some(seconds) if whole_seconds(seconds) => None,
        Some(seconds) => Some(format!("'{name}' declares 'membersChange: {{ relistEverySeconds: {} }}': expected a positive whole number of seconds", seconds.to_json())),
        None => Some(format!("'{name}' declares membersChange {}: expected 'pushed' or {{ relistEverySeconds: <seconds> }}", change.to_json())),
    }
}

/// Why a key's `absent` cannot be compared as its key compares a value: on
/// a `type` key, a list on an `eq` key that is not one value, or a value its
/// `values` do not spell (engine-contracts `absentRefusal` says the same).
/// An `events` key's `absent` naming only events that choose a mapping
/// (`chooses`, the `byEvent` events) is spent choosing, never compared.
fn absent_refusal(name: &str, key: &movement_parser::catalog::types::KeyBecomes, chooses: &[&str]) -> Option<String> {
    if key.absent_field.is_some() && key.absent.is_none() {
        return Some(format!("'listenSettingsBecome' gives '{name}' an 'absentField' but no 'absent' value to compare on it"));
    }
    let texts = key.absent.as_ref()?.texts();
    if name == "events" && !chooses.is_empty() && texts.iter().all(|t| chooses.contains(&t.as_str())) {
        return None;
    }
    if key.op == KeyOp::Type {
        return Some(format!("'listenSettingsBecome' gives '{name}' an absent value, but a 'type' key compares no field"));
    }
    if matches!(key.op, KeyOp::Eq | KeyOp::Neq) && texts.len() != 1 {
        let keyed = if key.op == KeyOp::Eq { "an 'eq'" } else { "a 'neq'" };
        return Some(format!("'listenSettingsBecome' gives '{name}' {} absent values, but {keyed} key compares one", texts.len()));
    }
    let unspelled = key.values.as_ref().and_then(|values| texts.iter().find(|t| values.get(t.as_str()).is_none()))?;
    Some(format!("'listenSettingsBecome' gives '{name}' the absent value \"{unspelled}\", which its values do not spell"))
}

fn op_name(op: KeyOp) -> &'static str {
    match op {
        KeyOp::Eq => "eq",
        KeyOp::Neq => "neq",
        KeyOp::In => "in",
        KeyOp::Contains => "contains",
        KeyOp::Type => "type",
    }
}

/// The refusal of a module's `listenSettingsBecome` that cannot be the
/// traversal it says (engine-contracts `unreadableSettingsBecome` says the
/// same): an alias count that is not one per edge, a key mapped past the path
/// or compared on no field, a `lowercase` on a key that compares no text, an
/// `absent` its key cannot compare, a `fieldChange` past the path or on keys
/// it also maps, a path that starts at no root collection, or an
/// edge its type before it does not have; each `byEvent` mapping is judged
/// the same. A connection positioned at a member
/// stands on the path's first hops, so the path is read from its first edge
/// that is a root collection here. A type nobody described is not judged.
pub fn unreadable_settings_become(become_: &SettingsBecome, entries: &[Js], descriptors: &IndexMap<String, Js>) -> Option<String> {
    let chooses: Vec<&str> = become_.by_event.iter().flat_map(|ways| ways.keys()).map(String::as_str).collect();
    let ways = become_.by_event.iter().flat_map(|ways| ways.iter());
    unreadable_mapping(become_, &chooses, entries, descriptors).or_else(|| ways.into_iter().find_map(|(_, way)| unreadable_mapping(way, &[], entries, descriptors)))
}

fn unreadable_mapping(become_: &SettingsBecome, chooses: &[&str], entries: &[Js], descriptors: &IndexMap<String, Js>) -> Option<String> {
    let path = &become_.path;
    if become_.aliases.len() != path.len() {
        return Some(format!("'listenSettingsBecome' gives {} aliases for a path of {} edges: give one per edge", become_.aliases.len(), path.len()));
    }
    for (name, key) in become_.keys.iter() {
        if key.hop >= path.len() {
            return Some(format!("'listenSettingsBecome' maps '{name}' to hop {}, past the last of its {} edges", key.hop, path.len()));
        }
        if key.op != KeyOp::Type && key.field.is_none() {
            return Some(format!("'listenSettingsBecome' maps '{name}' by '{}' but names no field to compare", op_name(key.op)));
        }
        if key.lowercase == Some(true) && key.op == KeyOp::Type {
            return Some(format!("'listenSettingsBecome' gives '{name}' 'lowercase: true', but a 'type' key compares no text"));
        }
        if let Some(refusal) = absent_refusal(name, key, chooses) {
            return Some(refusal);
        }
    }
    if let Some(change) = &become_.field_change {
        if change.hop >= path.len() {
            return Some(format!("'listenSettingsBecome' compares 'fieldChange' on hop {}, past the last of its {} edges", change.hop, path.len()));
        }
        if let Some(key) = [&change.field, &change.becomes].into_iter().find(|key| become_.keys.contains_key(key.as_str())) {
            return Some(format!("'listenSettingsBecome' maps '{key}' as a key and in 'fieldChange': name it in one"));
        }
    }
    std::iter::once(path).chain(become_.also_arrives_on.iter().flatten()).find_map(|path| unreadable_path(path, entries, descriptors))
}

/// A path that starts at no root collection, or names an edge its type
/// before it does not have.
fn unreadable_path(path: &[String], entries: &[Js], descriptors: &IndexMap<String, Js>) -> Option<String> {
    let roots: Vec<&Js> = entries.iter().filter(|e| is_collection(e)).collect();
    let Some(start) = path.iter().position(|edge| roots.iter().any(|e| collection_name_of(e) == *edge)) else {
        let named: Vec<String> = roots.iter().map(|e| collection_name_of(e)).collect();
        return Some(format!(
            "'listenSettingsBecome' starts nowhere: none of {} is a root collection (the root collections: {})",
            path.join(", "),
            if named.is_empty() { "none".to_string() } else { named.join(", ") }
        ));
    };
    let mut at: Vec<String> = roots.iter().filter(|e| collection_name_of(e) == path[start]).map(|e| key(e.get("typeId"))).collect();
    for hop in start + 1..path.len() {
        let edge = &path[hop];
        let described: Vec<&Js> = at.iter().filter_map(|t| descriptors.get(t)).collect();
        if described.is_empty() {
            return None;
        }
        let references: Vec<&Js> = described.iter().flat_map(|d| items(d.get("references"))).collect();
        let matched: Vec<&&Js> = references.iter().filter(|r| reference_name(r) == *edge).collect();
        if matched.is_empty() {
            let edges: IndexSet<String> = references.iter().map(|r| reference_name(r)).collect();
            let types: Vec<String> = described.iter().map(|d| format!("'{}'", key(d.get("displayName")))).collect();
            return Some(format!(
                "'listenSettingsBecome' names '{edge}' after '{}', which is no edge off {} (its edges: {})",
                path[hop - 1],
                types.join(" or "),
                if edges.is_empty() { "none".to_string() } else { edges.into_iter().collect::<Vec<_>>().join(", ") }
            ));
        }
        at = matched.iter().flat_map(|r| reference_target_type_ids(r)).collect::<IndexSet<_>>().into_iter().collect();
    }
    None
}

/// The refusal of a listenable edge name that lands on one record type from
/// more than one record type (engine-contracts `ambiguousArrivals` says the
/// same). An arrival names its edge and the record type it landed on, and the
/// host tells the arrivals on one edge name apart by that record type alone
/// (every Stripe object's `Changes` lands on its own change type), so two of
/// them landing on one record type could not be told apart. A root collection
/// of the same name is not one of them: its arrivals name no key.
pub fn ambiguous_arrivals(entries: &[Js], descriptors: &IndexMap<String, Js>) -> Option<String> {
    let display = |type_id: &str| {
        descriptors.get(type_id).or_else(|| entries.iter().find(|e| key(e.get("typeId")) == type_id)).map_or_else(|| type_id.to_string(), |d| key(d.get("displayName")))
    };
    // Each listenable edge name's landings: the record type, and where each edge to it hangs off.
    let mut landings: IndexMap<String, IndexMap<String, Vec<String>>> = IndexMap::new();
    let mut add = |edge: String, from: String, targets: Vec<String>| {
        let by_target = landings.entry(edge).or_default();
        for target in targets {
            by_target.entry(target).or_default().push(from.clone());
        }
    };
    for (owner, descriptor) in descriptors {
        for reference in items(descriptor.get("references")).iter().filter(|r| Js::is_true(r.get("listenable"))) {
            add(key(nullish_or(reference.get("name"), reference.get("fieldId"))), format!("'{}'", display(owner)), reference_target_type_ids(reference));
        }
    }
    let (edge, target, froms) = landings.iter().flat_map(|(edge, by_target)| by_target.iter().map(move |(target, froms)| (edge, target, froms))).find(|(_, _, froms)| froms.len() > 1)?;
    let (last, rest) = froms.split_last()?;
    Some(format!(
        "'{edge}' off {} and {last}, each landing on '{}': an arrival names its edge and the record type it landed on, so arrivals on these could not be told apart; land each on its own record type",
        rest.join(", "),
        display(target)
    ))
}

/// `carries` names hops before the declarant, outermost first: read from
/// the innermost, each must be an edge into the type the one after it hangs
/// off, or into a type before that one on a path to it. A hop it does not
/// carry may come between (Slack's reaction carries its channel, not the
/// message it is on).
fn unreadable_carries(declarant: &Declarant, entries: &[Js], descriptors: &IndexMap<String, Js>) -> Option<String> {
    let carries = items(declarant.declared().get("carries"));
    if carries.is_empty() {
        return None;
    }
    let name = declarant.name();
    let into = edges_into(entries, descriptors);
    let display = |type_id: &str| {
        descriptors.get(type_id).or_else(|| entries.iter().find(|e| key(e.get("typeId")) == type_id)).map_or_else(|| type_id.to_string(), |d| key(d.get("displayName")))
    };
    let (mut hangs_off, mut inner): (IndexSet<String>, String) = match declarant {
        Declarant::Reference { owner, .. } => ([owner.to_string()].into_iter().collect(), name.clone()),
        Declarant::Entry(_) => (IndexSet::new(), name.clone()),
    };
    // An edge on a path to the declarant, named past the root: the hops are
    // written innermost first.
    let on_its_path: IndexSet<String> = types_before(&hangs_off, &into).iter().flat_map(|t| into.get(t).into_iter().flatten()).map(|(edge, _)| edge.clone()).collect();
    for hop in carries.iter().rev() {
        let hop = key(Some(hop));
        if hangs_off.is_empty() {
            let order = if on_its_path.contains(&hop) { format!("; 'carries' lists hops outermost first, so '{inner}' comes before '{hop}'") } else { String::new() };
            return Some(format!("'{name}' says its arrivals carry earlier hops, but 'carries' names '{hop}', and '{inner}' is a root collection: nothing comes before it{order}"));
        }
        let before = types_before(&hangs_off, &into);
        let edges_in = || before.iter().flat_map(|t| into.get(t).into_iter().flatten());
        let matched: Vec<&Option<String>> = edges_in().filter(|(edge, _)| *edge == hop).map(|(_, owner)| owner).collect();
        if matched.is_empty() {
            let types: Vec<String> = hangs_off.iter().map(|t| format!("'{}'", display(t))).collect();
            let edges: IndexSet<&str> = edges_in().map(|(edge, _)| edge.as_str()).collect();
            return Some(format!(
                "'{name}' says its arrivals carry earlier hops, but 'carries' names '{hop}', which is no edge into {} or a record before it (the edges into them: {})",
                types.join(" or "),
                if edges.is_empty() { "none".to_string() } else { edges.into_iter().collect::<Vec<_>>().join(", ") }
            ));
        }
        hangs_off = matched.into_iter().flatten().cloned().collect();
        inner = hop;
    }
    None
}

/// `types`, then each type an edge into one of them hangs off, and so on
/// out to the instance: the types on a path to them.
fn types_before(types: &IndexSet<String>, into: &HashMap<String, Vec<(String, Option<String>)>>) -> IndexSet<String> {
    let mut before = types.clone();
    let mut at = 0;
    while let Some(t) = before.get_index(at).cloned() {
        for (_, owner) in into.get(&t).into_iter().flatten() {
            if let Some(owner) = owner {
                before.insert(owner.clone());
            }
        }
        at += 1;
    }
    before
}

/// Each type's edges in, by its type id: (edge name, the type it hangs off,
/// none for the instance), the references first in the descriptors' order,
/// then the root collections.
fn edges_into(entries: &[Js], descriptors: &IndexMap<String, Js>) -> HashMap<String, Vec<(String, Option<String>)>> {
    let mut into: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    for (owner, descriptor) in descriptors {
        for reference in items(descriptor.get("references")) {
            for target in reference_target_type_ids(reference) {
                into.entry(target).or_default().push((key(nullish_or(reference.get("name"), reference.get("fieldId"))), Some(owner.clone())));
            }
        }
    }
    for entry in entries.iter().filter(|e| is_collection(e)) {
        into.entry(key(entry.get("typeId"))).or_default().push((collection_name_of(entry), None));
    }
    into
}

/// `scopedBy` names an earlier hop that comes before the edge on every path
/// to it from the instance, and only an edge subscribed per scope is scoped
/// by one: the host subscribes once per record that hop lands on. A type no
/// root collection reaches is not judged.
fn unreadable_scoped_by(declarant: &Declarant, entries: &[Js], descriptors: &IndexMap<String, Js>) -> Option<String> {
    let scoped_by = declarant.declared().get("scopedBy")?;
    let name = declarant.name();
    let Declarant::Reference { owner, .. } = declarant else {
        return Some(format!("'{name}' declares 'scopedBy', and '{name}' is a root collection: nothing comes before it to scope a subscription by"));
    };
    if declarant.declared().get("delivery").and_then(Js::as_str) != Some("scope") {
        return Some(format!("'{name}' declares 'scopedBy' but not 'delivery: scope': only an edge subscribed per scope is scoped by an earlier hop"));
    }
    let scoped_by = key(Some(scoped_by));
    let into = edges_into(entries, descriptors);
    // A path from the instance to the edge that no hop named `scoped_by` is
    // on, innermost hop first.
    fn unscoped(into: &HashMap<String, Vec<(String, Option<String>)>>, scoped_by: &str, at: &str, seen: &mut HashSet<String>, path: &mut Vec<String>) -> bool {
        if !seen.insert(at.to_string()) {
            return false;
        }
        for (edge, from) in into.get(at).into_iter().flatten().filter(|(edge, _)| edge != scoped_by) {
            path.push(edge.clone());
            match from {
                None => return true,
                Some(from) if unscoped(into, scoped_by, from, seen, path) => return true,
                Some(_) => {}
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    if !unscoped(&into, &scoped_by, owner, &mut HashSet::new(), &mut path) {
        return None;
    }
    let path: Vec<String> = path.into_iter().rev().chain([name.clone()]).collect();
    Some(format!("'{name}' declares 'scopedBy: {scoped_by}', but the path {} comes through no '{scoped_by}': it must come before '{name}' on every path to it", path.join(" → ")))
}

/// The refusal of a reference whose `literalsFrom` cannot type what it says
/// (engine-contracts `unreadableLiteralsFrom` says the same): a `from` path
/// that does not parse, an `at` naming no field of the landing, a landing of
/// more than one type on the way, or a field that is not a single text field
/// (a write's literals are text). A landing nobody described is not judged.
pub fn unreadable_literals_from(reference: &Js, descriptors: &IndexMap<String, Js>) -> Option<String> {
    let declared = items(reference.get("literalsFrom"));
    if declared.is_empty() {
        return None;
    }
    let name = key(nullish_or(reference.get("name"), reference.get("fieldId")));
    let one_landing = |edge: &str, reference: &Js| match reference_target_type_ids(reference).as_slice() {
        [one] => Ok(one.clone()),
        many => Err(format!(
            "'{name}' declares literalsFrom, but '{edge}' lands on more than one type ({}): a field typed by a write's literals needs one landing",
            many.iter().map(|id| descriptors.get(id).map_or_else(|| id.clone(), |d| key(d.get("displayName")))).collect::<Vec<_>>().join(", ")
        )),
    };
    let first = match one_landing(&name, reference) {
        Ok(first) => first,
        Err(refusal) => return Some(refusal),
    };
    'entries: for entry in declared {
        let from = key(entry.get("from"));
        if let Err(problem) = movement_checker::families::writes::literals::parse_write_path(&from) {
            return Some(format!("'{name}' declares a literalsFrom path that cannot be read: {problem}"));
        }
        let at: Vec<String> = items(entry.get("at")).iter().map(|step| key(Some(step))).collect();
        let Some((field, hops)) = at.split_last() else {
            return Some(format!("'{name}' declares a literalsFrom with an empty 'at': name the field of its landing that the literals type"));
        };
        let spelled = at.join(".");
        let mut landing_id = first.clone();
        for hop in hops {
            let Some(landing) = descriptors.get(&landing_id) else { continue 'entries };
            let references = items(landing.get("references"));
            let Some(next) = references.iter().find(|r| key(nullish_or(r.get("name"), r.get("fieldId"))) == *hop) else {
                let has: Vec<String> = references.iter().map(|r| key(nullish_or(r.get("name"), r.get("fieldId")))).collect();
                return Some(format!(
                    "'{name}' declares literalsFrom at '{spelled}', but its landing '{}' has no reference '{hop}' (it has: {})",
                    key(landing.get("displayName")),
                    if has.is_empty() { "nothing".to_string() } else { has.join(", ") }
                ));
            };
            match one_landing(hop, next) {
                Ok(next) => landing_id = next,
                Err(refusal) => return Some(refusal),
            }
        }
        let Some(landing) = descriptors.get(&landing_id) else { continue };
        let landing_name = key(landing.get("displayName"));
        let fields = items(landing.get("fields"));
        match fields.iter().find(|f| f.get("displayName").and_then(Js::as_str) == Some(field.as_str())) {
            None => {
                let declared: Vec<&str> = fields.iter().filter_map(|f| f.get("displayName").and_then(Js::as_str)).collect();
                return Some(format!(
                    "'{name}' declares literalsFrom at '{spelled}', a field its landing '{landing_name}' does not declare (it declares: {})",
                    if declared.is_empty() { "nothing".to_string() } else { declared.join(", ") }
                ));
            }
            Some(found) if found.get("kind").and_then(Js::as_str) != Some("string") || found.get("cardinality").and_then(Js::as_str) == Some("many") => {
                return Some(format!(
                    "'{name}' declares literalsFrom at '{spelled}', but '{field}' on '{landing_name}' is not a single text field: a write's text literals type only text"
                ));
            }
            Some(_) => {}
        }
    }
    None
}

/// The refusal of a reference whose `answerShapeFrom` cannot type what it
/// says (engine-contracts `unreadableAnswerShapeFrom` says the same): it
/// names no field of the type it hangs off (`owner`), or one that is not a
/// single writable json field (the engine sends the node's fields as json),
/// or the reference lands on more than one type.
pub fn unreadable_answer_shape_from(reference: &Js, owner: &Js, descriptors: &IndexMap<String, Js>) -> Option<String> {
    let field = reference.get("answerShapeFrom").and_then(Js::as_str)?;
    let name = key(nullish_or(reference.get("name"), reference.get("fieldId")));
    let landings = reference_target_type_ids(reference);
    if landings.len() != 1 {
        let named: Vec<String> = landings.iter().map(|id| descriptors.get(id).map_or_else(|| id.clone(), |d| key(d.get("displayName")))).collect();
        return Some(format!("'{name}' takes its answer's shape from '{field}', but it lands on more than one type ({}): a shape gives one landing its fields", named.join(", ")));
    }
    let owner_name = key(owner.get("displayName"));
    let fields = items(owner.get("fields"));
    let Some(found) = fields.iter().find(|f| f.get("displayName").and_then(Js::as_str) == Some(field)) else {
        let declared: Vec<&str> = fields.iter().filter_map(|f| f.get("displayName").and_then(Js::as_str)).collect();
        return Some(format!(
            "'{name}' takes its answer's shape from '{field}', a field '{owner_name}' does not declare (it declares: {})",
            if declared.is_empty() { "nothing".to_string() } else { declared.join(", ") }
        ));
    };
    let single_json = found.get("kind").and_then(Js::as_str) == Some("json") && found.get("cardinality").and_then(Js::as_str) != Some("many");
    if !single_json || !Js::is_true(found.get("writable")) {
        return Some(format!(
            "'{name}' takes its answer's shape from '{field}', but '{field}' on '{owner_name}' is not a single writable json field: the write names a node there, and the module receives its fields as json"
        ));
    }
    None
}

/// A non-empty `description` the adapter wrote on a type, field or reference.
fn described(declared: &Js) -> Option<String> {
    declared.get("description").and_then(Js::as_str).filter(|d| !d.is_empty()).map(str::to_string)
}

/// An adapter's introspection answers, and what the host adds to them.
pub struct Introspected<'a> {
    pub entries: &'a [Js],
    /// Types with a position and no root collection (crate::actor).
    pub reached: &'a [Js],
    pub descriptors: &'a IndexMap<String, Js>,
}

/// The projection over an adapter's own introspection answers, as
/// `listen-fire check` and a session ask it of each adapter external (crate::check `describe_external`).
pub fn describe_external_schema(adapter_type: &str, introspected: &Introspected) -> Js {
    instance_schema_from_descriptors(&ProjectionInput {
        adapter_type,
        entries: introspected.entries,
        reached: introspected.reached,
        descriptors: introspected.descriptors,
        meta_descriptor: None,
        // A remote adapter always has `updateRecord` (it is not one of the
        // optional methods the client prunes), so `typeof … === 'function'`.
        supports_in_place_update: true,
        edges_carry_properties: false,
        all_entries: None,
        lazily_walked: false,
    })
    .schema
}

/// `--project-schema`: the projection over `instanceSchemaFromDescriptors`'s
/// input as JSON (`descriptors` as `[typeId, descriptor]` pairs, a `Map`'s
/// entries), answering `{ schema, notes }`.
pub fn probe(input: &Js) -> Result<Js, String> {
    let list = |key: &str| input.get(key).and_then(Js::as_array).map(<[Js]>::to_vec);
    let entries = list("entries").ok_or("entries: expected an array")?;
    let reached = list("reached").unwrap_or_default();
    let all_entries = list("allEntries");
    let mut descriptors = IndexMap::new();
    for pair in list("descriptors").ok_or("descriptors: expected [typeId, descriptor] pairs")? {
        match pair.as_array() {
            Some([Js::Str(type_id), descriptor]) => {
                descriptors.insert(type_id.clone(), descriptor.clone());
            }
            _ => return Err("descriptors: expected [typeId, descriptor] pairs".into()),
        }
    }
    let projection = instance_schema_from_descriptors(&ProjectionInput {
        adapter_type: input.get("adapterType").and_then(Js::as_str).ok_or("adapterType: expected a string")?,
        entries: &entries,
        reached: &reached,
        descriptors: &descriptors,
        meta_descriptor: input.get("metaDescriptor"),
        supports_in_place_update: Js::is_true(input.get("supportsInPlaceUpdate")),
        edges_carry_properties: Js::is_true(input.get("edgesCarryProperties")),
        all_entries: all_entries.as_deref(),
        lazily_walked: Js::is_true(input.get("lazilyWalked")),
    });
    Ok(Js::from(obj! { "schema" => projection.schema, "notes" => Js::strings(projection.notes) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(text: &str) -> Js {
        Js::parse(text.as_bytes()).unwrap()
    }

    /// The type's words fall back to its entry point's; every described field
    /// lands on the position, write-only ones too; a reference's on its edge.
    #[test]
    fn the_adapter_s_own_words_ride_the_projection() {
        let entries = [js(r#"{ "typeId": "co", "displayName": "Company", "writable": true, "readable": true, "description": "A company." }"#)];
        let descriptor = js(
            r#"{ "typeId": "co", "displayName": "Company",
                 "fields": [
                   { "fieldId": "n", "displayName": "Name", "kind": "string", "writable": true, "description": "Its legal name." },
                   { "fieldId": "s", "displayName": "Secret", "kind": "string", "writable": true, "readable": false, "description": "Read it on the Notes edge." },
                   { "fieldId": "t", "displayName": "Tag", "kind": "string", "writable": false, "description": "" }
                 ],
                 "references": [{ "fieldId": "notes", "name": "Notes", "targetTypeId": "co", "cardinality": "many", "direction": "outgoing", "description": "What people wrote." }] }"#,
        );
        let descriptors: IndexMap<String, Js> = [("co".to_string(), descriptor)].into_iter().collect();
        let schema = describe_external_schema("crm", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        let company = schema.get("positions").and_then(|p| p.get("co")).unwrap();
        assert_eq!(company.get("description").and_then(Js::as_str), Some("A company."));
        let docs = company.get("fieldDocs").unwrap();
        assert_eq!(docs.get("Name").and_then(Js::as_str), Some("Its legal name."));
        assert_eq!(docs.get("Secret").and_then(Js::as_str), Some("Read it on the Notes edge."));
        assert!(docs.get("Tag").is_none(), "an empty description says nothing");
        assert_eq!(company.get("edges").and_then(|e| e.get("Notes")).and_then(|e| e.get("description")).and_then(Js::as_str), Some("What people wrote."));
    }

    /// A type a record field holds is described though marked not readable,
    /// and so is one a member of it holds: a value written to the field is
    /// held to them. Neither gets a collection to walk to.
    #[test]
    fn every_type_a_record_field_holds_is_described() {
        let entries = [
            js(r#"{ "typeId": "Deal", "displayName": "Deal", "writable": true, "readable": true }"#),
            js(r#"{ "typeId": "money", "displayName": "money", "writable": false, "readable": false }"#),
            js(r#"{ "typeId": "fx", "displayName": "fx", "writable": false, "readable": false }"#),
            js(r#"{ "typeId": "unheld", "displayName": "unheld", "writable": false, "readable": false }"#),
        ];
        let described = |type_id: &str, fields: &str| js(&format!(r#"{{ "typeId": "{type_id}", "displayName": "{type_id}", "fields": [{fields}], "references": [] }}"#));
        let descriptors: IndexMap<String, Js> = [
            ("Deal".to_string(), described("Deal", r#"{ "fieldId": "Value", "displayName": "Value", "kind": "record", "record": { "typeId": "money" }, "writable": true }"#)),
            ("money".to_string(), described("money", r#"{ "fieldId": "rate", "displayName": "rate", "kind": "record", "record": { "typeId": "fx" }, "writable": false }"#)),
            ("fx".to_string(), described("fx", r#"{ "fieldId": "to", "displayName": "to", "kind": "string", "writable": false }"#)),
            ("unheld".to_string(), described("unheld", "")),
        ]
        .into_iter()
        .collect();
        let schema = describe_external_schema("crm", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        let positions = schema.get("positions").unwrap();
        assert_eq!(positions.get("money").and_then(|p| p.get("properties")).unwrap().to_json(), r#"{"rate":{"kind":"record","position":{"kind":"position","position":"fx"}}}"#);
        assert_eq!(positions.get("fx").and_then(|p| p.get("properties")).unwrap().to_json(), r#"{"to":"text"}"#);
        assert!(positions.get("unheld").is_none(), "a type nothing holds is left out as before");
        let held_only = |name: &str| positions.get(name).and_then(|p| p.get("heldOnly")).map(|flag| flag.to_json());
        assert_eq!((held_only("money"), held_only("fx"), held_only("Deal")), (Some("true".to_string()), Some("true".to_string()), None), "no program names a type it reaches only through a field");
        assert_eq!(schema.get("collections").unwrap().to_json(), r#"{"Deal":{"target":"Deal"}}"#);
    }

    /// Two bases' tables of one name: two types, each keyed by the module's
    /// id for it and showing the name; every map names a type by that key.
    #[test]
    fn two_types_of_one_name_are_two_positions_keyed_by_their_ids() {
        let entries = [
            js(r#"{ "typeId": "tblA", "displayName": "Deals", "collectionName": "Pipeline Deals", "writable": true, "readable": true }"#),
            js(r#"{ "typeId": "tblB", "displayName": "Deals", "collectionName": "Ops Deals", "writable": true, "readable": true }"#),
            js(r#"{ "typeId": "Note", "displayName": "Note", "writable": false, "readable": true }"#),
        ];
        let described = |type_id: &str, field: &str, references: &str| {
            js(&format!(r#"{{ "typeId": "{type_id}", "displayName": "Deals", "fields": [{{ "fieldId": "{field}", "displayName": "{field}", "kind": "string", "writable": true }}], "references": [{references}], "refusals": [{{ "kind": "Closed", "fields": [] }}] }}"#))
        };
        let descriptors: IndexMap<String, Js> = [
            ("tblA".to_string(), described("tblA", "Stage", r#"{ "fieldId": "n", "name": "Notes", "targetTypeId": "Note", "cardinality": "many", "writable": true }"#)),
            ("tblB".to_string(), described("tblB", "Amount", "")),
        ]
        .into_iter()
        .collect();
        let schema = describe_external_schema("crm", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        let keys = |map: &str| match schema.get(map) {
            Some(Js::Obj(entries)) => entries.keys().cloned().collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        assert_eq!(keys("positions"), ["tblA", "tblB", "Note"]);
        let shows = |key: &str| schema.get("positions").and_then(|p| p.get(key)).and_then(|p| p.get("displayName")).map(Js::to_json);
        assert_eq!((shows("tblA"), shows("tblB"), shows("Note")), (Some(r#""Deals""#.into()), Some(r#""Deals""#.into()), None), "a key equal to its name shows nothing more");
        assert_eq!(schema.get("positions").and_then(|p| p.get("tblB")).and_then(|p| p.get("properties")).unwrap().to_json(), r#"{"Amount":"text"}"#);
        assert_eq!(schema.get("collections").unwrap().to_json(), r#"{"Pipeline Deals":{"target":"tblA"},"Ops Deals":{"target":"tblB"},"Note":{"target":"Note"}}"#);
        assert_eq!((keys("writableRoots"), keys("refusals")), (vec!["tblA".to_string(), "tblB".to_string()], vec!["tblA".to_string(), "tblB".to_string()]));
        assert_eq!(schema.get("positions").and_then(|p| p.get("tblA")).and_then(|p| p.get("edges")).and_then(|e| e.get("Notes")).and_then(|e| e.get("target")).map(Js::to_json), Some(r#""Note""#.into()));
    }

    /// A type only written to has no position, so its write shape says the
    /// name it shows, where its key is not it; a module whose ids are its
    /// names gets the catalog it had before.
    #[test]
    fn a_type_only_written_to_shows_its_name_on_its_write_shape_where_the_key_is_not_it() {
        let projected = |type_id: &str| {
            let entries = [js(&format!(r#"{{ "typeId": "{type_id}", "displayName": "Notes", "writable": true, "readable": false }}"#))];
            let described = js(&format!(r#"{{ "typeId": "{type_id}", "displayName": "Notes", "fields": [{{ "fieldId": "Title", "displayName": "Title", "kind": "string", "writable": true }}], "references": [] }}"#));
            let descriptors: IndexMap<String, Js> = [(type_id.to_string(), described)].into_iter().collect();
            let schema = describe_external_schema("crm", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
            assert!(schema.get("positions").is_some_and(|p| p.get(type_id).is_none()), "a type only written to has no position");
            schema.get("writableRoots").unwrap().to_json()
        };
        assert_eq!(
            projected("tblNote"),
            r#"{"tblNote":{"fields":{"Title":"text"},"resultShape":{"externalId":"text","url":"text","Title":"text"},"displayName":"Notes"}}"#
        );
        assert_eq!(
            projected("Notes"),
            r#"{"Notes":{"fields":{"Title":"text"},"resultShape":{"externalId":"text","url":"text","Title":"text"}}}"#,
            "a key equal to its name shows nothing more"
        );
    }

    #[test]
    fn a_connection_whose_module_gives_two_shapes_one_id_is_refused() {
        let deals = js(r#"{ "typeId": "tblA", "displayName": "Deals", "writable": true, "readable": true }"#);
        let other = js(r#"{ "typeId": "tblA", "displayName": "Leads", "writable": false, "readable": true }"#);
        assert_eq!(
            one_type_per_id(&[deals.clone(), other]).as_deref(),
            Some("lists two different types under the id 'tblA' ('Deals' and 'Leads'): give each type its own id")
        );
        assert_eq!(one_type_per_id(&[deals.clone(), deals]), None, "one type listed twice alike is one type");
    }

    /// Two entries showing one name say how the author can tell them apart:
    /// by the name both show, whichever is listed first.
    #[test]
    fn two_shapes_under_one_id_that_show_one_name_are_named_once() {
        let deals = js(r#"{ "typeId": "Deals", "displayName": "Deals", "writable": true, "readable": true }"#);
        let other = js(r#"{ "typeId": "Deals", "displayName": "Deals", "writable": false, "readable": true }"#);
        let said = Some("lists two different types under the id 'Deals', both shown 'Deals': give each type its own id");
        assert_eq!(one_type_per_id(&[deals.clone(), other.clone()]).as_deref(), said);
        assert_eq!(one_type_per_id(&[other, deals]).as_deref(), said);
    }

    fn described_with(refusals: &str) -> Js {
        js(&format!(r#"{{ "typeId": "co", "displayName": "Company", "fields": [], "references": [], "refusals": {refusals} }}"#))
    }

    #[test]
    fn refusals_ride_a_type_that_is_only_written() {
        let entries = [js(r#"{ "typeId": "co", "displayName": "Company", "writable": true, "readable": false }"#)];
        let descriptor = described_with(
            r#"[{ "kind": "LegalHold", "description": "A hold forbids it.", "fields": { "Rule text": { "kind": "string" }, "Until": { "kind": "date" }, "Ids": { "kind": "number", "cardinality": "many" } } }, { "kind": "Locked" }]"#,
        );
        let descriptors: IndexMap<String, Js> = [("co".to_string(), descriptor)].into_iter().collect();
        let schema = describe_external_schema("crm", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        assert!(schema.get("positions").and_then(|p| p.get("co")).is_none(), "a write-only type makes no position");
        assert_eq!(
            schema.get("refusals").unwrap().to_json(),
            r#"{"co":[{"kind":"LegalHold","description":"A hold forbids it.","fields":{"Rule text":"text","Until":"date","Ids":{"kind":"list","of":"number"}}},{"kind":"Locked","fields":{}}]}"#
        );
    }

    #[test]
    fn a_descriptor_with_no_refusals_projects_no_refusals_member() {
        let entries = [js(r#"{ "typeId": "co", "displayName": "Company", "writable": true, "readable": true }"#)];
        let descriptors: IndexMap<String, Js> = [("co".to_string(), described_with("[]"))].into_iter().collect();
        let schema = describe_external_schema("crm", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        assert!(schema.get("refusals").is_none());
    }

    /// The cases engine-contracts' `refusalFaults` and its descriptor schema read too.
    #[test]
    fn a_descriptor_s_refusals_are_refused_in_the_words_engine_contracts_uses() {
        for case in js(include_str!("../../../packages/engine-contracts/__test__/refusal_descriptor.cases.json")).as_array().unwrap() {
            let mut descriptor = Obj::new();
            for (name, value) in [("typeId", case.get("typeId").cloned()), ("displayName", Some(Js::str("Company"))), ("fields", Some(Js::Arr(vec![]))), ("references", Some(Js::Arr(vec![]))), ("refusals", case.get("refusals").cloned())] {
                if let Some(value) = value {
                    descriptor.insert(name.into(), value);
                }
            }
            let faults: Vec<String> = case.get("faults").and_then(Js::as_array).unwrap().iter().map(|f| f.as_str().unwrap().to_string()).collect();
            assert_eq!(refusal_faults("co", &Js::Obj(descriptor)), faults, "{:?}", case.get("case"));
        }
    }

    #[test]
    fn a_refusal_field_named_kind_is_refused() {
        let fault = refusal_refused("co", &described_with(r#"[{ "kind": "LegalHold", "fields": { "Kind": { "kind": "string" } } }]"#)).unwrap();
        assert_eq!(fault, "'co' refusal 'LegalHold' has a field named 'Kind': every refusal already carries a Kind and a Message, so name the field otherwise");
        assert!(refusal_refused("co", &described_with(r#"[{ "kind": "A", "fields": { "Message": { "kind": "string" } } }]"#)).unwrap().contains("'Message'"));
    }

    #[test]
    fn two_kinds_sharing_a_field_with_different_types_are_refused() {
        let fault = refusal_refused("co", &described_with(r#"[{ "kind": "A", "fields": { "Until": { "kind": "date" } } }, { "kind": "B", "fields": { "Until": { "kind": "string" } } }]"#)).unwrap();
        assert_eq!(fault, "'co' refusals 'A' and 'B' both have a field 'Until', of date and of text: give the field one type, or name them apart");
        assert_eq!(refusal_refused("co", &described_with(r#"[{ "kind": "A", "fields": { "Until": { "kind": "date" } } }, { "kind": "B", "fields": { "Until": { "kind": "date" } } }]"#)), None);
    }

    #[test]
    fn a_repeated_kind_is_refused() {
        let fault = refusal_refused("co", &described_with(r#"[{ "kind": "A" }, { "kind": "A" }]"#)).unwrap();
        assert_eq!(fault, "'co' refusal 'A' is declared twice: one kind, one meaning");
        assert!(refusal_refused("co", &described_with(r#"[{ "kind": "" }]"#)).unwrap().contains("no kind"));
    }

    #[test]
    fn a_refusal_field_of_a_kind_a_refusal_cannot_carry_is_refused() {
        let fault = refusal_refused("co", &described_with(r#"[{ "kind": "A", "fields": { "Blob": { "kind": "json" } } }]"#)).unwrap();
        assert_eq!(fault, "'co' refusal 'A' field 'Blob' is of kind 'json': a refusal field is text (string), number, boolean, date or datetime, or a list of one of them");
    }

    #[test]
    fn a_reference_projects_how_many_records_its_edge_holds() {
        let holds = |reference: &str| Js::from(edge_schema(&js(reference), Some("Row"), false, "owner")).to_json();
        assert_eq!(holds(r#"{"name":"Owner","cardinality":"many"}"#), r#"{"target":"Row"}"#);
        assert_eq!(holds(r#"{"name":"Owner","cardinality":"one"}"#), r#"{"target":"Row","holds":"oneOrZero"}"#);
        assert_eq!(holds(r#"{"name":"Owner","cardinality":"one","neverEmpty":true}"#), r#"{"target":"Row","holds":"one"}"#);
        assert_eq!(holds(r#"{"name":"Owner","cardinality":"one","neverEmpty":false}"#), r#"{"target":"Row","holds":"oneOrZero"}"#);
        assert_eq!(holds(r#"{"name":"Owner"}"#), r#"{"target":"Row"}"#);
    }

    #[test]
    fn a_reference_never_empty_beside_many_is_refused_saying_why() {
        assert_eq!(
            never_empty_beside_many(&js(r#"{"name":"Owner","cardinality":"many","neverEmpty":true}"#)).unwrap(),
            "'Owner' declares 'neverEmpty: true' beside cardinality 'many': an edge that holds many records is not never empty. Say cardinality 'one' to declare exactly one, or drop 'neverEmpty'"
        );
        assert_eq!(never_empty_beside_many(&js(r#"{"name":"Owner","cardinality":"one","neverEmpty":true}"#)), None);
        assert_eq!(never_empty_beside_many(&js(r#"{"name":"Owner","cardinality":"many"}"#)), None);
    }

    #[test]
    fn a_listenable_reference_projects_its_capabilities() {
        let edge = edge_schema(&js(r#"{"name":"Replies","listenable":true,"cursor":false,"identity":"Timestamp","version":"Edited","sequenced":"chronological"}"#), Some("Message"), false, "replies");
        assert_eq!(Js::from(edge).to_json(), r#"{"target":"Message","sequenced":"chronological","listenable":true,"cursor":false,"identity":"Timestamp","version":"Edited"}"#);
    }

    #[test]
    fn a_reference_typed_by_a_writes_literals_projects_where_they_are() {
        let edge = edge_schema(
            &js(r#"{"name":"Interactions","readable":false,"listenable":true,"literalsFrom":[{"at":["Actions","Value"],"from":"Buttons[].Value"}]}"#),
            Some("Interaction"),
            false,
            "interactions",
        );
        assert_eq!(
            Js::from(edge).to_json(),
            r#"{"target":"Interaction","readable":false,"listenable":true,"literalsFrom":[{"at":["Actions","Value"],"from":"Buttons[].Value"}]}"#
        );
        let edge = edge_schema(&js(r#"{"name":"Responses","readable":false,"listenable":true,"answerShapeFrom":"Questions"}"#), Some("Response"), false, "responses");
        assert_eq!(Js::from(edge).to_json(), r#"{"target":"Response","readable":false,"listenable":true,"answerShapeFrom":"Questions"}"#);
    }

    #[test]
    fn an_awaitable_reference_is_refused_naming_listenable() {
        assert_eq!(
            retired_reference_key(&js(r#"{"name":"Replies","awaitable":true}"#)).unwrap(),
            "'Replies' declares 'awaitable', retired in 0.13: declare 'listenable: true' (and, optionally, 'identity': the landing's field that names an arrival)"
        );
        assert_eq!(
            retired_reference_key(&js(r#"{"fieldId":"replies","watchable":true}"#)).unwrap(),
            "'replies' declares 'watchable', retired in 0.13: declare 'listenable: true' (and, optionally, 'identity': the landing's field that names an arrival)"
        );
        assert_eq!(retired_reference_key(&js(r#"{"name":"Replies","listenable":true}"#)), None);
    }

    /// The cases engine-contracts' `retiredEntryKey` reads too.
    #[test]
    fn a_reference_declaring_fires_is_refused_naming_listenable() {
        let cases = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../packages/engine-contracts/__test__/retired_entry_key.cases.json")).unwrap();
        for case in Js::parse(&cases).unwrap().as_array().unwrap() {
            let declared = case.get("declared").unwrap();
            let refusal = match case.get("on").and_then(Js::as_str) {
                Some("entry") => retired_entry_key(case.get("name").and_then(Js::as_str).unwrap(), declared, &RETIRED_ENTRY_KEYS),
                // A reference is named as its other refusals name it.
                Some("reference") => retired_entry_key(&reference_name(declared), declared, &RETIRED_ENTRY_KEYS),
                _ => retired_entry_key(case.get("name").and_then(Js::as_str).unwrap(), declared, &RETIRED_MANIFEST_KEYS),
            };
            assert_eq!(refusal.as_deref(), case.get("refusal").and_then(Js::as_str), "{:?}", case.get("case"));
        }
    }

    #[test]
    fn a_reference_declaring_resolves_empty_is_refused_by_name() {
        assert_eq!(
            retired_reference_key(&js(r#"{"name":"Interactions","listenable":true,"resolvesEmpty":true}"#)).unwrap(),
            "'Interactions' declares 'resolvesEmpty', retired in 0.13: a deleted record leaves the wait waiting on every edge, so there is nothing to declare: drop it"
        );
    }

    #[test]
    fn an_identity_or_version_must_name_a_field_the_landing_declares() {
        let message = js(r#"{ "typeId": "m", "displayName": "Message", "fields": [{ "fieldId": "ts", "displayName": "Timestamp", "kind": "date" }], "references": [] }"#);
        let descriptors: IndexMap<String, Js> = [("m".to_string(), message)].into_iter().collect();
        let replies = |extra: &str| js(&format!(r#"{{ "fieldId": "replies", "name": "Replies", "targetTypeId": "m", "listenable": true{extra} }}"#));
        assert_eq!(undeclared_arrival_field(&replies(r#", "identity": "Timestamp""#), &descriptors), None);
        assert_eq!(
            undeclared_arrival_field(&replies(r#", "identity": "ts""#), &descriptors).unwrap(),
            "'Replies' names 'ts' as its identity, a field its landing 'Message' does not declare (it declares: Timestamp)"
        );
        assert_eq!(
            undeclared_arrival_field(&replies(r#", "identity": "Timestamp", "version": "Edited""#), &descriptors).unwrap(),
            "'Replies' names 'Edited' as its version, a field its landing 'Message' does not declare (it declares: Timestamp)"
        );
        assert_eq!(undeclared_arrival_field(&replies(r#", "identity": "Anything""#), &IndexMap::new()), None, "an undescribed landing is not judged");
    }

    #[test]
    fn an_answer_shape_from_must_name_one_writable_json_field_of_its_owner() {
        let survey = js(r#"{ "typeId": "f", "displayName": "Survey", "fields": [
            { "fieldId": "title", "displayName": "Name", "kind": "string", "writable": true },
            { "fieldId": "fields", "displayName": "Questions", "kind": "json", "writable": true },
            { "fieldId": "url", "displayName": "Url", "kind": "string", "writable": false },
            { "fieldId": "seen", "displayName": "Seen", "kind": "json", "writable": false }
        ], "references": [] }"#);
        let descriptors: IndexMap<String, Js> =
            [("f".to_string(), survey.clone()), ("s".to_string(), js(r#"{ "typeId": "s", "displayName": "Response", "fields": [], "references": [] }"#))].into_iter().collect();
        let responses = |field: &str, landings: &str| {
            js(&format!(r#"{{ "fieldId": "responses", "name": "Responses", "targetTypeId": "s", {landings} "listenable": true, "answerShapeFrom": "{field}" }}"#))
        };
        let refusal = |field: &str| unreadable_answer_shape_from(&responses(field, ""), &survey, &descriptors);
        assert_eq!(refusal("Questions"), None);
        assert_eq!(
            refusal("Topics").unwrap(),
            "'Responses' takes its answer's shape from 'Topics', a field 'Survey' does not declare (it declares: Name, Questions, Url, Seen)"
        );
        for field in ["Name", "Seen"] {
            assert_eq!(
                refusal(field).unwrap(),
                format!("'Responses' takes its answer's shape from '{field}', but '{field}' on 'Survey' is not a single writable json field: the write names a node there, and the module receives its fields as json")
            );
        }
        assert_eq!(
            unreadable_answer_shape_from(&responses("Questions", r#""targetTypeIds": ["s", "f"],"#), &survey, &descriptors).unwrap(),
            "'Responses' takes its answer's shape from 'Questions', but it lands on more than one type (Response, Survey): a shape gives one landing its fields"
        );
        assert_eq!(unreadable_answer_shape_from(&js(r#"{ "fieldId": "x", "targetTypeId": "s" }"#), &survey, &descriptors), None);
    }

    #[test]
    fn a_literals_from_must_type_one_text_field_of_its_landing() {
        let descriptors: IndexMap<String, Js> = [
            ("i", r#"{ "typeId": "i", "displayName": "Interaction", "fields": [{ "fieldId": "id", "displayName": "Id", "kind": "string" }],
                "references": [{ "fieldId": "actions", "name": "Actions", "targetTypeId": "a" }, { "fieldId": "on", "name": "On", "targetTypeId": "a", "targetTypeIds": ["a", "i"] }] }"#),
            ("a", r#"{ "typeId": "a", "displayName": "Action", "fields": [{ "fieldId": "v", "displayName": "Value", "kind": "string" },
                { "fieldId": "n", "displayName": "Count", "kind": "number" }, { "fieldId": "t", "displayName": "Tags", "kind": "string", "cardinality": "many" }], "references": [] }"#),
        ]
        .into_iter()
        .map(|(id, d)| (id.to_string(), js(d)))
        .collect();
        let interactions = |at: &str, from: &str| {
            js(&format!(r#"{{ "fieldId": "interactions", "name": "Interactions", "targetTypeId": "i", "listenable": true, "literalsFrom": [{{ "at": {at}, "from": "{from}" }}] }}"#))
        };
        let refusal = |at: &str, from: &str| unreadable_literals_from(&interactions(at, from), &descriptors);
        assert_eq!(refusal(r#"["Actions", "Value"]"#, "Buttons[].Value"), None);
        assert_eq!(refusal(r#"["Id"]"#, "Buttons[].Value"), None);
        assert_eq!(
            refusal(r#"["Actions", "Value"]"#, "Buttons[.Value").unwrap(),
            "'Interactions' declares a literalsFrom path that cannot be read: 'Buttons[.Value' has a stray bracket in 'Buttons[': only '[]' may follow a field, before the next '.'"
        );
        assert_eq!(
            refusal(r#"["Actions", "Valu"]"#, "Buttons[].Value").unwrap(),
            "'Interactions' declares literalsFrom at 'Actions.Valu', a field its landing 'Action' does not declare (it declares: Value, Count, Tags)"
        );
        assert_eq!(
            refusal(r#"["Action", "Value"]"#, "Buttons[].Value").unwrap(),
            "'Interactions' declares literalsFrom at 'Action.Value', but its landing 'Interaction' has no reference 'Action' (it has: Actions, On)"
        );
        assert_eq!(
            refusal(r#"["On", "Value"]"#, "Buttons[].Value").unwrap(),
            "'Interactions' declares literalsFrom, but 'On' lands on more than one type (Action, Interaction): a field typed by a write's literals needs one landing"
        );
        for field in ["Count", "Tags"] {
            assert_eq!(
                refusal(&format!(r#"["Actions", "{field}"]"#), "Buttons[].Value").unwrap(),
                format!("'Interactions' declares literalsFrom at 'Actions.{field}', but '{field}' on 'Action' is not a single text field: a write's text literals type only text")
            );
        }
        let polymorphic = js(r#"{ "fieldId": "x", "name": "Answers", "targetTypeId": "a", "targetTypeIds": ["a", "i"], "literalsFrom": [{ "at": ["Value"], "from": "Options[].Key" }] }"#);
        assert_eq!(
            unreadable_literals_from(&polymorphic, &descriptors).unwrap(),
            "'Answers' declares literalsFrom, but 'Answers' lands on more than one type (Action, Interaction): a field typed by a write's literals needs one landing"
        );
        assert_eq!(unreadable_literals_from(&interactions(r#"["Anything"]"#, "Buttons[].Value"), &IndexMap::new()), None, "an undescribed landing is not judged");
    }

    fn tick_schema(entry: &str) -> Js {
        let tick = js(r#"{ "typeId": "tick", "displayName": "Tick", "fields": [{ "fieldId": "schedule", "displayName": "Schedule", "kind": "owned", "owned": { "name": "Cron" }, "writable": false, "required": true }], "references": [] }"#);
        let descriptors: IndexMap<String, Js> = [("tick".to_string(), tick)].into_iter().collect();
        describe_external_schema("cron", &Introspected { entries: &[js(entry)], reached: &[], descriptors: &descriptors })
    }

    #[test]
    fn a_listenable_root_projects_its_capabilities() {
        let schema = tick_schema(
            r#"{"typeId":"tick","displayName":"Tick","writable":false,"listenable":true,"readable":false,"bounded":false,"boundedBy":["Schedule"],"delivery":"polled","pollEverySeconds":60}"#,
        );
        let collection = schema.get("collections").and_then(|c| c.get("Tick")).unwrap();
        assert_eq!(
            collection.to_json(),
            r#"{"target":"tick","readable":false,"listenable":true,"bounded":false,"boundedBy":["Schedule"],"delivery":"polled","pollEverySeconds":60}"#
        );
        assert!(schema.get("positions").and_then(|p| p.get("tick")).is_some(), "what a root listen lands on is a position");
    }

    #[test]
    fn an_entry_point_s_count_rides_its_root_collection() {
        let counted = tick_schema(r#"{"typeId":"tick","displayName":"Tick","writable":false,"readable":true,"expectedRecords":40}"#);
        let collection = counted.get("collections").and_then(|c| c.get("Tick")).unwrap();
        assert_eq!(collection.get("expectedRecords").map(Js::to_json).as_deref(), Some("40"));
        let uncounted = tick_schema(r#"{"typeId":"tick","displayName":"Tick","writable":false,"readable":true}"#);
        assert!(uncounted.get("collections").and_then(|c| c.get("Tick")).unwrap().get("expectedRecords").is_none());
    }

    #[test]
    fn a_reference_projects_how_it_is_listened_to() {
        let edge = edge_schema(
            &js(r#"{"name":"Changes","listenable":true,"identity":"Id","delivery":"scope","carries":["Bases","Tables"],"scopedBy":"Bases","attributes":true,"bounded":true}"#),
            Some("Change"),
            false,
            "changes",
        );
        assert_eq!(
            Js::from(edge).to_json(),
            r#"{"target":"Change","listenable":true,"identity":"Id","bounded":true,"delivery":"scope","carries":["Bases","Tables"],"scopedBy":"Bases","attributes":true}"#
        );
        let tables = edge_schema(&js(r#"{"name":"Tables","membersChange":"pushed"}"#), Some("Table"), false, "tables");
        assert_eq!(Js::from(tables).to_json(), r#"{"target":"Table","membersChange":"pushed"}"#);
    }

    fn owned_by(owner: &str) -> Projecting<'_> {
        Projecting { owner, position_of: &|type_id| type_id.to_string() }
    }

    #[test]
    fn a_record_field_projects_as_the_record_of_its_types_position() {
        let field = js(r#"{"fieldId":"cur","displayName":"Current","kind":"record","record":{"typeId":"tblCAND01"},"mayBeAbsent":true,"writable":false,"required":false}"#);
        let position_of = |type_id: &str| if type_id == "tblCAND01" { "Candidates".to_string() } else { type_id.to_string() };
        assert_eq!(
            field_type_from_descriptor(&field, &Projecting { owner: "airtable", position_of: &position_of }).unwrap().to_json(),
            r#"{"kind":"maybeAbsent","of":{"kind":"record","position":{"kind":"position","position":"Candidates"}}}"#
        );
    }

    #[test]
    fn a_type_with_no_position_says_what_it_is_on_its_root_edge() {
        let entries = [
            js(r#"{"typeId":"Ask","displayName":"Ask","writable":true,"readable":false,"collectionName":"Asks"}"#),
            js(r#"{"typeId":"Deals","displayName":"Deals","writable":true,"readable":true}"#),
        ];
        let described = |id: &str| js(&format!(r#"{{"typeId":"{id}","displayName":"{id}","description":"What a {id} is.","fields":[{{"fieldId":"Title","displayName":"Title","kind":"string","writable":true,"required":true,"description":"Its title."}}],"references":[]}}"#));
        let descriptors: IndexMap<String, Js> = ["Ask", "Deals"].map(|id| (id.to_string(), described(id))).into_iter().collect();
        let schema = describe_external_schema("asks", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        let collection = |name: &str| schema.get("collections").and_then(|c| c.get(name));
        assert_eq!(collection("Asks").and_then(|c| c.get("description")).and_then(Js::as_str), Some("What a Ask is."));
        assert_eq!(collection("Deals").and_then(|c| c.get("description")), None);
        assert_eq!(schema.get("positions").and_then(|p| p.get("Deals")).and_then(|d| d.get("description")).and_then(Js::as_str), Some("What a Deals is."));
        assert_eq!(schema.get("writableRoots").and_then(|w| w.get("Ask")).and_then(|f| f.get("fieldDocs")).and_then(|d| d.get("Title")).and_then(Js::as_str), Some("Its title."));
    }

    #[test]
    fn a_field_s_advertised_functions_ride_its_write_shape_by_name() {
        let entries = [js(r#"{"typeId":"Msg","displayName":"Message","writable":true,"readable":true}"#)];
        let function = r#"{"name":"SLACK_MESSAGE","displayName":"Compose","summary":"s","params":[{"name":"instructions","kind":"string","doc":"d"}]}"#;
        let descriptor = format!(
            r#"{{"typeId":"Msg","displayName":"Message","fields":[{{"fieldId":"text","displayName":"Message","kind":"string","writable":true,"functions":[{function}]}},{{"fieldId":"ts","displayName":"Ts","kind":"string","writable":true}}],"references":[]}}"#
        );
        let descriptors: IndexMap<String, Js> = [("Msg".to_string(), js(&descriptor))].into_iter().collect();
        let schema = describe_external_schema("chat", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        let shape = schema.get("writableRoots").and_then(|w| w.get("Msg")).unwrap();
        assert_eq!(shape.get("fieldFunctions").unwrap().to_json(), r#"{"Message":["SLACK_MESSAGE"]}"#);
        // A shape no field of which offers one says nothing.
        let plain = format!(r#"{{"typeId":"Msg","displayName":"Message","fields":[{{"fieldId":"ts","displayName":"Ts","kind":"string","writable":true}}],"references":[]}}"#);
        let descriptors: IndexMap<String, Js> = [("Msg".to_string(), js(&plain))].into_iter().collect();
        let schema = describe_external_schema("chat", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        assert!(schema.get("writableRoots").and_then(|w| w.get("Msg")).unwrap().get("fieldFunctions").is_none());
    }

    /// Two fields of one display name: a write is held to the last, as the
    /// engine writes the last of a name (its type, whether required, its
    /// functions); a read stays the first.
    /// The engine requires a name on a create where ANY field of that name
    /// is required and writable (write.rs `apply_create`, which also skips a
    /// field hidden for that kind of create; the projection has one list for
    /// both kinds, so a hidden field counts). A read only field never counts,
    /// whatever its flag, and wherever it stands among the fields.
    #[test]
    fn a_shared_name_is_required_when_any_writable_field_of_it_is_in_every_order() {
        let entries = [js(r#"{"typeId":"Msg","displayName":"Message","writable":true,"readable":true}"#)];
        // (name, field json without the id and display name, counts as required)
        let states: [(&str, &str, bool); 4] = [
            ("required writable", r#""writable":true,"required":true"#, true),
            ("writable", r#""writable":true,"required":false"#, false),
            ("read only, flagged required", r#""writable":false,"required":true"#, false),
            ("required writable, hidden on root", r#""writable":true,"required":true,"hideOn":"root""#, true),
        ];
        for (first_name, first, first_counts) in states {
            for (second_name, second, second_counts) in states {
                for third in [None, Some(states[2]), Some(states[1])] {
                    let mut fields = vec![(first, first_counts), (second, second_counts)];
                    fields.extend(third.map(|(_, json, counts)| (json, counts)));
                    let listed: Vec<String> = fields.iter().enumerate().map(|(i, (json, _))| format!(r#"{{"fieldId":"f{i}","displayName":"Body","kind":"string",{json}}}"#)).collect();
                    // A field of another name keeps the type writable at all.
                    let descriptor = format!(r#"{{"typeId":"Msg","displayName":"Message","fields":[{{"fieldId":"t","displayName":"Title","kind":"string","writable":true}},{}],"references":[]}}"#, listed.join(","));
                    let descriptors: IndexMap<String, Js> = [("Msg".to_string(), js(&descriptor))].into_iter().collect();
                    let schema = describe_external_schema("chat", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
                    let shape = schema.get("writableRoots").and_then(|w| w.get("Msg"));
                    let listed = shape.and_then(|shape| shape.get("requiredFields")).is_some_and(|r| r.to_json().contains("Body"));
                    let expected = fields.iter().any(|(_, counts)| *counts);
                    assert_eq!(listed, expected, "{first_name}, {second_name}, then {:?}: {}", third.map(|(name, _, _)| name), shape.map(|s| s.to_json()).unwrap_or_default());
                }
            }
        }
    }

    #[test]
    fn a_write_to_a_name_two_fields_share_is_held_to_the_last() {
        let entries = [js(r#"{"typeId":"Msg","displayName":"Message","writable":true,"readable":true}"#)];
        let function = |name: &str| format!(r#"{{"name":"{name}","displayName":"Compose","summary":"s","params":[]}}"#);
        let schema_of = |first_required: bool, last_required: bool| {
            let descriptor = format!(
                r#"{{"typeId":"Msg","displayName":"Message","fields":[{{"fieldId":"a","displayName":"Body","kind":"string","writable":true,"required":{first_required},"functions":[{}]}},{{"fieldId":"b","displayName":"Body","kind":"number","writable":true,"required":{last_required},"functions":[{}]}}],"references":[]}}"#,
                function("FIRST_ONE"),
                function("LAST_ONE")
            );
            let descriptors: IndexMap<String, Js> = [("Msg".to_string(), js(&descriptor))].into_iter().collect();
            describe_external_schema("chat", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors })
        };
        let schema = schema_of(true, false);
        let shape = schema.get("writableRoots").and_then(|w| w.get("Msg")).unwrap();
        assert_eq!(shape.get("fieldFunctions").unwrap().to_json(), r#"{"Body":["LAST_ONE"]}"#);
        assert_eq!(shape.get("fields").and_then(|f| f.get("Body")).unwrap().to_json(), r#""number""#);
        let read = schema.get("positions").and_then(|p| p.get("Msg")).and_then(|p| p.get("properties")).and_then(|p| p.get("Body")).unwrap();
        assert_eq!(read.to_json(), r#""text""#);
        // The engine fails a write missing the name where ANY field of the name
        // is required (write.rs `apply_create`), so the schema says it is
        // required in each combination but neither.
        for (first, last, required) in [(false, false, false), (true, false, true), (false, true, true), (true, true, true)] {
            let schema = schema_of(first, last);
            let shape = schema.get("writableRoots").and_then(|w| w.get("Msg")).unwrap();
            let listed = shape.get("requiredFields").is_some_and(|r| r.to_json().contains("Body"));
            assert_eq!(listed, required, "first required: {first}, last required: {last}: {}", shape.to_json());
        }
    }

    #[test]
    fn a_type_updated_in_place_but_never_created_files_its_shape_apart() {
        let entries = [
            js(r#"{"typeId":"Theme","displayName":"Theme","writable":false,"readable":true,"listenable":true}"#),
            js(r#"{"typeId":"Page","displayName":"Page","writable":true,"readable":true}"#),
            js(r#"{"typeId":"Block","displayName":"Block","writable":false,"readable":false}"#),
        ];
        let accent = r#"{"fieldId":"Accent","displayName":"Accent","kind":"enum","enumValues":["lime","red"],"writable":true,"required":false}"#;
        let descriptors: IndexMap<String, Js> = [
            ("Theme", format!(r#"{{"typeId":"Theme","displayName":"Theme","fields":[{accent}],"references":[]}}"#)),
            ("Page", format!(r#"{{"typeId":"Page","displayName":"Page","fields":[{accent}],"references":[{{"fieldId":"blocks","name":"Blocks","targetTypeId":"Block","cardinality":"many","direction":"outgoing","writable":true}}]}}"#)),
            ("Block", format!(r#"{{"typeId":"Block","displayName":"Block","fields":[{accent}],"references":[]}}"#)),
        ]
        .map(|(id, descriptor)| (id.to_string(), js(&descriptor)))
        .into_iter()
        .collect();
        let registry = |schema: &Js, name: &str| -> Vec<String> {
            match schema.get(name) {
                Some(Js::Obj(shapes)) => shapes.keys().cloned().collect(),
                _ => Vec::new(),
            }
        };
        let schema = describe_external_schema("page", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        assert_eq!(registry(&schema, "writableRoots"), ["Page"]);
        assert_eq!(registry(&schema, "createShapes"), ["Block"]);
        assert_eq!(registry(&schema, "updateShapes"), ["Theme"]);
        assert_eq!(
            schema.get("updateShapes").and_then(|u| u.get("Theme")).and_then(|t| t.get("fields")).and_then(|f| f.get("Accent")).map(Js::to_json).as_deref(),
            Some(r#"{"kind":"enum","options":["lime","red"]}"#)
        );

        let without_updates = instance_schema_from_descriptors(&ProjectionInput {
            adapter_type: "page",
            entries: &entries,
            reached: &[],
            descriptors: &descriptors,
            meta_descriptor: None,
            supports_in_place_update: false,
            edges_carry_properties: false,
            all_entries: None,
            lazily_walked: false,
        })
        .schema;
        assert_eq!(without_updates.get("updateShapes"), None);
    }

    #[test]
    fn a_field_that_may_be_absent_is_written_with_a_value() {
        let entries = [js(r#"{"typeId":"Deals","displayName":"Deals","writable":true,"readable":true}"#)];
        let descriptors: IndexMap<String, Js> = [(
            "Deals".to_string(),
            js(r#"{"typeId":"Deals","displayName":"Deals","fields":[{"fieldId":"Name","displayName":"Name","kind":"string","mayBeAbsent":true,"writable":true,"required":false}],"references":[]}"#),
        )]
        .into_iter()
        .collect();
        let schema = describe_external_schema("airtable", &Introspected { entries: &entries, reached: &[], descriptors: &descriptors });
        assert_eq!(schema.get("positions").and_then(|p| p.get("Deals")).and_then(|d| d.get("properties")).and_then(|p| p.get("Name")).map(Js::to_json).as_deref(), Some(r#"{"kind":"maybeAbsent","of":"text"}"#));
        assert_eq!(schema.get("writableRoots").and_then(|w| w.get("Deals")).and_then(|d| d.get("fields")).and_then(|f| f.get("Name")).map(Js::to_json).as_deref(), Some(r#""text""#));
    }

    #[test]
    fn a_branded_descriptor_projects_to_a_branded_type() {
        let field = js(r#"{"fieldId":"from","displayName":"User Email","kind":"string","brands":["claim:email/address"],"mayBeAbsent":true,"writable":false,"required":false}"#);
        assert_eq!(
            field_type_from_descriptor(&field, &owned_by("slack")).unwrap().to_json(),
            r#"{"kind":"maybeAbsent","of":{"kind":"branded","of":"text","brands":["claim:email/address"]}}"#
        );
        let id = js(r#"{"fieldId":"id","displayName":"Id","kind":"number","brands":["claim:github/user_id"],"writable":false,"required":true}"#);
        assert_eq!(field_type_from_descriptor(&id, &owned_by("github")).unwrap().to_json(), r#"{"kind":"branded","of":"number","brands":["claim:github/user_id"]}"#);
        let many = js(r#"{"fieldId":"to","displayName":"To","kind":"string","cardinality":"many","brands":["claim:email/address"],"writable":false,"required":false}"#);
        assert_eq!(
            field_type_from_descriptor(&many, &owned_by("email")).unwrap().to_json(),
            r#"{"kind":"list","of":{"kind":"branded","of":"text","brands":["claim:email/address"]}}"#
        );
    }

    #[test]
    fn a_brand_on_a_kind_that_is_not_a_scalar_drops_the_field() {
        for kind in ["boolean", "json", "date", "enum"] {
            let field = js(&format!(r#"{{"fieldId":"f","displayName":"F","kind":"{kind}","brands":["claim:x/y"],"writable":false,"required":false}}"#));
            assert!(field_type_from_descriptor(&field, &owned_by("x")).is_none(), "{kind}");
        }
        let empty = js(r#"{"fieldId":"f","displayName":"F","kind":"string","brands":[],"writable":false,"required":false}"#);
        assert!(field_type_from_descriptor(&empty, &owned_by("x")).is_none());
    }

    #[test]
    fn an_owned_field_projects_as_owned() {
        let field = js(r#"{"fieldId":"schedule","displayName":"Schedule","kind":"owned","owned":{"name":"Cron"},"writable":false,"required":true}"#);
        assert_eq!(field_type_from_descriptor(&field, &owned_by("cron")).unwrap().to_json(), r#"{"kind":"owned","name":"Cron","owner":"cron"}"#);
        let keyed = js(r#"{"fieldId":"key","displayName":"Key","kind":"owned","owned":{"name":"Key","allowPattern":"^[a-z0-9]+$"},"cardinality":"many","writable":false,"required":true}"#);
        assert_eq!(
            field_type_from_descriptor(&keyed, &owned_by("email")).unwrap().to_json(),
            r#"{"kind":"list","of":{"kind":"owned","name":"Key","owner":"email","allowPattern":"^[a-z0-9]+$"}}"#
        );
        let schema = tick_schema(r#"{"typeId":"tick","displayName":"Tick","writable":false,"readable":true}"#);
        let read: movement_parser::catalog::types::InstanceSchema = movement_parser::catalog::types::read_catalog(&schema.to_json()).unwrap();
        assert_eq!(
            read.positions["tick"].properties["Schedule"],
            movement_parser::catalog::types::FieldType::Composite(movement_parser::catalog::types::Composite::Owned {
                name: "Cron".into(),
                owner: "cron".into(),
                allow_pattern: None,
                format: None
            })
        );
    }

    /// The entry point `Ticks`, its descriptor and the refusal of what it declares.
    fn ticks_refusal(declares: &str) -> Option<String> {
        let entry = js(&format!(r#"{{"typeId":"tick","displayName":"Tick","collectionName":"Ticks","writable":false,"readable":false,"listenable":true{declares}}}"#));
        let tick = js(r#"{ "typeId": "tick", "displayName": "Tick", "fields": [{ "fieldId": "schedule", "displayName": "Schedule", "kind": "string", "writable": false, "required": true }], "references": [] }"#);
        let descriptors: IndexMap<String, Js> = [("tick".to_string(), tick)].into_iter().collect();
        unreadable_listening(Declarant::Entry(&entry), std::slice::from_ref(&entry), &descriptors)
    }

    #[test]
    fn bounded_false_without_bounded_by_is_refused_naming_it() {
        assert_eq!(ticks_refusal(r#","bounded":false"#).unwrap(), "'Ticks' declares 'bounded: false' but no 'boundedBy': name the fields a listen narrows it by");
        assert_eq!(ticks_refusal(r#","bounded":false,"boundedBy":[]"#).unwrap(), "'Ticks' declares 'bounded: false' but no 'boundedBy': name the fields a listen narrows it by");
        assert_eq!(ticks_refusal(r#","bounded":false,"boundedBy":["Schedule"]"#), None);
        assert_eq!(
            ticks_refusal(r#","boundedBy":["Schedule"]"#).unwrap(),
            "'Ticks' declares 'boundedBy' but not 'bounded: false': only an unbounded edge is narrowed by it"
        );
    }

    #[test]
    fn bounded_by_must_name_a_field_the_landing_declares() {
        assert_eq!(
            ticks_refusal(r#","bounded":false,"boundedBy":["Cron"]"#).unwrap(),
            "'Ticks' names 'Cron' in its boundedBy, a field its landing 'Tick' does not declare (it declares: Schedule)"
        );
        assert_eq!(
            ticks_refusal(r#","identity":"Id""#).unwrap(),
            "'Ticks' names 'Id' as its identity, a field its landing 'Tick' does not declare (it declares: Schedule)",
            "a root collection's identity is held to its landing as an edge's is"
        );
    }

    #[test]
    fn a_polled_edge_states_its_interval() {
        assert_eq!(
            ticks_refusal(r#","delivery":"polled""#).unwrap(),
            "'Ticks' declares 'delivery: polled' but no 'pollEverySeconds': state how often the module polls it"
        );
        assert_eq!(ticks_refusal(r#","delivery":"polled","pollEverySeconds":60"#), None);
        // No bound is stated for an interval: one too long to print is polled at the last instant one holds (edge_polls).
        assert_eq!(ticks_refusal(r#","delivery":"polled","pollEverySeconds":10000000000000"#), None);
        assert_eq!(ticks_refusal(r#","delivery":"polled","pollEverySeconds":18446744073709551615"#), None);
        assert_eq!(
            ticks_refusal(r#","delivery":"polled","pollEverySeconds":0"#).unwrap(),
            "'Ticks' declares 'pollEverySeconds: 0': expected a positive whole number of seconds"
        );
        assert_eq!(
            ticks_refusal(r#","delivery":"connection","pollEverySeconds":60"#).unwrap(),
            "'Ticks' declares 'pollEverySeconds' but not 'delivery: polled': only a polled edge is polled"
        );
        assert_eq!(
            ticks_refusal(r#","delivery":"pushed""#).unwrap(),
            r#"'Ticks' declares delivery "pushed", which is none of 'connection', 'scope' or 'polled'"#
        );
    }

    #[test]
    fn a_root_collection_cannot_deliver_by_scope() {
        assert_eq!(
            ticks_refusal(r#","delivery":"scope""#).unwrap(),
            "'Ticks' declares 'delivery: scope', and 'Ticks' is a root collection: nothing comes before it to scope a subscription by"
        );
        assert_eq!(ticks_refusal(r#","delivery":"connection""#), None);
    }

    #[test]
    fn a_hop_says_how_its_members_changes_are_learnt_in_one_member() {
        assert_eq!(ticks_refusal(r#","membersChange":{"relistEverySeconds":300}"#), None);
        assert_eq!(ticks_refusal(r#","membersChange":"pushed""#), None);
        for declared in [r#""polled""#, r#"{"relistEverySeconds":300,"pushed":true}"#, r#"{}"#, "true"] {
            assert_eq!(
                ticks_refusal(&format!(r#","membersChange":{declared}"#)).unwrap(),
                format!("'Ticks' declares membersChange {declared}: expected 'pushed' or {{ relistEverySeconds: <seconds> }}")
            );
        }
    }

    #[test]
    fn a_number_of_seconds_is_a_positive_whole_number() {
        for (declared, shown) in [("0", "0"), ("-5", "-5"), ("1.5", "1.5"), (r#""300""#, r#""300""#)] {
            assert_eq!(
                ticks_refusal(&format!(r#","membersChange":{{"relistEverySeconds":{declared}}}"#)).unwrap(),
                format!("'Ticks' declares 'membersChange: {{ relistEverySeconds: {shown} }}': expected a positive whole number of seconds")
            );
        }
    }

    #[test]
    fn a_hop_whose_changes_are_pushed_announces_them() {
        let entry = js(r#"{"typeId":"board","displayName":"Board","collectionName":"Boards","writable":false,"membersChange":"pushed"}"#);
        let board = js(r#"{ "typeId": "board", "displayName": "Board", "fields": [], "references": [] }"#);
        let descriptors: IndexMap<String, Js> = [("board".to_string(), board)].into_iter().collect();
        assert_eq!(
            unreadable_listening(Declarant::Entry(&entry), std::slice::from_ref(&entry), &descriptors).unwrap(),
            "'Boards' declares 'membersChange: pushed' but not 'listenable: true': the module reports its members' changes as arrivals on 'Boards' itself, so it must announce them"
        );
        assert_eq!(ticks_refusal(r#","membersChange":"pushed""#), None, "a listenable root may");
    }

    #[test]
    fn a_listen_settings_mapping_is_judged_by_the_edges_described() {
        let cases = js(include_str!("../../../packages/engine-contracts/__test__/settings_become.cases.json"));
        let descriptors: IndexMap<String, Js> = match cases.get("descriptors") {
            Some(Js::Obj(d)) => d.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            _ => panic!("descriptors"),
        };
        assert!(!items(cases.get("cases")).is_empty());
        for case in items(cases.get("cases")) {
            let entries = items(cases.get(if Js::is_true(case.get("positioned")) { "positioned" } else { "entries" }));
            let become_ = crate::externals::settings_become(case.get("become").unwrap()).unwrap();
            let expected = case.get("refusal").and_then(Js::as_str).map(str::to_string);
            assert_eq!(unreadable_settings_become(&become_, entries, &descriptors), expected, "{}", key(case.get("name")));
        }
    }

    #[test]
    fn scoped_by_names_a_hop_before_the_edge_on_every_path_to_it() {
        let cases = js(include_str!("../../../packages/engine-contracts/__test__/scoped_by.cases.json"));
        let descriptors: IndexMap<String, Js> = match cases.get("descriptors") {
            Some(Js::Obj(d)) => d.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            _ => panic!("descriptors"),
        };
        assert!(!items(cases.get("cases")).is_empty());
        for case in items(cases.get("cases")) {
            let entries = items(cases.get(if Js::is_true(case.get("positioned")) { "positioned" } else { "entries" }));
            let owner = key(case.get("owner"));
            let declarant = match case.get("entry") {
                Some(entry) => Declarant::Entry(entry),
                None => Declarant::Reference { reference: case.get("reference").unwrap(), owner: &owner },
            };
            let expected = case.get("refusal").and_then(Js::as_str).map(str::to_string);
            assert_eq!(unreadable_listening(declarant, entries, &descriptors), expected, "{}", key(case.get("name")));
        }
    }

    /// The cases the movement-engine package's projection reads too.
    #[test]
    fn a_unions_members_are_placed_in_the_order_the_engine_package_places_them() {
        let cases = js(include_str!("../../../packages/movement-engine/services/translation_graph/__test__/union_order.cases.json"));
        let descriptors: IndexMap<String, Js> = match cases.get("descriptors") {
            Some(Js::Obj(d)) => d.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            _ => panic!("descriptors"),
        };
        let schema = instance_schema_from_descriptors(&ProjectionInput {
            adapter_type: "crm",
            entries: items(cases.get("entries")),
            reached: &[],
            descriptors: &descriptors,
            meta_descriptor: None,
            supports_in_place_update: false,
            edges_carry_properties: false,
            all_entries: None,
            lazily_walked: false,
        })
        .schema;
        assert!(!items(cases.get("cases")).is_empty());
        for case in items(cases.get("cases")) {
            let edge = key(case.get("edge"));
            let target = schema.get("positions").and_then(|p| p.get("tblCo")).and_then(|t| t.get("edges")).and_then(|e| e.get(&edge)).and_then(|e| e.get("target")).and_then(Js::as_str).unwrap();
            let members = schema.get("unions").and_then(|u| u.get(target)).map(Js::to_json);
            assert_eq!(members, case.get("members").map(Js::to_json), "{}", key(case.get("name")));
        }
    }

    #[test]
    fn a_root_collection_carries_no_earlier_hop() {
        assert_eq!(
            ticks_refusal(r#","carries":["Bases"]"#).unwrap(),
            "'Ticks' says its arrivals carry earlier hops, but 'carries' names 'Bases', and 'Ticks' is a root collection: nothing comes before it"
        );
    }

    #[test]
    fn a_record_field_without_its_type_is_refused_by_name() {
        let refusal = |field: &str| unreadable_record_field(&js(field));
        assert_eq!(refusal(r#"{"fieldId":"cur","displayName":"Current","kind":"record","record":{"typeId":"Row"}}"#), None);
        let expected = "'Current' is of kind 'record' but declares no 'record.typeId': name the type of the record it holds";
        assert_eq!(refusal(r#"{"fieldId":"cur","displayName":"Current","kind":"record"}"#).unwrap(), expected);
        assert_eq!(refusal(r#"{"fieldId":"cur","displayName":"Current","kind":"record","record":{"typeId":""}}"#).unwrap(), expected);
    }

    #[test]
    fn an_owned_field_without_its_name_is_refused_by_name() {
        let refusal = |field: &str| unreadable_owned_field(&js(field));
        assert_eq!(refusal(r#"{"fieldId":"schedule","displayName":"Schedule","kind":"owned","owned":{"name":"Cron"}}"#), None);
        assert_eq!(refusal(r#"{"fieldId":"schedule","displayName":"Schedule","kind":"string"}"#), None);
        let expected = "'Schedule' is of kind 'owned' but declares no 'owned.name': name the scalar its adapter parses";
        assert_eq!(refusal(r#"{"fieldId":"schedule","displayName":"Schedule","kind":"owned"}"#).unwrap(), expected);
        assert_eq!(refusal(r#"{"fieldId":"schedule","displayName":"Schedule","kind":"owned","owned":{}}"#).unwrap(), expected);
        assert_eq!(refusal(r#"{"fieldId":"schedule","displayName":"Schedule","kind":"owned","owned":{"name":""}}"#).unwrap(), expected);
    }

    #[test]
    fn carries_names_the_hops_before_the_edge_outermost_first() {
        let entries = [js(r#"{"typeId":"base","displayName":"Base","collectionName":"Bases","writable":false,"readable":true}"#)];
        let base = js(r#"{ "typeId": "base", "displayName": "Base", "fields": [], "references": [{ "fieldId": "tables", "name": "Tables", "targetTypeId": "table", "cardinality": "many", "direction": "outgoing" }] }"#);
        let table = js(r#"{ "typeId": "table", "displayName": "Table", "fields": [], "references": [] }"#);
        let descriptors: IndexMap<String, Js> = [("base".to_string(), base), ("table".to_string(), table)].into_iter().collect();
        let changes = |carries: &str| {
            let reference = js(&format!(r#"{{"fieldId":"changes","name":"Changes","targetTypeId":"table","listenable":true,"carries":{carries}}}"#));
            unreadable_listening(Declarant::Reference { reference: &reference, owner: "table" }, &entries, &descriptors)
        };
        assert_eq!(changes(r#"["Bases","Tables"]"#), None);
        assert_eq!(changes(r#"["Tables"]"#), None);
        // A hop not carried may come between: the base, not the table.
        assert_eq!(changes(r#"["Bases"]"#), None);
        assert_eq!(
            changes(r#"["Nope"]"#).unwrap(),
            "'Changes' says its arrivals carry earlier hops, but 'carries' names 'Nope', which is no edge into 'Table' or a record before it (the edges into them: Tables, Bases)"
        );
        assert_eq!(
            changes(r#"["Tables","Bases"]"#).unwrap(),
            "'Changes' says its arrivals carry earlier hops, but 'carries' names 'Tables', and 'Bases' is a root collection: nothing comes before it; 'carries' lists hops outermost first, so 'Bases' comes before 'Tables'",
            "outermost first: the innermost hop is last"
        );
        assert_eq!(
            changes(r#"["Nope","Bases","Tables"]"#).unwrap(),
            "'Changes' says its arrivals carry earlier hops, but 'carries' names 'Nope', and 'Bases' is a root collection: nothing comes before it"
        );
    }

    /// The same cases as engine-contracts' `ambiguousArrivals` tests, with the same words.
    #[test]
    fn a_listenable_edge_name_off_several_record_types_must_land_on_a_record_type_of_its_own_from_each() {
        let entry = |id: &str, name: &str, collection: &str, more: &str| js(&format!(r#"{{"typeId":"{id}","displayName":"{name}","collectionName":"{collection}","writable":false,"readable":true{more}}}"#));
        let entries = [entry("invoice", "Invoice", "Invoices", ""), entry("customer", "Customer", "Customers", "")];
        let described = |id: &str, name: &str, references: &str| (id.to_string(), js(&format!(r#"{{"typeId":"{id}","displayName":"{name}","fields":[],"references":[{references}]}}"#)));
        let changes = |target: &str, listenable: bool| format!(r#"{{"fieldId":"changes","name":"Changes","targetTypeId":"{target}","cardinality":"many","direction":"outgoing","listenable":{listenable}}}"#);
        let module = |invoice: &str, customer: &str| -> IndexMap<String, Js> {
            [described("invoice", "Invoice", invoice), described("customer", "Customer", customer), described("change", "Change", ""), described("invoice_change", "InvoiceChange", ""), described("customer_change", "CustomerChange", "")].into_iter().collect()
        };
        let own = module(&changes("invoice_change", true), &changes("customer_change", true));
        assert_eq!(ambiguous_arrivals(&entries, &own), None, "each lands on its own record type");
        let shared = module(&changes("change", true), &changes("change", true));
        assert_eq!(
            ambiguous_arrivals(&entries, &shared).unwrap(),
            "'Changes' off 'Invoice' and 'Customer', each landing on 'Change': an arrival names its edge and the record type it landed on, so arrivals on these could not be told apart; land each on its own record type"
        );
        let unlistened = module(&changes("change", true), &changes("change", false));
        assert_eq!(ambiguous_arrivals(&entries, &unlistened), None, "nothing arrives on an edge no listen can take");
        let rooted = [entries[0].clone(), entry("change", "Change", "Changes", r#","listenable":true"#)];
        assert_eq!(ambiguous_arrivals(&rooted, &module(&changes("change", true), "")), None, "a root collection's arrivals name no key");
    }
}
