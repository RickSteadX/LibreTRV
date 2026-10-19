//! Schema-driven decoding for tools and logs.
//!
//! [`decode`] never fails: what does not fit the schema is kept and described in
//! [`DecodedMessage::anomalies`]. Values of fields marked sensitive (and of fields that look like tickets or
//! emails) are held in [`Sensitive`], which prints as `<secret N bytes>`, `<account_id>` or
//! `<personal N bytes>` in [`fmt::Display`], [`fmt::Debug`] and JSON alike.
//!
//! [`decode_with`] also enforces [`ParseLimits`]: a message decodes at most `max_fields` fields, its nested
//! ones included, and parses nested sequences down to `max_depth` levels below its body. What lies beyond
//! is reported as an anomaly. A nested sequence the limits stopped is kept as bytes and sealed, whatever
//! it looks like. Read whole, it could hide a value that the unlimited decode, going field by field,
//! seals.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use bytes::Bytes;
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Serialize, Serializer};
use trove_schema::{ConstValue, FieldDef, FieldKind, MessageDef, SchemaSet, Sensitivity};

use crate::limits::{FieldBudget, ParseLimits};
use crate::raw::{self, RawField, RawMessage, RawValue};
use crate::secret::Secret;
use crate::wire::wires;

/// Depth limit for guessing nested sequences inside unknown fields (adversarial input could nest deeply).
const GUESS_DEPTH: usize = 4;

/// Depth limit for schema-driven nesting. Struct fields cannot nest without bound (trove-schema rejects
/// struct cycles), but an envelope may list an inner type that is itself an envelope carrying it again.
const MAX_NESTING: usize = 16;

/// Text longer than this is cut in [`fmt::Display`] output.
const DISPLAY_TEXT_LIMIT: usize = 200;

/// Bytes longer than this are cut in [`fmt::Display`] output.
const DISPLAY_BYTES_LIMIT: usize = 48;

/// A message decoded with a schema set.
#[derive(Clone, Debug)]
pub struct DecodedMessage {
    /// Schema name, `None` when the type id is not in the set.
    pub name: Option<String>,
    /// Type id.
    pub type_id: u32,
    /// Fields the schema names, in wire order (repeats included).
    pub fields: Vec<DecodedField>,
    /// Fields the schema does not name, in wire order.
    pub unknown: Vec<UnknownField>,
    /// Everything that did not fit the schema, with field paths. Inner messages report theirs here too.
    pub anomalies: Vec<String>,
}

/// A field the schema names.
#[derive(Clone, Debug)]
pub struct DecodedField {
    /// Field number.
    pub num: u32,
    /// Field name.
    pub name: String,
    /// The value.
    pub value: DecodedValue,
}

/// A field the schema does not name.
#[derive(Clone, Debug)]
pub struct UnknownField {
    /// Field number.
    pub num: u32,
    /// Wire.
    pub wire: u8,
    /// The value, as far as it can be guessed.
    pub value: DecodedValue,
}

/// A decoded value.
#[derive(Clone, Debug)]
pub enum DecodedValue {
    /// An integer.
    Int(i128),
    /// An integer with an enum.
    Enum {
        /// The value.
        value: i128,
        /// Its name, if the enum has one.
        name: Option<String>,
    },
    /// A boolean.
    Bool(bool),
    /// UTF-8 text.
    Text(String),
    /// Opaque bytes.
    Bytes(Bytes),
    /// A typed blob (kept as bytes).
    Blob {
        /// Codec name.
        codec: String,
        /// The bytes.
        bytes: Bytes,
    },
    /// A nested struct.
    Struct {
        /// Struct name.
        name: String,
        /// Its named fields.
        fields: Vec<DecodedField>,
        /// Its unknown fields.
        unknown: Vec<UnknownField>,
    },
    /// An envelope's inner message.
    Inner(Box<DecodedMessage>),
    /// An unknown wire-6 value that parses as a field sequence (a guess).
    Fields(Vec<UnknownField>),
    /// A raw value: kind `any`, an unknown integer, or a value whose wire does not fit its kind.
    Raw(RawValue),
    /// A sensitive value, never shown.
    Sensitive(Sensitive),
}

