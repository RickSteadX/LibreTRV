//! Serde shapes of the YAML files under `protocol/`. These mirror the files one to one; [`crate::load`] turns
//! them into the validated model.

use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, Visitor};

use crate::model::{
    BlobPart, BlobTransform, Cipher, Compression, Confidence, Connection, Direction, ForceWire,
    IntType, KeySource, Padding, Sensitivity, Status,
};

/// A YAML mapping kept in file order, rejecting duplicate keys (serde's map impls silently keep the last).
#[derive(Debug)]
pub(crate) struct OrderedMap<V>(pub(crate) Vec<(String, V)>);

impl<'de, V: Deserialize<'de>> Deserialize<'de> for OrderedMap<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor<V>(PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for MapVisitor<V> {
            type Value = OrderedMap<V>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a mapping")
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                // An empty file or `key:` with nothing after it.
                Ok(OrderedMap(Vec::new()))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries: Vec<(String, V)> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    if entries.iter().any(|(k, _)| *k == key) {
                        return Err(de::Error::custom(format_args!("duplicate key `{key}`")));
                    }
                    let value = map.next_value()?;
                    entries.push((key, value));
                }
                Ok(OrderedMap(entries))
            }
        }

        deserializer.deserialize_any(MapVisitor(PhantomData))
    }
}

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

/// `schemas/<set>/schema.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetDoc {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: String,
    pub(crate) status: Status,
    #[serde(default)]
    pub(crate) source: String,
    #[serde(default)]
    pub(crate) notes: String,
}

/// `provenance:` of a type entry.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProvenanceDoc {
    pub(crate) source: String,
    #[serde(default)]
    pub(crate) exe_hits: Option<u32>,
    #[serde(default)]
    pub(crate) verified_on: Vec<String>,
    #[serde(default)]
    pub(crate) exe: Option<ExeProvenanceDoc>,
}

/// `provenance.exe:` of a type entry: addresses in the build's exe, each `0x` and 1 to 16 hex digits.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExeProvenanceDoc {
    #[serde(default)]
    pub(crate) ctor: Option<String>,
    #[serde(default)]
    pub(crate) vtable: Option<String>,
    #[serde(default)]
    pub(crate) struct_vtable: Option<String>,
    #[serde(default)]
    pub(crate) schema_builder: Option<String>,
    #[serde(default)]
    pub(crate) handlers: Vec<String>,
    #[serde(default)]
    pub(crate) builders: Vec<String>,
}

/// One entry of `types.yaml` or `inner_types.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TypeDoc {
    pub(crate) id: String,
    pub(crate) direction: Direction,
    pub(crate) connection: Connection,
    #[serde(default)]
    pub(crate) also_on: Vec<Connection>,
    pub(crate) provenance: ProvenanceDoc,
    #[serde(default)]
    pub(crate) notes: String,
}

/// Field kinds as spelled in YAML.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KindDoc {
    Int,
    Bool,
    String,
    Bytes,
    Message,
    Blob,
    EnvelopePayload,
    F32,
    F64,
    Byte,
    Result,
    Struct,
    List,
    Any,
}

/// `items:` of a list field: the kind every item holds, with its attributes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ItemsDoc {
    pub(crate) kind: KindDoc,
    #[serde(default)]
    pub(crate) int: Option<IntType>,
    #[serde(default)]
    pub(crate) message: Option<String>,
    #[serde(default)]
    pub(crate) codec: Option<String>,
    #[serde(default, rename = "enum")]
    pub(crate) enum_name: Option<String>,
    #[serde(default)]
    pub(crate) items: Option<Box<ItemsDoc>>,
}

/// One numbered field.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FieldDoc {
    pub(crate) num: u32,
    pub(crate) name: String,
    pub(crate) kind: KindDoc,
    #[serde(default)]
    pub(crate) int: Option<IntType>,
    #[serde(default)]
    pub(crate) message: Option<String>,
    #[serde(default)]
    pub(crate) codec: Option<String>,
    #[serde(default, rename = "enum")]
    pub(crate) enum_name: Option<String>,
    #[serde(default)]
    pub(crate) items: Option<ItemsDoc>,
    #[serde(default)]
    pub(crate) force_wire: Option<ForceWire>,
    #[serde(default)]
    pub(crate) optional: bool,
    #[serde(default)]
    pub(crate) repeated: bool,
    #[serde(default, rename = "const")]
    pub(crate) const_value: Option<serde_norway::Value>,
    #[serde(default)]
    pub(crate) default: Option<serde_norway::Value>,
    #[serde(default)]
    pub(crate) sensitive: Sensitivity,
    #[serde(default)]
    pub(crate) free_text: bool,
    #[serde(default)]
    pub(crate) notes: String,
}

