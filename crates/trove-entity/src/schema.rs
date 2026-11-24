//! The component schema: `protocol/components/p1-103-457.yaml`, read once from the copy built into
//! this crate.
//!
//! Each component is a reflected class of the client. Its body is one section per class in the
//! visitor chain, each closed by END, and each section lists fields by number with a serializer type
//! tag (docs/research/protocol-map/encoding.md section 3). The flag word marks fields that never
//! travel (bit 0x1) and fields only the owner gets (bit 0x2). A field a body leaves out keeps the
//! constructor's default (FACT, the reader in encoding.md section 3), so a body built here carries
//! only the fields its builder sets.
//!
//! One entry is not a registered component: wire 0, an entity's own reflected fields (FACT,
//! encoding.md section 3). It describes a player's (entity kind 0) only, hand-written from
//! docs/research/protocol-map/player-build.md section 1, and has no registry index or
//! registration ([`ComponentDef::index`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;
use trove_content::binfab;

use crate::body::{Obj, Val};
use crate::wires;

/// The schema file, as committed.
const SCHEMA_YAML: &str = include_str!("../../../protocol/components/p1-103-457.yaml");

/// The format line the schema file must carry.
pub const FORMAT: &str = "troveps-components/1";

/// Flag bit: the field is never written (FACT).
pub const FLAG_NEVER_SENT: u32 = 0x1;
/// Flag bit: only the owner gets the field (INFERRED, the reader mask; OBSERVED on the own entity
/// against other players').
pub const FLAG_OWNER_ONLY: u32 = 0x2;

static SCHEMA: LazyLock<Schema> =
    LazyLock::new(|| Schema::parse(SCHEMA_YAML).expect("the committed component schema parses"));

/// The component schema of the build the file names.
#[derive(Debug)]
pub struct Schema {
    build: String,
    components: BTreeMap<u64, ComponentDef>,
    classes: BTreeMap<String, ClassDef>,
}

/// One component class, or wire 0: a player entity's own sections ([`crate::wires::ENTITY`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentDef {
    /// The wire id: twice the registry index; 0 for a player entity's own sections.
    pub wire: u64,
    /// The registry index; `None` for wire 0, the entity's own fields, which are not a registered
    /// component (FACT, docs/research/protocol-map/encoding.md section 3).
    #[serde(default)]
    pub index: Option<u64>,
    /// The registration the client uses: `client`, `shared` or `third`; `None` for wire 0.
    #[serde(default)]
    pub registration: Option<String>,
    /// The protocol map's reading, if it has one.
    #[serde(default)]
    pub reading: Option<String>,
    /// The sections, each a list of fields in ascending number.
    pub sections: Vec<Vec<FieldDef>>,
}

/// A nested class: the element of a container or the value of an object field.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassDef {
    /// The sections, each a list of fields in ascending number.
    pub sections: Vec<Vec<FieldDef>>,
}

/// One field of a section.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    /// The field number.
    pub num: u64,
    /// The serializer type.
    #[serde(rename = "type")]
    pub kind: FieldType,
    /// The flag word.
    pub flags: u32,
    /// The constructor's default, where the code writes a plain one.
    #[serde(default)]
    pub default: Option<serde_norway::Value>,
    /// A container's element.
    #[serde(default)]
    pub element: Option<ElementDef>,
    /// An object field's class.
    #[serde(default)]
    pub class: Option<String>,
    /// The protocol map's meaning, with its marker.
    #[serde(default)]
    pub meaning: Option<String>,
}

impl FieldDef {
    /// Whether the field never travels.
    pub fn never_sent(&self) -> bool {
        self.flags & FLAG_NEVER_SENT != 0
    }

    /// Whether only the owner gets the field.
    pub fn owner_only(&self) -> bool {
        self.flags & FLAG_OWNER_ONLY != 0
    }

