//! Value types (`FieldType` in checker/catalog.ts) and the operations on them
//! that live in checker/typing.ts: absence, unions, tuples widening to
//! lists, equality, fit (assignability) and the author-facing spelling.
//!
//! The TypeScript spells a scalar as a bare string and a composite as a
//! tagged object; here both are one enum, so every `match` is exhaustive.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use movement_parser::catalog::types::{Composite, FieldType as SchemaFieldType, JsMap, OwnedFormat, Scalar};
use movement_parser::catalog::written_type::{WrittenParam, WrittenRest, WrittenType};

use super::unions::{joined_under, one_record_of};
use super::position::{ClosureType, EXTRACT_ROOT_NAME, PlaneType, Position, display_name_of, positions_match, record_field_types, same_starting_point};

#[derive(Debug, Clone)]
pub enum Ty {
    Text,
    Number,
    Boolean,
    Date,
    Datetime,
    File,
    /// The data top type: every data shape fits it, nothing reads from it.
    Json,
    /// The type of the `null` literal, and of nothing else.
    Absent,
    /// What a value that never arrives has (`fail("…")`): TypeScript's `never`. It fits every type, and a union with
    /// it is the union's other members.
    Never,
    List { of: Rc<Ty>, unordered: bool },
    /// A slot is `None` where its value could not be typed.
    Tuple { of: Rc<Vec<Option<Ty>>>, rest: Option<TupleRest> },
    /// `shape` is a literal's keys, in JavaScript's key order.
    Dict { of: Rc<Ty>, shape: Option<Rc<JsMap<Option<Ty>>>> },
    Enum { options: Vec<String>, open: Option<OpenEnum> },
    /// A named scalar only its owner (the module that declared it) can
    /// evaluate: a cron schedule, a mailbox key. It is held as text; what
    /// the owner says of its values is checked where a literal is written.
    Owned(Rc<OwnedScalar>),
    /// `T | absent`. Build with `maybe_absent`, which never nests.
    MaybeAbsent(Rc<Ty>),
    /// `of & Brand<"a">`: `of`, narrowed by each brand, as TypeScript's
    /// intersection narrows. It fits wherever `of` is asked for, and where a
    /// brand is asked for only if it carries that brand. Only a schema and a
    /// plugin's signature declare one, and every operation drops it, so a
    /// program cannot make one. Build with `branded`, which never wraps an
    /// absence, a union or another brand.
    Branded { of: Rc<Ty>, brands: BTreeSet<String> },
    /// Build only with `value_union`, which keeps the member set canonical.
    Union(Rc<Vec<Ty>>),
    /// A record held as a value; `None` is a record nobody can name.
    Record(Option<Rc<Position>>),
    /// What a `record` field holds (`c.Current`): a record's fields as a
    /// value, TypeScript's plain object type. Its fields read with `.` as the
    /// record's do; it has no edges and no identity, so no walk, write or
    /// record parameter takes it.
    HeldRecord(Rc<HeldRecord>),
}

/// The fields a `record` field holds, by the position that declares them.
#[derive(Debug, Clone)]
pub struct HeldRecord {
    pub position: Position,
    /// The edge off the record holding the field that reaches the live
    /// record, when it has exactly one: what a refused walk points to.
    pub live_edge: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TupleRest {
    pub at: usize,
    pub of: Option<Rc<Ty>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedScalar {
    pub name: String,
    pub owner: String,
    pub allow_pattern: Option<String>,
    pub format: Option<OwnedFormat>,
}

#[derive(Debug, Clone, Default)]
pub struct OpenEnum {
    pub allow_pattern: Option<String>,
}

impl Ty {
    pub fn list(of: Ty) -> Ty {
        Ty::List { of: Rc::new(of), unordered: false }
    }

    /// A record held as a value. A value says it may be absent once, with
    /// the outer `MaybeAbsent`: a maybe-empty position (the record plane's
    /// spelling) becomes that wrapper here, so a name and the same
    /// expression written inline are one type.
    pub fn record(position: Option<Position>) -> Ty {
        match position {
            Some(Position::MaybeEmpty(of)) => maybe_absent(Ty::record(Some(*of))),
            position => Ty::Record(position.map(Rc::new)),
        }
    }

    pub fn is_absent_literal(&self) -> bool {
        matches!(self, Ty::Absent)
    }

    /// An adapter surface's type, as the typing layer holds it. A record
    /// field's position names no instance here: read off a position, the
    /// instance it is of is known (`from_schema_in`).
    pub fn from_schema(schema: &SchemaFieldType) -> Ty {
        Ty::from_schema_in(schema, &|_| None)
    }

    /// `from_schema`, a record field typed by the fields `held` finds for its
    /// position's name. A record field whose position is not found holds
    /// fields nobody can name: data that reads nothing.
    pub fn from_schema_in(schema: &SchemaFieldType, held: &dyn Fn(&str) -> Option<HeldRecord>) -> Ty {
        let from_schema = |schema: &SchemaFieldType| Ty::from_schema_in(schema, held);
        match schema {
            SchemaFieldType::Scalar(scalar) => match scalar {
                Scalar::Text => Ty::Text,
                Scalar::Number => Ty::Number,
                Scalar::Boolean => Ty::Boolean,
                Scalar::Date => Ty::Date,
                Scalar::Datetime => Ty::Datetime,
                Scalar::File => Ty::File,
                Scalar::Json => Ty::Json,
                Scalar::Absent => Ty::Absent,
                Scalar::Never => Ty::Never,
            },
            SchemaFieldType::Composite(composite) => match composite {
                Composite::List { of, unordered } => Ty::List { of: Rc::new(from_schema(of)), unordered: *unordered == Some(true) },
                Composite::Tuple { of, rest } => Ty::Tuple {
                    of: Rc::new(of.iter().map(|slot| slot.as_ref().map(from_schema)).collect()),
                    rest: rest.as_ref().map(|r| TupleRest { at: r.at.0 as usize, of: r.of.as_deref().map(|t| Rc::new(from_schema(t))) }),
                },
                Composite::Dict { of, shape } => Ty::Dict {
                    of: Rc::new(from_schema(of)),
                    shape: shape.as_ref().map(|s| Rc::new(s.iter().map(|(k, v)| (k.clone(), v.as_ref().map(from_schema))).collect())),
                },
                Composite::Enum { options, open } => {
                    Ty::Enum { options: options.clone(), open: open.as_ref().map(|o| OpenEnum { allow_pattern: o.allow_pattern.clone() }) }
                }
                Composite::MaybeAbsent { of } => maybe_absent(from_schema(of)),
                Composite::Union { of } => value_union(&of.iter().map(from_schema).collect::<Vec<_>>()).unwrap_or(Ty::Json),
                Composite::Record { position: None } => Ty::Record(None),
                Composite::Record { position: Some(position) } => match position.name().and_then(held) {
                    Some(fields) => Ty::HeldRecord(Rc::new(fields)),
                    None => Ty::Json,
                },
                Composite::Owned { name, owner, allow_pattern, format } => {
                    Ty::Owned(Rc::new(OwnedScalar { name: name.clone(), owner: owner.clone(), allow_pattern: allow_pattern.clone(), format: *format }))
                }
                Composite::Branded { of, brands } => branded(from_schema(of), brands.iter().cloned()),
            },
        }
    }

    /// The inverse of `from_schema`, for a type the program spelled where the
    /// TypeScript holds one surface for both (an extracted record's fields
    /// as a write shape). A record keeps no position, as a schema's never does.
    pub fn to_schema(&self) -> SchemaFieldType {
        let composite = match self {
            Ty::Text => return SchemaFieldType::Scalar(Scalar::Text),
            Ty::Number => return SchemaFieldType::Scalar(Scalar::Number),
            Ty::Boolean => return SchemaFieldType::Scalar(Scalar::Boolean),
            Ty::Date => return SchemaFieldType::Scalar(Scalar::Date),
            Ty::Datetime => return SchemaFieldType::Scalar(Scalar::Datetime),
            Ty::File => return SchemaFieldType::Scalar(Scalar::File),
            Ty::Json => return SchemaFieldType::Scalar(Scalar::Json),
            Ty::Absent => return SchemaFieldType::Scalar(Scalar::Absent),
            Ty::Never => return SchemaFieldType::Scalar(Scalar::Never),
            Ty::List { of, unordered } => Composite::List { of: Box::new(of.to_schema()), unordered: unordered.then_some(true) },
            Ty::Tuple { of, rest } => Composite::Tuple {
                of: of.iter().map(|slot| slot.as_ref().map(Ty::to_schema)).collect(),
                rest: rest.as_ref().map(|r| movement_parser::catalog::types::TupleRest {
                    at: movement_parser::tree::JsNumber(r.at as f64),
                    of: r.of.as_deref().map(|t| Box::new(t.to_schema())),
                }),
            },
            Ty::Dict { of, shape } => Composite::Dict {
                of: Box::new(of.to_schema()),
                shape: shape.as_ref().map(|s| s.iter().map(|(k, v)| (k.clone(), v.as_ref().map(Ty::to_schema))).collect()),
            },
            Ty::Enum { options, open } => Composite::Enum {
                options: options.clone(),
                open: open.as_ref().map(|o| movement_parser::catalog::types::OpenEnum { allow_pattern: o.allow_pattern.clone() }),
            },
            Ty::Owned(owned) => {
                Composite::Owned { name: owned.name.clone(), owner: owned.owner.clone(), allow_pattern: owned.allow_pattern.clone(), format: owned.format }
            }
            Ty::MaybeAbsent(of) => Composite::MaybeAbsent { of: Box::new(of.to_schema()) },
            Ty::Branded { of, brands } => Composite::Branded { of: Box::new(of.to_schema()), brands: brands.iter().cloned().collect() },
            Ty::Union(of) => Composite::Union { of: of.iter().map(Ty::to_schema).collect() },
            Ty::Record(_) => Composite::Record { position: None },
            Ty::HeldRecord(held) => Composite::Record {
                position: super::position::position_name(&held.position)
                    .map(|position| movement_parser::catalog::types::PositionRef::Position { position: position.to_string() }),
            },
        };
        SchemaFieldType::Composite(composite)
    }

    /// `parseFieldTypeName`: a scalar's surface spelling.
    pub fn from_scalar_name(name: &str) -> Option<Ty> {
        Some(match name {
            "text" => Ty::Text,
            "number" => Ty::Number,
            "boolean" => Ty::Boolean,
            "date" => Ty::Date,
            "datetime" => Ty::Datetime,
            "file" => Ty::File,
            "json" => Ty::Json,
            _ => return None,
        })
    }
}

// ── Shared nesting ──

/// The identity of a composite type's own allocation. A nested type is held
/// once and shared wherever it recurs (a closure chain's `{ k: a(), j: a() }`
/// holds `a()`'s type twice, not two copies of it), so a walk over a type
/// remembers the nodes it has been through by this key and visits each
/// distinct node once. Equal keys mean the same type, as an `Rc` is never
/// changed while it is shared. `None` for a type with no nesting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeKey(u8, usize, usize, usize);

impl Ty {
    pub fn node_key(&self) -> Option<NodeKey> {
        fn at<T: ?Sized>(rc: &Rc<T>) -> usize {
            Rc::as_ptr(rc) as *const u8 as usize
        }
        Some(match self {
            Ty::List { of, unordered } => NodeKey(1, at(of), usize::from(*unordered), 0),
            Ty::Tuple { of, rest } => NodeKey(
                2,
                at(of),
                rest.as_ref().and_then(|r| r.of.as_ref()).map_or(0, at),
                rest.as_ref().map_or(usize::MAX, |r| r.at),
            ),
            Ty::Dict { of, shape } => NodeKey(3, at(of), shape.as_ref().map_or(0, at), 0),
            Ty::MaybeAbsent(of) => NodeKey(4, at(of), 0, 0),
            Ty::Union(members) => NodeKey(5, at(members), 0, 0),
            _ => return None,
        })
    }

    /// The types nested directly inside this one.
    pub fn children(&self) -> Vec<&Ty> {
        match self {
            Ty::List { of, .. } | Ty::MaybeAbsent(of) | Ty::Branded { of, .. } => vec![&**of],
            Ty::Tuple { of, rest } => of.iter().flatten().chain(rest.as_ref().and_then(|r| r.of.as_deref())).collect(),
            Ty::Dict { of, shape } => shape.iter().flat_map(|s| s.values().flatten()).chain(std::iter::once(&**of)).collect(),
            Ty::Union(members) => members.iter().collect(),
            _ => Vec::new(),
        }
    }
}

// ── The size limit ──

/// How many structurally distinct parts an inferred type may have before the
/// checker stops growing it (`MOV_TYPE_TOO_LARGE`). A safety limit, not
/// language semantics: every walk over a type is linear in its distinct
/// parts, so this bounds the time one program can take to check.
pub const TYPE_PARTS_LIMIT: usize = 10_000;

/// `typesTooLarge`: do these types, together, have more than
/// `TYPE_PARTS_LIMIT` structurally distinct parts? A part is a type anywhere
/// inside them, a bare scalar included; two parts with the same structure are
/// one part however often, and through however many paths, they occur — so
/// the answer does not depend on how much of the type is shared in memory.
/// A dict's keys count in sorted order, a union's members as a set, and a
/// record by the position it holds.
pub fn types_too_large(types: &[Option<&Ty>]) -> bool {
    let mut parts = Parts::default();
    types.iter().flatten().try_for_each(|ty| parts.part_of(ty).map(|_| ())).is_err()
}

#[derive(Default)]
struct Parts {
    of_node: HashMap<NodeKey, usize>,
    of_structure: HashMap<String, usize>,
    of_position: HashMap<usize, usize>,
}

/// The limit is passed: the count stops there.
struct TooLarge;

impl Parts {
    fn part_of(&mut self, ty: &Ty) -> Result<usize, TooLarge> {
        let node = ty.node_key();
        if let Some(id) = node.and_then(|k| self.of_node.get(&k)) {
            return Ok(*id);
        }
        let structure = self.structure_of(ty)?;
        let next = self.of_structure.len();
        let id = *self.of_structure.entry(structure).or_insert(next);
        if self.of_structure.len() > TYPE_PARTS_LIMIT {
            return Err(TooLarge);
        }
        if let Some(node) = node {
            self.of_node.insert(node, id);
        }
        Ok(id)
    }

    fn slot(&mut self, ty: Option<&Ty>) -> Result<String, TooLarge> {
        Ok(match ty {
            Some(ty) => self.part_of(ty)?.to_string(),
            None => "-1".to_string(),
        })
    }

    /// One part's structure, its own parts named by their ids.
    fn structure_of(&mut self, ty: &Ty) -> Result<String, TooLarge> {
        Ok(match ty {
            Ty::Text => "text".to_string(),
            Ty::Owned(owned) => format!("owned({}:{})", owned.owner, owned.name),
            Ty::Number => "number".to_string(),
            Ty::Boolean => "boolean".to_string(),
            Ty::Date => "date".to_string(),
            Ty::Datetime => "datetime".to_string(),
            Ty::File => "file".to_string(),
            Ty::Json => "json".to_string(),
            Ty::Absent => "absent".to_string(),
            Ty::Never => "never".to_string(),
            Ty::List { of, unordered } => format!("list{}({})", if *unordered { "~" } else { "" }, self.part_of(of)?),
            Ty::Tuple { of, rest } => {
                let slots = of.iter().map(|slot| self.slot(slot.as_ref())).collect::<Result<Vec<_>, _>>()?.join(",");
                let run = match rest {
                    Some(rest) => format!(";{}:{}", rest.at, self.slot(rest.of.as_deref())?),
                    None => String::new(),
                };
                format!("tuple({slots}{run})")
            }
            Ty::Dict { of, shape } => {
                let of = self.part_of(of)?;
                let keys = match shape {
                    Some(shape) => {
                        let mut keys: Vec<&String> = shape.keys().collect();
                        keys.sort();
                        let keys = keys
                            .into_iter()
                            .map(|key| Ok(format!("{}:{}", serde_json::to_string(key).unwrap_or_default(), self.slot(shape[key].as_ref())?)))
                            .collect::<Result<Vec<_>, _>>()?;
                        format!("{{{}}}", keys.join(","))
                    }
                    None => String::new(),
                };
                format!("dict({of}{keys})")
            }
            Ty::Union(members) => {
                let mut ids = members.iter().map(|m| self.part_of(m)).collect::<Result<Vec<_>, _>>()?;
                ids.sort_unstable();
                ids.dedup();
                format!("union({})", ids.iter().map(usize::to_string).collect::<Vec<_>>().join(","))
            }
            Ty::MaybeAbsent(of) => format!("maybe({})", self.part_of(of)?),
            Ty::Branded { of, brands } => format!("branded({};{})", self.part_of(of)?, serde_json::to_string(brands).unwrap_or_default()),
            Ty::Enum { options, open } => format!(
                "enum({}{})",
                serde_json::to_string(options).unwrap_or_default(),
                open.as_ref().map_or(String::new(), |o| format!("~{}", serde_json::to_string(&o.allow_pattern).unwrap_or_default()))
            ),
            Ty::Record(None) => "record".to_string(),
            Ty::Record(Some(position)) => {
                let next = self.of_position.len();
                format!("record@{}", self.of_position.entry(Rc::as_ptr(position) as usize).or_insert(next))
            }
            Ty::HeldRecord(held) => {
                let next = self.of_position.len();
                format!("held@{}", self.of_position.entry(Rc::as_ptr(held) as usize).or_insert(next))
            }
        })
    }
}

/// `typeTooLargeMessage`.
pub fn type_too_large_message(name: &str) -> String {
    format!(
        "'{name}' builds a type too large to check (over {TYPE_PARTS_LIMIT} parts) — split the value into named parts or declare its shape (node <Name> {{ … }})"
    )
}

// ── Absence ──

/// `maybeAbsent`: `T | absent`, flattened.
pub fn maybe_absent(ty: Ty) -> Ty {
    match ty {
        Ty::MaybeAbsent(_) => ty,
        // `never | null` is `null`.
        Ty::Never => Ty::Absent,
        other => Ty::MaybeAbsent(Rc::new(other)),
    }
}

pub fn maybe_absent_opt(ty: Option<Ty>) -> Option<Ty> {
    ty.map(maybe_absent)
}

/// `stripAbsent`: the present component.
pub fn strip_absent(ty: &Ty) -> &Ty {
    match ty {
        Ty::MaybeAbsent(of) => of,
        other => other,
    }
}

pub fn is_maybe_absent(ty: Option<&Ty>) -> bool {
    matches!(ty, Some(Ty::MaybeAbsent(_)))
}

/// Always absent, or "T or absent".
pub fn may_be_absent(ty: &Ty) -> bool {
    matches!(ty, Ty::Absent | Ty::MaybeAbsent(_))
}

/// Why a value that may be absent does not stand where `target` asks for one
/// present: it is always absent (`null`, and whatever is typed as it), or it
/// is "T or absent". A record that may be absent is "T or absent" too
/// (`value_of_record`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Absence {
    Null,
    Maybe,
}

/// The one test of absence at a destination (a typed variable, a return, an
/// argument, a record's key). `json` takes `null`, as a literal of its own.
pub fn absence_misfit(value: &Ty, target: &Ty) -> Option<Absence> {
    match value {
        _ if may_be_absent(target) => None,
        Ty::Absent if matches!(unbranded(target), Ty::Json) => None,
        Ty::Absent => Some(Absence::Null),
        Ty::MaybeAbsent(_) => Some(Absence::Maybe),
        _ => None,
    }
}

impl Absence {
    /// The words after a destination's opening: `this` names the value.
    pub fn said(self, this: &str, remedy: &str) -> String {
        match self {
            Absence::Null => format!("null is absent, and this type may not be — {remedy}"),
            Absence::Maybe => format!("{this} may be absent — {remedy}"),
        }
    }