#[derive(Clone)]
enum SensitiveValue {
    Int(i128),
    Text(Secret<String>),
    Bytes(Secret<Vec<u8>>),
    Other,
}

/// A sensitive value: kept for code that needs it ([`Sensitive::expose_int`] and friends), never printed.
#[derive(Clone)]
pub struct Sensitive {
    class: Sensitivity,
    value: SensitiveValue,
}

impl Sensitive {
    /// Why the value is sensitive.
    pub fn class(&self) -> Sensitivity {
        self.class
    }

    /// Length in bytes of a text or bytes value (`None` for integers).
    pub fn byte_len(&self) -> Option<usize> {
        match &self.value {
            SensitiveValue::Text(t) => Some(t.len()),
            SensitiveValue::Bytes(b) => Some(b.len()),
            SensitiveValue::Int(_) | SensitiveValue::Other => None,
        }
    }

    /// The integer, if it is one.
    pub fn expose_int(&self) -> Option<i128> {
        match &self.value {
            SensitiveValue::Int(v) => Some(*v),
            _ => None,
        }
    }

    /// The text, if it is text.
    pub fn expose_text(&self) -> Option<&str> {
        match &self.value {
            SensitiveValue::Text(t) => Some(t.expose()),
            _ => None,
        }
    }

    /// The bytes, if they are bytes.
    pub fn expose_bytes(&self) -> Option<&[u8]> {
        match &self.value {
            SensitiveValue::Bytes(b) => Some(b.expose()),
            SensitiveValue::Text(t) => Some(t.expose().as_bytes()),
            _ => None,
        }
    }

    fn label(&self) -> &'static str {
        match self.class {
            Sensitivity::AccountId => "account_id",
            Sensitivity::Personal => "personal",
            Sensitivity::Secret | Sensitivity::None => "secret",
        }
    }
}

impl fmt::Display for Sensitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.byte_len() {
            Some(len) => write!(f, "<{} {len} bytes>", self.label()),
            None => write!(f, "<{}>", self.label()),
        }
    }
}

impl fmt::Debug for Sensitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Serialize for Sensitive {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("redacted", self.label())?;
        if let Some(len) = self.byte_len() {
            map.serialize_entry("len", &len)?;
        }
        map.end()
    }
}

/// Wraps a decoded value so it can no longer be printed.
fn seal(class: Sensitivity, value: DecodedValue) -> DecodedValue {
    if class == Sensitivity::None {
        return value;
    }
    let value = match value {
        DecodedValue::Int(v) | DecodedValue::Enum { value: v, .. } => SensitiveValue::Int(v),
        DecodedValue::Bool(b) => SensitiveValue::Int(i128::from(b)),
        DecodedValue::Text(t) => SensitiveValue::Text(Secret::new(t)),
        DecodedValue::Bytes(b) | DecodedValue::Blob { bytes: b, .. } => {
            SensitiveValue::Bytes(Secret::new(b.to_vec()))
        }
        DecodedValue::Raw(raw) => match raw.as_int() {
            Some(v) => SensitiveValue::Int(v),
            None => match raw.as_bytes() {
                Some(b) => SensitiveValue::Bytes(Secret::new(b.to_vec())),
                None => SensitiveValue::Other,
            },
        },
        DecodedValue::Sensitive(s) => s.value,
        DecodedValue::Struct { .. } | DecodedValue::Inner(_) | DecodedValue::Fields(_) => {
            SensitiveValue::Other
        }
    };
    DecodedValue::Sensitive(Sensitive { class, value })
}

/// Whether text or bytes look like something that must not be shown even though the schema does not mark
/// it: an email address, a Glyph ticket or a signature line.
fn looks_sensitive(bytes: &[u8]) -> Option<Sensitivity> {
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    if has(b"<authTicket") || has(b"Signature:") {
        Some(Sensitivity::Secret)
    } else if has_email(bytes) {
        Some(Sensitivity::Personal)
    } else {
        None
    }
}

