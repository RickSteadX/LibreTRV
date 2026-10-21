//! The in-memory protocol model that the YAML under `protocol/` loads into.
//!
//! Everything here is plain data: the loader in [`crate::load`] builds it and checks its invariants, and the
//! codec and the code generator read it. None of it is secret; key and IV bytes never enter this model, only
//! where to find them and their SHA-256 digests.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Who sends a message type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Client to server.
    C2s,
    /// Server to client.
    S2c,
    /// Both directions.
    Both,
    /// Not known.
    Unknown,
}

/// Which TCP connection carries a message type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Connection {
    /// The auth server connection, which also carries the lobby stage.
    As,
    /// The world connection.
    World,
    /// The short-lived post-login ("mapdata") connection to the world server.
    Mapdata,
    /// Seen on every connection.
    Any,
    /// Not known.
    Unknown,
}

/// How well a statement in a profile is established.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Derived from static analysis or prior art, not yet seen in a capture of this build.
    Inferred,
    /// Confirmed on a capture of this build.
    Confirmed,
}

/// Support level of a profile or schema set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Usable, but built from prior art and static checks; expect corrections once captures exist.
    Provisional,
    /// Verified end to end against this build.
    Supported,
}

/// Where a type id was found and whether a capture confirmed it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Provenance {
    /// Short free-text origin with citation, e.g. `P1/src/utils/proto/type_names.hpp:20`.
    pub source: String,
    /// Little-endian u32 occurrences of the id in the build's `Trove_x64.exe`, when counted.
    pub exe_hits: Option<u32>,
    /// Build ids on which a capture confirmed this entry (empty until then).
    pub verified_on: Vec<String>,
}

/// Whether a type id names a top-level message or one carried inside an envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeScope {
    /// Sent as a whole message with a `[total][type_id]` header.
    TopLevel,
    /// Carried as an inner field sequence of an envelope message (see [`EnvelopeDef`]).
    Inner,
}

/// One entry of a schema set's type table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDef {
    /// SCREAMING_SNAKE_CASE name; also the name of its [`MessageDef`].
    pub name: String,
    /// The 32-bit type id.
    pub id: u32,
    /// Top-level or inner.
    pub scope: TypeScope,
    /// Who sends it.
    pub direction: Direction,
    /// Main connection.
    pub connection: Connection,
    /// Other connections where it was also seen.
    pub also_on: Vec<Connection>,
    /// Origin of the entry.
    pub provenance: Provenance,
    /// Free-text notes.
    pub notes: String,
}

/// Integer width and signedness of an `int` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntType {
    /// Unsigned 8-bit.
    U8,
    /// Unsigned 16-bit.
    U16,
    /// Unsigned 32-bit.
    U32,
    /// Unsigned 64-bit.
    U64,
    /// Signed 8-bit.
    I8,
    /// Signed 16-bit.
    I16,
    /// Signed 32-bit.
    I32,
    /// Signed 64-bit.
    I64,
}

impl IntType {
    /// Smallest value of the type.
    pub fn min(self) -> i128 {
        match self {
            Self::U8 | Self::U16 | Self::U32 | Self::U64 => 0,
            Self::I8 => i8::MIN.into(),
            Self::I16 => i16::MIN.into(),
            Self::I32 => i32::MIN.into(),
            Self::I64 => i64::MIN.into(),
        }
    }

    /// Largest value of the type.
    pub fn max(self) -> i128 {
        match self {
            Self::U8 => u8::MAX.into(),
            Self::U16 => u16::MAX.into(),
            Self::U32 => u32::MAX.into(),
            Self::U64 => u64::MAX.into(),
            Self::I8 => i8::MAX.into(),
            Self::I16 => i16::MAX.into(),
            Self::I32 => i32::MAX.into(),
            Self::I64 => i64::MAX.into(),
        }
    }

    /// Whether `value` fits in the type.
    pub fn contains(self, value: i128) -> bool {
        (self.min()..=self.max()).contains(&value)
    }