    /// `said`, for a value that is a call's answer: the function is named,
    /// where `this` could be any value. `call` is the function as the
    /// program spells it.
    pub fn said_of_call(self, call: Option<&str>, this: &str, remedy: &str) -> String {
        match (self, call) {
            (Absence::Maybe, Some(call)) => format!("'{call}' may answer nothing — {remedy}"),
            _ => self.said(this, remedy),
        }
    }
}

// ── Brands ──

/// `of & Brand<"a"> & …`, canonical: a brand on `T | null` or on a union is
/// on each member (TypeScript's `(A | B) & C` is `A & C | B & C`), brands on
/// a brand are one set, and nothing is brand of `null` or `never`.
pub fn branded(of: Ty, brands: impl IntoIterator<Item = String>) -> Ty {
    let brands: BTreeSet<String> = brands.into_iter().collect();
    if brands.is_empty() {
        return of;
    }
    match of {
        Ty::Absent | Ty::Never => of,
        Ty::MaybeAbsent(of) => maybe_absent(branded(Rc::unwrap_or_clone(of), brands)),
        Ty::Union(members) => value_union(&members.iter().map(|m| branded(m.clone(), brands.iter().cloned())).collect::<Vec<_>>()).unwrap_or(Ty::Json),
        Ty::Branded { of, brands: had } => Ty::Branded { of, brands: had.into_iter().chain(brands).collect() },
        of => Ty::Branded { of: Rc::new(of), brands },
    }
}

/// The type with every brand dropped, at any depth: what an operation on
/// a value of it reads (`Text.lower(e)`, `"${e}"`, `c ? e : f`), whose
/// answer is never branded.
pub fn unbranded(ty: &Ty) -> Ty {
    if !has_brand(ty, &mut std::collections::HashSet::new()) {
        return ty.clone();
    }
    let unbrand = |of: &Rc<Ty>| Rc::new(unbranded(of));
    match ty {
        Ty::Branded { of, .. } => unbranded(of),
        Ty::List { of, unordered } => Ty::List { of: unbrand(of), unordered: *unordered },
        Ty::Tuple { of, rest } => Ty::Tuple {
            of: Rc::new(of.iter().map(|slot| slot.as_ref().map(unbranded)).collect()),
            rest: rest.as_ref().map(|rest| TupleRest { at: rest.at, of: rest.of.as_ref().map(unbrand) }),
        },
        Ty::Dict { of, shape } => Ty::Dict {
            of: unbrand(of),
            shape: shape.as_ref().map(|shape| Rc::new(shape.iter().map(|(key, slot)| (key.clone(), slot.as_ref().map(unbranded))).collect())),
        },
        Ty::MaybeAbsent(of) => maybe_absent(unbranded(of)),
        Ty::Union(members) => value_union(&members.iter().map(unbranded).collect::<Vec<_>>()).unwrap_or(Ty::Json),
        other => other.clone(),
    }
}

/// A value that does not fit `target` only for a brand it lacks: its base
/// fits, but `target` (or every member of it the base fits) asks for a
/// brand the value does not carry (MOV_BRAND_REQUIRED).
pub fn lacks_a_brand(source: &Ty, target: &Ty) -> bool {
    if field_assignable(source, target) {
        return false;
    }
    let (base, asked) = (unbranded(source), unbranded(target));
    // Plain text where an option set is asked is a warning of its own, not a
    // missing base: the brand is what the value lacks, as for a branded text.
    field_assignable(&base, &asked) || (matches!(strip_absent(&base), Ty::Text) && is_enum(Some(strip_absent(&asked))))
}

/// A value whose type says nothing (unknown, or `json`) where `target` asks
/// for a brand: nothing vouches for it, so it is no more a brand than plain
/// text is (MOV_BRAND_REQUIRED).
pub fn unvouched_for_a_brand(source: Option<&Ty>, target: &Ty) -> bool {
    source.is_none_or(|source| matches!(strip_absent(source), Ty::Json)) && has_brand(target, &mut Default::default())
}

/// MOV_BRAND_REQUIRED's words: `expected` says what asks for the brand
/// (`'t.isMember' takes … for 'e'`), `argument` names what was handed it
/// (`given` is None when its type is unknown).
pub fn brand_required_message(expected: &str, argument: &str, given: Option<&Ty>) -> String {
    format!(
        "{expected}, but {argument} is {} — only a value read from a module's field or a plugin's answer carries a brand, and any operation on it (a function, an operator, a conditional) drops the brand. Use the value as it was read",
        given.map_or_else(|| "of unknown type".to_string(), |given| spell_type(strip_absent(given)))
    )
}

/// Does a brand sit anywhere in `ty`? Each shared node is looked inside once.
fn has_brand(ty: &Ty, clean: &mut std::collections::HashSet<NodeKey>) -> bool {
    if matches!(ty, Ty::Branded { .. }) {
        return true;
    }
    let key = ty.node_key();
    if key.is_some_and(|k| clean.contains(&k)) {
        return false;
    }
    let found = ty.children().into_iter().any(|child| has_brand(child, clean));
    if !found && let Some(key) = key {
        clean.insert(key);
    }
    found
}

// ── Shape predicates ──

pub fn is_enum(ty: Option<&Ty>) -> bool {
    matches!(ty, Some(Ty::Enum { .. }))
}

pub fn is_list(ty: Option<&Ty>) -> bool {
    matches!(ty, Some(Ty::List { .. }))
}

pub fn is_dict(ty: &Ty) -> bool {
    matches!(ty, Ty::Dict { .. })
}

/// A record value's keys and their types, as a literal wrote them.
pub type DictShape = Option<Rc<JsMap<Option<Ty>>>>;

/// What each record value of `ty` holds, absence peeled: the one record, or
/// every member of a union of records. `None` for anything else.
pub fn dict_members(ty: &Ty) -> Option<Vec<(Rc<Ty>, DictShape)>> {
    let one = |ty: &Ty| match ty {
        Ty::Dict { of, shape } => Some((of.clone(), shape.clone())),
        _ => None,
    };
    match strip_absent(ty) {
        Ty::Union(members) => members.iter().map(one).collect(),
        present => one(present).map(|dict| vec![dict]),
    }
}

pub fn is_tuple(ty: &Ty) -> bool {
    matches!(ty, Ty::Tuple { .. })
}

/// `isRecordType`: a record, absence aside.
pub fn is_record(ty: Option<&Ty>) -> bool {
    matches!(ty.map(strip_absent), Some(Ty::Record(_)))
}

/// `recordsAlone`: the records a value is, when it is records and nothing
/// else — a record, a union of them, or a tuple of record slots (an edge list).
pub fn records_alone(ty: Option<&Ty>) -> Option<Vec<Ty>> {
    let ty = ty?;
    let variant = strip_absent(ty);
    if let Ty::Record(_) = variant {
        return Some(vec![variant.clone()]);
    }
    let (members, tuple): (Vec<Option<&Ty>>, bool) = match variant {
        Ty::Union(of) => (of.iter().map(Some).collect(), false),
        Ty::Tuple { of, rest } => {
            let mut members: Vec<Option<&Ty>> = of.iter().map(Option::as_ref).collect();
            members.push(rest.as_ref().and_then(|r| r.of.as_deref()));
            (members, true)
        }
        _ => return None,
    };
    let mut found = Vec::new();
    for member in members {
        if member.is_none() && tuple {
            continue;
        }
        found.extend(records_alone(member)?);
    }
    (!found.is_empty()).then_some(found)
}

/// `isCollectionType`: a list or a tuple, absence aside.
pub fn is_collection(ty: Option<&Ty>) -> bool {
    matches!(ty.map(strip_absent), Some(Ty::List { .. } | Ty::Tuple { .. }))
}

// ── Tuples, lists and unions ──

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionOrder {
    Ordered,
    Unordered,
    Unknown,
}

/// How a tuple's disagreeing members widen: to their one shared type
/// (`Shared`) or to their union (`Union`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Widening {
    Shared,
    Union,
}