/// Whether `bytes` contain something shaped like an email address: an address character, `@`, then a
/// host name with at least one dot. A bare `0x40` byte in binary data is not enough, or most unknown
/// binary values would be hidden from the tools that need to see them.
fn has_email(bytes: &[u8]) -> bool {
    let local = |b: &u8| b.is_ascii_alphanumeric() || b"._%+-".contains(b);
    let host = |b: &u8| b.is_ascii_alphanumeric() || b".-".contains(b);
    bytes.iter().enumerate().any(|(at, b)| {
        if *b != b'@'
            || !at
                .checked_sub(1)
                .and_then(|i| bytes.get(i))
                .is_some_and(local)
        {
            return false;
        }
        let after = bytes.get(at + 1..).unwrap_or_default();
        let name = after
            .get(..after.iter().position(|b| !host(b)).unwrap_or(after.len()))
            .unwrap_or_default();
        name.contains(&b'.')
            && name.first().is_some_and(u8::is_ascii_alphanumeric)
            && name.last().is_some_and(u8::is_ascii_alphanumeric)
    })
}

/// Sensitivity for bytes that should follow `def` but were not parsed, `error` saying why. Secret when
/// the layout can carry a sensitive value or a parse limit stopped them; otherwise whatever the bytes
/// look like.
///
/// Bytes a limit stopped would parse, and without the limit their fields would be judged one by one.
/// Judged whole, a field's neighbours can hide what it holds (the tag byte after an email's host name
/// may be `.`), so they are sealed whatever they look like.
fn undecoded_class(
    schema: &SchemaSet,
    def: Option<&MessageDef>,
    bytes: &[u8],
    error: &raw::FieldsError,
) -> Sensitivity {
    if error.is_limit() || def.is_some_and(|d| schema.holds_sensitive(d)) {
        Sensitivity::Secret
    } else {
        looks_sensitive(bytes).unwrap_or(Sensitivity::None)
    }
}

fn is_printable(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(|b| (0x20..=0x7e).contains(b))
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}

/// Decodes `raw` with `schema`, without limits.
pub fn decode(schema: &SchemaSet, raw: &RawMessage) -> DecodedMessage {
    decode_with(schema, raw, ParseLimits::UNLIMITED)
}

/// Decodes `raw` with `schema` within `limits`: at most [`ParseLimits::max_fields`] fields are decoded,
/// top level and nested sequences together, and nested sequences are parsed down to
/// [`ParseLimits::max_depth`] levels below the body. Top-level fields beyond the limit are left out;
/// nested sequences that do not fit are kept as bytes and sealed. Each case is an anomaly.
pub fn decode_with(schema: &SchemaSet, raw: &RawMessage, limits: ParseLimits) -> DecodedMessage {
    let mut decoder = Decoder {
        schema,
        anomalies: Vec::new(),
        budget: FieldBudget::new(limits),
    };
    let def = schema.message_by_id(raw.type_id);
    if def.is_none() {
        decoder.anomalies.push(format!(
            "type 0x{:08X} is not in schema set {}",
            raw.type_id,
            schema.name()
        ));
    }
    let fields = decoder.top_level(&raw.fields);
    let (fields, unknown) = decoder.body(def, fields, "", 0);
    DecodedMessage {
        name: def.map(|d| d.name.clone()),
        type_id: raw.type_id,
        fields,
        unknown,
        anomalies: decoder.anomalies,
    }
}

type Body = (Vec<DecodedField>, Vec<UnknownField>);

/// One decoding: the schema, the anomalies found so far and the message's field budget.
struct Decoder<'s> {
    schema: &'s SchemaSet,
    anomalies: Vec<String>,
    budget: FieldBudget,
}