    /// Whether the type is signed.
    pub fn is_signed(self) -> bool {
        matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64)
    }

    /// The schema spelling, which is also the Rust primitive name (`u32`, `i64`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
        }
    }
}

impl fmt::Display for IntType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A wire that a sender always uses for an integer field, overriding the value rule.
///
/// The value rule writes 0 as wire 0, 1 as wire 1, negatives as wire 2 and everything else as wire 3. Some
/// senders ignore it for some fields (P1 writes the AUTH_LOGIN account id with tag `0x13`, wire 3, whatever
/// the value), and the schema records that here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ForceWire {
    /// Always wire 3, unsigned varint.
    Varint,
    /// Always wire 2, zigzag varint.
    Zigzag,
}

impl ForceWire {
    /// The wire number.
    pub fn wire(self) -> u8 {
        match self {
            Self::Varint => 3,
            Self::Zigzag => 2,
        }
    }
}

/// How a field's value must be treated in logs, debug output, captures and redaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    /// Not sensitive.
    #[default]
    None,
    /// A credential or session secret (ticket XML, signature, session tokens).
    Secret,
    /// An account identifier.
    AccountId,
    /// Personal data (email, player name).
    Personal,
}

impl Sensitivity {
    /// The schema spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Secret => "secret",
            Self::AccountId => "account_id",
            Self::Personal => "personal",
        }
    }

    /// Whether the value needs any protection.
    pub fn is_sensitive(self) -> bool {
        self != Self::None
    }

    /// The stronger of two marks: `secret` over `account_id` over `personal` over `none`.
    pub fn strongest(self, other: Self) -> Self {
        let rank = |s: Self| match s {
            Self::None => 0,
            Self::Personal => 1,
            Self::AccountId => 2,
            Self::Secret => 3,
        };
        if rank(other) > rank(self) {
            other
        } else {
            self
        }
    }
}

impl fmt::Display for Sensitivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a field holds and therefore which wires it accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    /// An integer: wires 0, 1, 2 or 3 on receipt, the value rule (or [`FieldDef::force_wire`]) on send.
    Int {
        /// Width and signedness.
        ty: IntType,
        /// Optional enum giving names to values.
        enum_name: Option<String>,
    },
    /// A boolean: wire 0 is false, wire 1 is true.
    Bool,
    /// Text in a wire-6 field (UTF-8; P1 only ever sends ASCII).
    String,
    /// Opaque bytes in a wire-6 field.
    Bytes,
    /// A nested field sequence in a wire-6 field, ending with its own `0x0F`, laid out as another message.
    Message {
        /// Name of the nested [`MessageDef`].
        name: String,
    },
    /// A typed blob in a wire-6 field with a layout of its own (see [`BlobDef`]).
    Blob {
        /// Name of the [`BlobDef`].
        codec: String,
    },
    /// The payload of an envelope: an inner field sequence whose schema the envelope's type field selects.
    EnvelopePayload,
    /// A double in a wire-5 field: exactly eight bytes, little-endian IEEE-754.
    F64,
    /// An embedded typed message in a wire-23 field: a varint type id, then that type's field sequence
    /// closed by its own `0x0F`, with no length prefix.
    Struct {
        /// The [`MessageDef`] the struct always is, a type with an id; `None` when the schema does not say
        /// (the type id on the wire then picks it, see [`SchemaSet::embedded_message`]).
        message: Option<String>,
    },
    /// A list in a wire-31 field: a varint count, then that many values tagged with field number 0, with
    /// no terminator.
    List {
        /// What every item holds (any kind but [`FieldKind::EnvelopePayload`]).
        items: Box<FieldKind>,
    },
    /// Wire and type unknown: any wire is accepted and the raw value is kept.
    Any,
}

