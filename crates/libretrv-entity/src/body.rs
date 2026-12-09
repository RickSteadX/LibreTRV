//! Component bodies built field by field and checked against the [`Schema`].
//!
//! A [`Body`] holds the fields a builder sets; every other field keeps the client's constructor
//! default, because the reader leaves a field the stream lacks as it is (FACT,
//! docs/research/protocol-map/encoding.md section 3). [`Body::set`] refuses a field the component
//! does not have, a field that never travels and a value the field's type cannot take, so a wrong
//! field is a build error here rather than a silent misreading in the client.
//!
//! A full body's containers start with the reset (vectors) or clear (maps) and their entries are
//! written whole (encoding.md section 3.1).

use libretrv_content::binfab::{self, DeltaEntry, Element, Field, Object, Pointer, Value};
use libretrv_content::varint::{unzigzag, write_uleb, zigzag};

use crate::schema::{
    ElementDef, Expect, FieldDef, FieldType, POLYMORPHIC, Schema, container_element,
};

/// A field value, owned.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    /// `int`, `enum` and `uint` fields: a zigzag varint (a uint element of an array a plain one,
    /// on wire 1).
    Int(i64),
    /// `bool` fields.
    Bool(bool),
    /// `float` fields.
    F32(f32),
    /// `color` fields: the four bytes as the client keeps them.
    Color(u32),
    /// `double` fields.
    F64(f64),
    /// `int64` and `uint64` fields: eight bytes.
    I64(i64),
    /// `string` fields (and a single-string `formatstring`).
    Str(String),
    /// `vector2`, `vector3`, `vector4` and `quaternion` fields.
    Floats(Vec<f32>),
    /// `coordinate` and `intpair` fields.
    Ints(Vec<i64>),
    /// `object` fields, and object elements.
    Obj(Obj),
    /// `array`, `objectarray` and `formatstring` fields: elements of one kind.
    List(Vec<Val>),
    /// `array` and `objectarray` fields inside a changed object (a map entry patched in place):
    /// only the elements named, read into the ones the client holds after resizing to `count`
    /// (FACT, the vector readers' sparse form, encoding.md section 3.1). [`Val::List`] there
    /// resets every element first.
    Elements {
        /// The vector's count after the change.
        count: u64,
        /// Index and element, in rising index order, each below `count`.
        items: Vec<(u64, Val)>,
    },
    /// `array` and `objectarray` fields, in a delta: the elements from index `from` on, after a
    /// reset of the vector from `from` (the token `from<<4`, 1 <= from <= count): the official
    /// server's appends to a delve's 0x3AC f0 and f1 (OBSERVED, the delve captures; plan D0b).
    /// [`Val::List`] is the same at 0.
    Appended {
        /// The vector's count after the change.
        count: u64,
        /// The index of the first element written, and of the reset.
        from: u64,
        /// The elements `from..count`, in order.
        items: Vec<Val>,
    },
    /// `map` fields (and `bigmap` written in the map form): int keys.
    Map(Vec<(u64, Val)>),
    /// `map` and `bigmap` fields inside a changed object: only the entries named, each read into
    /// the entry the client holds, created if missing (op 2), a `bigmap`'s in the op-byte form
    /// (FACT, the map readers' ops, encoding.md section 3.1). [`Val::Map`] there clears the map
    /// first.
    Entries(Vec<(u64, Val)>),
    /// `map` and `bigmap` fields inside a changed object: only the entries named, each made fresh at
    /// the client's defaults and then read (op 1), a `bigmap`'s in the op-byte form (FACT, the map
    /// readers' ops, encoding.md section 3.1; OBSERVED, a delve tier's 0x3AC f1 element f6).
    Inserted(Vec<(u64, Val)>),
    /// `stringmap` fields.
    StrMap(Vec<(String, Val)>),
    /// `custom` fields: no entity.
    Null,
    /// `custom` fields: an embedded entity.
    Entity(EmbeddedEntity),
    /// `custom` fields: an entity the client builds from its own prefab, gives this id and then
    /// reads the overrides over, as an update's components; the payload `00 [uleb len][path]
    /// [zigzag id][component*]` (FACT, the pointer reader `FUN_140762660`,
    /// docs/research/protocol-map/player-build.md section 2.2; [`Val::prefab_with`]).
    Prefab {
        /// The prefab's path in the short form class files write: `abilities/knight/basic_melee`.
        path: String,
        /// The entity's id.
        id: i64,
        /// Component wire ids and bodies, read as deltas over the prefab's components, in order.
        overrides: Vec<(u64, Vec<u8>)>,
    },
    /// `custom` fields, in a delta: a change of the entity the client already holds there, which
    /// keeps the entity and its id; the payload `01 00 [component*]`, the components read as an
    /// update's (FACT, the pointer reader `FUN_140762660` → `FUN_1408c5f30`,
    /// docs/research/protocol-map/player-build.md section 2.2).
    Patch {
        /// Component wire ids and bodies, read as deltas over the entity's, in order.
        changes: Vec<(u64, Vec<u8>)>,
    },
}

impl Val {
    /// A `custom` value the client fills by building the prefab at `path` (the short form, as
    /// class files write it: `abilities/knight/basic_melee`) and giving it `id` (FACT, the pointer
    /// reader `FUN_140762660`; docs/research/protocol-map/player-build.md section 2.2).
    pub fn prefab(path: &str, id: i64) -> Self {
        Self::prefab_with(path, id, Vec::new())
    }