/// A field without a number (documentation only).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnnumberedDoc {
    pub(crate) name: String,
    pub(crate) kind: KindDoc,
    #[serde(default)]
    pub(crate) int: Option<IntType>,
    #[serde(default)]
    pub(crate) message: Option<String>,
    #[serde(default)]
    pub(crate) codec: Option<String>,
    #[serde(default)]
    pub(crate) items: Option<ItemsDoc>,
    #[serde(default)]
    pub(crate) notes: String,
}

/// `envelope:` of a message.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EnvelopeDoc {
    pub(crate) payload_field: u32,
    pub(crate) type_field: u32,
    pub(crate) inner: Vec<String>,
}

/// One byte-exact example.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExampleDoc {
    pub(crate) hex: String,
    #[serde(default)]
    pub(crate) note: String,
    #[serde(default = "default_true")]
    pub(crate) clean: bool,
}

fn default_true() -> bool {
    true
}

/// One entry of a `messages/*.yaml` file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MessageDoc {
    #[serde(default)]
    pub(crate) fields: Vec<FieldDoc>,
    #[serde(default)]
    pub(crate) unnumbered_fields: Vec<UnnumberedDoc>,
    #[serde(default)]
    pub(crate) envelope: Option<EnvelopeDoc>,
    #[serde(default)]
    pub(crate) unknown_fields_sensitive: Sensitivity,
    #[serde(default)]
    pub(crate) examples: Vec<ExampleDoc>,
    #[serde(default)]
    pub(crate) notes: String,
    #[serde(default)]
    pub(crate) cite: String,
}

/// One entry of `marks:` in `blobs.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BlobMarkDoc {
    pub(crate) part: BlobPart,
    pub(crate) sensitive: Sensitivity,
    #[serde(default)]
    pub(crate) notes: String,
}

/// One entry of `blobs.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BlobDoc {
    pub(crate) layout: String,
    #[serde(default, rename = "enum")]
    pub(crate) enum_name: Option<String>,
    #[serde(default)]
    pub(crate) wraps: Option<String>,
    #[serde(default)]
    pub(crate) transform: Option<BlobTransform>,
    #[serde(default)]
    pub(crate) marks: Vec<BlobMarkDoc>,
    #[serde(default)]
    pub(crate) notes: String,
    #[serde(default)]
    pub(crate) cite: String,
}

/// One entry of `netevents.yaml`, keyed by the event name: each parameter list a list of kind words
/// ([`crate::model::ParamKind`]).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NetEventDoc {
    #[serde(default)]
    pub(crate) component: Option<u32>,
    #[serde(default)]
    pub(crate) params_handled: Vec<Vec<String>>,
    #[serde(default)]
    pub(crate) params_sent: Vec<Vec<String>>,
    #[serde(default)]
    pub(crate) notes: String,
}

/// One value of an enum: either a bare integer or a mapping with notes.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum EnumValueDoc {
    Bare(i64),
    Full(EnumValueFullDoc),
}

/// The mapping form of an enum value (a separate struct so that unknown keys are rejected).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EnumValueFullDoc {
    pub(crate) value: i64,
    #[serde(default)]
    pub(crate) notes: String,
}

/// One entry of an `enums/*.yaml` file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EnumDoc {
    pub(crate) repr: IntType,
    pub(crate) values: OrderedMap<EnumValueDoc>,
    #[serde(default)]
    pub(crate) notes: String,
    #[serde(default)]
    pub(crate) cite: String,
}

/// `version_check:` of a profile.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VersionCheckDoc {
    pub(crate) value: String,
    pub(crate) status: Confidence,
    pub(crate) rule: String,
}

/// `framing.key` / `framing.iv` of a profile.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyLocationDoc {
    pub(crate) source: KeySource,
    pub(crate) file: String,
    pub(crate) offset: String,
    pub(crate) len: u32,
    pub(crate) sha256: String,
}

/// `framing:` of a profile.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FramingDoc {
    pub(crate) cipher: Cipher,
    pub(crate) padding: Padding,
    pub(crate) compression: Compression,
    pub(crate) key: KeyLocationDoc,
    pub(crate) iv: KeyLocationDoc,
    pub(crate) status: Confidence,
    #[serde(default)]
    pub(crate) notes: String,
}

/// `exe_registry:` of a profile.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExeRegistryDoc {
    pub(crate) source: String,
    pub(crate) total: u32,
    pub(crate) unnamed: OrderedMap<u32>,
}

/// `profiles/<build>.yaml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileDoc {
    pub(crate) build: String,
    pub(crate) manifest_version: String,
    pub(crate) status: Status,
    pub(crate) schema_set: String,
    pub(crate) executables: OrderedMap<String>,
    pub(crate) version_check: VersionCheckDoc,
    pub(crate) framing: FramingDoc,
    #[serde(default)]
    pub(crate) exe_registry: Option<ExeRegistryDoc>,
    #[serde(default)]
    pub(crate) notes: String,
}