impl FieldKind {
    /// The schema spelling of the kind.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Int { .. } => "int",
            Self::Bool => "bool",
            Self::String => "string",
            Self::Bytes => "bytes",
            Self::Message { .. } => "message",
            Self::Blob { .. } => "blob",
            Self::EnvelopePayload => "envelope_payload",
            Self::F64 => "f64",
            Self::Struct { .. } => "struct",
            Self::List { .. } => "list",
            Self::Any => "any",
        }
    }

    /// The wire a value of this kind travels as, `None` for integers and booleans (the value rule picks
    /// one of wires 0 to 3) and for [`FieldKind::Any`].
    pub fn wire(&self) -> Option<u8> {
        match self {
            Self::Int { .. } | Self::Bool | Self::Any => None,
            Self::String
            | Self::Bytes
            | Self::Message { .. }
            | Self::Blob { .. }
            | Self::EnvelopePayload => Some(6),
            Self::F64 => Some(5),
            Self::Struct { .. } => Some(23),
            Self::List { .. } => Some(31),
        }
    }

    /// This kind followed by the item kinds of its lists, outermost first: `list of list of int` gives
    /// the outer list, the inner list and `int`.
    pub fn with_items(&self) -> impl Iterator<Item = &FieldKind> {
        std::iter::successors(Some(self), |kind| match kind {
            Self::List { items } => Some(items.as_ref()),
            _ => None,
        })
    }

    /// Whether the kind travels as wire 6.
    pub fn is_length_delimited(&self) -> bool {
        matches!(
            self,
            Self::String
                | Self::Bytes
                | Self::Message { .. }
                | Self::Blob { .. }
                | Self::EnvelopePayload
        )
    }
}

/// A fixed value a field always carried, in prior art or in a capture (the field's notes say which).
///
/// Decoders do not reject other values (they only flag them); encoders use the constant as the default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstValue {
    /// Integer constant (fits the field's [`IntType`]).
    Int(i128),
    /// Boolean constant.
    Bool(bool),
    /// String constant.
    Str(String),
    /// Bytes constant (written in hex in the YAML).
    Bytes(Vec<u8>),
}

impl fmt::Display for ConstValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(v) => write!(f, "{v}"),
            Self::Bool(v) => write!(f, "{v}"),
            Self::Str(v) => write!(f, "{v:?}"),
            Self::Bytes(v) => {
                f.write_str("0x")?;
                v.iter().try_for_each(|b| write!(f, "{b:02x}"))
            }
        }
    }
}

/// One numbered field of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDef {
    /// Field number.
    pub num: u32,
    /// snake_case name.
    pub name: String,
    /// What it holds.
    pub kind: FieldKind,
    /// Wire the sender always uses for this integer field, if it ignores the value rule.
    pub force_wire: Option<ForceWire>,
    /// May be absent.
    pub optional: bool,
    /// May occur several times; each occurrence is one element.
    pub repeated: bool,
    /// The value the field always carried, in prior art or in a capture.
    pub const_value: Option<ConstValue>,
    /// Sensitivity of the value.
    pub sensitive: Sensitivity,
    /// Free text such as a chat line rather than a name or another identifier (only on `personal`
    /// strings). Redaction replaces it where it is marked, but searches for copies of it elsewhere only
    /// when it is specific enough: a short line is often a common word that also occurs in unrelated data.
    pub free_text: bool,
    /// Free-text notes.
    pub notes: String,
}

/// A field that prior art describes without a field number (for example "the third parsed field").
///
/// Kept for documentation only; codecs never match on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnnumberedField {
    /// snake_case name.
    pub name: String,
    /// What it holds, as far as known.
    pub kind: FieldKind,
    /// Free-text notes, including where it sits.
    pub notes: String,
}

/// Envelope description: a message whose payload field carries an inner field sequence and whose type field
/// names the inner type, from the same id space as top-level types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvelopeDef {
    /// Number of the [`FieldKind::EnvelopePayload`] field.
    pub payload_field: u32,
    /// Number of the integer field holding the inner type id.
    pub type_field: u32,
    /// Names of the inner types (scope [`TypeScope::Inner`]) this envelope can carry.
    pub inner: Vec<String>,
}

/// A byte-exact example of a whole top-level message, used as documentation and as a test fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    /// The bytes, header included.
    pub bytes: Vec<u8>,
    /// What the example shows. Example values are always fake placeholders.
    pub note: String,
    /// Whether a schema-driven decode of the example reports no anomaly.
    pub clean: bool,
}