    /// The value the client holds for the field when a body or object leaves it out, as a reader
    /// gives it: the constructor's default where the schema writes one, and the empty value of a
    /// string, a container or an object, which the constructors start empty (FACT, the string
    /// and container constructors the schema's types name); `None` otherwise, and for a default
    /// that does not fit the field's type.
    pub fn default_val(&self) -> Option<Val> {
        use FieldType as T;
        let Some(value) = &self.default else {
            return match self.kind {
                T::String => Some(Val::Str(String::new())),
                T::Array | T::Objectarray => Some(Val::List(Vec::new())),
                T::Map | T::Bigmap => Some(Val::Map(Vec::new())),
                T::Stringmap => Some(Val::StrMap(Vec::new())),
                T::Object => Some(Val::Obj(Obj::new())),
                _ => None,
            };
        };
        let int = |value: &serde_norway::Value| match value {
            serde_norway::Value::Number(n) => n.as_i64(),
            serde_norway::Value::String(s) => i64::from_str_radix(s.strip_prefix("0x")?, 16).ok(),
            _ => None,
        };
        let float = |value: &serde_norway::Value| value.as_f64();
        let list = |value: &serde_norway::Value| value.as_sequence().cloned();
        Some(match self.kind {
            T::Int | T::Enum | T::Uint => Val::Int(int(value)?),
            T::Int64 | T::Uint64 => Val::I64(int(value)?),
            T::Bool => Val::Bool(value.as_bool()?),
            T::Float => Val::F32(float(value)? as f32),
            T::Double => Val::F64(float(value)?),
            T::Color => Val::Color(u32::try_from(int(value)?).ok()?),
            T::Vector2 | T::Vector3 | T::Vector4 | T::Quaternion => Val::Floats(
                list(value)?
                    .iter()
                    .map(|v| float(v).map(|f| f as f32))
                    .collect::<Option<_>>()?,
            ),
            T::Coordinate | T::Intpair => {
                Val::Ints(list(value)?.iter().map(int).collect::<Option<_>>()?)
            }
            T::String | T::Formatstring => Val::Str(value.as_str()?.to_owned()),
            _ => return None,
        })
        .filter(|val| crate::body::check_value(self, val, "default").is_ok())
    }
}

/// A container's element.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementDef {
    /// The element's serializer type: a plain array's the tag its constructor passes to the array
    /// property's (FACT, `spikes/protomap/arraytags.py`), `object` in an objectarray or a map;
    /// `unknown` where the exe did not tell.
    #[serde(rename = "type")]
    pub kind: FieldType,
    /// An object element's class.
    #[serde(default)]
    pub class: Option<String>,
    /// The element name the code gives, when no class was read.
    #[serde(default)]
    pub name: Option<String>,
    /// The element's vtable, for an element whose type is unknown or an object element whose class
    /// is.
    #[serde(default)]
    pub vtable: Option<String>,
    /// A polymorphicobject element's category: the client's registry keeps each category's class
    /// names apart (FACT, `ChallengeStatus` registers `quest` as 0x23A's objectives do another), so
    /// f0 names the class `<category>.<name>` of the schema first
    /// ([`Schema::polymorphic_class_in`]).
    #[serde(default)]
    pub category: Option<String>,
}

/// What the schema expects of a value, as the builders write it and the reader reads it: a
/// field's or a container element's type, element and class.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Expect<'s> {
    /// The type, `None` where the schema has none: the value is read by its wire type.
    pub(crate) kind: Option<FieldType>,
    /// A container's element.
    pub(crate) element: Option<&'s ElementDef>,
    /// An object's class.
    pub(crate) class: Option<&'s str>,
    /// A polymorphicobject's category, from its container's element ([`ElementDef::category`]).
    pub(crate) category: Option<&'s str>,
}

impl<'s> Expect<'s> {
    /// What field `def` holds.
    pub(crate) fn field(def: &'s FieldDef) -> Self {
        Self {
            kind: known(def.kind),
            element: def.element.as_ref(),
            class: def.class.as_deref(),
            category: None,
        }
    }

    /// What an element of a container whose element is `def` is.
    pub(crate) fn element(def: Option<&'s ElementDef>) -> Self {
        def.map_or_else(Self::default, |def| Self {
            kind: known(def.kind),
            element: None,
            class: def.class.as_deref(),
            category: def.category.as_deref(),
        })
    }