impl<'s> Decoder<'s> {
    /// The top-level fields that fit the budget, charged.
    fn top_level<'f>(&mut self, fields: &'f [RawField]) -> &'f [RawField] {
        let keep = fields.len().min(self.budget.remaining());
        if keep < fields.len() {
            self.anomalies.push(format!(
                "{} fields, more than the parse limit of {}: the fields after the first {keep} are not \
                 decoded",
                fields.len(),
                self.budget.limits().max_fields
            ));
        }
        // `keep` fits by construction.
        let _ = self.budget.charge(keep);
        fields.get(..keep).unwrap_or_default()
    }

    /// Parses a nested sequence one level below the current one, within the budget.
    fn parse_nested(&mut self, bytes: &Bytes) -> Result<Vec<RawField>, raw::FieldsError> {
        self.budget.parse_nested(bytes)
    }

    /// Runs `f` one nesting level deeper.
    fn deeper<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.budget.enter();
        let result = f(self);
        self.budget.leave();
        result
    }

    fn body(
        &mut self,
        def: Option<&'s MessageDef>,
        fields: &[RawField],
        path: &str,
        depth: usize,
    ) -> Body {
        let mut named = Vec::new();
        let mut unknown = Vec::new();
        let mut seen: BTreeMap<u32, usize> = BTreeMap::new();
        for raw in fields {
            let count = seen.entry(raw.num).or_default();
            *count += 1;
            match def.and_then(|d| d.field(raw.num).map(|fd| (d, fd))) {
                Some((msg, fd)) => {
                    if *count == 2 && !fd.repeated {
                        self.anomalies.push(format!(
                            "{}: field {} appears more than once",
                            join(path, &fd.name),
                            fd.num
                        ));
                    }
                    let value = self.value(msg, fd, raw, fields, path, depth);
                    named.push(DecodedField {
                        num: raw.num,
                        name: fd.name.clone(),
                        value,
                    });
                }
                None => {
                    let class = def.map_or(Sensitivity::None, |d| d.unknown_fields_sensitive);
                    unknown.push(self.unknown(class, raw, path, 0));
                }
            }
        }
        if let Some(def) = def {
            for fd in &def.fields {
                if !fd.optional && !fd.repeated && !seen.contains_key(&fd.num) {
                    self.anomalies.push(format!(
                        "{}: required field {} is missing",
                        join(path, &fd.name),
                        fd.num
                    ));
                }
            }
        }
        (named, unknown)
    }

    fn note_unusual_wire(&mut self, raw: &RawField, path: &str) {
        if let RawValue::Extended { wire, .. } = &raw.value {
            self.anomalies.push(format!(
                "{}field {}: unusual wire {} (varint payload assumed)",
                if path.is_empty() {
                    String::new()
                } else {
                    format!("{path}: ")
                },
                raw.num,
                wire.get()
            ));
        }
    }

    fn mismatch(&mut self, fpath: &str, raw: &RawField, kind: &str) -> DecodedValue {
        self.anomalies.push(format!(
            "{fpath}: wire {} does not fit kind {kind}",
            raw.value.wire()
        ));
        DecodedValue::Raw(raw.value.clone())
    }

    fn value(
        &mut self,
        msg: &'s MessageDef,
        fd: &'s FieldDef,
        raw: &RawField,
        siblings: &[RawField],
        path: &str,
        depth: usize,
    ) -> DecodedValue {
        let schema = self.schema;
        let fpath = join(path, &fd.name);
        self.note_unusual_wire(raw, path);
        let shown = fd.sensitive == Sensitivity::None;
        let value = match &fd.kind {
            FieldKind::Int { ty, enum_name } => match int_of(&raw.value, ty.is_signed()) {
                Some(v) => {
                    if !ty.contains(v) {
                        self.anomalies
                            .push(format!("{fpath}: value does not fit {ty}"));
                    }
                    if let Some(ConstValue::Int(c)) = &fd.const_value
                        && *c != v
                    {
                        self.anomalies.push(if shown {
                            format!("{fpath}: expected the constant {c}, got {v}")
                        } else {
                            format!("{fpath}: expected the constant {c}")
                        });
                    }
                    match enum_name.as_deref().and_then(|n| schema.enum_def(n)) {
                        Some(e) => DecodedValue::Enum {
                            value: v,
                            name: e.name_of(v).map(str::to_owned),
                        },
                        None => DecodedValue::Int(v),
                    }
                }
                None => self.mismatch(&fpath, raw, fd.kind.name()),
            },
            FieldKind::Bool => match raw.value.as_int() {
                Some(v @ (0 | 1)) => {
                    let value = v == 1;
                    if let Some(ConstValue::Bool(c)) = &fd.const_value
                        && *c != value
                    {
                        self.anomalies
                            .push(format!("{fpath}: expected the constant {c}"));
                    }
                    DecodedValue::Bool(value)
                }
                _ => self.mismatch(&fpath, raw, fd.kind.name()),
            },
            FieldKind::String => match raw.value.as_bytes() {
                Some(b) => match std::str::from_utf8(b) {
                    Ok(text) => {
                        if let Some(ConstValue::Str(c)) = &fd.const_value
                            && c != text
                        {
                            self.anomalies
                                .push(format!("{fpath}: expected the constant {c:?}"));
                        }
                        DecodedValue::Text(text.to_owned())
                    }
                    Err(_) => {
                        self.anomalies
                            .push(format!("{fpath}: text is not valid UTF-8"));
                        DecodedValue::Bytes(b.clone())
                    }
                },
                None => self.mismatch(&fpath, raw, fd.kind.name()),
            },
            FieldKind::Bytes => match raw.value.as_bytes() {
                Some(b) => DecodedValue::Bytes(b.clone()),
                None => self.mismatch(&fpath, raw, fd.kind.name()),
            },
            FieldKind::Blob { codec } => match raw.value.as_bytes() {
                Some(b) => DecodedValue::Blob {
                    codec: codec.clone(),
                    bytes: b.clone(),
                },
                None => self.mismatch(&fpath, raw, fd.kind.name()),
            },
            FieldKind::Message { .. } | FieldKind::EnvelopePayload if depth >= MAX_NESTING => {
                match raw.value.as_bytes() {
                    Some(b) => {
                        self.anomalies.push(format!(
                            "{fpath}: nested more than {MAX_NESTING} levels deep; kept as bytes"
                        ));
                        seal(Sensitivity::Secret, DecodedValue::Bytes(b.clone()))
                    }
                    None => self.mismatch(&fpath, raw, fd.kind.name()),
                }
            }
            FieldKind::Message { name } => match raw.value.as_bytes() {
                Some(b) => match self.parse_nested(b) {
                    Ok(fields) => {
                        let (named, unknown) = self.deeper(|decoder| {
                            decoder.body(schema.message(name), &fields, &fpath, depth + 1)
                        });
                        DecodedValue::Struct {
                            name: name.clone(),
                            fields: named,
                            unknown,
                        }
                    }
                    Err(err) => {
                        self.anomalies
                            .push(format!("{fpath}: nested {name} does not parse: {err}"));
                        let class = undecoded_class(schema, schema.message(name), b, &err);
                        seal(class, DecodedValue::Bytes(b.clone()))
                    }
                },
                None => self.mismatch(&fpath, raw, fd.kind.name()),
            },
            FieldKind::EnvelopePayload => match raw.value.as_bytes() {
                Some(b) => self.envelope(msg, b, siblings, &fpath, depth),
                None => self.mismatch(&fpath, raw, fd.kind.name()),
            },
            FieldKind::Any => DecodedValue::Raw(raw.value.clone()),
        };
        seal(fd.sensitive, value)
    }

    fn envelope(
        &mut self,
        msg: &'s MessageDef,
        payload: &Bytes,
        siblings: &[RawField],
        fpath: &str,
        depth: usize,
    ) -> DecodedValue {
        let schema = self.schema;
        let Some(env) = &msg.envelope else {
            return DecodedValue::Bytes(payload.clone());
        };
        let inner_id = siblings
            .iter()
            .find(|f| f.num == env.type_field)
            .and_then(|f| f.value.as_int())
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        let inner = schema.inner_message(env, inner_id);
        if inner.is_none() {
            self.anomalies.push(format!(
                "{fpath}: inner type 0x{inner_id:08X} is not carried by {} in this schema set",
                msg.name
            ));
        }
        match self.parse_nested(payload) {
            Ok(fields) => {
                let (named, unknown) =
                    self.deeper(|decoder| decoder.body(inner, &fields, fpath, depth + 1));
                DecodedValue::Inner(Box::new(DecodedMessage {
                    name: inner.map(|d| d.name.clone()),
                    type_id: inner_id,
                    fields: named,
                    unknown,
                    anomalies: Vec::new(),
                }))
            }
            Err(err) => {
                self.anomalies.push(format!(
                    "{fpath}: inner field sequence does not parse: {err}"
                ));
                // An unparseable payload of a type whose fields are sensitive must not be shown either.
                seal(
                    undecoded_class(schema, inner, payload, &err),
                    DecodedValue::Bytes(payload.clone()),
                )
            }
        }
    }

    fn unknown(
        &mut self,
        class: Sensitivity,
        raw: &RawField,
        path: &str,
        depth: usize,
    ) -> UnknownField {
        if depth == 0 {
            self.note_unusual_wire(raw, path);
        }
        let value = match &raw.value {
            RawValue::Bytes(b) => {
                if is_printable(b) {
                    DecodedValue::Text(String::from_utf8_lossy(b).into_owned())
                } else {
                    match self.guess_fields(raw, b, path, depth) {
                        Guess::Fields(fields) => DecodedValue::Fields(self.deeper(|decoder| {
                            fields
                                .iter()
                                .map(|f| decoder.unknown(class, f, path, depth + 1))
                                .collect()
                        })),
                        Guess::Bytes => DecodedValue::Bytes(b.clone()),
                        // Its fields would be judged one by one without the limits; whole, they can
                        // hide what they hold (see `undecoded_class`).
                        Guess::BeyondLimits => {
                            seal(Sensitivity::Secret, DecodedValue::Bytes(b.clone()))
                        }
                    }
                }
            }
            other => DecodedValue::Raw(other.clone()),
        };
        let value = match value {
            // A guessed nested sequence of an unmarked field seals its fields one by one (above), so a single
            // sensitive-looking field does not hide its siblings.
            DecodedValue::Fields(fields) if class == Sensitivity::None => {
                DecodedValue::Fields(fields)
            }
            other => {
                let class = if class != Sensitivity::None {
                    class
                } else {
                    raw.value
                        .as_bytes()
                        .and_then(|b| looks_sensitive(b))
                        .unwrap_or(Sensitivity::None)
                };
                seal(class, other)
            }
        };
        UnknownField {
            num: raw.num,
            wire: raw.wire,
            value,
        }
    }

    /// P1-style plausibility test for a nested sequence in an unknown field: it parses completely, has a
    /// field, uses only the common wires and small field numbers. The test allocates nothing; a plausible
    /// sequence is then parsed within the budget, and one that does not fit is an anomaly.
    fn guess_fields(&mut self, field: &RawField, bytes: &Bytes, path: &str, depth: usize) -> Guess {
        if depth >= GUESS_DEPTH || bytes.len() < 2 {
            return Guess::Bytes;
        }
        let plausible = raw::is_sequence_where(bytes, |num, wire| {
            num <= 255
                && matches!(
                    wire,
                    wires::ZERO | wires::ONE | wires::ZIGZAG | wires::VARINT | wires::BYTES
                )
        });
        if !plausible {
            return Guess::Bytes;
        }
        match self.parse_nested(bytes) {
            Ok(fields) => Guess::Fields(fields),
            Err(err) => {
                self.anomalies.push(format!(
                    "{}field {}: not read as nested fields: {err}",
                    if path.is_empty() {
                        String::new()
                    } else {
                        format!("{path}: ")
                    },
                    field.num
                ));
                if err.is_limit() {
                    Guess::BeyondLimits
                } else {
                    Guess::Bytes
                }
            }
        }
    }
}