/// How a message definition is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageRole {
    /// A top-level type with this id.
    TopLevel(u32),
    /// An inner type with this id, carried by one or more envelopes.
    Inner(u32),
    /// A nested field sequence without an id, used by `message` fields.
    Struct,
}

/// The field layout of one message, inner message or nested struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageDef {
    /// SCREAMING_SNAKE_CASE name; equals the [`TypeDef`] name unless the role is [`MessageRole::Struct`].
    pub name: String,
    /// Role in the set.
    pub role: MessageRole,
    /// Numbered fields in ascending order.
    pub fields: Vec<FieldDef>,
    /// Fields known from prior art but without a number (documentation only).
    pub unnumbered_fields: Vec<UnnumberedField>,
    /// Present when this message is an envelope.
    pub envelope: Option<EnvelopeDef>,
    /// Sensitivity applied to every field this definition does not name (and to repeats of named
    /// non-repeated fields): used where a message's whole content is a session secret of unknown layout.
    pub unknown_fields_sensitive: Sensitivity,
    /// Byte-exact examples (top-level messages only).
    pub examples: Vec<Example>,
    /// Free-text notes.
    pub notes: String,
    /// Citations.
    pub cite: String,
    /// File the definition was loaded from.
    pub file: PathBuf,
}

impl MessageDef {
    /// The field with number `num`.
    pub fn field(&self, num: u32) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.num == num)
    }

    /// The field named `name`.
    pub fn field_by_name(&self, name: &str) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// The type id, unless this is a struct.
    pub fn type_id(&self) -> Option<u32> {
        match self.role {
            MessageRole::TopLevel(id) | MessageRole::Inner(id) => Some(id),
            MessageRole::Struct => None,
        }
    }
}

/// Byte transform applied before a blob's own layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlobTransform {
    /// zlib-wrapped DEFLATE (RFC 1950).
    Zlib,
}

/// A part of a blob that a codec finds by the blob's layout, so that a mark can name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobPart {
    /// The name of an entity laid out as `[kind u8][zigzag id][uleb length][component*]`: the string of
    /// field 2 in the second section of component 0, the first component (S1,
    /// docs/research/s1-gameplay-messages.md section 12.2).
    EntityName,
}

impl BlobPart {
    /// The schema spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EntityName => "entity_name",
        }
    }
}

impl fmt::Display for BlobPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A mark on a part of a blob: decoders and the redactor treat that part as a value with this mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobMark {
    /// Which part.
    pub part: BlobPart,
    /// Its sensitivity (never [`Sensitivity::None`]).
    pub sensitive: Sensitivity,
    /// Free-text notes.
    pub notes: String,
}

/// A typed blob layout carried inside a wire-6 field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobDef {
    /// UpperCamelCase codec name.
    pub name: String,
    /// Layout description.
    pub layout: String,
    /// Enum naming the blob's tags or kinds, if any.
    pub enum_name: Option<String>,
    /// For transformed blobs: the blob layout of the transformed bytes.
    pub wraps: Option<String>,
    /// Transform applied to the field bytes before `wraps` applies.
    pub transform: Option<BlobTransform>,
    /// Marks on parts of the layout (a blob that wraps another takes the marks of the one it wraps).
    pub marks: Vec<BlobMark>,
    /// Free-text notes.
    pub notes: String,
    /// Citations.
    pub cite: String,
}

/// One named value of an enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumValue {
    /// snake_case name.
    pub name: String,
    /// The value.
    pub value: i128,
    /// Free-text notes.
    pub notes: String,
}

/// Names for the values of an integer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumDef {
    /// snake_case name.
    pub name: String,
    /// Integer type of the values.
    pub repr: IntType,
    /// Values in ascending order.
    pub values: Vec<EnumValue>,
    /// Free-text notes.
    pub notes: String,
    /// Citations.
    pub cite: String,
}