/// `tupleMembers`: every type a tuple's members can have, its run included.
pub fn tuple_members(of: &[Option<Ty>], rest: Option<&TupleRest>) -> Vec<Option<Ty>> {
    let mut members = of.to_vec();
    if let Some(rest) = rest {
        members.push(rest.of.as_deref().cloned());
    }
    members
}

/// `widenTuple`: the list a tuple reads as; `None` when no element can be named.
pub fn widen_tuple(of: &[Option<Ty>], rest: Option<&TupleRest>, widening: Widening) -> Option<Ty> {
    widen_tuple_in(of, rest, widening, false, &mut HashMap::new())
}

/// A tuple nested in itself many times over (`[a(), a(), a()]` a link
/// further each time) widens each distinct tuple once.
fn widen_tuple_in(
    of: &[Option<Ty>],
    rest: Option<&TupleRest>,
    widening: Widening,
    joins: bool,
    widened: &mut HashMap<NodeKey, Option<Ty>>,
) -> Option<Ty> {
    let members: Vec<Option<Ty>> = tuple_members(of, rest).into_iter().map(|m| widen_tuples_in(m, widening, joins, widened)).collect();
    // `[]` holds nothing, so it is a list of what never arrives, as
    // TypeScript's `never[]`: it fits any list and no one value.
    if members.is_empty() {
        return Some(Ty::list(Ty::Never));
    }
    // What the members share comes first, so a tuple that widened before
    // still widens to exactly that.
    // What the members share is compared without absence: a `null` member
    // shares nothing, and a member that may be absent makes the shared
    // member one that may be.
    let present: Vec<Option<Ty>> = members.iter().filter(|m| !matches!(m, Some(Ty::Absent))).cloned().collect();
    // Record values of differing keys are each their own type, so the list
    // holds their union, as TypeScript reads `[{ a: 1 }, { a: 1, b: 2 }]`:
    // a key one member lacks then reads as absent off it. A map of their
    // values would know none of their keys.
    if differ_in_keys(&present)
        && let Some(typed) = members.iter().cloned().collect::<Option<Vec<Ty>>>()
        && let Some(union) = value_union(&typed)
    {
        return Some(Ty::list(union));
    }
    if let Some(shared) = unify_value_types_under(if present.is_empty() { &members } else { &present }, joins) {
        let absent = members.iter().flatten().any(|m| matches!(m, Ty::MaybeAbsent(_) | Ty::Absent));
        return Some(Ty::list(if absent { maybe_absent(shared) } else { shared }));
    }
    if widening == Widening::Shared {
        return None;
    }
    let typed: Option<Vec<Ty>> = members.into_iter().collect();
    value_union(&typed?).map(Ty::list)
}

/// Two or more record values (`{ … }`), every one typed, whose key sets are
/// not all one.
fn differ_in_keys(members: &[Option<Ty>]) -> bool {
    let keys = |member: &Option<Ty>| match member.as_ref().map(strip_absent) {
        Some(Ty::Dict { shape: Some(shape), .. }) => Some(shape.keys().cloned().collect::<BTreeSet<String>>()),
        _ => None,
    };
    let Some(sets) = members.iter().map(keys).collect::<Option<Vec<_>>>() else { return false };
    sets.len() > 1 && sets.iter().any(|set| set != &sets[0])
}

/// `tupleAsList`.
pub fn tuple_as_list(of: &[Option<Ty>], rest: Option<&TupleRest>) -> Option<Ty> {
    widen_tuple(of, rest, Widening::Union)
}

/// `widenTuples`: a tuple at the top read as its list, absence kept.
pub fn widen_tuples(ty: Option<Ty>) -> Option<Ty> {
    widen_tuples_by(ty, Widening::Union)
}

/// `widenTuples` with the union rule: a tuple of records read as a list of
/// what they join to.
pub fn widen_tuples_joining(ty: Option<Ty>) -> Option<Ty> {
    widen_tuples_in(ty, Widening::Union, true, &mut HashMap::new())
}

pub fn widen_tuples_by(ty: Option<Ty>, widening: Widening) -> Option<Ty> {
    widen_tuples_in(ty, widening, false, &mut HashMap::new())
}

fn widen_tuples_in(ty: Option<Ty>, widening: Widening, joins: bool, widened: &mut HashMap<NodeKey, Option<Ty>>) -> Option<Ty> {
    let ty = ty?;
    let tuple = strip_absent(&ty);
    let Ty::Tuple { of, rest } = tuple else { return Some(ty) };
    let key = tuple.node_key();
    let list = match key.and_then(|k| widened.get(&k)) {
        Some(list) => list.clone(),
        None => {
            let list = widen_tuple_in(of, rest.as_ref(), widening, joins, widened);
            if let Some(key) = key {
                widened.insert(key, list.clone());
            }
            list
        }
    };
    if is_maybe_absent(Some(&ty)) { maybe_absent_opt(list) } else { list }
}

/// `unwrapList`: through every list (and tuple) to what it holds.
pub fn unwrap_list(ty: &Ty) -> Ty {
    let t = strip_absent(ty);
    match t {
        Ty::List { of, .. } => unwrap_list(of),
        Ty::Tuple { of, rest } => match widen_tuple(of, rest.as_ref(), Widening::Shared) {
            Some(list) => unwrap_list(&list),
            None => t.clone(),
        },
        _ => t.clone(),
    }
}

/// `valueUnion`: `A | B | …` in its canonical form. `None` for a mixture of
/// records and values, or no members.
pub fn value_union(types: &[Ty]) -> Option<Ty> {
    if types.is_empty() {
        return None;
    }
    let mut absent = false;
    let mut flat: Vec<Ty> = Vec::new();
    fn add(ty: &Ty, absent: &mut bool, flat: &mut Vec<Ty>) {
        if is_maybe_absent(Some(ty)) {
            *absent = true;
        }
        match strip_absent(ty) {
            Ty::Absent => *absent = true,
            // A member that never arrives adds nothing (TypeScript's `never`).
            Ty::Never => {}
            Ty::Union(members) => members.iter().for_each(|m| add(m, absent, flat)),
            present => flat.push(present.clone()),
        }
    }
    types.iter().for_each(|t| add(t, &mut absent, &mut flat));
    let with_absence = |one: Ty| if absent { maybe_absent(one) } else { one };
    if flat.is_empty() {
        return Some(if !absent && types.iter().all(|t| matches!(t, Ty::Never)) { Ty::Never } else { Ty::Absent });
    }
    let records = flat.iter().filter(|m| is_record(Some(m))).count();
    if records > 0 {
        if records != flat.len() {
            return None;
        }
        let members: Vec<Option<Ty>> = flat.into_iter().map(Some).collect();
        return unify_value_types(&members).map(with_absence);
    }
    let kept: Vec<Ty> = flat
        .iter()
        .enumerate()
        .filter(|(i, member)| {
            !flat.iter().enumerate().any(|(j, other)| j != *i && member_absorbs(other, member) && (j < *i || !member_absorbs(member, other)))
        })
        .map(|(_, m)| m.clone())
        .collect();
    if kept.len() == 1 {
        return Some(with_absence(kept.into_iter().next().unwrap_or(Ty::Absent)));
    }
    let mut keyed: Vec<(String, Ty)> = kept.into_iter().map(|m| (spell_type(&m), m)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    Some(with_absence(Ty::Union(Rc::new(keyed.into_iter().map(|(_, m)| m).collect()))))
}

fn member_absorbs(wide: &Ty, narrow: &Ty) -> bool {
    if field_type_equals(wide, narrow) {
        return true;
    }
    // A brand narrows: `text | text & Brand<"a">` is `text`, and a value
    // with more brands is one of the values with fewer.
    match (wide, narrow) {
        (Ty::Branded { of: wide, brands: asked }, Ty::Branded { of: narrow, brands: has }) => return asked.is_subset(has) && member_absorbs(wide, narrow),
        (Ty::Branded { .. }, _) => return false,
        (_, Ty::Branded { of: narrow, .. }) => return member_absorbs(wide, narrow),
        _ => {}
    }
    match wide {
        Ty::Json => is_data_shaped(narrow),
        Ty::Text => is_enum(Some(narrow)) || matches!(narrow, Ty::Owned(_)),
        // `string[] | []` is `string[]` in TypeScript: a tuple each of whose
        // members the list holds is one of the list's values.
        Ty::List { of, .. } => match narrow {
            Ty::Tuple { of: members, rest } => {
                let held = |m: Option<&Ty>| m.is_some_and(|m| member_absorbs(of, m));
                members.iter().all(|m| held(m.as_ref())) && rest.as_ref().is_none_or(|r| held(r.of.as_deref()))
            }
            // `string[] | never[]` is `string[]`: a list of nothing is one of any list's values.
            Ty::List { of: narrow_of, .. } => matches!(strip_absent(narrow_of), Ty::Never),
            _ => false,
        },
        _ => false,
    }
}

/// `unionMembers`: a union's members, or the one type; absence peeled.
pub fn union_members(ty: &Ty) -> Vec<Ty> {
    match strip_absent(ty) {
        Ty::Union(members) => members.to_vec(),
        present => vec![present.clone()],
    }
}

/// `armsUnion`: what the arms of a choice may hold, side by side. Not a
/// canonical union: a walk input, never a type a reader sees.
pub fn arms_union(arms: &[Option<Ty>]) -> Option<Ty> {
    // An arm that never arrives (`fail(…)`) holds nothing.
    let arms: Vec<&Option<Ty>> = arms.iter().filter(|arm| !matches!(arm, Some(Ty::Never))).collect();
    let known: Vec<Ty> = arms.iter().copied().flatten().cloned().collect();
    if known.is_empty() {
        return None;
    }
    if arms.len() == 1 { known.into_iter().next() } else { Some(Ty::Union(Rc::new(known))) }
}

/// `unifyValueTypes`: the one type every member shares.
pub fn unify_value_types(types: &[Option<Ty>]) -> Option<Ty> {
    unify_value_types_under(types, false)
}

/// `unifyValueTypes` with the union rule's switch: records are what it joins
/// them to where `joins`, and elsewhere the first's type where they are one
/// and an unnamed record where not.
pub fn unify_value_types_under(types: &[Option<Ty>], joins: bool) -> Option<Ty> {
    let first = types.first()?.as_ref()?;
    let typed: Option<Vec<Ty>> = types.iter().cloned().collect();
    if let Some(typed) = typed.filter(|typed| typed.iter().all(|t| is_record(Some(t)))) {
        let old = if typed.iter().all(|t| field_type_equals(t, first)) { first.clone() } else { Ty::Record(None) };
        return if joins { joined_under(one_record_of(&typed), Some(old)) } else { Some(old) };
    }
    if types.iter().all(|t| t.as_ref().is_some_and(|t| field_type_equals(t, first))) {
        return Some(first.clone());
    }
    let unshaped: Vec<Option<Ty>> = types.iter().map(|t| t.as_ref().map(without_shape)).collect();
    let head = unshaped[0].as_ref()?;
    if unshaped.iter().all(|t| t.as_ref().is_some_and(|t| field_type_equals(t, head))) {
        return Some(head.clone());
    }
    None
}

fn without_shape(ty: &Ty) -> Ty {
    match strip_absent(ty) {
        Ty::Dict { of, .. } => {
            let unshaped = Ty::Dict { of: of.clone(), shape: None };
            if is_maybe_absent(Some(ty)) { maybe_absent(unshaped) } else { unshaped }
        }
        _ => ty.clone(),
    }
}

/// `mixedTupleMessage`: a tuple of records and values read as a list.
pub fn mixed_tuple_message(ty: Option<&Ty>) -> Option<String> {
    let Ty::Tuple { of, rest } = strip_absent(ty?) else { return None };
    let members: Vec<Ty> = tuple_members(of, rest.as_ref()).into_iter().flatten().collect();
    let record = members.iter().find(|m| is_record(Some(m)));
    // A member typed never is what an empty list spread in holds: it adds no second kind (TypeScript's `[...never[], x]` is `x[]`).
    let value = members.iter().find(|m| !is_record(Some(m)) && !matches!(strip_absent(m), Ty::Absent | Ty::Never));
    if let (Some(record), Some(value)) = (record, value) {
        let shown = widen_tuples_by(Some(value.clone()), Widening::Shared).unwrap_or_else(|| value.clone());
        return Some(format!(
            "a list holds one kind of thing, and this one holds both: {} is a record, and another member is {}. A tuple may hold both — read one slot with '{}' — but read as a list it may not. Build a list of records and walk it ('both = [one, two]' … 'both-[c:company]-> {{ … }}'), or read the records' fields first and build a list of the values.",
            spell_type(strip_absent(record)),
            spell_type(&shown),
            movement_parser::surface::phrase::spell_code("AT(t, 0)")
        ));
    }
    members.iter().find_map(|m| mixed_tuple_message(Some(m)))
}

/// `collectionElementOf`: what one member of a collection is.
pub fn collection_element_of(ty: &Ty) -> Option<Ty> {
    match strip_absent(ty) {
        Ty::List { of, .. } => Some((**of).clone()),
        Ty::Tuple { of, rest } => match widen_tuple(of, rest.as_ref(), Widening::Shared)? {
            Ty::List { of, .. } => Some(Rc::unwrap_or_clone(of)),
            _ => None,
        },
        Ty::Union(members) => {
            let elements: Option<Vec<Ty>> = members.iter().map(collection_element_of).collect();
            value_union(&elements?)
        }
        _ => None,
    }
}

/// `collectionOrderOf`.
pub fn collection_order_of(ty: Option<&Ty>) -> CollectionOrder {
    match ty.map(strip_absent) {
        Some(Ty::Tuple { .. }) => CollectionOrder::Ordered,
        Some(Ty::List { unordered, .. }) => {
            if *unordered {
                CollectionOrder::Unordered
            } else {
                CollectionOrder::Ordered
            }
        }
        _ => CollectionOrder::Unknown,
    }
}

/// How many records a walk lands on off one record, by what its edges
/// declare (`EdgeSchema::holds`). A walk nothing declares a count for holds
/// many, as every walk did before an edge could say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkHolds {
    One,
    OneOrZero,
    Many,
}