    /// An object of class `class`.
    pub(crate) fn object(class: &'s str) -> Self {
        Self {
            kind: Some(FieldType::Object),
            element: None,
            class: Some(class),
            category: None,
        }
    }
}

fn known(kind: FieldType) -> Option<FieldType> {
    (kind != FieldType::Unknown).then_some(kind)
}

/// The class whose objects carry an object of another class: f0 names that class and f1 holds the
/// object (FACT, its constructor 0x14088cfb0 and the setter `FUN_14088d190`, which makes f1's
/// object once the name is in). f1's object has every section of the class f0 names, base first.
pub const POLYMORPHIC: &str = "polymorphicobject";

/// The element tag of elements of type `kind` (FACT, `FUN_14091c4e0`, the wire each type tag
/// travels in); `None` for a type the schema does not know.
pub(crate) fn element_of(kind: FieldType) -> Option<binfab::Element> {
    use FieldType as T;
    use binfab::Element;
    Some(match kind {
        T::Int | T::Enum | T::Bool => Element::Scalar(0x0),
        T::Uint => Element::Scalar(0x2),
        T::Float | T::Color => Element::Scalar(0x4),
        T::Int64 | T::Double | T::Uint64 => Element::Scalar(0x6),
        T::String => Element::Scalar(0x8),
        T::Vector2 | T::Vector3 | T::Vector4 | T::Quaternion | T::Coordinate | T::Intpair => {
            Element::Scalar(0xC)
        }
        T::Object => Element::Composite(2),
        T::Objectarray | T::Array | T::Formatstring => Element::Composite(3),
        T::Map => Element::Composite(4),
        T::Custom => Element::Composite(5),
        T::Bigmap => Element::Composite(6),
        T::Stringmap => Element::Composite(7),
        T::Unknown => return None,
    })
}

/// The element tag the client's reader takes in a container field of type `kind` whose element is
/// `element`; `None` where the schema does not say. The array reader `FUN_14091d010` fails the
/// field unless the tag is its element type's ([`element_of`]); the objectarray and map readers
/// take elements only under wire 23, an object's, whatever the element class (FACT, `FUN_14091c9b0`,
/// `FUN_14091c850` and docs/research/protocol-map/encoding.md section 3.1).
pub(crate) fn container_element(
    kind: Option<FieldType>,
    element: Option<&ElementDef>,
) -> Option<binfab::Element> {
    use FieldType as T;
    match kind {
        Some(T::Objectarray | T::Map | T::Bigmap | T::Stringmap) => {
            Some(binfab::Element::Composite(2))
        }
        _ => element.and_then(|def| element_of(def.kind)),
    }
}

/// A serializer type tag (encoding.md section 3), by the name the exe's type table gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    /// Tag 0: a zigzag varint.
    Int,
    /// Tag 1: four bytes.
    Float,
    /// Tag 2: length and bytes.
    String,
    /// Tag 3: eight bytes.
    Int64,
    /// Tag 4: three floats in a fixed array.
    Vector3,
    /// Tag 5: four floats in a fixed array.
    Vector4,
    /// Tag 6: a zigzag varint, true when not zero.
    Bool,
    /// Tag 7: three zigzag ints in a fixed array.
    Coordinate,
    /// Tag 8: an object.
    Object,
    /// Tag 9: a vector of objects.
    Objectarray,
    /// Tag 10: an int-keyed map.
    Map,
    /// Tag 11: a vector of scalars.
    Array,
    /// Tag 12: a pointer: null or an embedded entity.
    Custom,
    /// Tag 13: four bytes, a colour.
    Color,
    /// Tag 14: a zigzag varint.
    Enum,
    /// Tag 15: two floats in a fixed array.
    Vector2,
    /// Tag 16: eight bytes, a double.
    Double,
    /// Tag 17: an int-keyed map with 64-bit keys.
    Bigmap,
    /// Tag 18: an unsigned varint.
    Uint,
    /// Tag 19: two zigzag ints in a fixed array.
    Intpair,
    /// Tag 20: four floats in a fixed array.
    Quaternion,
    /// Tag 21: a string-keyed map.
    Stringmap,
    /// Tag 22: a string, or a vector of strings.
    Formatstring,
    /// Tag 23: eight bytes.
    Uint64,
    /// Not recorded.
    Unknown,
}