/// What [`Decoder::guess_fields`] made of an unknown wire-6 value.
enum Guess {
    /// A nested field sequence, parsed.
    Fields(Vec<RawField>),
    /// Not a plausible field sequence: plain bytes.
    Bytes,
    /// A plausible field sequence that the parse limits stopped.
    BeyondLimits,
}

/// Integer value of a field, reading wire-3 values above `i64::MAX` as two's complement in signed fields.
fn int_of(raw: &RawValue, signed: bool) -> Option<i128> {
    match raw {
        RawValue::Varint(v) if signed && *v > i64::MAX as u64 => Some(i128::from(*v as i64)),
        other => other.as_int(),
    }
}

impl DecodedMessage {
    /// The first named field called `name`.
    pub fn field(&self, name: &str) -> Option<&DecodedValue> {
        self.fields
            .iter()
            .find(|f| f.name == name)
            .map(|f| &f.value)
    }

    /// The inner message of an envelope.
    pub fn inner(&self) -> Option<&DecodedMessage> {
        self.fields.iter().find_map(|f| match &f.value {
            DecodedValue::Inner(m) => Some(m.as_ref()),
            _ => None,
        })
    }

    /// JSON export (sensitive values appear as `{"redacted": ..., "len": ...}`).
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }
}

fn write_text(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    let mut shown = String::new();
    for (count, c) in text.chars().enumerate() {
        if count == DISPLAY_TEXT_LIMIT {
            return write!(f, "\"{shown}\"... ({} bytes)", text.len());
        }
        let _ = write!(shown, "{}", c.escape_debug());
    }
    write!(f, "\"{shown}\"")
}