    /// As [`Val::prefab`], with component bodies the client then reads over the prefab's as
    /// deltas (FACT, the same reader; OBSERVED in the ability slots of mob spawns,
    /// docs/research/s7-spawn-and-chat.md section 3.2). An override is taken as given, not checked
    /// against the schema: build it with [`crate::Body`] where the schema has its fields, as the
    /// mobs' 0x62 override is built.
    pub fn prefab_with(path: &str, id: i64, overrides: Vec<(u64, Vec<u8>)>) -> Self {
        Self::Prefab {
            path: path.to_owned(),
            id,
            overrides,
        }
    }
}

/// Appends components framed as an update's, `{[uleb wire][uleb length][body]}*`.
pub(crate) fn write_components(components: &[(u64, Vec<u8>)], out: &mut Vec<u8>) {
    for (wire, body) in components {
        write_uleb(*wire, out);
        write_uleb(body.len() as u64, out);
        out.extend_from_slice(body);
    }
}

/// `01 00`, then the changes framed as an update's components.
fn patch_payload(changes: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut payload = vec![0x01, 0x00];
    write_components(changes, &mut payload);
    payload
}

/// The payload of a [`Val::Prefab`]: `00`, the path's uleb length and bytes, the zigzag id, then
/// the overrides framed as an update's components, `[uleb wire][uleb length][body]`; public for a
/// pointer written outside a schema body (a loot cube's item, trvd's `protocol::loot`).
#[must_use]
pub fn prefab_payload(path: &str, id: i64, overrides: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut payload = vec![0x00];
    write_uleb(path.len() as u64, &mut payload);
    payload.extend_from_slice(path.as_bytes());
    write_uleb(zigzag(id), &mut payload);
    write_components(overrides, &mut payload);
    payload
}

/// An entity embedded in a `custom` field: an item in a slot, an ability in an ability slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedEntity {
    /// The entity kind byte.
    pub kind: u8,
    /// The entity id.
    pub id: i64,
    /// Component wire ids and encoded bodies, in order.
    pub components: Vec<(u64, Vec<u8>)>,
}

/// An object value: sections of fields. Most classes have one section.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Obj {
    pub(crate) sections: Vec<Vec<(u64, Val)>>,
}

impl Obj {
    /// An empty object of one section.
    pub fn new() -> Self {
        Self {
            sections: vec![Vec::new()],
        }
    }

    /// This object with field `num` of its first section set to `value`.
    #[must_use]
    pub fn with(mut self, num: u64, value: Val) -> Self {
        self.put(0, num, value);
        self
    }

    /// Sets field `num` of section `section`, replacing an earlier value.
    pub fn put(&mut self, section: usize, num: u64, value: Val) {
        if self.sections.len() <= section {
            self.sections.resize_with(section + 1, Vec::new);
        }
        let fields = &mut self.sections[section];
        match fields.iter_mut().find(|(n, _)| *n == num) {
            Some(slot) => slot.1 = value,
            None => fields.push((num, value)),
        }
    }

    /// The value of field `num` of section `section`, if set.
    pub fn get(&self, section: usize, num: u64) -> Option<&Val> {
        self.sections
            .get(section)?
            .iter()
            .find(|(n, _)| *n == num)
            .map(|(_, v)| v)
    }

    /// The fields of section `section` in the order read, a number repeated where a polymorphic
    /// holder's own fields follow its base's (none past the last section).
    pub fn fields(&self, section: usize) -> &[(u64, Val)] {
        self.sections.get(section).map_or(&[], Vec::as_slice)
    }
}

/// Why a body cannot be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BuildError {
    /// The schema has no such component.
    #[error("component {0:#x} is not in the schema")]
    UnknownComponent(u64),
    /// The schema has no nested class of this name ([`crate::ObjectBuilder`]).
    #[error("class {0:?} is not in the schema")]
    UnknownClass(String),
    /// The component or class has no such field.
    #[error("{at}: no field {num} in section {section}")]
    NoSuchField {
        /// Where: component and path.
        at: String,
        /// The section.
        section: usize,
        /// The field number.
        num: u64,
    },
    /// The field number occurs in more than one section; name the section.
    #[error("{at}: field {num} is in more than one section")]
    Ambiguous {
        /// Where.
        at: String,
        /// The field number.
        num: u64,
    },
    /// The field never travels (flag 0x1), so the client would not read it.
    #[error("{at}: field {num} is never sent")]
    NeverSent {
        /// Where.
        at: String,
        /// The field number.
        num: u64,
    },
    /// The value's kind does not fit the field's type.
    #[error("{at}: field {num} is {expected:?}, not {got}")]
    WrongType {
        /// Where.
        at: String,
        /// The field number.
        num: u64,
        /// The field's type.
        expected: FieldType,
        /// The value's kind.
        got: &'static str,
    },
    /// An empty plain array whose element type the schema does not know: the client's array
    /// reader takes it only under its element type's tag (FACT, `FUN_14091d010`), which nothing
    /// here can tell, where a list with elements takes its tag from the first.
    #[error("{at}: field {num} is an empty array of an element type the schema does not know")]
    UnknownElement {
        /// Where.
        at: String,
        /// The field number.
        num: u64,
    },
    /// A list mixes element kinds, or its kind does not fit the element type.
    #[error("{at}: field {num}: {why}")]
    BadElements {
        /// Where.
        at: String,
        /// The field number.
        num: u64,
        /// What is wrong.
        why: &'static str,
    },
    /// A change of a [`crate::Delta`] that does not fit the field's earlier ones or its
    /// container: an index not below the count, another count than before, another form of
    /// change than before.
    #[error("{at}: field {num}: {why}")]
    BadDelta {
        /// Where.
        at: String,
        /// The field number.
        num: u64,
        /// What is wrong.
        why: &'static str,
    },
    /// [`crate::Delta::set_observed`] or [`crate::ObjectBuilder::set_read`] on a field it does
    /// not take: one the client writes, which goes through `set`, or a never-sent one the
    /// official server was not seen sending.
    #[error("{at}: field {num} of section {section} {why}")]
    NotObserved {
        /// Where.
        at: String,
        /// The section.
        section: usize,
        /// The field number.
        num: u64,
        /// What is wrong.
        why: &'static str,
    },
}