/// Why the schema file cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum SchemaError {
    /// The YAML does not parse into the schema's shape.
    #[error("component schema: {0}")]
    Parse(String),
    /// The file names another format.
    #[error("component schema: format {found:?}, expected {FORMAT:?}")]
    Format {
        /// The format the file names.
        found: String,
    },
    /// A wire id is not twice the index, occurs twice, or comes without an index and registration
    /// (wire 0 only does) or with them (wire 0 never does).
    #[error("component schema: component {wire:#x} is listed wrongly ({why})")]
    Component {
        /// The wire id.
        wire: u64,
        /// What is wrong.
        why: &'static str,
    },
    /// A field or element names a class the file does not define.
    #[error("component schema: class {0:?} is used but not defined")]
    MissingClass(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: String,
    build: String,
    components: Vec<ComponentDef>,
    classes: BTreeMap<String, ClassDef>,
}

impl Schema {
    /// The committed schema.
    pub fn get() -> &'static Schema {
        &SCHEMA
    }

    /// Parses a schema file and checks that it hangs together.
    pub fn parse(yaml: &str) -> Result<Self, SchemaError> {
        let file: File =
            serde_norway::from_str(yaml).map_err(|e| SchemaError::Parse(e.to_string()))?;
        if file.format != FORMAT {
            return Err(SchemaError::Format { found: file.format });
        }
        let mut components = BTreeMap::new();
        for component in file.components {
            let wire = component.wire;
            let registered = (component.index, component.registration.as_ref());
            let wrong = match registered {
                (None, None) if wire == wires::ENTITY => None,
                _ if wire == wires::ENTITY => {
                    Some("wire 0 is the entity's own sections, which have no index or registration")
                }
                (Some(index), Some(_)) if index.checked_mul(2) == Some(wire) => None,
                (Some(_), Some(_)) => Some("the wire id is not twice the index"),
                _ => Some("the registry index or the registration is missing"),
            };
            if let Some(why) = wrong {
                return Err(SchemaError::Component { wire, why });
            }
            if components.insert(wire, component).is_some() {
                return Err(SchemaError::Component {
                    wire,
                    why: "listed twice",
                });
            }
        }
        let schema = Self {
            build: file.build,
            components,
            classes: file.classes,
        };
        let sections = schema
            .components
            .values()
            .flat_map(|c| &c.sections)
            .chain(schema.classes.values().flat_map(|c| &c.sections));
        for field in sections.flatten() {
            let named = field
                .class
                .iter()
                .chain(field.element.iter().filter_map(|e| e.class.as_ref()));
            for class in named {
                if !schema.classes.contains_key(class) {
                    return Err(SchemaError::MissingClass(class.clone()));
                }
            }
        }
        Ok(schema)
    }

    /// The build the schema describes.
    pub fn build(&self) -> &str {
        &self.build
    }

    /// The component with this wire id.
    pub fn component(&self, wire: u64) -> Option<&ComponentDef> {
        self.components.get(&wire)
    }

    /// Every component, by wire id.
    pub fn components(&self) -> impl Iterator<Item = &ComponentDef> {
        self.components.values()
    }

    /// The nested class of this name.
    pub fn class(&self, name: &str) -> Option<&ClassDef> {
        self.classes.get(name)
    }

    /// The class a polymorphicobject's f0 names ([`POLYMORPHIC`]), with its name in the schema:
    /// the name itself, or the name in lower case, as the client registers its classes (FACT,
    /// `FUN_140019450` lowers the name it registers `claimprefab` under; the install's claim
    /// files name it `ClaimPrefab`).
    pub fn polymorphic_class(&self, name: &str) -> Option<(&str, &ClassDef)> {
        self.classes
            .get_key_value(name)
            .or_else(|| {
                self.classes
                    .get_key_value(name.to_ascii_lowercase().as_str())
            })
            .map(|(key, def)| (key.as_str(), def))
    }

    /// The class a polymorphicobject's f0 names in `category` ([`ElementDef::category`]): the
    /// class `<category>.<name>` first, then `name` as [`Schema::polymorphic_class`] finds it.
    pub fn polymorphic_class_in(
        &self,
        category: Option<&str>,
        name: &str,
    ) -> Option<(&str, &ClassDef)> {
        category
            .and_then(|category| self.polymorphic_class(&format!("{category}.{name}")))
            .or_else(|| self.polymorphic_class(name))
    }
}