impl EnumDef {
    /// Name of `value`, if the enum has one.
    pub fn name_of(&self, value: i128) -> Option<&str> {
        self.values
            .iter()
            .find(|v| v.value == value)
            .map(|v| v.name.as_str())
    }
}

/// Metadata of a schema set (`schema.yaml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetMeta {
    /// Set name; equals the directory name.
    pub name: String,
    /// One-paragraph description.
    pub description: String,
    /// Support level.
    pub status: Status,
    /// Where the set comes from.
    pub source: String,
    /// Free-text notes.
    pub notes: String,
}

/// A loaded, validated schema set: type table, message layouts, blobs and enums.
#[derive(Debug, Clone)]
pub struct SchemaSet {
    pub(crate) meta: SetMeta,
    pub(crate) dir: PathBuf,
    pub(crate) types: BTreeMap<String, TypeDef>,
    pub(crate) messages: BTreeMap<String, MessageDef>,
    pub(crate) blobs: BTreeMap<String, BlobDef>,
    pub(crate) enums: BTreeMap<String, EnumDef>,
    pub(crate) top_by_id: BTreeMap<u32, String>,
    /// The first inner type by name for each id.
    pub(crate) inner_by_id: BTreeMap<u32, String>,
}

impl SchemaSet {
    /// The set name, e.g. `p1-103-453`.
    pub fn name(&self) -> &str {
        &self.meta.name
    }

    /// Metadata from `schema.yaml`.
    pub fn meta(&self) -> &SetMeta {
        &self.meta
    }

    /// Directory the set was loaded from.
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Top-level types, sorted by name.
    pub fn types(&self) -> impl Iterator<Item = &TypeDef> {
        self.types
            .values()
            .filter(|t| t.scope == TypeScope::TopLevel)
    }

    /// Inner types, sorted by name.
    pub fn inner_types(&self) -> impl Iterator<Item = &TypeDef> {
        self.types.values().filter(|t| t.scope == TypeScope::Inner)
    }

    /// The top-level type with id `id`.
    pub fn type_by_id(&self, id: u32) -> Option<&TypeDef> {
        self.top_by_id
            .get(&id)
            .and_then(|name| self.types.get(name))
    }

    /// The top-level or inner type named `name`.
    pub fn type_by_name(&self, name: &str) -> Option<&TypeDef> {
        self.types.get(name)
    }

    /// Every message definition (top-level, inner and structs), sorted by name.
    pub fn messages(&self) -> impl Iterator<Item = &MessageDef> {
        self.messages.values()
    }

    /// The message definition named `name`.
    pub fn message(&self, name: &str) -> Option<&MessageDef> {
        self.messages.get(name)
    }

    /// The message definition of the top-level type with id `id`.
    pub fn message_by_id(&self, id: u32) -> Option<&MessageDef> {
        self.top_by_id
            .get(&id)
            .and_then(|name| self.messages.get(name))
    }

    /// The message definition a wire-23 struct with type id `id` decodes as when its field does not
    /// name one: the top-level type with that id, else the inner type with that id (the first by name
    /// when several share it). One type id names one message class wherever it travels (INFERRED from
    /// S1, docs/research/s1-gameplay-messages.md section 8.4).
    pub fn embedded_message(&self, id: u32) -> Option<&MessageDef> {
        self.top_by_id
            .get(&id)
            .or_else(|| self.inner_by_id.get(&id))
            .and_then(|name| self.messages.get(name))
    }

    /// The inner type with id `id` among those `envelope` carries.
    pub fn inner_type(&self, envelope: &EnvelopeDef, id: u32) -> Option<&TypeDef> {
        envelope
            .inner
            .iter()
            .filter_map(|name| self.types.get(name))
            .find(|t| t.id == id)
    }

    /// The message definition of the inner type with id `id` among those `envelope` carries.
    pub fn inner_message(&self, envelope: &EnvelopeDef, id: u32) -> Option<&MessageDef> {
        self.inner_type(envelope, id)
            .and_then(|t| self.messages.get(&t.name))
    }

    /// Blob codecs, sorted by name.
    pub fn blobs(&self) -> impl Iterator<Item = &BlobDef> {
        self.blobs.values()
    }