/// A component body under construction.
#[derive(Debug, Clone)]
pub struct Body {
    wire: u64,
    obj: Obj,
}

impl Body {
    /// An empty body of component `wire`: every field at the client's default.
    pub fn new(wire: u64) -> Result<Self, BuildError> {
        let def = Schema::get()
            .component(wire)
            .ok_or(BuildError::UnknownComponent(wire))?;
        Ok(Self {
            wire,
            obj: Obj {
                sections: vec![Vec::new(); def.sections.len()],
            },
        })
    }

    /// The component's wire id.
    pub fn wire(&self) -> u64 {
        self.wire
    }

    /// Sets field `num` in the one section that has it.
    pub fn set(&mut self, num: u64, value: Val) -> Result<&mut Self, BuildError> {
        let section = only_section(&self.def().sections, num, &format!("{:#x}", self.wire))?;
        self.set_in(section, num, value)
    }

    /// Sets field `num` of section `section`.
    pub fn set_in(
        &mut self,
        section: usize,
        num: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        let at = format!("{:#x}", self.wire);
        let field = self
            .def()
            .field(section, num)
            .ok_or_else(|| BuildError::NoSuchField {
                at: at.clone(),
                section,
                num,
            })?;
        check(field, &value, &at)?;
        self.obj.put(section, num, value);
        Ok(self)
    }

    /// The value set for field `num` of section `section`.
    pub fn get(&self, section: usize, num: u64) -> Option<&Val> {
        self.obj.get(section, num)
    }

    /// The body's bytes: each section's set fields in ascending number, each section closed by END.
    pub fn encode(&self) -> Vec<u8> {
        encode_obj(&self.obj, &self.def().sections)
    }

    fn def(&self) -> &'static crate::schema::ComponentDef {
        Schema::get()
            .component(self.wire)
            .expect("a body's component is in the schema")
    }
}

/// The one section of `sections` that has field `num`; `at` names the component or class in an
/// error.
pub(crate) fn only_section(
    sections: &[Vec<FieldDef>],
    num: u64,
    at: &str,
) -> Result<usize, BuildError> {
    let mut found = sections
        .iter()
        .enumerate()
        .filter(|(_, fields)| fields.iter().any(|f| f.num == num))
        .map(|(i, _)| i);
    let section = found.next().ok_or_else(|| BuildError::NoSuchField {
        at: at.to_owned(),
        section: 0,
        num,
    })?;
    if found.next().is_some() {
        return Err(BuildError::Ambiguous {
            at: at.to_owned(),
            num,
        });
    }
    Ok(section)
}

/// An object's bytes: each section's set fields in ascending number, closed by END; `defs`, the
/// class's sections, give an empty container its element type at any depth.
pub(crate) fn encode_obj(obj: &Obj, defs: &[Vec<FieldDef>]) -> Vec<u8> {
    let payloads = Payloads::of(obj.sections.iter().flatten().map(|(_, value)| value));
    let sections: Vec<Object<'_>> = obj
        .sections
        .iter()
        .enumerate()
        .map(|(i, fields)| object(fields, defs.get(i).map(Vec::as_slice), None, &payloads))
        .collect();
    binfab::encode_sections(&sections)
}

/// Checks `value` against `field`, its elements and nested objects included.
pub(crate) fn check(field: &FieldDef, value: &Val, at: &str) -> Result<(), BuildError> {
    sent(field, at)?;
    check_value(field, value, at)
}

/// Refuses a field that never travels (flag 0x1).
pub(crate) fn sent(field: &FieldDef, at: &str) -> Result<(), BuildError> {
    if field.never_sent() {
        return Err(BuildError::NeverSent {
            at: at.to_owned(),
            num: field.num,
        });
    }
    Ok(())
}

/// Checks `value` against the type of `field`, its elements and nested objects included, whatever
/// the field's flags.
pub(crate) fn check_value(field: &FieldDef, value: &Val, at: &str) -> Result<(), BuildError> {
    let num = field.num;
    use FieldType as T;
    match (field.kind, value) {
        (T::Unknown, Val::Int(_)) => Ok(()),
        (kind, value) if scalar_fits(kind, value) => Ok(()),
        (T::Object, Val::Obj(obj)) => {
            check_obj(field.class.as_deref(), None, obj, &format!("{at} f{num}"))
        }
        (T::Array | T::Objectarray | T::Formatstring, Val::List(items)) => {
            if items.is_empty()
                && container_element(Some(field.kind), field.element.as_ref()).is_none()
            {
                return Err(BuildError::UnknownElement {
                    at: at.to_owned(),
                    num,
                });
            }
            check_elements(field, items.iter(), at)
        }
        (T::Array | T::Objectarray, Val::Elements { count, items }) => {
            if items.windows(2).any(|pair| pair[0].0 >= pair[1].0)
                || items.last().is_some_and(|(index, _)| index >= count)
            {
                return Err(BuildError::BadElements {
                    at: at.to_owned(),
                    num,
                    why: "the indexes are not rising below the count",
                });
            }
            check_elements(field, items.iter().map(|(_, v)| v), at)
        }
        (T::Array | T::Objectarray, Val::Appended { count, from, items }) => {
            if *from == 0 || *from > *count || *from + items.len() as u64 != *count {
                return Err(BuildError::BadElements {
                    at: at.to_owned(),
                    num,
                    why: "the elements are not the vector's from the reset to its count",
                });
            }
            check_elements(field, items.iter(), at)
        }
        (
            T::Map | T::Bigmap,
            Val::Map(entries) | Val::Inserted(entries) | Val::Entries(entries),
        ) => check_elements(field, entries.iter().map(|(_, v)| v), at),
        (T::Stringmap, Val::StrMap(entries)) => {
            check_elements(field, entries.iter().map(|(_, v)| v), at)
        }
        _ => Err(BuildError::WrongType {
            at: at.to_owned(),
            num,
            expected: field.kind,
            got: kind_name(value),
        }),
    }
}