fn write_bytes(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    let shown = bytes.get(..DISPLAY_BYTES_LIMIT).unwrap_or(bytes);
    write!(f, "<{} bytes>", bytes.len())?;
    if !shown.is_empty() {
        f.write_str(" ")?;
        for (i, b) in shown.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{b:02x}")?;
        }
        if shown.len() < bytes.len() {
            f.write_str(" ...")?;
        }
    }
    Ok(())
}

fn write_raw(f: &mut fmt::Formatter<'_>, raw: &RawValue) -> fmt::Result {
    match raw {
        RawValue::Bytes(b) => write_bytes(f, b),
        RawValue::Extended { wire, payload } => write!(f, "{payload} (wire {})", wire.get()),
        other => match other.as_int() {
            Some(v) => write!(f, "{v} (wire {})", other.wire()),
            None => f.write_str("?"),
        },
    }
}

fn write_value(f: &mut fmt::Formatter<'_>, value: &DecodedValue, indent: usize) -> fmt::Result {
    match value {
        DecodedValue::Int(v) => writeln!(f, "{v}"),
        DecodedValue::Enum { value, name } => {
            writeln!(f, "{value} ({})", name.as_deref().unwrap_or("?"))
        }
        DecodedValue::Bool(b) => writeln!(f, "{b}"),
        DecodedValue::Text(t) => {
            write_text(f, t)?;
            writeln!(f)
        }
        DecodedValue::Bytes(b) => {
            write_bytes(f, b)?;
            writeln!(f)
        }
        DecodedValue::Blob { codec, bytes } => {
            write!(f, "{codec} ")?;
            write_bytes(f, bytes)?;
            writeln!(f)
        }
        DecodedValue::Struct {
            name,
            fields,
            unknown,
        } => {
            writeln!(f, "{name}")?;
            write_body(f, fields, unknown, indent + 1)
        }
        DecodedValue::Inner(m) => {
            writeln!(
                f,
                "{} 0x{:08X}",
                m.name.as_deref().unwrap_or("UNKNOWN"),
                m.type_id
            )?;
            write_body(f, &m.fields, &m.unknown, indent + 1)
        }
        DecodedValue::Fields(fields) => {
            writeln!(f, "fields?")?;
            write_body(f, &[], fields, indent + 1)
        }
        DecodedValue::Raw(raw) => {
            write_raw(f, raw)?;
            writeln!(f)
        }
        DecodedValue::Sensitive(s) => writeln!(f, "{s}"),
    }
}