impl WalkHolds {
    /// A walk of two hops holds many if either does; else it may be empty
    /// if either may be.
    pub fn then(self, hop: WalkHolds) -> WalkHolds {
        match (self, hop) {
            (WalkHolds::Many, _) | (_, WalkHolds::Many) => WalkHolds::Many,
            (WalkHolds::OneOrZero, _) | (_, WalkHolds::OneOrZero) => WalkHolds::OneOrZero,
            (WalkHolds::One, WalkHolds::One) => WalkHolds::One,
        }
    }

    /// What a walk holding this many of `of` is: a list of them in `order`,
    /// one that may be absent (the type `only(walk)` has), or the one.
    pub fn of(self, of: Ty, order: CollectionOrder) -> Ty {
        match self {
            WalkHolds::Many => list_of(of, order),
            WalkHolds::OneOrZero => maybe_absent(of),
            WalkHolds::One => of,
        }
    }
}

/// `listOf`.
pub fn list_of(of: Ty, ordering: CollectionOrder) -> Ty {
    Ty::List { of: Rc::new(of), unordered: ordering == CollectionOrder::Unordered }
}

/// `tupleSlotType`: what `AT(t, index)` reads off a tuple.
pub fn tuple_slot_type(of: &[Option<Ty>], rest: Option<&TupleRest>, index: Option<i64>) -> Option<Ty> {
    let any_of = |members: Vec<Option<Ty>>| -> Option<Ty> {
        match tuple_as_list(&members, None)? {
            Ty::List { of, .. } => Some(maybe_absent(Rc::unwrap_or_clone(of))),
            _ => None,
        }
    };
    let Some(index) = index else { return any_of(tuple_members(of, rest)) };
    let len = of.len() as i64;
    let Some(rest) = rest else {
        let resolved = if index < 0 { len + index } else { index };
        if resolved < 0 || resolved >= len {
            return Some(Ty::Absent);
        }
        return of[resolved as usize].clone();
    };
    let at = rest.at as i64;
    let run = rest.of.as_deref().cloned();
    if index >= 0 {
        if index < at {
            return of.get(index as usize).cloned().flatten();
        }
        let mut members = vec![run];
        members.extend(of[rest.at.min(of.len())..].iter().cloned());
        return any_of(members);
    }
    let from_end = len + index;
    if from_end >= at {
        return if from_end >= 0 { of.get(from_end as usize).cloned().flatten() } else { None };
    }
    let mut members: Vec<Option<Ty>> = of[..rest.at.min(of.len())].to_vec();
    members.push(run);
    any_of(members)
}

/// `coalesceType`: `COALESCE(a, b, …)` typed as TypeScript types `a ?? b`.
pub fn coalesce_type(args: &[Option<Ty>]) -> Option<Ty> {
    coalesce_type_with(args, |_, old| old)
}

/// `coalesceType` with records joined by `join` (the union rule's switch,
/// told the old answer: the shared kind where the arguments agree).
pub fn coalesce_type_with(args: &[Option<Ty>], join: impl Fn(&[Ty], Option<Ty>) -> Option<Ty>) -> Option<Ty> {
    // An argument that never arrives ends the search: `coalesce(x,
    // fail("…"))` is `x` present, or the run has failed there, and nothing
    // after it is reached.
    let Some(cut) = args.iter().position(|t| matches!(t, Some(Ty::Never))) else { return coalesce_reached(args, join) };
    if cut == 0 {
        return Some(Ty::Never);
    }
    match coalesce_reached(&args[..cut], join)? {
        Ty::MaybeAbsent(of) => Some(Rc::unwrap_or_clone(of)),
        Ty::Absent => Some(Ty::Never),
        other => Some(other),
    }
}

/// `coalesce_type_with` over the arguments a run reaches, as TypeScript
/// types `a ?? b ?? c`: each argument that may be absent hands on to the
/// next, so the answer is the union of what each reached argument holds,
/// absent only where the last one reached may be. The first argument that is
/// always there is the last one reached.
fn coalesce_reached(args: &[Option<Ty>], join: impl Fn(&[Ty], Option<Ty>) -> Option<Ty>) -> Option<Ty> {
    let present = |t: &Option<Ty>| t.as_ref().is_some_and(|t| !matches!(t, Ty::Absent) && !is_maybe_absent(Some(t)));
    let reached = args.iter().position(present).map_or(args, |last| &args[..=last]);
    let typed: Vec<&Ty> = reached.iter().map(Option::as_ref).collect::<Option<_>>()?;
    let valued: Vec<&Ty> = typed.into_iter().filter(|t| !matches!(t, Ty::Absent)).collect();
    if valued.is_empty() {
        return Some(Ty::Absent);
    }
    let kinds: Vec<Ty> = valued.iter().map(|t| strip_absent(t).clone()).collect();
    let shared = join(&kinds, kinds.iter().all(|k| field_type_equals(k, &kinds[0])).then(|| kinds[0].clone())).or_else(|| value_union(&kinds))?;
    Some(if valued.iter().all(|t| is_maybe_absent(Some(t))) { maybe_absent(shared) } else { shared })
}

/// `multiType`: `MULTI(a, b, …)` — a list where the members share a record or a file.
pub fn multi_type(args: &[Option<Ty>]) -> Option<Ty> {
    let mut members: Vec<Option<Ty>> = Vec::new();
    for arg in args {
        let present = strip_absent(arg.as_ref()?);
        match present {
            Ty::Absent => continue,
            Ty::List { of, .. } => members.push(Some(strip_absent(of).clone())),
            Ty::Tuple { of, rest } => {
                members.extend(of.iter().map(|slot| slot.as_ref().map(|s| strip_absent(s).clone())));
                if let Some(run) = rest.as_ref().and_then(|r| r.of.as_deref()) {
                    members.push(Some(strip_absent(run).clone()));
                }
            }
            other => members.push(Some(other.clone())),
        }
    }
    let shared = unify_value_types_under(&members, true)?;
    handle_within(Some(&shared), &HeldWalk::default())?;
    Some(list_of(shared, CollectionOrder::Ordered))
}

/// What `Dict.keys`, `Dict.values` and `Dict.entries` answer. A dict holds
/// its keys as a set, as a walk holds its landings: the list comes back in no
/// order, so `first`, a join and a fold need a `sort` first.
pub fn dict_view_type(function: &str, dict: Option<&Ty>) -> Option<Ty> {
    let Ty::Dict { of, shape } = strip_absent(dict?) else { return None };
    let value = match shape {
        Some(keys) if keys.values().all(Option::is_some) => value_union(&keys.values().flatten().cloned().collect::<Vec<_>>()).unwrap_or_else(|| (**of).clone()),
        _ => (**of).clone(),
    };
    let member = match function {
        "dict.keys" => Ty::Text,
        "dict.values" => value,
        // Each entry is the dict literal `{ key: k, value: v }` would be.
        _ => {
            let of = if field_type_equals(&value, &Ty::Text) { Ty::Text } else { Ty::Json };
            let entry: JsMap<Option<Ty>> = JsMap([("key".to_string(), Some(Ty::Text)), ("value".to_string(), Some(value))].into_iter().collect());
            Ty::Dict { of: Rc::new(of), shape: Some(Rc::new(entry)) }
        }
    };
    Some(list_of(member, CollectionOrder::Unordered))
}

/// What `List.distinct` answers: the list it is handed, each member once and
/// where it first appears, so its order (or its lack of one) is the list's.
pub fn distinct_type(list: Option<&Ty>) -> Option<Ty> {
    match strip_absent(list?) {
        list @ Ty::List { .. } => Some(list.clone()),
        Ty::Tuple { of, rest } => tuple_as_list(of, rest.as_ref()),
        _ => None,
    }
}

// ── Kinds and categories ──

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseKind {
    Text,
    Number,
    Boolean,
    Date,
    Datetime,
    File,
    Json,
    Absent,
    Record,
}

/// `baseKinds`: the base kind of each member a value may be.
pub fn base_kinds(ty: &Ty) -> Vec<BaseKind> {
    union_members(&unwrap_list(ty)).iter().map(member_base_kind).collect()
}

/// `baseKind`: `None` is the TypeScript's `'mixed'`.
pub fn base_kind(ty: &Ty) -> Option<BaseKind> {
    let kinds = base_kinds(ty);
    if kinds.iter().all(|k| *k == kinds[0]) { kinds.first().copied() } else { None }
}