/// Checks container elements: one kind throughout, objects only where the client reads only
/// objects ([`container_element`]), fitting the element type where it is known, objects against
/// their class.
pub(crate) fn check_elements<'v>(
    field: &FieldDef,
    items: impl Iterator<Item = &'v Val>,
    at: &str,
) -> Result<(), BuildError> {
    let bad = |why| BuildError::BadElements {
        at: at.to_owned(),
        num: field.num,
        why,
    };
    let element = field.element.as_ref();
    let objects_only =
        container_element(Some(field.kind), element) == Some(binfab::Element::Composite(2));
    let mut first: Option<&'static str> = None;
    for (i, item) in items.enumerate() {
        let kind = kind_name(item);
        match first {
            None => first = Some(kind),
            Some(k) if k != kind => return Err(bad("the elements are of more than one kind")),
            Some(_) => {}
        }
        if objects_only && !matches!(item, Val::Obj(_)) {
            return Err(bad("the client reads only objects in this container"));
        }
        if let Some(ElementDef {
            kind: elem_kind,
            class,
            category,
            ..
        }) = element
        {
            let fits = match (elem_kind, item) {
                (FieldType::Unknown, _) => true,
                (FieldType::Object, Val::Obj(obj)) => {
                    let at = format!("{at} f{}[{i}]", field.num);
                    check_obj(class.as_deref(), category.as_deref(), obj, &at)?;
                    true
                }
                (FieldType::Objectarray, Val::List(_)) => true,
                // A map's vector element travels as an object holding the vector at field 0, the
                // map reader taking only objects (FACT, encoding.md section 3.1; OBSERVED, the
                // official 0xEE s1 f11 of the 103-459 boom capture).
                (FieldType::Objectarray, Val::Obj(obj)) => {
                    matches!(obj.get(0, 0), Some(Val::List(_) | Val::Elements { .. }))
                }
                (FieldType::Object, _) => false,
                (kind, item) => scalar_fits(*kind, item),
            };
            if !fits {
                return Err(bad("an element does not fit the element type"));
            }
        }
    }
    Ok(())
}

/// Whether a value of this kind is what a field of the scalar or fixed-array type `kind` takes;
/// `false` for a container or object type, and for [`FieldType::Unknown`].
fn scalar_fits(kind: FieldType, value: &Val) -> bool {
    use FieldType as T;
    match (kind, value) {
        (T::Int | T::Enum | T::Uint, Val::Int(_))
        | (T::Bool, Val::Bool(_))
        | (T::Float, Val::F32(_))
        | (T::Color, Val::Color(_))
        | (T::Double, Val::F64(_))
        | (T::Int64 | T::Uint64, Val::I64(_))
        | (T::String | T::Formatstring, Val::Str(_))
        | (T::Custom, Val::Null | Val::Entity(_) | Val::Prefab { .. } | Val::Patch { .. }) => true,
        (T::Vector2, Val::Floats(v)) => v.len() == 2,
        (T::Vector3, Val::Floats(v)) => v.len() == 3,
        (T::Vector4 | T::Quaternion, Val::Floats(v)) => v.len() == 4,
        (T::Coordinate, Val::Ints(v)) => v.len() == 3,
        (T::Intpair, Val::Ints(v)) => v.len() == 2,
        _ => false,
    }
}

/// The never-sent fields (flag 0x1) an object takes all the same, by class and number
/// ([`crate::ObjectBuilder::set_read`]): an `MTXProduct`'s f26, its kind, whose "Bundle / Pack"
/// the store window draws on a pack's tile (FACT, `FUN_1403818c0`; OBSERVED in every official
/// book).
pub(crate) const READ_UNSENT: [(&str, u64); 1] = [("MTXProduct", 26)];

/// Checks an object's fields against its class, when the class is known; a polymorphicobject's
/// f1 against the class its f0 names in `category`, when the schema has that class
/// ([`POLYMORPHIC`]).
fn check_obj(
    class: Option<&str>,
    category: Option<&str>,
    obj: &Obj,
    at: &str,
) -> Result<(), BuildError> {
    let Some(def) = class.and_then(|name| Schema::get().class(name)) else {
        return Ok(());
    };
    for (section, fields) in obj.sections.iter().enumerate() {
        for (num, value) in fields {
            let field = def
                .field(section, *num)
                .ok_or_else(|| BuildError::NoSuchField {
                    at: at.to_owned(),
                    section,
                    num: *num,
                })?;
            match class {
                Some(class) if READ_UNSENT.contains(&(class, *num)) => {
                    check_value(field, value, at)?;
                }
                _ => check(field, value, at)?,
            }
        }
    }
    if class == Some(POLYMORPHIC)
        && let (Some(named), Some(Val::Obj(held))) =
            (polymorphic_class(obj, category), obj.get(0, 1))
    {
        check_obj(Some(named), None, held, &format!("{at} f1 ({named})"))?;
    }
    Ok(())
}