    /// The blob codec named `name`.
    pub fn blob(&self, name: &str) -> Option<&BlobDef> {
        self.blobs.get(name)
    }

    /// Enums, sorted by name.
    pub fn enums(&self) -> impl Iterator<Item = &EnumDef> {
        self.enums.values()
    }

    /// The enum named `name`.
    pub fn enum_def(&self, name: &str) -> Option<&EnumDef> {
        self.enums.get(name)
    }

    /// The marks a blob codec puts on parts of its layout, following `wraps` (at most as many steps as
    /// there are codecs, so a cycle the loader refused cannot loop).
    pub fn blob_marks(&self, codec: &str) -> &[BlobMark] {
        let mut current = self.blobs.get(codec);
        for _ in 0..=self.blobs.len() {
            match current {
                Some(blob) if !blob.marks.is_empty() => return &blob.marks,
                Some(blob) => current = blob.wraps.as_deref().and_then(|w| self.blobs.get(w)),
                None => break,
            }
        }
        &[]
    }

    /// Whether a field sequence laid out as `def` can carry a sensitive value: a marked field, sensitive
    /// unknown fields, a marked blob part, or a nested struct, embedded struct, list item or envelope inner
    /// type that can. Codecs use it to decide what to do with bytes that should follow `def` but do not
    /// parse.
    pub fn holds_sensitive(&self, def: &MessageDef) -> bool {
        self.strongest_sensitivity(def).is_sensitive()
    }

    /// The strongest mark ([`Sensitivity::strongest`]) a field sequence laid out as `def` can carry,
    /// counting the same places as [`SchemaSet::holds_sensitive`].
    pub fn strongest_sensitivity(&self, def: &MessageDef) -> Sensitivity {
        let mut strongest = Sensitivity::None;
        let mut seen = BTreeSet::new();
        let mut pending = vec![def];
        while let Some(def) = pending.pop() {
            if !seen.insert(def.name.as_str()) {
                continue;
            }
            strongest = strongest.strongest(def.unknown_fields_sensitive);
            for field in &def.fields {
                strongest = strongest.strongest(field.sensitive);
            }
            for kind in def.fields.iter().flat_map(|f| f.kind.with_items()) {
                match kind {
                    FieldKind::Message { name }
                    | FieldKind::Struct {
                        message: Some(name),
                    } => pending.extend(self.messages.get(name)),
                    FieldKind::EnvelopePayload => {
                        if let Some(env) = &def.envelope {
                            pending.extend(env.inner.iter().filter_map(|n| self.messages.get(n)));
                        }
                    }
                    FieldKind::Blob { codec } => {
                        for mark in self.blob_marks(codec) {
                            strongest = strongest.strongest(mark.sensitive);
                        }
                    }
                    _ => {}
                }
            }
        }
        strongest
    }
}

/// The cipher of the frame layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Cipher {
    /// AES-128 in CFB mode with 128-bit feedback, one continuous stream per direction per connection.
    #[serde(rename = "aes-128-cfb128")]
    Aes128Cfb128,
}

impl Cipher {
    /// Key length in bytes.
    pub fn key_len(self) -> u32 {
        match self {
            Self::Aes128Cfb128 => 16,
        }
    }

    /// IV length in bytes.
    pub fn iv_len(self) -> u32 {
        match self {
            Self::Aes128Cfb128 => 16,
        }
    }
}

/// Padding applied to each frame body before encryption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Padding {
    /// ANSI X9.23-style padding to a 16-byte multiple (zeros, then the pad length; always 1 to 16 bytes).
    #[serde(rename = "x923-16")]
    X923Block16,
}

/// Compression of flag-1 frame bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Compression {
    /// One continuous zlib stream per connection per direction, each chunk ending in a sync flush.
    #[serde(rename = "zlib-per-direction-sync-flush")]
    ZlibPerDirectionSyncFlush,
}

/// Where key material is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeySource {
    /// A file of the user's game install, at a fixed offset.
    Exe,
}