fn member_base_kind(ty: &Ty) -> BaseKind {
    match unwrap_list(ty) {
        Ty::Branded { of, .. } => member_base_kind(&of),
        Ty::Record(_) => BaseKind::Record,
        Ty::Tuple { .. } | Ty::Dict { .. } | Ty::HeldRecord(_) | Ty::Union(_) => BaseKind::Json,
        Ty::Enum { .. } | Ty::MaybeAbsent(_) | Ty::List { .. } | Ty::Text | Ty::Owned(_) => BaseKind::Text,
        Ty::Number => BaseKind::Number,
        Ty::Boolean => BaseKind::Boolean,
        Ty::Date => BaseKind::Date,
        Ty::Datetime => BaseKind::Datetime,
        Ty::File => BaseKind::File,
        Ty::Json => BaseKind::Json,
        // Never written: it fits wherever absence does.
        Ty::Absent | Ty::Never => BaseKind::Absent,
    }
}

/// `isDataShaped`: no record and no file anywhere inside.
pub fn is_data_shaped(ty: &Ty) -> bool {
    handle_within(Some(ty), &HeldWalk::default()).is_none()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparisonCategory {
    Temporal,
    Numeric,
    Textual,
    Boolean,
    Structural,
    Record,
    Opaque,
    Absent,
    /// A value that never arrives (a member of `[]`): it meets every
    /// category, as TypeScript's `never` is assignable to every type.
    Never,
}

impl ComparisonCategory {
    /// Whether values of these two categories compare.
    pub fn meets(self, other: ComparisonCategory) -> bool {
        self == other || self == ComparisonCategory::Never || other == ComparisonCategory::Never
    }
}

/// A value that never arrives (what a member of `[]` is): the one rule that
/// lets it stand anywhere a value of some type is wanted, for arithmetic,
/// a comparison and a comparison member by member alike.
pub fn never_arrives(ty: &Ty) -> bool {
    comparison_category(ty) == ComparisonCategory::Never
}

/// `comparisonCategory`.
pub fn comparison_category(ty: &Ty) -> ComparisonCategory {
    match strip_absent(ty) {
        Ty::Record(_) => ComparisonCategory::Record,
        Ty::Enum { .. } | Ty::Text | Ty::Owned(_) => ComparisonCategory::Textual,
        Ty::List { .. } | Ty::Tuple { .. } | Ty::Dict { .. } | Ty::HeldRecord(_) | Ty::MaybeAbsent(_) | Ty::File => ComparisonCategory::Structural,
        Ty::Date | Ty::Datetime => ComparisonCategory::Temporal,
        Ty::Number => ComparisonCategory::Numeric,
        Ty::Boolean => ComparisonCategory::Boolean,
        Ty::Json => ComparisonCategory::Opaque,
        Ty::Absent => ComparisonCategory::Absent,
        Ty::Never => ComparisonCategory::Never,
        Ty::Branded { of, .. } => comparison_category(of),
        Ty::Union(members) => {
            let categories: Vec<ComparisonCategory> = members.iter().map(comparison_category).collect();
            if categories.iter().all(|c| *c == categories[0]) { categories[0] } else { ComparisonCategory::Structural }
        }
    }
}

/// `membersComparable`.
pub fn members_comparable(left: &Ty, right: &Ty) -> bool {
    let category = comparison_category(left);
    category.meets(comparison_category(right)) && (category != ComparisonCategory::Structural || field_type_equals(left, right))
}

// ── Handles held inside a value ──

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldStep {
    Key(String),
    Slot(usize),
    Member,
}

/// `HeldHandle`: a record or a file found inside a value, and where.
#[derive(Debug, Clone)]
pub struct HeldHandle {
    pub steps: Vec<HeldStep>,
    pub handle: Ty,
    /// Found in one member of a union: the value may hold it.
    pub may: bool,
}

impl HeldHandle {
    pub fn is_file(&self) -> bool {
        matches!(self.handle, Ty::File)
    }
}

/// `HeldWalk`: the handle kinds a destination takes (those are not reported).
#[derive(Clone, Default)]
pub struct HeldWalk {
    pub steps: Vec<HeldStep>,
    pub accepts_record: bool,
    pub accepts_file: bool,
    /// `HeldWalk.inspect`: for a target that takes an object only on terms
    /// (an extraction prompt renders a record as its fields, which must be in
    /// hand) — asked of EVERY accepted object the walk meets, at any depth
    /// and in any arm, instead of passing over it. What it answers is what
    /// the walk found.
    pub inspect: Option<InspectHeld>,
}

/// What `HeldWalk::inspect` asks of an accepted object.
pub type InspectHeld = std::rc::Rc<dyn Fn(HeldHandle) -> Option<HeldHandle>>;

impl std::fmt::Debug for HeldWalk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeldWalk")
            .field("steps", &self.steps)
            .field("accepts_record", &self.accepts_record)
            .field("accepts_file", &self.accepts_file)
            .field("inspect", &self.inspect.is_some())
            .finish()
    }
}

/// `HandleKind`s a target takes (`ReadonlySet<HandleKind>`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HandleKinds {
    pub record: bool,
    pub file: bool,
}

impl HandleKinds {
    /// `handleKindsTaken(target)`.
    pub fn taken_by(target: Option<&Ty>) -> HandleKinds {
        let (record, file) = target.map(kinds_held_by).unwrap_or((false, false));
        HandleKinds { record, file }
    }

    /// `heldWalk(kinds)`.
    pub fn walk(self) -> HeldWalk {
        HeldWalk { steps: Vec::new(), accepts_record: self.record, accepts_file: self.file, inspect: None }
    }
}

impl HeldWalk {
    pub fn into(&self, step: HeldStep) -> HeldWalk {
        let mut next = self.clone();
        next.steps.push(step);
        next
    }

    /// `heldWalk(FILES_ONLY)`.
    pub fn files_only() -> HeldWalk {
        HeldWalk { accepts_file: true, ..HeldWalk::default() }
    }

    /// `heldWalk(handleKindsTaken(target))`: the kinds `target` holds.
    pub fn taken_by(target: Option<&Ty>) -> HeldWalk {
        let (record, file) = target.map(kinds_held_by).unwrap_or((false, false));
        HeldWalk { steps: Vec::new(), accepts_record: record, accepts_file: file, inspect: None }
    }

    /// An accepted object, handed to the walk's inspection if it has one (`acceptedHandle`).
    fn accepted(&self, handle: Ty) -> Option<HeldHandle> {
        self.inspect.as_ref().and_then(|inspect| inspect(HeldHandle { steps: self.steps.clone(), handle, may: false }))
    }
}

fn kinds_held_by(ty: &Ty) -> (bool, bool) {
    kinds_held_in(ty, &mut HashMap::new())
}

fn kinds_held_in(ty: &Ty, seen: &mut HashMap<NodeKey, (bool, bool)>) -> (bool, bool) {
    fn walk(ty: &Ty, seen: &mut HashMap<NodeKey, (bool, bool)>) -> (bool, bool) {
        let ty = strip_absent(ty);
        let key = ty.node_key();
        if let Some(found) = key.and_then(|k| seen.get(&k)) {
            return *found;
        }
        let found = match ty {
            Ty::Record(_) => (true, false),
            Ty::File => (false, true),
            Ty::List { .. } | Ty::Tuple { .. } | Ty::Dict { .. } | Ty::Union(_) | Ty::Branded { .. } => {
                ty.children().into_iter().map(|m| walk(m, seen)).fold((false, false), |a, b| (a.0 || b.0, a.1 || b.1))
            }
            _ => (false, false),
        };
        if let Some(key) = key {
            seen.insert(key, found);
        }
        found
    }
    walk(ty, seen)
}

/// `showsMoreHandles`: does `wider` hold a kind of engine object `ty` does not show?
pub fn shows_more_handles(wider: &Ty, ty: Option<&Ty>) -> bool {
    let (record, file) = kinds_held_by(wider);
    let (shown_record, shown_file) = ty.map(kinds_held_by).unwrap_or((false, false));
    (record && !shown_record) || (file && !shown_file)
}

/// `handleWithin`: the first record or file inside `ty` the walk does not accept.
pub fn handle_within(ty: Option<&Ty>, walk: &HeldWalk) -> Option<HeldHandle> {
    handle_within_in(ty, walk, &mut HeldNothing::default())
}

/// What one search knows of the parts it has met. A part that holds no
/// record or file is passed over by any search. What a search finds in a
/// part does not depend on where the part sits, unless an inspection reads
/// the steps to it, so the parts it found nothing in are remembered only by
/// a search without one.
#[derive(Default)]
struct HeldNothing {
    empty: std::collections::HashSet<NodeKey>,
    kinds: HashMap<NodeKey, (bool, bool)>,
}

impl HeldNothing {
    fn knows(&mut self, ty: &Ty, walk: &HeldWalk) -> bool {
        if walk.inspect.is_none() && ty.node_key().is_some_and(|k| self.empty.contains(&k)) {
            return true;
        }
        ty.node_key().is_some() && kinds_held_in(ty, &mut self.kinds) == (false, false)
    }

    fn after(&mut self, ty: &Ty, walk: &HeldWalk, found: Option<HeldHandle>) -> Option<HeldHandle> {
        if found.is_none()
            && walk.inspect.is_none()
            && let Some(key) = ty.node_key()
        {
            self.empty.insert(key);
        }
        found
    }
}

fn handle_within_in(ty: Option<&Ty>, walk: &HeldWalk, nothing: &mut HeldNothing) -> Option<HeldHandle> {
    let ty = strip_absent(ty?);
    if nothing.knows(ty, walk) {
        return None;
    }
    let found = handle_within_node(ty, walk, nothing);
    nothing.after(ty, walk, found)
}

fn handle_within_node(ty: &Ty, walk: &HeldWalk, nothing: &mut HeldNothing) -> Option<HeldHandle> {
    match ty {
        Ty::Record(position) if walk.accepts_record => walk.accepted(Ty::Record(position.clone())),
        Ty::Record(position) => Some(HeldHandle { steps: walk.steps.clone(), handle: Ty::Record(position.clone()), may: false }),
        Ty::File if walk.accepts_file => walk.accepted(Ty::File),
        Ty::File => Some(HeldHandle { steps: walk.steps.clone(), handle: Ty::File, may: false }),
        list @ (Ty::List { .. } | Ty::Tuple { .. }) => among_members_node(list, walk, HeldStep::Slot, nothing),
        Ty::Dict { of, shape } => {
            for (key, value) in shape.iter().flat_map(|s| s.iter()) {
                if let Some(held) = handle_within_in(value.as_ref(), &walk.into(HeldStep::Key(key.clone())), nothing) {
                    return Some(held);
                }
            }
            handle_within_in(Some(of), &walk.into(HeldStep::Member), nothing)
        }
        Ty::Union(members) => members.iter().find_map(|m| handle_within_in(Some(m), walk, nothing)).map(|held| HeldHandle { may: true, ..held }),
        Ty::Branded { of, .. } => handle_within_in(Some(of), walk, nothing),
        _ => None,
    }
}

/// `handleAmongMembers`: a handle among a collection's members, each one
/// `step_for(slot)` further into the walk (a spread splices members, so it
/// asks with every slot unnumbered: `|_| HeldStep::Member`).
pub fn handle_among_members(ty: Option<&Ty>, walk: &HeldWalk, step_for: fn(usize) -> HeldStep) -> Option<HeldHandle> {
    among_members_node(strip_absent(ty?), walk, step_for, &mut HeldNothing::default())
}

fn among_members_node(ty: &Ty, walk: &HeldWalk, step_for: fn(usize) -> HeldStep, nothing: &mut HeldNothing) -> Option<HeldHandle> {
    match ty {
        Ty::List { of, .. } => handle_within_in(Some(of), &walk.into(HeldStep::Member), nothing),
        Ty::Tuple { of, rest } => {
            for (index, slot) in of.iter().enumerate() {
                if let Some(held) = handle_within_in(slot.as_ref(), &walk.into(step_for(index)), nothing) {
                    return Some(held);
                }
            }
            handle_within_in(rest.as_ref().and_then(|r| r.of.as_deref()), &walk.into(HeldStep::Member), nothing)
        }
        Ty::Union(members) => members
            .iter()
            .find_map(|m| among_members_node(strip_absent(m), walk, step_for, nothing))
            .map(|held| HeldHandle { may: true, ..held }),
        _ => None,
    }
}

/// `handleRefusedBy`: a handle in `value` that `target` does not take.
pub fn handle_refused_by(value: Option<&Ty>, target: Option<&Ty>) -> Option<HeldHandle> {
    handle_within(value, &HeldWalk::taken_by(target))
}

/// `handleSpreadOf`: a handle a `...` spread of `ty` would copy.
pub fn handle_spread_of(ty: Option<&Ty>, walk: &HeldWalk) -> Option<HeldHandle> {
    match strip_absent(ty?) {
        Ty::Record(position) => {
            let fields = record_field_types(position.as_deref()?)?;
            fields.iter().find_map(|(field, field_ty)| handle_within(field_ty.as_ref(), &walk.into(HeldStep::Key(field.clone()))))
        }
        Ty::Union(members) => members.iter().find_map(|m| handle_spread_of(Some(m), walk)).map(|held| HeldHandle { may: true, ..held }),
        Ty::File => None,
        _ => handle_within(ty, walk),
    }
}