/// The class a polymorphicobject's f0 names in `category`, by its name in the schema, when the
/// schema has it ([`Schema::polymorphic_class_in`]).
fn polymorphic_class(obj: &Obj, category: Option<&str>) -> Option<&'static str> {
    match obj.get(0, 0) {
        Some(Val::Str(name)) => Some(Schema::get().polymorphic_class_in(category, name)?.0),
        _ => None,
    }
}

fn kind_name(value: &Val) -> &'static str {
    match value {
        Val::Int(_) => "an int",
        Val::Bool(_) => "a bool",
        Val::F32(_) => "a float",
        Val::Color(_) => "a colour",
        Val::F64(_) => "a double",
        Val::I64(_) => "an int64",
        Val::Str(_) => "a string",
        Val::Floats(_) => "floats",
        Val::Ints(_) => "ints",
        Val::Obj(_) => "an object",
        Val::List(_) => "a list",
        Val::Elements { .. } => "elements",
        Val::Appended { .. } => "appended elements",
        Val::Map(_) => "a map",
        Val::Entries(_) => "map entries",
        Val::Inserted(_) => "inserted map entries",
        Val::StrMap(_) => "a string map",
        Val::Null | Val::Entity(_) | Val::Prefab { .. } | Val::Patch { .. } => "a pointer",
    }
}

/// The payloads of the prefab and patch pointers under some values, each with the value it is made
/// from: a [`Val::Prefab`] or a [`Val::Patch`] holds its parts, and the binfab tree borrows every
/// byte it writes.
pub(crate) struct Payloads<'v>(Vec<(&'v Val, Vec<u8>)>);

impl<'v> Payloads<'v> {
    /// The payload of every [`Val::Prefab`] and [`Val::Patch`] under `values`.
    pub(crate) fn of(values: impl IntoIterator<Item = &'v Val>) -> Self {
        let mut out = Vec::new();
        let mut stack: Vec<&'v Val> = values.into_iter().collect();
        while let Some(value) = stack.pop() {
            match value {
                Val::Prefab {
                    path,
                    id,
                    overrides,
                } => out.push((value, prefab_payload(path, *id, overrides))),
                Val::Patch { changes } => out.push((value, patch_payload(changes))),
                Val::Obj(obj) => stack.extend(obj.sections.iter().flatten().map(|(_, v)| v)),
                Val::List(items) => stack.extend(items),
                Val::Elements { items, .. } => stack.extend(items.iter().map(|(_, v)| v)),
                Val::Appended { items, .. } => stack.extend(items),
                Val::Map(entries) | Val::Entries(entries) | Val::Inserted(entries) => {
                    stack.extend(entries.iter().map(|(_, v)| v));
                }
                Val::StrMap(entries) => stack.extend(entries.iter().map(|(_, v)| v)),
                _ => {}
            }
        }
        Self(out)
    }

    /// The payload made from `prefab`, found by its address: the tree is built from the values
    /// [`Payloads::of`] walked.
    fn get(&self, prefab: &Val) -> &[u8] {
        self.0
            .iter()
            .find(|(from, _)| std::ptr::eq(*from, prefab))
            .map(|(_, payload)| payload.as_slice())
            .expect("every prefab's payload is made before its tree")
    }
}

/// An object section as the binfab tree: its set fields in ascending number, each as its field in
/// `defs` (the class's section) has it. In a polymorphicobject's section, `held` is the class f1's
/// object has ([`POLYMORPHIC`]).
fn object<'a>(
    fields: &'a [(u64, Val)],
    defs: Option<&[FieldDef]>,
    held: Option<&str>,
    payloads: &'a Payloads<'_>,
) -> Object<'a> {
    let mut fields: Vec<&(u64, Val)> = fields.iter().collect();
    fields.sort_by_key(|(num, _)| *num);
    Object {
        fields: fields
            .into_iter()
            .map(|(num, value)| {
                let expect = match (num, held) {
                    (1, Some(class)) => Expect::object(class),
                    _ => defs
                        .and_then(|d| d.iter().find(|f| f.num == *num))
                        .map_or_else(Expect::default, Expect::field),
                };
                Field {
                    number: *num,
                    value: tree(value, expect, payloads),
                }
            })
            .collect(),
    }
}