/// Location and digest of a key or IV. Never the bytes themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyLocation {
    /// Where to read it.
    pub source: KeySource,
    /// File relative to the install directory (the `Live` folder), e.g. `Trove_x64.exe`.
    pub file: String,
    /// File offset.
    pub offset: u64,
    /// Length in bytes.
    pub len: u32,
    /// Lowercase hex SHA-256 of the bytes.
    pub sha256: String,
}

/// Frame-layer parameters of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framing {
    /// Cipher.
    pub cipher: Cipher,
    /// Padding.
    pub padding: Padding,
    /// Compression.
    pub compression: Compression,
    /// AES key location.
    pub key: KeyLocation,
    /// IV location.
    pub iv: KeyLocation,
    /// How well the framing is established for this build.
    pub status: Confidence,
    /// Free-text notes.
    pub notes: String,
}

/// The version-check string the client sends in field 0 of both handshakes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionCheck {
    /// The string, e.g. `STABLE-103-455`.
    pub value: String,
    /// How well it is established.
    pub status: Confidence,
    /// How it is derived from the build.
    pub rule: String,
}

/// The message type registry of a build's exe: ids registered with the shared message base constructor that
/// the schema set does not name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeRegistry {
    /// How the registry was obtained.
    pub source: String,
    /// Number of distinct registered ids, named and unnamed.
    pub total: u32,
    /// Unnamed registered ids and their little-endian hit counts in the exe.
    pub unnamed: BTreeMap<u32, u32>,
}

/// A client build: fingerprints, version check, framing and the schema set it speaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Build id, e.g. `STABLE-103-455-A-339046`; equals the file stem.
    pub build: String,
    /// First line of the install's `manifest.txt`, without the `version ` prefix.
    pub manifest_version: String,
    /// Support level.
    pub status: Status,
    /// Name of the schema set.
    pub schema_set: String,
    /// Install files (relative to the `Live` folder) and their lowercase hex SHA-256 digests.
    pub executables: BTreeMap<String, String>,
    /// Handshake version string.
    pub version_check: VersionCheck,
    /// Frame layer.
    pub framing: Framing,
    /// Message type registry of the exe, when extracted.
    pub exe_registry: Option<ExeRegistry>,
    /// Free-text notes.
    pub notes: String,
    /// File the profile was loaded from.
    pub file: PathBuf,
}

/// The version-check string a build sends, derived from its manifest version: the first three dash-separated
/// parts, upper-cased (`STABLE-103-455-A-339046` gives `STABLE-103-455`).
///
/// This is the rule read from the 103-455 exe's static initializer (format `{0}-{1}-{2}` over the upper-cased
/// branch, the major and the minor; docs/research/s2-static-exe-check.md section 3). It is INFERRED until a
/// capture confirms it. Returns `None` when the version has fewer than three parts.
pub fn derive_version_check(manifest_version: &str) -> Option<String> {
    let mut parts = manifest_version.trim().split('-');
    let branch = parts.next().filter(|p| !p.is_empty())?;
    let major = parts.next().filter(|p| !p.is_empty())?;
    let minor = parts.next().filter(|p| !p.is_empty())?;
    Some(format!(
        "{}-{}-{}",
        branch.to_ascii_uppercase(),
        major,
        minor
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_check_rule() {
        assert_eq!(
            derive_version_check("STABLE-103-455-A-339046").as_deref(),
            Some("STABLE-103-455")
        );
        assert_eq!(
            derive_version_check("stable-103-265-b-312640").as_deref(),
            Some("STABLE-103-265")
        );
        assert_eq!(derive_version_check("STABLE-103"), None);
        assert_eq!(derive_version_check(""), None);
    }

    #[test]
    fn int_ranges() {
        assert!(IntType::U32.contains(u32::MAX.into()));
        assert!(!IntType::U32.contains(-1));
        assert!(IntType::I64.contains(i64::MIN.into()));
        assert!(!IntType::I8.contains(128));
        assert_eq!(IntType::U64.max(), u64::MAX as i128);
    }
}