/// `spellHeldSteps`.
pub fn spell_held_steps(steps: &[HeldStep]) -> String {
    steps
        .iter()
        .map(|step| match step {
            HeldStep::Key(key) => format!(".{}", crate::families::names::spell_name(key)),
            HeldStep::Slot(index) => format!("[{index}]"),
            HeldStep::Member => "[…]".to_string(),
        })
        .collect()
}

// ── Records inside values ──

/// `recordIn`: the record a value is or holds, through lists and tuples;
/// the inner `None` is a record nobody can name.
pub fn record_in(ty: Option<&Ty>) -> Option<Option<Position>> {
    match strip_absent(ty?) {
        Ty::Tuple { of, rest } => record_in(widen_tuple(of, rest.as_ref(), Widening::Shared).as_ref()),
        Ty::List { of, .. } => record_in(Some(of)),
        Ty::Record(position) => Some(position.as_deref().cloned()),
        _ => None,
    }
}

/// `recordHeadPosition`: the position a walk off this value starts from.
pub fn record_head_position(ty: Option<&Ty>) -> Option<Position> {
    record_in(ty).flatten()
}

/// What a walk may start from is a graph record (or a list of them). False
/// when nothing is known of the value, so an untyped name is never refused.
pub fn cannot_start_a_walk(ty: &Ty) -> bool {
    match strip_absent(ty) {
        Ty::Record(_) | Ty::Never => false,
        Ty::Union(members) => members.iter().all(cannot_start_a_walk),
        Ty::List { of, .. } => cannot_start_a_walk(of),
        Ty::Tuple { of, rest } => {
            of.iter().all(|slot| slot.as_ref().is_some_and(cannot_start_a_walk)) && rest.as_ref().is_none_or(|rest| rest.of.as_deref().is_some_and(cannot_start_a_walk))
        }
        _ => true,
    }
}

/// The held record a value is, or a list of: what a refused walk can point
/// back to the live record of.
pub fn held_record_in(ty: &Ty) -> Option<&Rc<HeldRecord>> {
    match strip_absent(ty) {
        Ty::HeldRecord(held) => Some(held),
        Ty::List { of, .. } => held_record_in(of),
        Ty::Tuple { of, .. } => of.iter().flatten().find_map(held_record_in),
        _ => None,
    }
}

/// `holdsRecords`.
pub fn holds_records(ty: Option<&Ty>) -> bool {
    record_in(ty).is_some()
}

/// `valuesBesideRecord`: the value members of a union that also holds a record.
pub fn values_beside_record(ty: Option<&Ty>) -> Vec<Ty> {
    let Some(ty) = ty else { return Vec::new() };
    let mut members = Vec::new();
    fn add(member: &Ty, members: &mut Vec<Ty>) {
        match strip_absent(member) {
            Ty::Union(of) => of.iter().for_each(|m| add(m, members)),
            stripped => members.push(stripped.clone()),
        }
    }
    add(ty, &mut members);
    let present: Vec<Ty> = members.into_iter().filter(|m| !matches!(m, Ty::Absent)).collect();
    if present.iter().any(|m| matches!(m, Ty::Record(_))) { present.into_iter().filter(|m| !matches!(m, Ty::Record(_))).collect() } else { Vec::new() }
}

/// `mixesRecordWithValue`: the mixed record/value case of a `COALESCE` or an `IF`.
pub fn mixes_record_with_value(ty: Option<&Ty>) -> bool {
    !values_beside_record(ty).is_empty()
}

/// `recordValueOf`: a position held as a value.
pub fn record_value_of(position: Option<&Position>) -> Option<Ty> {
    position.map(|position| Ty::record(Some(position.clone())))
}

/// A record as a value, and a record that may be absent as one that may:
/// the inverse of `held_record`.
pub fn value_of_record(position: &Position) -> Ty {
    match position {
        Position::MaybeEmpty(of) => maybe_absent(Ty::record(Some((**of).clone()))),
        position => Ty::record(Some(position.clone())),
    }
}

/// The record a value holds, on the record plane, and whether it may be
/// absent (a maybe-empty position): the one reading every destination that
/// takes a record (a typed variable, a return, an argument) holds a value's
/// type to. `None` where the value is no record anyone can name.
pub fn held_record(ty: &Ty) -> Option<Position> {
    match ty {
        Ty::Record(Some(position)) => Some((**position).clone()),
        Ty::MaybeAbsent(of) => match &**of {
            Ty::Record(Some(position)) => Some(Position::MaybeEmpty(Box::new((**position).clone()))),
            _ => None,
        },
        _ => None,
    }
}

// ── Equality and fit ──

fn slots_agree(left: &[Option<&Ty>], right: &[Option<&Ty>], known: &mut HashMap<(NodeKey, NodeKey), bool>) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(l, r)| match (l, r) {
            (Some(l), Some(r)) => equals_in(l, r, known),
            (None, None) => true,
            _ => false,
        })
}

/// `fieldTypeEquals`: absence aside at the top, structurally. A list's
/// members are compared with their absence.
pub fn field_type_equals(a: &Ty, b: &Ty) -> bool {
    equals_in(a, b, &mut HashMap::new())
}

/// Each pair of distinct nodes is compared once: a shared node is equal to
/// itself without a look inside, and a pair met again answers as it did.
fn equals_in(a: &Ty, b: &Ty, known: &mut HashMap<(NodeKey, NodeKey), bool>) -> bool {
    let (left, right) = (strip_absent(a), strip_absent(b));
    let pair = left.node_key().zip(right.node_key());
    if let Some((l, r)) = pair {
        if l == r {
            return true;
        }
        if let Some(answer) = known.get(&(l, r)) {
            return *answer;
        }
    }
    let answer = equals_node(left, right, known);
    if let Some(pair) = pair {
        known.insert(pair, answer);
    }
    answer
}

fn equals_node(left: &Ty, right: &Ty, known: &mut HashMap<(NodeKey, NodeKey), bool>) -> bool {
    match (left, right) {
        (Ty::Text, Ty::Text)
        | (Ty::Number, Ty::Number)
        | (Ty::Boolean, Ty::Boolean)
        | (Ty::Date, Ty::Date)
        | (Ty::Datetime, Ty::Datetime)
        | (Ty::File, Ty::File)
        | (Ty::Json, Ty::Json)
        | (Ty::Absent, Ty::Absent) => true,
        (Ty::Owned(l), Ty::Owned(r)) => l == r,
        (Ty::Branded { of: l, brands: lb }, Ty::Branded { of: r, brands: rb }) => lb == rb && equals_in(l, r, known),
        // Absence is set aside at the top only: `(number | null)[]` is not
        // `number[]`, as in TypeScript.
        (Ty::List { of: l, .. }, Ty::List { of: r, .. }) => may_be_absent(l) == may_be_absent(r) && equals_in(l, r, known),
        (Ty::Tuple { of: l, rest: lr }, Ty::Tuple { of: r, rest: rr }) => {
            fn slots(of: &[Option<Ty>]) -> Vec<Option<&Ty>> {
                of.iter().map(Option::as_ref).collect()
            }
            if !slots_agree(&slots(l), &slots(r), known) {
                return false;
            }
            match (lr, rr) {
                (None, None) => true,
                (Some(lr), Some(rr)) => lr.at == rr.at && slots_agree(&[lr.of.as_deref()], &[rr.of.as_deref()], known),
                _ => false,
            }
        }
        (Ty::Dict { of: lo, shape: ls }, Ty::Dict { of: ro, shape: rs }) => {
            if !equals_in(lo, ro, known) {
                return false;
            }
            match (ls, rs) {
                (None, None) => true,
                (Some(ls), Some(rs)) => {
                    ls.len() == rs.len()
                        && ls.iter().all(|(key, slot)| match rs.get(key) {
                            None => false,
                            Some(other) => match (slot, other) {
                                (Some(s), Some(o)) => equals_in(s, o, known),
                                (None, None) => true,
                                _ => false,
                            },
                        })
                }
                _ => false,
            }
        }
        (Ty::Record(l), Ty::Record(r)) => match (l, r) {
            (None, None) => true,
            (Some(l), Some(r)) => same_starting_point(l, r),
            _ => false,
        },
        (Ty::HeldRecord(l), Ty::HeldRecord(r)) => same_starting_point(&l.position, &r.position),
        (Ty::Enum { options: l, .. }, Ty::Enum { options: r, .. }) => l == r,
        (Ty::MaybeAbsent(l), Ty::MaybeAbsent(r)) => equals_in(l, r, known),
        (Ty::Union(l), Ty::Union(r)) => l.len() == r.len() && l.iter().all(|m| r.iter().any(|o| equals_in(m, o, known))),
        _ => false,
    }
}

/// Whether a value of type `ty` is, or may be, a list: a list, a tuple, or a
/// union with either among its arms. A JSON value is not one, nor is a value
/// the checker could not type. Each place that takes one value refuses such a
/// value by this, whatever wrote it: a text part (MOV_TEXT_PART_LIST), a
/// field that holds one value (MOV_WRITE_FIELD_TYPE), a comparison with one
/// value (MOV_COMPARE_TYPE_MISMATCH); families::list_for_one says the remedy.
pub fn may_be_list(ty: &Ty) -> bool {
    // A brand narrows what it wraps, a union of lists included.
    union_members(&unbranded(ty)).iter().any(|arm| matches!(strip_absent(arm), Ty::List { .. } | Ty::Tuple { .. }))
}

/// A list that can never be absent: every member of the type is a list (or a
/// tuple), none absent, none unknown. A list field of a record that may be
/// absent (`text[] | null`), a JSON value and a value of no known type are
/// not. Since 0.17 an empty list is not absent, so a fallback or a null test
/// on such a value is never taken, and as a condition it is always true.
pub fn is_list_never_absent(ty: &Ty) -> bool {
    let ty = unbranded(ty);
    if matches!(ty, Ty::MaybeAbsent(_) | Ty::Absent) {
        return false;
    }
    let members = union_members(&ty);
    !members.is_empty() && members.iter().all(|arm| matches!(arm, Ty::List { .. } | Ty::Tuple { .. }))
}

/// A value that can never be absent and that may be a list: every member of
/// its type is known, none absent and none JSON, and one of them is a list
/// (`flag ? m-[:Lair]->.Title : "-"`). A null test or a fallback on it says
/// nothing of the list it may be, which since 0.17 is never absent.
pub fn may_be_list_never_absent(ty: &Ty) -> bool {
    let ty = unbranded(ty);
    if matches!(ty, Ty::MaybeAbsent(_) | Ty::Absent) {
        return false;
    }
    let members = union_members(&ty);
    members.iter().all(|arm| !matches!(arm, Ty::MaybeAbsent(_) | Ty::Absent | Ty::Json)) && members.iter().any(|arm| matches!(arm, Ty::List { .. } | Ty::Tuple { .. }))
}

/// Whether a field of type `target` takes a list: one declared to hold a
/// list (or that may), or one that holds any data.
pub fn takes_a_list(target: &Ty) -> bool {
    may_be_list(target) || matches!(strip_absent(&unbranded(target)), Ty::Json)
}

/// `fieldTypeCompatible`: whether a value may be written into a field of `target`.
pub fn field_type_compatible(value: &Ty, target: &Ty) -> bool {
    if handle_refused_by(Some(value), Some(target)).is_some() {
        return false;
    }
    // What a value's base kinds are reads through a list, so the list is
    // asked first: a field that holds one value takes no list.
    if may_be_list(value) && !takes_a_list(target) {
        return false;
    }
    field_kinds_compatible(value, target)
}

/// Whether a value fits a field by its base kinds alone, a list read through
/// to its members: what an append (`+:`) is judged by.
pub fn field_kinds_compatible(value: &Ty, target: &Ty) -> bool {
    if handle_refused_by(Some(value), Some(target)).is_some() {
        return false;
    }
    let Some(written) = widen_tuples_by(Some(value.clone()), Widening::Shared) else { return true };
    let targets = base_kinds(target);
    base_kinds(&written).iter().all(|v| targets.iter().any(|t| base_kind_writable(*v, *t)))
        && plain_text_misfit(&written, target).is_none()
        && option_misfit(&written, target).is_none()
}

/// Why a value does not fit where an option with fixed choices is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionMisfit {
    /// Plain text, or an option that may hold more choices than it lists:
    /// TypeScript's `"Web" | string` is `string`.
    PlainText,
    /// A kind no choice is: a number, a boolean, a date, a date and time.
    Kind,
    /// Choices of another option the target's options lack: `"Seed" |
    /// "Exit"` does not fit `"Seed" | "Series A"`, as in TypeScript.
    Choices(Vec<String>),
}

