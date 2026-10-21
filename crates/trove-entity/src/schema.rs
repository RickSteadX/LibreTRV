//! The component schema: `protocol/components/p1-103-457.yaml`, read once from the copy built into
//! this crate.
//!
//! Each component is a reflected class of the client. Its body is one section per class in the
//! visitor chain, each closed by END, and each section lists fields by number with a serializer type
//! tag (docs/research/protocol-map/encoding.md section 3). The flag word marks fields that never
//! travel (bit 0x1) and fields only the owner gets (bit 0x2). A field a body leaves out keeps the
//! constructor's default (FACT, the reader in encoding.md section 3), so a body built here carries
//! only the fields its builder sets.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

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

/// One component class.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentDef {
    /// The wire id: twice the registry index.
    pub wire: u64,
    /// The registry index.
    pub index: u64,
    /// The registration the client uses: `client`, `shared`, `third` or `none`.
    pub registration: String,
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
}

/// A container's element.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementDef {
    /// The element's serializer type; `unknown` where the registry did not record it (plain arrays).
    #[serde(rename = "type")]
    pub kind: FieldType,
    /// An object element's class.
    #[serde(default)]
    pub class: Option<String>,
    /// The element name the code gives, when no class was read.
    #[serde(default)]
    pub name: Option<String>,
    /// The element's vtable, for an element whose type is unknown.
    #[serde(default)]
    pub vtable: Option<String>,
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
    /// A wire id is not twice the index, or occurs twice.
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
            if wire != component.index * 2 {
                return Err(SchemaError::Component {
                    wire,
                    why: "the wire id is not twice the index",
                });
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
        assert_eq!(schema.components().count(), 665);
        // Health (FACT, symptom.md section 3): field 22 is the current health, a double.
        let health = schema.component(0x02).expect("health");
        assert_eq!(health.index, 1);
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
        let missing = "format: troveps-components/1\nbuild: x\ncomponents:\n  - wire: 0x2\n    index: 1\n    \
                       registration: shared\n    sections:\n      - - {num: 0, type: object, flags: 0x0, class: \
                       Nope}\nclasses: {}\n";
        assert!(matches!(
            Schema::parse(missing),
            Err(SchemaError::MissingClass(name)) if name == "Nope"
        ));
    }
}