/// A value as the binfab tree, as `expect` has it: a container takes its element tag and an
/// object its class's field types from there; a uint, field or element, goes on wire 1 as a plain
/// varint. The client's array reader takes uint elements on that wire and no other (FACT
/// `FUN_14091d010` against `FUN_14091c4e0`, encoding.md section 3.1); its field reader takes a
/// uint on either wire, and the official server wrote every uint field seen plain (OBSERVED: the
/// world seed, the delve service's `DelvePlayerData` f7-f9 and its members' f1, gap-1-12 §7).
/// A uint is 32 bits, as the client's readers keep (FACT `FUN_1409f9c90`): the low 32 bits of its
/// value travel, so a signed number of the same bits gives the same varint. A prefab's payload
/// comes from `payloads`.
pub(crate) fn tree<'a>(
    value: &'a Val,
    expect: Expect<'_>,
    payloads: &'a Payloads<'_>,
) -> Value<'a> {
    let element = Expect::element(expect.element);
    match value {
        // The tree writes a `Signed` as the zigzag of its value: the plain varint of the uint.
        Val::Int(v) if expect.kind == Some(FieldType::Uint) => {
            Value::Signed(unzigzag(u64::from(*v as u32)))
        }
        Val::Int(v) => Value::Varint(zigzag(*v)),
        Val::Bool(b) => Value::Varint(if *b { zigzag(1) } else { 0 }),
        Val::F32(v) => Value::Fixed32(v.to_bits()),
        Val::Color(v) => Value::Fixed32(*v),
        Val::F64(v) => Value::Fixed64(v.to_bits()),
        Val::I64(v) => Value::Fixed64(*v as u64),
        Val::Str(s) => Value::Bytes(s.as_bytes()),
        Val::Floats(v) => Value::FixedArray {
            items: v.iter().map(|f| Value::Fixed32(f.to_bits())).collect(),
            element: Element::Scalar(0x4),
        },
        Val::Ints(v) => Value::FixedArray {
            items: v.iter().map(|i| Value::Varint(zigzag(*i))).collect(),
            element: Element::Scalar(0x0),
        },
        Val::Obj(obj) => element_object(obj, expect.class, expect.category, payloads),
        Val::List(items) => Value::Vector {
            items: items
                .iter()
                .map(|item| tree(item, element, payloads))
                .collect(),
            element: element_tag(items.first(), expect, payloads),
            header_extra: 0,
        },
        Val::Elements { count, items } => Value::VectorDelta {
            count: *count,
            reset: None,
            entries: items
                .iter()
                .map(|(index, item)| (*index, tree(item, element, payloads)))
                .collect(),
            element: element_tag(items.first().map(|(_, v)| v), expect, payloads),
        },
        Val::Appended { count, from, items } => Value::VectorDelta {
            count: *count,
            reset: Some(*from),
            entries: (*from..)
                .zip(items)
                .map(|(index, item)| (index, tree(item, element, payloads)))
                .collect(),
            element: element_tag(items.first(), expect, payloads),
        },
        Val::Map(entries) => Value::Map {
            entries: entries
                .iter()
                .map(|(key, item)| (*key, tree(item, element, payloads)))
                .collect(),
            element: element_tag(entries.first().map(|(_, v)| v), expect, payloads),
            header_extra: 0,
        },
        Val::Inserted(entries) if expect.kind == Some(FieldType::Bigmap) => Value::IntMapDelta {
            count: entries.len() as u64,
            entries: entries
                .iter()
                .map(|(key, item)| {
                    let key = zigzag(*key as i64);
                    (key, DeltaEntry::Replace(tree(item, element, payloads)))
                })
                .collect(),
            element: element_tag(entries.first().map(|(_, v)| v), expect, payloads),
        },
        Val::Inserted(entries) => Value::MapDelta {
            count: entries.len() as u64,
            entries: entries
                .iter()
                .map(|(key, item)| (*key, DeltaEntry::Replace(tree(item, element, payloads))))
                .collect(),
            element: element_tag(entries.first().map(|(_, v)| v), expect, payloads),
        },
        Val::Entries(entries) if expect.kind == Some(FieldType::Bigmap) => Value::IntMapDelta {
            count: entries.len() as u64,
            entries: entries
                .iter()
                .map(|(key, item)| {
                    let key = zigzag(*key as i64);
                    (key, DeltaEntry::Update(tree(item, element, payloads)))
                })
                .collect(),
            element: element_tag(entries.first().map(|(_, v)| v), expect, payloads),
        },
        Val::Entries(entries) => Value::MapDelta {
            count: entries.len() as u64,
            entries: entries
                .iter()
                .map(|(key, item)| (*key, DeltaEntry::Update(tree(item, element, payloads))))
                .collect(),
            element: element_tag(entries.first().map(|(_, v)| v), expect, payloads),
        },
        Val::StrMap(entries) => Value::StringMap {
            entries: entries
                .iter()
                .map(|(key, item)| (key.as_bytes(), tree(item, element, payloads)))
                .collect(),
            element: element_tag(entries.first().map(|(_, v)| v), expect, payloads),
            header_extra: [0, 0],
        },
        Val::Null => Value::Pointer(Pointer::Null),
        Val::Prefab { .. } | Val::Patch { .. } => {
            Value::Pointer(Pointer::Other(payloads.get(value)))
        }
        Val::Entity(entity) => Value::Pointer(Pointer::Entity(binfab::Entity {
            kind: entity.kind,
            id: entity.id,
            components: entity
                .components
                .iter()
                .map(|(wire, body)| (*wire, body.as_slice()))
                .collect(),
        })),
    }
}

/// An object as a field value or element, its fields as its class has them (a polymorphicobject's
/// f1 as the class its f0 names in `category`): one section as an object, several as sections.
fn element_object<'a>(
    obj: &'a Obj,
    class: Option<&str>,
    category: Option<&str>,
    payloads: &'a Payloads<'_>,
) -> Value<'a> {
    let def = class.and_then(|name| Schema::get().class(name));
    let held = if class == Some(POLYMORPHIC) {
        polymorphic_class(obj, category)
    } else {
        None
    };
    let section = |i: usize, fields: &'a [(u64, Val)]| {
        let defs = def.and_then(|d| d.sections.get(i)).map(Vec::as_slice);
        object(fields, defs, held, payloads)
    };
    if obj.sections.len() <= 1 {
        let fields = obj.sections.first().map_or(&[][..], Vec::as_slice);
        Value::Object(section(0, fields))
    } else {
        Value::Sections(
            obj.sections
                .iter()
                .enumerate()
                .map(|(i, fields)| section(i, fields))
                .collect(),
        )
    }
}