/// The one fit of a value where an option with fixed choices is taken: a
/// field, a typed variable, a typed parameter, a declared return. Where every
/// member of `target` that takes text is such an option, `value` fits when
/// every value it can hold is among their choices, in any order (a narrower
/// option fits). `None` where it fits, or `target` takes text another way.
/// A value the checker types as JSON is left to the place's own fit.
pub fn option_misfit(value: &Ty, target: &Ty) -> Option<OptionMisfit> {
    let takers = union_members(&unbranded(&unwrap_list(target)));
    let mut choices: Vec<&String> = Vec::new();
    for taker in takers.iter().filter(|t| base_kind_writable(BaseKind::Text, member_base_kind(t))) {
        match taker {
            Ty::Enum { open: None, options } if !options.is_empty() => choices.extend(options),
            _ => return None,
        }
    }
    if choices.is_empty() {
        return None;
    }
    let members = union_members(&unwrap_list(value));
    let other_kinds: Vec<BaseKind> = takers.iter().map(member_base_kind).filter(|kind| *kind != BaseKind::Text).collect();
    let mut lacked: Vec<String> = Vec::new();
    let mut kind = false;
    for member in &members {
        match unbranded(member) {
            Ty::Enum { open: None, options } => lacked.extend(options.iter().filter(|o| !choices.contains(o)).cloned()),
            Ty::Enum { open: Some(_), .. } | Ty::Text | Ty::Owned(_) => return Some(OptionMisfit::PlainText),
            Ty::Json | Ty::Absent | Ty::Never => {}
            other => kind |= !other_kinds.contains(&member_base_kind(&other)),
        }
    }
    if kind {
        return Some(OptionMisfit::Kind);
    }
    (!lacked.is_empty()).then_some(OptionMisfit::Choices(lacked))
}

/// What plain text is not, where a field takes only that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlainTextMisfit {
    /// An option with fixed choices: `"Seed" | "Series A"` takes no `text`,
    /// as TypeScript's union of literals takes no `string`.
    Option,
    Date,
}

/// Where a member of `value` is plain text and no member of `target` takes
/// plain text: what the target is instead. An option the module may hold more
/// choices for (`open`) takes text, and so does one with no choices, whose
/// every write is refused for its empty domain (MOV_ENUM_EMPTY_DOMAIN).
pub fn plain_text_misfit(value: &Ty, target: &Ty) -> Option<PlainTextMisfit> {
    if !union_members(&unwrap_list(value)).iter().any(|member| matches!(unbranded(member), Ty::Text)) {
        return None;
    }
    let mut misfit = None;
    for taker in union_members(&unbranded(&unwrap_list(target))).iter().filter(|t| base_kind_writable(BaseKind::Text, member_base_kind(t))) {
        misfit = Some(match taker {
            Ty::Enum { open: None, options } if !options.is_empty() => PlainTextMisfit::Option,
            Ty::Date => misfit.unwrap_or(PlainTextMisfit::Date),
            _ => return None,
        });
    }
    misfit
}

fn base_kind_writable(v: BaseKind, t: BaseKind) -> bool {
    use BaseKind as K;
    if v == K::Absent {
        return true;
    }
    if v == K::Record || t == K::Record {
        return false;
    }
    if t == K::Json {
        return v != K::File;
    }
    if v == K::Json {
        return false;
    }
    // A text field takes text only: a number is written as text by the
    // program (`Number.toText`), never by the engine or the module.
    v == t || (v == K::Text && t == K::Date)
}

fn closure_of_record(ty: &Ty) -> Option<&ClosureType> {
    match ty {
        Ty::Record(Some(position)) => match &**position {
            Position::Closure(closure) => Some(closure),
            _ => None,
        },
        _ => None,
    }
}

/// `mayBeClosure`.
pub fn may_be_closure(ty: Option<&Ty>) -> bool {
    match ty.map(strip_absent) {
        Some(Ty::Union(members)) => members.iter().any(|m| may_be_closure(Some(m))),
        Some(t) => closure_of_record(t).is_some(),
        None => false,
    }
}

/// `closureNotDataMessage`.
pub fn closure_not_data_message(where_: &str) -> String {
    format!(
        "{where_} a closure, and a closure is not data — keep it in a variable ('g = …', called as 'g()') or pass it as an argument ('all(f, g)', 'MAP(xs, (x) => …)')"
    )
}

/// `fieldAssignable`: TypeScript's `source extends target`, absence aside,
/// but for `null`, which fits only a type that may be absent.
pub fn field_assignable(source: &Ty, target: &Ty) -> bool {
    // `[null]`'s member is `null | null` (`maybe_absent`), which is `null`.
    if matches!(strip_absent(source), Ty::Absent) && may_be_absent(target) {
        return true;
    }
    let source = strip_absent(source);
    let target = strip_absent(target);
    // A value that never arrives fits wherever it is written (TypeScript's `never`).
    if matches!(source, Ty::Never) || field_type_equals(source, target) {
        return true;
    }
    // A list fits one whose members may be absent, or are records, where its
    // members fit them: TypeScript's `number[]` and `null[]` into
    // `(number | null)[]`, `Monster[]` into `(Monster | Note)[]`.
    if let (Ty::List { of, .. }, Ty::List { of: target_of, .. }) = (source, target)
        && (may_be_absent(target_of) || holds_record_arguments(target_of))
    {
        return field_assignable(of, target_of);
    }
    // A list of records of values, or of lists of them, fits member by
    // member, as one record does (`{ sku: text }[]` into
    // `{ sku: text, note?: text }[]`); a member that may be absent fits only
    // where the declared member may be.
    if let (Ty::List { of, .. }, Ty::List { of: target_of, .. }) = (source, target)
        && records_of_values_within(target_of)
        && !may_be_absent(of)
    {
        return field_assignable(of, target_of);
    }
    // `[]` is a list of nothing (TypeScript's `never[]`): any list takes it.
    if matches!(source, Ty::List { of, .. } if matches!(strip_absent(of), Ty::Never)) && matches!(target, Ty::List { .. }) {
        return true;
    }
    if let (Some(s), Some(t)) = (closure_of_record(source), closure_of_record(target)) {
        return closure_assignable(s, t);
    }
    if let Ty::List { of: target_of, .. } = target
        && closure_of_record(strip_absent(target_of)).is_some()
    {
        let source_list = match source {
            Ty::Tuple { of, rest } => widen_tuple(of, rest.as_ref(), Widening::Shared),
            other => Some(other.clone()),
        };
        if let Some(Ty::List { of, .. }) = source_list {
            return field_assignable(&of, target_of);
        }
    }
    if handle_refused_by(Some(source), Some(target)).is_some() {
        return false;
    }
    if let Ty::Union(members) = source {
        return members.iter().all(|m| field_assignable(m, target));
    }
    if let Ty::Union(members) = target {
        return members.iter().any(|m| field_assignable(source, m));
    }
    if let (Ty::HeldRecord(given), Ty::HeldRecord(asked)) = (source, target) {
        return held_record_fits(given, asked);
    }
    // A record a field holds takes a value of its members' object type.
    if let Ty::HeldRecord(_) = target {
        let object = super::position::held_as_object(target);
        return !matches!(object, Ty::HeldRecord(_)) && field_assignable(source, &object);
    }
    // TypeScript's `A & Brand<"a"> extends B & Brand<"b">`: the bases fit
    // and the source carries every brand asked for. A value with no brand
    // never fits a branded target, and a branded one fits where its base does.
    match (source, target) {
        (Ty::Branded { of: source, brands: has }, Ty::Branded { of: target, brands: asked }) => return asked.is_subset(has) && field_assignable(source, target),
        (_, Ty::Branded { .. }) => return false,
        (Ty::Branded { of, .. }, _) => return field_assignable(of, target),
        _ => {}
    }
    // A list written in place, of records of values, fits a declared list of
    // them member by member, as a list of them does: records of two shapes
    // are not first joined into one whose keys are data.
    if let (Ty::Tuple { of, rest }, Ty::List { of: target_of, .. }) = (source, target)
        && records_of_values_within(strip_absent(target_of))
        && let Some(members) = tuple_members(of, rest.as_ref()).into_iter().collect::<Option<Vec<Ty>>>()
    {
        return members.iter().all(|member| field_assignable(member, target_of));
    }
    // A tuple fits as the list an argument and a return see it as: members
    // that share no type are a list of their union, never a fit for anything.
    if let (Ty::Tuple { of, rest }, false) = (source, is_tuple(target)) {
        return widen_tuple(of, rest.as_ref(), Widening::Union).is_none_or(|list| field_assignable(&list, target));
    }
    if let (Ty::Dict { of: source_of, shape: given }, Ty::Dict { of: target_of, shape: asked }) = (source, target) {
        return record_of_values_fits((source_of, given.as_deref()), (target_of, asked.as_deref()));
    }
    if matches!(target, Ty::Json) {
        return is_data_shaped(source);
    }
    if matches!(source, Ty::Json) {
        return false;
    }
    // TypeScript's `Monster` into `Monster | Note`, and a system's record
    // into a declared node it carries the fields of: a record held as a value
    // fits a record as a record argument does.
    if let (Ty::Record(Some(record)), Ty::Record(Some(asked))) = (source, target)
        && takes_a_record_argument(asked)
    {
        return matches!(crate::families::arg_fit::record_arg_fit(record, asked), Some(Ok(())));
    }
    if base_kind(source) == Some(BaseKind::Record) || base_kind(target) == Some(BaseKind::Record) {
        return false;
    }
    if matches!(target, Ty::Text) && (matches!(source, Ty::Text | Ty::Owned(_)) || is_enum(Some(source))) {
        return true;
    }
    // Text may be one of the owner's values: a literal is checked where it
    // is written (MOV_OWNED_VALUE_INVALID), anything else by the owner.
    if let Ty::Owned(owned) = target {
        return match source {
            Ty::Owned(other) => owned == other,
            _ => matches!(source, Ty::Text),
        };
    }
    // A closed choice fits another when every value it can be is one the
    // other takes, in any order (`"EUR" | "USD"` into `"USD" | "EUR"`, and
    // `"EUR"` into either), as TypeScript relates two unions of literals and
    // as `option_misfit` holds a value to a place's choices.
    if let (Ty::Enum { options: given, open: None }, Ty::Enum { options: asked, .. }) = (source, target) {
        return given.iter().all(|option| asked.contains(option));
    }
    if is_enum(Some(target)) {
        return false;
    }
    let category = comparison_category(source);
    category.meets(comparison_category(target)) && category != ComparisonCategory::Structural
}

