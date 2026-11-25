//! Declarative protocol description: build profiles, schema sets, type tables and message field maps loaded
//! from the `protocol/` YAML.
//!
//! Layout (see `protocol/README.md` for the full format reference):
//!
//! ```text
//! protocol/
//!   profiles/<BUILD>.yaml            build fingerprints, version check, framing, schema set
//!   schemas/<set>/schema.yaml        set metadata
//!   schemas/<set>/types.yaml         top-level type table: name -> id, direction, connection, provenance
//!   schemas/<set>/inner_types.yaml   types carried inside envelopes (same id space)
//!   schemas/<set>/messages/*.yaml    field layouts, one message per mapping key
//!   schemas/<set>/enums/*.yaml       named integer values
//!   schemas/<set>/blobs.yaml         layouts of typed blobs inside wire-6 fields
//!   schemas/<set>/netevents.yaml     net events by name: handling component, parameter lists
//! ```
//!
//! [`Catalog::load`] reads and validates all of it. This crate is model and loader only; the wire codec is
//! `libretrv-codec` and the Rust code generator is `libretrv-proto-gen`.

mod catalog;
mod error;
mod load;
mod model;
mod yaml;

pub use catalog::Catalog;
pub use error::{Issue, LoadError};
pub use model::{
    BlobDef, BlobMark, BlobPart, BlobTransform, Cipher, Compression, Confidence, Connection,
    ConstValue, DefaultValue, Direction, EnumDef, EnumValue, EnvelopeDef, Example, ExeProvenance,
    ExeRegistry, FieldDef, FieldKind, ForceWire, Framing, IntType, KeyLocation, KeySource,
    MessageDef, MessageRole, NetEventDef, Padding, ParamKind, Profile, Provenance, SchemaSet,
    Sensitivity, SetMeta, Status, TypeDef, TypeScope, UnnumberedField, VersionCheck,
    derive_version_check,
};

/// Formats a type id the way the YAML spells it: `0x` and eight upper-case hex digits.
pub fn format_type_id(id: u32) -> String {
    format!("0x{id:08X}")
}

/// Parses a type id spelled as in the YAML (`0x` and eight hex digits).
pub fn parse_type_id(text: &str) -> Option<u32> {
    load::parse_type_id(text.trim())
}