fn write_body(
    f: &mut fmt::Formatter<'_>,
    fields: &[DecodedField],
    unknown: &[UnknownField],
    indent: usize,
) -> fmt::Result {
    for field in fields {
        write!(
            f,
            "{:width$}{} {}: ",
            "",
            field.num,
            field.name,
            width = indent * 2
        )?;
        write_value(f, &field.value, indent)?;
    }
    for field in unknown {
        write!(
            f,
            "{:width$}{} ?(wire {}): ",
            "",
            field.num,
            field.wire,
            width = indent * 2
        )?;
        write_value(f, &field.value, indent)?;
    }
    Ok(())
}

/// Multi-line listing: the message name and id, one line per field (nested values indented), then the
/// anomalies prefixed with `!`. Sensitive values print as placeholders.
impl fmt::Display for DecodedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} 0x{:08X}",
            self.name.as_deref().unwrap_or("UNKNOWN"),
            self.type_id
        )?;
        write_body(f, &self.fields, &self.unknown, 1)?;
        for anomaly in &self.anomalies {
            writeln!(f, "  ! {anomaly}")?;
        }
        Ok(())
    }
}

impl fmt::Display for DecodedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_value(f, self, 0)
    }
}

struct HexBytes<'a>(&'a [u8]);

impl Serialize for HexBytes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(self.0))
    }
}