thread_local! {
    /// The pairs of held records `held_record_fits` is comparing now.
    static HELD_PAIRS_OPEN: std::cell::RefCell<Vec<(HeldKey, HeldKey)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A held record's type within one comparison: its instance's place in
/// memory and the position's name.
type HeldKey = (usize, String);

fn held_key(held: &HeldRecord) -> Option<HeldKey> {
    let instance = super::position::instance_of_position(&held.position)?;
    Some((Rc::as_ptr(instance) as usize, super::position::position_name(&held.position)?.to_string()))
}

/// A record a field holds fits one asked for by its members, as TypeScript
/// relates two object types, wherever each type was written: which system
/// holds it is no part of the fit, so a record read in one place fits a
/// field whose type was written in another. The same record is a fit
/// without a look inside. A pair met again inside its own comparison is
/// taken to fit, as TypeScript assumes of a recursive pair, so two types
/// that each hold themselves are opened once.
fn held_record_fits(given: &Rc<HeldRecord>, asked: &Rc<HeldRecord>) -> bool {
    if same_starting_point(&given.position, &asked.position) {
        return true;
    }
    let pair = held_key(given).zip(held_key(asked));
    if let Some(pair) = &pair
        && HELD_PAIRS_OPEN.with(|open| open.borrow().contains(pair))
    {
        return true;
    }
    let (source, target) = (super::position::held_as_object(&Ty::HeldRecord(given.clone())), super::position::held_as_object(&Ty::HeldRecord(asked.clone())));
    if matches!(source, Ty::HeldRecord(_)) || matches!(target, Ty::HeldRecord(_)) {
        return false;
    }
    let _open = OpenPair::open(pair);
    field_assignable(&source, &target)
}

/// A pair of held records `held_record_fits` is comparing, open until it is
/// dropped, so a comparison that unwinds closes its pair as one that
/// returns does: a pair left open would later be taken to fit.
struct OpenPair(Option<(HeldKey, HeldKey)>);

impl OpenPair {
    fn open(pair: Option<(HeldKey, HeldKey)>) -> OpenPair {
        if let Some(pair) = pair.clone() {
            HELD_PAIRS_OPEN.with(|open| open.borrow_mut().push(pair));
        }
        OpenPair(pair)
    }
}

impl Drop for OpenPair {
    fn drop(&mut self) {
        let Some(pair) = self.0.take() else { return };
        HELD_PAIRS_OPEN.with(|open| {
            let mut open = open.borrow_mut();
            if let Some(at) = open.iter().rposition(|p| *p == pair) {
                open.remove(at);
            }
        });
    }
}

#[cfg(test)]
mod open_pair_tests {
    use super::{HELD_PAIRS_OPEN, OpenPair};

    /// A comparison that panics with its pair open leaves no pair open.
    #[test]
    fn a_comparison_that_unwinds_closes_its_pair() {
        let pair = ((1usize, "money".to_string()), (2usize, "money".to_string()));
        let unwound = std::panic::catch_unwind(|| {
            let _open = OpenPair::open(Some(pair.clone()));
            assert!(HELD_PAIRS_OPEN.with(|open| open.borrow().contains(&pair)));
            panic!("inside the comparison");
        });
        assert!(unwound.is_err());
        assert!(HELD_PAIRS_OPEN.with(|open| open.borrow().is_empty()));
    }
}

/// TypeScript's structural fit of an object type, for a record of values
/// (its `of` is what its keys hold together, and is read only where its
/// keys are data). A declared record takes one whose every key it names
/// fits, where a key it may go without may be left out; a key it does not
/// name is the written literal's to refuse (`fit_keys`), as TypeScript's
/// excess property check is. An open record, whose keys are data, takes one
/// whose every value fits what it holds.
fn record_of_values_fits((source_of, given): (&Ty, Option<&JsMap<Option<Ty>>>), (target_of, asked): (&Ty, Option<&JsMap<Option<Ty>>>)) -> bool {
    match (given, asked) {
        (Some(given), Some(asked)) if shares_no_optional_key(given, asked) => false,
        (Some(given), Some(asked)) => asked.0.iter().all(|(key, asked)| match (asked, given.0.get(key)) {
            (Some(asked), Some(Some(given))) => (!may_be_absent(given) || may_be_absent(asked)) && field_assignable(given, asked),
            (Some(asked), None) => may_be_absent(asked),
            // A key whose type is not known is not judged, as `fit_keys` does not.
            (None, _) | (Some(_), Some(None)) => true,
        }),
        (Some(given), None) => given.0.values().flatten().all(|given| field_assignable(given, target_of)),
        (None, None) => field_assignable(source_of, target_of),
        // Keys that are data say nothing of the keys a declared record names.
        (None, Some(_)) => false,
    }
}

/// TypeScript's weak type check: a declared record whose every key is
/// optional takes no record that has keys and shares none of them
/// (`{ b: 1 }` for `{ a?: number }`). An empty record still fits it.
pub fn shares_no_optional_key(given: &JsMap<Option<Ty>>, asked: &JsMap<Option<Ty>>) -> bool {
    !asked.0.is_empty()
        && !given.0.is_empty()
        && asked.0.values().all(|asked| asked.as_ref().is_some_and(may_be_absent))
        && !given.0.keys().any(|key| asked.0.contains_key(key))
}

/// A record of values, or a list of them at any depth. A record a field
/// holds is one, of the members its type declares.
fn records_of_values_within(ty: &Ty) -> bool {
    match ty {
        Ty::Dict { .. } | Ty::HeldRecord(_) => true,
        Ty::List { of, .. } => records_of_values_within(strip_absent(of)),
        _ => false,
    }
}

/// Records, or lists of them at any depth, each held as a record argument is.
fn holds_record_arguments(ty: &Ty) -> bool {
    match strip_absent(ty) {
        Ty::List { of, .. } => holds_record_arguments(of),
        Ty::Record(Some(asked)) => takes_a_record_argument(asked),
        _ => false,
    }
}

/// A record type a record argument is held to (`record_arg_fit`).
fn takes_a_record_argument(asked: &Position) -> bool {
    match asked {
        Position::Position(_) | Position::Union(_) | Position::OneOf(_) => true,
        Position::Meta { .. } | Position::Handle(_) | Position::Extract { .. } | Position::Closure(_) | Position::MaybeEmpty(_) | Position::Local(_) => false,
    }
}

/// `fieldAssignable` as it was before 0.17.1 began telling a list whose
/// members may be absent from one whose members never are: a write's field
/// keeps it, parked by the owner until he rules on that destination. A
/// plugin's argument does not (ruled 23 December): it is held as a
/// function's argument is.
pub fn field_assignable_parked(source: &Ty, target: &Ty) -> bool {
    fn members_present(ty: &Ty) -> Ty {
        match strip_absent(ty) {
            Ty::Tuple { of, rest } => widen_tuple(of, rest.as_ref(), Widening::Shared).map_or_else(|| ty.clone(), |list| members_present(&list)),
            Ty::List { of, unordered } if !matches!(**of, Ty::Absent) => Ty::List { of: Rc::new(members_present(strip_absent(of))), unordered: *unordered },
            _ => ty.clone(),
        }
    }
    field_assignable(source, target) || field_assignable(&members_present(source), target)
}

/// The member `target`'s list asks for, where `source` is a list that fits it
/// but for members that may be absent: `[1, null]` for `<number[]>`.
pub fn absent_member_misfit<'a>(source: &Ty, target: &'a Ty) -> Option<&'a Ty> {
    let Ty::List { of: wanted, .. } = strip_absent(target) else { return None };
    let source = match strip_absent(source) {
        Ty::Tuple { of, rest } => widen_tuple(of, rest.as_ref(), Widening::Shared)?,
        other => other.clone(),
    };
    let Ty::List { of, .. } = &source else { return None };
    (may_be_absent(of) && !may_be_absent(wanted) && field_assignable(strip_absent(of), wanted)).then_some(&**wanted)
}

/// `planeFits`: a value on either plane against what a slot accepts.
pub fn plane_fits(source: &PlaneType, target: &PlaneType) -> bool {
    if let Some(target_field) = &target.field {
        if let Some(source_field) = &source.field {
            return field_assignable(source_field, target_field);
        }
        return source.pos.as_deref().is_none_or(|p| record_value_of(Some(p)).is_some_and(|r| field_assignable(&r, target_field)));
    }
    if let Some(target_pos) = &target.pos {
        if let Some(source_pos) = &source.pos {
            return positions_match(source_pos, target_pos) != Some(false);
        }
        return source.field.as_ref().is_none_or(|f| is_record(Some(f)));
    }
    true
}

/// Whether a parameter typed `plane` may be handed nothing: `plane_fits`
/// leaves absence to the fit that reports it, and a call of an optional
/// parameter hands it absent.
fn plane_takes_absent(plane: &PlaneType) -> bool {
    match (&plane.field, plane.pos.as_deref()) {
        (Some(field), _) => may_be_absent(field),
        (None, Some(pos)) => matches!(pos, Position::MaybeEmpty(_)),
        (None, None) => true,
    }
}

/// `closureAssignable`: parameters contravariant, the return covariant. As
/// TypeScript, the source may take fewer parameters, and more only where a
/// call may leave them out; a target's optional parameter is handed absent
/// too, so the source's in its place must take that.
pub fn closure_assignable(source: &ClosureType, target: &ClosureType) -> bool {
    if source.required() > target.params.len() {
        return false;
    }
    if !source.params.iter().zip(&target.params).all(|(param, target_param)| plane_fits(&target_param.plane, &param.plane) && (!target_param.optional || plane_takes_absent(&param.plane))) {
        return false;
    }
    if !target.returns.returns {
        return true;
    }
    if !source.returns.returns {
        return false;
    }
    let returned = match &source.returns.may_hold {
        Some(held) => PlaneType { field: Some(held.clone()), pos: None },
        None => source.returns.plane.clone(),
    };
    plane_fits(&returned, &target.returns.plane)
}

// ── Spelling ──

/// `ty` as a program writes it, in the parser's forms (`WrittenType`), which
/// hold every format this has: what only typing holds is said by those forms too.
pub fn written_type(ty: &Ty) -> WrittenType {
    match ty {
        Ty::Text => WrittenType::name("text"),
        Ty::Number => WrittenType::name("number"),
        Ty::Boolean => WrittenType::name("boolean"),
        Ty::Date => WrittenType::name("date"),
        Ty::Datetime => WrittenType::name("datetime"),
        Ty::File => WrittenType::name("file"),
        Ty::Json => WrittenType::name("json"),
        Ty::Absent => WrittenType::Null,
        Ty::Never => WrittenType::name("never"),
        Ty::List { of, .. } => WrittenType::List(Box::new(written_type(of))),
        Ty::Tuple { of, rest } => WrittenType::Tuple {
            slots: of.iter().map(|slot| slot.as_ref().map_or(WrittenType::Unknown, written_type)).collect(),
            rest: rest.as_ref().map(|rest| WrittenRest { at: rest.at, of: Box::new(rest.of.as_deref().map_or(WrittenType::Unknown, written_type)) }),
        },
        Ty::Dict { shape: Some(shape), .. } => WrittenType::keys(shape.iter().map(|(key, slot)| (key.clone(), slot.as_ref().map_or(WrittenType::Unknown, written_type)))),
        Ty::Dict { of, shape: None } => WrittenType::Dict(Box::new(written_type(of))),
        Ty::Enum { options, open } => WrittenType::Enum { options: options.clone(), open: open.is_some() },
        Ty::Owned(owned) => WrittenType::name(&owned.name),
        Ty::MaybeAbsent(of) => WrittenType::or_null(written_type(of)),
        Ty::Branded { of, brands } => WrittenType::branded(written_type(of), brands.iter().cloned()),
        Ty::Union(members) => WrittenType::union(members.iter().map(written_type)),
        Ty::Record(None) => WrittenType::name("record"),
        Ty::Record(Some(position)) => written_position(position),
        Ty::HeldRecord(held) => written_position(&held.position),
    }
}

/// `ty` spelled whole.
pub fn spell_type(ty: &Ty) -> String {
    written_type(ty).spell()
}

/// A record as a value's type: its type's name, one of several as a union of them.
pub fn written_position(position: &Position) -> WrittenType {
    match position {
        Position::Position(record) => WrittenType::name(display_name_of(&record.instance, &record.position)),
        Position::Union(union) => match union.instance.schema.union_display_names.as_ref().and_then(|names| names.get(&union.union)) {
            Some(shown) => WrittenType::Words(shown.clone()),
            // A union its module names keeps that name; one a narrowing made has none.
            None if union.instance.schema.unions.as_ref().is_some_and(|unions| unions.contains_key(&union.union)) => WrittenType::name(&union.union),
            None => WrittenType::union(union.variants.iter().map(|variant| WrittenType::name(display_name_of(&union.instance, variant)))),
        },
        Position::Handle(handle) => WrittenType::name(handle.position.as_deref().map_or(handle.written_type.clone(), |name| display_name_of(&handle.instance, name))),
        Position::MaybeEmpty(of) => WrittenType::or_null(written_position(of)),
        Position::OneOf(members) => WrittenType::union(members.iter().map(written_position)),
        Position::Closure(closure) => WrittenType::Closure {
            params: closure
                .params
                .iter()
                .map(|param| match param.optional {
                    // `o?: <T>` says the absence itself.
                    true => WrittenParam { name: param.name.clone(), type_: written_plane(&param.plane.present()), optional: true },
                    false => WrittenParam { name: param.name.clone(), type_: written_plane(&param.plane), optional: false },
                })
                .collect(),
            returns: Box::new(written_return(&closure.returns)),
        },
        // The program's own words for what no schema names.
        Position::Meta { instance } => WrittenType::Words(format!("'{}' (the instance itself)", instance.name)),
        Position::Extract { node, .. } if node.name == EXTRACT_ROOT_NAME => WrittenType::Words("the extract result".to_string()),
        Position::Extract { node, .. } => WrittenType::Words(format!("the extracted node '{}'", node.name)),
        Position::Local(local) => WrittenType::Words(local.label.clone()),
    }
}

fn written_plane(plane: &PlaneType) -> WrittenType {
    match (&plane.pos, &plane.field) {
        (Some(position), _) => written_position(position),
        (None, Some(field)) => written_type(field),
        (None, None) => WrittenType::Unknown,
    }
}

fn written_return(shape: &super::position::ReturnShape) -> WrittenType {
    match (shape.returns, &shape.may_hold) {
        (false, _) => WrittenType::Words("nothing".to_string()),
        (true, Some(held)) => written_type(held),
        (true, None) => written_plane(&shape.plane),
    }
}