/// The element tag of a container: from its first element as the container's element type has it
/// ([`tree`]), or, when it is empty, the tag the client's reader takes for the field
/// ([`container_element`]).
pub(crate) fn element_tag(
    first: Option<&Val>,
    expect: Expect<'_>,
    payloads: &Payloads<'_>,
) -> Element {
    if let Some(value) = first {
        let element = Expect::element(expect.element);
        return tree(value, element, payloads).element();
    }
    container_element(expect.kind, expect.element).unwrap_or(Element::Scalar(0x0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(bytes: &[u8]) -> binfab::Document<'_> {
        let doc = binfab::parse_sections(bytes);
        assert!(doc.is_complete(), "{:?}", doc.failure);
        doc
    }

    #[test]
    fn an_empty_body_is_one_end_per_section() {
        // Locomotion (0x58) has two sections (components.md).
        let body = Body::new(0x58).unwrap();
        assert_eq!(body.encode(), [0x1e, 0x1e]);
        assert_eq!(
            Body::new(0x3).map(|b| b.wire()),
            Err(BuildError::UnknownComponent(0x3))
        );
    }

    #[test]
    fn scalars_are_written_as_their_types_travel() {
        let mut health = Body::new(0x02).unwrap();
        health.set(22, Val::F64(250.0)).unwrap();
        health.set(5, Val::F32(100.0)).unwrap();
        let bytes = health.encode();
        let doc = parse(&bytes);
        let root = doc.root().unwrap();
        assert_eq!(root.get(22), Some(&Value::Fixed64(250.0f64.to_bits())));
        assert_eq!(root.get(5), Some(&Value::Fixed32(100.0f32.to_bits())));
        // Fields go out in ascending number whatever the order they were set in.
        assert_eq!(
            root.fields.iter().map(|f| f.number).collect::<Vec<_>>(),
            [5, 22]
        );
        let mut class = Body::new(0x14).unwrap();
        class
            .set(2, Val::Int(4))
            .unwrap()
            .set(3, Val::Bool(false))
            .unwrap();
        let bytes = class.encode();
        let root = parse(&bytes).sections[0].clone();
        assert_eq!(root.get(2).and_then(Value::as_zigzag), Some(4));
        assert_eq!(root.get(3), Some(&Value::Varint(0)));
    }

    #[test]
    fn wrong_fields_and_types_are_refused() {
        let mut health = Body::new(0x02).unwrap();
        assert!(matches!(
            health.set(22, Val::F32(1.0)),
            Err(BuildError::WrongType {
                expected: FieldType::Double,
                ..
            })
        ));
        assert!(matches!(
            health.set(99, Val::Int(1)),
            Err(BuildError::NoSuchField { num: 99, .. })
        ));
        // Field 7 never travels (flag 0x1).
        assert!(matches!(
            health.set(7, Val::Map(Vec::new())),
            Err(BuildError::NeverSent { num: 7, .. })
        ));
        // Locomotion has field 0 in both sections.
        let mut locomotion = Body::new(0x58).unwrap();
        assert!(matches!(
            locomotion.set(1, Val::Int(0)),
            Ok(_) | Err(BuildError::Ambiguous { .. })
        ));
        // A vector3 takes three floats.
        let mut transform = Body::new(0x2e).unwrap();
        assert!(transform.set(0, Val::Floats(vec![1.0, 2.0])).is_err());
        transform.set(0, Val::Floats(vec![1.0, 2.0, 3.0])).unwrap();
    }

    #[test]
    fn an_empty_array_of_an_unknown_element_is_refused() {
        // A plain array the schema gives no element type, as the export listed 319 before the
        // element tags were read out of the exe (the protocol-map pipeline's arraytags.py).
        let array = |element: FieldType, kind: FieldType| FieldDef {
            num: 4,
            kind,
            flags: 0,
            default: None,
            element: Some(ElementDef {
                kind: element,
                class: None,
                name: None,
                vtable: Some("0x140fe7ab8".into()),
                category: None,
            }),
            class: None,
            meaning: None,
        };
        let unknown = array(FieldType::Unknown, FieldType::Array);
        assert_eq!(
            check(&unknown, &Val::List(Vec::new()), "zq"),
            Err(BuildError::UnknownElement {
                at: "zq".into(),
                num: 4
            })
        );
        // With an element its tag is the first element's, and with a known element type the
        // empty array takes that type's.
        assert_eq!(check(&unknown, &Val::List(vec![Val::Int(3)]), "zq"), Ok(()));
        let ints = array(FieldType::Int, FieldType::Array);
        assert_eq!(check(&ints, &Val::List(Vec::new()), "zq"), Ok(()));
        // A format string without an element type is an array too (FACT, its constructor calls the
        // array's); a container of objects always takes an object's tag.
        let mut format = array(FieldType::Unknown, FieldType::Formatstring);
        format.element = None;
        assert!(matches!(
            check(&format, &Val::List(Vec::new()), "zq"),
            Err(BuildError::UnknownElement { num: 4, .. })
        ));
        assert_eq!(check(&format, &Val::Str("zq".into()), "zq"), Ok(()));
        let objects = array(FieldType::Unknown, FieldType::Objectarray);
        assert_eq!(check(&objects, &Val::List(Vec::new()), "zq"), Ok(()));
        // At any depth: an object's own empty array is checked by its class.
        let mut zone = crate::ObjectBuilder::new("ScenarioObjective").unwrap();
        zone.set(17, Val::List(Vec::new())).unwrap();
    }

    #[test]
    fn containers_and_nested_objects_follow_their_classes() {
        // The model rig: a skeleton and a map of PartAttachment {0 model, 1 attach point, 3 scale}.
        let part = |model: &str, point: &str| {
            Val::Obj(
                Obj::new()
                    .with(0, Val::Str(model.into()))
                    .with(1, Val::Str(point.into()))
                    .with(3, Val::F32(1.0)),
            )
        };
        let mut rig = Body::new(0x50).unwrap();
        rig.set(0, Val::Str("zq_mock.skeleton.gr2".into())).unwrap();
        rig.set(
            1,
            Val::Map(vec![
                (0, part("zq_torso", "AP_chest")),
                (1, part("zq_hand", "AP_l_hand")),
            ]),
        )
        .unwrap();
        let bytes = rig.encode();
        let doc = parse(&bytes);
        let Some(Value::Map { entries, .. }) = doc.root().unwrap().get(1) else {
            panic!("a map");
        };
        assert_eq!(entries.len(), 2);
        let Value::Object(first) = &entries[0].1 else {
            panic!("an object");
        };
        assert_eq!(
            first.get(1).and_then(Value::as_bytes),
            Some(&b"AP_chest"[..])
        );
        // A part field the class does not have is refused.
        let bad = Val::Obj(Obj::new().with(9, Val::Int(1)));
        assert!(matches!(
            rig.set(1, Val::Map(vec![(0, bad)])),
            Err(BuildError::NoSuchField { num: 9, .. })
        ));
        // Mixed lists are refused.
        let mut class = Body::new(0x14).unwrap();
        assert!(matches!(
            class.set(0, Val::List(vec![Val::Int(1), Val::Str("x".into())])),
            Err(BuildError::BadElements { .. })
        ));
        class.set(0, Val::List(vec![Val::Int(1); 18])).unwrap();
        let bytes = class.encode();
        let doc = parse(&bytes);
        assert_eq!(
            doc.root().unwrap().items(0).map(<[Value<'_>]>::len),
            Some(18)
        );
    }

    #[test]
    fn pointers_carry_embedded_entities() {
        // The ability bar's slots are objects (s1-gameplay-messages section 12.2); an item or ability
        // rides in a pointer as an embedded entity, `01 01` and the entity framing.
        let bar = Schema::get().component(0x194).unwrap();
        assert_eq!(bar.field(0, 0).unwrap().kind, FieldType::Objectarray);
        let entity = Val::Entity(EmbeddedEntity {
            kind: 0x4e,
            id: 77,
            components: vec![(0x62, vec![0x1e])],
        });
        let none = Payloads::of([]);
        let section = Object {
            fields: vec![Field {
                number: 1,
                value: tree(&entity, Expect::default(), &none),
            }],
        };
        let bytes = binfab::encode_sections(&[section]);
        let doc = parse(&bytes);
        let Some(Value::Pointer(Pointer::Entity(read))) = doc.root().unwrap().get(1) else {
            panic!("an embedded entity");
        };
        assert_eq!((read.kind, read.id), (0x4e, 77));
        assert_eq!(read.component(0x62), Some(&[0x1e][..]));
        // The prefab form: 00, the path's length and bytes, the zigzag id.
        let prefab = Val::prefab("abilities/jump/multi", 300);
        let payloads = Payloads::of([&prefab]);
        let mut out = Vec::new();
        binfab::encode_value(&tree(&prefab, Expect::default(), &payloads), &mut out);
        let mut expected = vec![24, 0x00, 20];
        expected.extend_from_slice(b"abilities/jump/multi");
        expected.extend_from_slice(&[0xd8, 0x04]);
        assert_eq!(out, expected);
        // With overrides, framed as an update's components after the id (the mob spawns' slot 0).
        let with = Val::prefab_with(
            "abilities/npc/made_up_bite",
            5,
            vec![(0x62, vec![0xe0, 0x02, 0x02, 0x1e])],
        );
        let payloads = Payloads::of([&with]);
        let mut out = Vec::new();
        binfab::encode_value(&tree(&with, Expect::default(), &payloads), &mut out);
        let mut expected = vec![35, 0x00, 26];
        expected.extend_from_slice(b"abilities/npc/made_up_bite");
        expected.extend_from_slice(&[0x0a, 0x62, 0x04, 0xe0, 0x02, 0x02, 0x1e]);
        assert_eq!(out, expected);
    }

    #[test]
    fn prefabs_anywhere_in_a_body_get_their_own_payloads() {
        // Three prefabs in the bar's slots, a null slot between them: each pointer carries its own
        // path and id, in its own slot.
        let slot = |path: &str, id| {
            Val::Obj(
                Obj::new()
                    .with(0, Val::prefab(path, id))
                    .with(1, Val::Int(1)),
            )
        };
        let mut bar = Body::new(0x194).unwrap();
        bar.set(
            0,
            Val::List(vec![
                slot("abilities/zq/one", 11),
                slot("abilities/zq/two", 12),
                Val::Obj(Obj::new().with(0, Val::Null)),
                slot("abilities/zq/three", 13),
            ]),
        )
        .unwrap();
        let bytes = bar.encode();
        let doc = parse(&bytes);
        let slots = doc.root().unwrap().items(0).unwrap();
        let read: Vec<Option<binfab::DeltaPointer<'_>>> = slots
            .iter()
            .map(|slot| match slot.as_object()?.get(0)? {
                Value::Pointer(Pointer::Other(payload)) => {
                    Some(binfab::read_delta_pointer(payload))
                }
                _ => None,
            })
            .collect();
        let named = |path: &[u8], id| {
            read.iter().flatten().any(|p| {
                matches!(p, binfab::DeltaPointer::Prefab { path: p, id: i, rest, .. }
                    if *p == path && *i == id && rest.is_empty())
            })
        };
        assert_eq!(read.iter().flatten().count(), 3);
        assert!(named(b"abilities/zq/one", 11));
        assert!(named(b"abilities/zq/two", 12));
        assert!(named(b"abilities/zq/three", 13));
        assert!(matches!(
            read[0],
            Some(binfab::DeltaPointer::Prefab { id: 11, .. })
        ));
        assert!(matches!(
            read[3],
            Some(binfab::DeltaPointer::Prefab { id: 13, .. })
        ));
    }
}