fn serialize_int<S: Serializer>(value: i128, serializer: S) -> Result<S::Ok, S::Error> {
    if let Ok(v) = i64::try_from(value) {
        serializer.serialize_i64(v)
    } else if let Ok(v) = u64::try_from(value) {
        serializer.serialize_u64(v)
    } else {
        serializer.serialize_str(&value.to_string())
    }
}

struct JsonInt(i128);

impl Serialize for JsonInt {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_int(self.0, serializer)
    }
}

impl Serialize for DecodedValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Int(v) => serialize_int(*v, serializer),
            Self::Enum { value, name } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("value", &JsonInt(*value))?;
                map.serialize_entry("name", name)?;
                map.end()
            }
            Self::Bool(b) => serializer.serialize_bool(*b),
            Self::Text(t) => serializer.serialize_str(t),
            Self::Bytes(b) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("len", &b.len())?;
                map.serialize_entry("hex", &HexBytes(b))?;
                map.end()
            }
            Self::Blob { codec, bytes } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("codec", codec)?;
                map.serialize_entry("len", &bytes.len())?;
                map.serialize_entry("hex", &HexBytes(bytes))?;
                map.end()
            }
            Self::Struct {
                name,
                fields,
                unknown,
            } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("struct", name)?;
                map.serialize_entry("fields", fields)?;
                map.serialize_entry("unknown", unknown)?;
                map.end()
            }
            Self::Inner(m) => m.serialize(serializer),
            Self::Fields(fields) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("guessed_fields", fields)?;
                map.end()
            }
            Self::Raw(raw) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("wire", &raw.wire())?;
                match raw {
                    RawValue::Bytes(b) => map.serialize_entry("hex", &HexBytes(b))?,
                    RawValue::Extended { payload, .. } => map.serialize_entry("value", payload)?,
                    other => map.serialize_entry("value", &other.as_int().map(JsonInt))?,
                }
                map.end()
            }
            Self::Sensitive(s) => s.serialize(serializer),
        }
    }
}

impl Serialize for DecodedField {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("DecodedField", 3)?;
        s.serialize_field("num", &self.num)?;
        s.serialize_field("name", &self.name)?;
        s.serialize_field("value", &self.value)?;
        s.end()
    }
}

impl Serialize for UnknownField {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("UnknownField", 3)?;
        s.serialize_field("num", &self.num)?;
        s.serialize_field("wire", &self.wire)?;
        s.serialize_field("value", &self.value)?;
        s.end()
    }
}

impl Serialize for DecodedMessage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("DecodedMessage", 5)?;
        s.serialize_field("name", &self.name)?;
        s.serialize_field("type_id", &format!("0x{:08X}", self.type_id))?;
        s.serialize_field("fields", &self.fields)?;
        s.serialize_field("unknown", &self.unknown)?;
        s.serialize_field("anomalies", &self.anomalies)?;
        s.end()
    }
}