impl ComponentDef {
    /// The field `num` of section `section`.
    pub fn field(&self, section: usize, num: u64) -> Option<&FieldDef> {
        find(&self.sections, section, num)
    }
}

impl ClassDef {
    /// The field `num` of section `section`.
    pub fn field(&self, section: usize, num: u64) -> Option<&FieldDef> {
        find(&self.sections, section, num)
    }
}

fn find(sections: &[Vec<FieldDef>], section: usize, num: u64) -> Option<&FieldDef> {
    sections.get(section)?.iter().find(|f| f.num == num)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_committed_schema_loads_whole() {
        let schema = Schema::get();
        assert_eq!(schema.build(), "STABLE-103-457-A-339204");
        // The 665 registered components, and the player entity's own sections.
        assert_eq!(schema.components().count(), 666);
        assert_eq!(
            schema.components().filter(|c| c.index.is_some()).count(),
            665
        );
        // Health (FACT, symptom.md section 3): field 22 is the current health, a double.
        let health = schema.component(0x02).expect("health");
        assert_eq!(health.index, Some(1));
        assert_eq!(health.registration.as_deref(), Some("client"));
        let current = health.field(0, 22).expect("current health");
        assert_eq!(current.kind, FieldType::Double);
        assert!(!current.never_sent());
        // The stats component's modifiers are ModData objects; field 6 never travels.
        let stats = schema.component(0x0e).expect("stats");
        let modifiers = stats.field(0, 1).expect("modifiers");
        let class = modifiers.element.as_ref().and_then(|e| e.class.as_deref());
        assert_eq!(class, Some("ModData"));
        assert!(schema.class("ModData").is_some());
        assert!(stats.field(0, 6).is_some_and(FieldDef::never_sent));
        // The model rig: a skeleton string and a map of PartAttachment.
        let rig = schema.component(0x50).expect("model rig");
        assert_eq!(rig.field(0, 0).map(|f| f.kind), Some(FieldType::String));
        assert_eq!(rig.field(0, 1).map(|f| f.kind), Some(FieldType::Map));
    }

    #[test]
    fn defaults_read_as_their_fields_take_them() {
        let schema = Schema::get();
        let field = |class: &str, section: usize, num: u64| {
            schema
                .class(class)
                .and_then(|c| c.field(section, num))
                .and_then(FieldDef::default_val)
        };
        // FACT, the constructors of the world definition, the scenario and a zone.
        assert_eq!(field("class_14094d980", 0, 14), Some(Val::Int(-1)));
        assert_eq!(field("class_14094d980", 0, 13), Some(Val::Bool(false)));
        assert_eq!(
            field("class_14094d980", 0, 15),
            Some(Val::Ints(vec![0, 0, 0]))
        );
        assert_eq!(
            field("class_14094d980", 0, 7),
            Some(Val::Str(String::new()))
        );
        assert_eq!(
            field("Scenario", 0, 5),
            Some(Val::Floats(vec![290.0, 290.0]))
        );
        assert_eq!(field("Scenario", 0, 12), Some(Val::F32(1.0)));
        assert_eq!(field("Scenario", 0, 2), Some(Val::List(Vec::new())));
        assert_eq!(
            field("ScenarioObjective", 0, 11),
            Some(Val::Color(0xff2a_c4b1))
        );
        assert_eq!(field("ScenarioObjective", 0, 14), Some(Val::Bool(true)));
        assert_eq!(field("class_14094d980", 0, 8), Some(Val::Obj(Obj::new())));
        // The player's own coordinate, written in hex; an int the schema gives no default.
        let own = schema
            .component(wires::ENTITY)
            .unwrap()
            .field(1, 0)
            .unwrap();
        assert_eq!(
            own.default_val(),
            Some(Val::Ints(vec![0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff]))
        );
        assert_eq!(field("portaldata", 0, 1), None);
        // Every default the file writes reads as its field's type.
        let unread: Vec<(String, u64)> = schema
            .components()
            .map(|c| (format!("{:#x}", c.wire), &c.sections))
            .chain(
                schema
                    .classes
                    .iter()
                    .map(|(name, c)| (name.clone(), &c.sections)),
            )
            .flat_map(|(at, sections)| {
                sections
                    .iter()
                    .flatten()
                    .filter(|f| f.default.is_some() && f.default_val().is_none())
                    .map(move |f| (at.clone(), f.num))
            })
            .collect();
        assert_eq!(unread, []);
    }

    #[test]
    fn every_container_has_its_element_type() {
        // Every plain array and format string of the committed schema has the element type its
        // constructor gives (FACT, spikes/protomap/arraytags.py), every objectarray and map holds
        // objects, so no empty container needs a guessed tag (BuildError::UnknownElement).
        let schema = Schema::get();
        let mut arrays = 0;
        let mut unknown = Vec::new();
        let sections = schema
            .components()
            .map(|c| (format!("{:#x}", c.wire), &c.sections))
            .chain(
                schema
                    .classes
                    .iter()
                    .map(|(name, c)| (name.clone(), &c.sections)),
            );
        for (at, sections) in sections {
            for field in sections.iter().flatten() {
                let container = matches!(
                    field.kind,
                    FieldType::Array
                        | FieldType::Formatstring
                        | FieldType::Objectarray
                        | FieldType::Map
                        | FieldType::Bigmap
                        | FieldType::Stringmap
                );
                if !container {
                    continue;
                }
                arrays += usize::from(matches!(field.kind, FieldType::Array));
                let element = field.element.as_ref().map(|e| e.kind);
                if matches!(element, None | Some(FieldType::Unknown)) {
                    unknown.push((at.clone(), field.num));
                }
                if container_element(Some(field.kind), field.element.as_ref()).is_none() {
                    unknown.push((at.clone(), field.num));
                }
            }
        }
        assert!(arrays > 300, "{arrays}");
        assert_eq!(unknown, []);
    }

    #[test]
    fn bad_files_are_refused() {
        assert!(matches!(
            Schema::parse("format: other/1\nbuild: x\ncomponents: []\nclasses: {}\n"),
            Err(SchemaError::Format { .. })
        ));
        let odd = "format: troveps-components/1\nbuild: x\ncomponents:\n  - wire: 0x3\n    index: 1\n    \
                   registration: shared\n    sections: []\nclasses: {}\n";
        assert!(matches!(
            Schema::parse(odd),
            Err(SchemaError::Component { wire: 3, .. })
        ));
        // Only wire 0, the entity's own sections, comes without a registry index and a
        // registration, and it never comes with them.
        let entry = |wire: &str, registered: &str| {
            format!(
                "format: troveps-components/1\nbuild: x\ncomponents:\n  - wire: {wire}\n{registered}    \
                 sections: []\nclasses: {{}}\n"
            )
        };
        let index = "    index: 0\n    registration: shared\n";
        assert!(Schema::parse(&entry("0x0", "")).is_ok());
        for (wire, registered, refused) in [
            ("0x0", index, 0),
            ("0x0", "    registration: shared\n", 0),
            ("0x2", "", 2),
            ("0x2", "    index: 1\n", 2),
        ] {
            assert!(
                matches!(
                    Schema::parse(&entry(wire, registered)),
                    Err(SchemaError::Component { wire: got, .. }) if got == refused
                ),
                "{wire} {registered:?}"
            );
        }
        let missing = "format: troveps-components/1\nbuild: x\ncomponents:\n  - wire: 0x2\n    index: 1\n    \
                       registration: shared\n    sections:\n      - - {num: 0, type: object, flags: 0x0, class: \
                       Nope}\nclasses: {}\n";
        assert!(matches!(
            Schema::parse(missing),
            Err(SchemaError::MissingClass(name)) if name == "Nope"
        ));
    }
}
