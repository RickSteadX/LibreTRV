//! Schema-driven decoding for tools and logs.
//!
//! [`decode`] never fails: what does not fit the schema is kept and described in
//! [`DecodedMessage::anomalies`]. Values of fields marked sensitive (and of fields that look like tickets or
//! emails) are held in [`Sensitive`], which prints as `<secret N bytes>`, `<account_id>` or
//! `<personal N bytes>` in [`fmt::Display`], [`fmt::Debug`] and JSON alike.
//!
//! Doubles (wire 5) decode as numbers. In a field of kind `f32`, `f64` or `byte`, wires 0 and 1 are the
//! numbers 0 and 1, as the exe's writers send them (FACT, docs/research/protocol-map/encoding.md section
//! 2). A field of kind `result` decodes as its code and text ([`DecodedValue::Result`]), the text shown
//! as an unmarked string's is and the whole value sealed under a mark. Without a schema kind, a single
//! byte (wire 4) and a float (wire 5 parsed under [`crate::Hint::Float`]) stay raw values that print as
//! numbers, and a result (wire 6 parsed under [`crate::Hint::Result`]) prints as its code and the size
//! of its text, never the text. A nested field sequence the schema lays out by a type id (an envelope's
//! payload, by the inner type its type field names; a `message` field whose type has an id) is parsed
//! under the set's hints ([`crate::WireHints`] for [`SchemaSet`]), so its Floats and Results read as
//! such; one guessed in an unknown field has no id and is parsed without them. A field with a schema
//! default may be absent. An embedded struct (wire 23) decodes as [`DecodedValue::Embedded`] with its
//! type id, its name when the schema set knows the id, and its fields laid out by that type. A list (wire
//! 31) decodes as [`DecodedValue::List`], each item by the list's item kind. Inside both, fields the type
//! marks are masked as anywhere else. A struct or list whose own field is marked keeps its shape, and
//! every value inside it is masked. A struct whose type id is not the type its field names is laid out by
//! its id, and the strongest mark the named type carries masks every value inside it: its fields could be
//! the named type's.
//!
//! A blob whose layout marks parts of itself ([`crate::blob`]) is sealed whole with the strongest of those
//! marks, and the parts are kept in it as sealed values ([`Sensitive::parts`]), so that code such as a
//! redaction post-scan can learn them. A blob whose marked parts cannot be found is sealed whole too, with an
//! anomaly.
//!
//! [`decode_with`] also enforces [`ParseLimits`]: a message decodes at most `max_fields` fields, its nested
//! ones included, and parses nested sequences, structs and lists down to `max_depth` levels below its body.
//! What lies beyond is reported as an anomaly. A nested sequence the limits stopped is kept as bytes and
//! sealed, whatever it looks like. Read whole, it could hide a value that the unlimited decode, going field
//! by field, seals. A struct or list the limits stopped is sealed the same way.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use bytes::Bytes;
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Serialize, Serializer};
use trove_schema::{ConstValue, FieldDef, FieldKind, MessageDef, SchemaSet, Sensitivity};

use crate::limits::{FieldBudget, ParseLimits};
use crate::raw::{self, RawField, RawMessage, RawValue};
use crate::secret::Secret;
use crate::wire;
use crate::wire::wires;

/// Depth limit for guessing nested sequences inside unknown fields (adversarial input could nest deeply).
const GUESS_DEPTH: usize = 4;

/// Depth limit for nesting of every kind: nested sequences, envelope inner messages, structs, lists and
/// guesses. Struct fields cannot nest without bound (trove-schema rejects struct cycles), but an envelope
/// may list an inner type that is itself an envelope carrying it again, and the structs inside a guessed
/// sequence bring their own fields.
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
    /// A float, a field of kind `f32`: four bytes on wire 5 (parsed under [`crate::Hint::Float`]), or
    /// 0.0 and 1.0 on wires 0 and 1.
    F32(f32),
    /// A double (wire 5, or 0.0 and 1.0 on wires 0 and 1 in a field of kind `f64`).
    F64(f64),
    /// A single byte, a field of kind `byte`: wire 4, or 0 and 1 on wires 0 and 1.
    Byte(u8),
    /// A result, a field of kind `result` (wire 6 parsed under [`crate::Hint::Result`]): its code and its
    /// text. A field marked secret or personal seals the whole value, its code too.
    Result {
        /// The code.
        code: i64,
        /// The text as it travelled, not checked to be UTF-8.
        text: Bytes,
    },
    /// A nested field sequence (wire 6) laid out by a `message` field; JSON calls it `struct`. An embedded
    /// struct (wire 23) is [`DecodedValue::Embedded`].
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
    /// An embedded typed message (wire 23): its type id, its name when the schema set knows the id, and
    /// its fields. Its `anomalies` stay empty; they are reported with the message that holds it.
    Embedded(Box<DecodedMessage>),
    /// A list (wire 31), its items in order.
    List(Vec<DecodedValue>),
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
    /// A blob sealed whole for the marked parts it holds: its length, and the parts.
    Blob {
        len: usize,
        parts: Vec<Sensitive>,
    },
    Other,
}

/// A sensitive value: kept for code that needs it ([`Sensitive::expose_int`] and friends), never printed.
#[derive(Clone)]
pub struct Sensitive {
    class: Sensitivity,
    value: SensitiveValue,
    free_text: bool,
}

impl Sensitive {
    fn new(class: Sensitivity, value: SensitiveValue) -> Self {
        Self {
            class,
            value,
            free_text: false,
        }
    }

    /// Why the value is sensitive.
    pub fn class(&self) -> Sensitivity {
        self.class
    }

    /// Whether the field marks the value as free text, such as a chat line, rather than a name
    /// ([`trove_schema::FieldDef::free_text`]).
    pub fn is_free_text(&self) -> bool {
        self.free_text
    }

    /// The marked parts of a blob sealed for them (see the module documentation); empty for any other
    /// value.
    pub fn parts(&self) -> &[Sensitive] {
        match &self.value {
            SensitiveValue::Blob { parts, .. } => parts,
            _ => &[],
        }
    }

    /// Length in bytes of a text, bytes or blob value (`None` for integers).
    pub fn byte_len(&self) -> Option<usize> {
        match &self.value {
            SensitiveValue::Text(t) => Some(t.len()),
            SensitiveValue::Bytes(b) => Some(b.len()),
            SensitiveValue::Blob { len, .. } => Some(*len),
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

/// Wraps a decoded value so it can no longer be printed. An embedded struct or a list keeps its shape:
/// every value inside it is sealed instead ([`seal_within`]).
fn seal(class: Sensitivity, value: DecodedValue) -> DecodedValue {
    if class == Sensitivity::None {
        return value;
    }
    let value = match value {
        DecodedValue::Int(v) | DecodedValue::Enum { value: v, .. } => SensitiveValue::Int(v),
        DecodedValue::Bool(b) => SensitiveValue::Int(i128::from(b)),
        DecodedValue::Byte(b) => SensitiveValue::Int(i128::from(b)),
        DecodedValue::Text(t) => SensitiveValue::Text(Secret::new(t)),
        // The text is what a mark on a result protects; its code is sealed with it.
        DecodedValue::Result { text, .. } => match String::from_utf8(text.to_vec()) {
            Ok(text) => SensitiveValue::Text(Secret::new(text)),
            Err(not_text) => SensitiveValue::Bytes(Secret::new(not_text.into_bytes())),
        },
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
        value @ (DecodedValue::Embedded(_) | DecodedValue::List(_)) => {
            return seal_within(class, value);
        }
        DecodedValue::F32(_)
        | DecodedValue::F64(_)
        | DecodedValue::Struct { .. }
        | DecodedValue::Inner(_)
        | DecodedValue::Fields(_) => SensitiveValue::Other,
    };
    DecodedValue::Sensitive(Sensitive::new(class, value))
}

/// A field's value sealed with its mark, keeping its `free_text` flag.
fn seal_field(fd: &FieldDef, value: DecodedValue) -> DecodedValue {
    match seal(fd.sensitive, value) {
        DecodedValue::Sensitive(mut s) if fd.free_text => {
            s.free_text = true;
            DecodedValue::Sensitive(s)
        }
        other => other,
    }
}

/// Seals every value inside a struct, inner message, list or guessed sequence with `class`, keeping its
/// shape; a value sealed already keeps its own class.
fn seal_within(class: Sensitivity, value: DecodedValue) -> DecodedValue {
    let fields = |fields: Vec<DecodedField>| -> Vec<DecodedField> {
        fields
            .into_iter()
            .map(|f| DecodedField {
                value: seal_within(class, f.value),
                ..f
            })
            .collect()
    };
    let unknown = |fields: Vec<UnknownField>| -> Vec<UnknownField> {
        fields
            .into_iter()
            .map(|f| UnknownField {
                value: seal_within(class, f.value),
                ..f
            })
            .collect()
    };
    let message = |m: Box<DecodedMessage>| -> Box<DecodedMessage> {
        let m = *m;
        Box::new(DecodedMessage {
            fields: fields(m.fields),
            unknown: unknown(m.unknown),
            ..m
        })
    };
    match value {
        DecodedValue::Sensitive(_) => value,
        DecodedValue::Embedded(m) => DecodedValue::Embedded(message(m)),
        DecodedValue::Inner(m) => DecodedValue::Inner(message(m)),
        DecodedValue::List(items) => DecodedValue::List(
            items
                .into_iter()
                .map(|item| seal_within(class, item))
                .collect(),
        ),
        DecodedValue::Struct {
            name,
            fields: named,
            unknown: rest,
        } => DecodedValue::Struct {
            name,
            fields: fields(named),
            unknown: unknown(rest),
        },
        DecodedValue::Fields(rest) => DecodedValue::Fields(unknown(rest)),
        leaf => seal(class, leaf),
    }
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
/// top level, structs, lists and nested sequences together, and nested sequences, structs and lists are
/// decoded down to [`ParseLimits::max_depth`] levels below the body. Top-level fields beyond the limit are
/// left out; nested sequences that do not fit are kept as bytes and sealed, and structs and lists below
/// the depth limit are sealed. Each case is an anomaly.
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

/// A value sealed whole, without anything to show (a struct or list that was not decoded).
fn sealed_whole() -> DecodedValue {
    DecodedValue::Sensitive(Sensitive::new(Sensitivity::Secret, SensitiveValue::Other))
}

/// One decoding: the schema, the anomalies found so far and the message's field budget.
struct Decoder<'s> {
    schema: &'s SchemaSet,
    anomalies: Vec<String>,
    budget: FieldBudget,
}

impl<'s> Decoder<'s> {
    /// The top-level fields whose slots (their own and those of their structs and lists) fit the
    /// budget, charged.
    fn top_level<'f>(&mut self, fields: &'f [RawField]) -> &'f [RawField] {
        let room = self.budget.remaining();
        let mut keep = 0;
        let mut slots = 0usize;
        for field in fields {
            let next = slots.saturating_add(field.slots());
            if next > room {
                break;
            }
            slots = next;
            keep += 1;
        }
        if keep < fields.len() {
            let total: usize = fields.iter().map(RawField::slots).sum();
            let held = if total == fields.len() {
                String::new()
            } else {
                format!(" ({total} with the contents of their structs and lists)")
            };
            self.anomalies.push(format!(
                "{} fields{held}, more than the parse limit of {}: the fields after the first {keep} are \
                 not decoded",
                fields.len(),
                self.budget.limits().max_fields
            ));
        }
        // `slots` fits by construction.
        let _ = self.budget.charge(slots);
        fields.get(..keep).unwrap_or_default()
    }

    /// Parses a nested sequence one level below the current one, within the budget: laid out as type
    /// `layout` when the schema gives it one, its Floats and Results read under the set's hints, and
    /// without hints when it has none (a sequence guessed in an unknown field).
    fn parse_nested(
        &mut self,
        bytes: &Bytes,
        layout: Option<u32>,
    ) -> Result<Vec<RawField>, raw::FieldsError> {
        match layout {
            Some(type_id) => self.budget.parse_nested_hinted(bytes, type_id, self.schema),
            None => self.budget.parse_nested(bytes),
        }
    }

    /// Runs `f` one nesting level deeper.
    fn deeper<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.budget.enter();
        let result = f(self);
        self.budget.leave();
        result
    }

    /// Whether nesting below the current level would pass [`MAX_NESTING`]. `depth` is the schema
    /// nesting a caller tracks; the budget's level also counts guesses, structs and lists.
    fn too_deep(&self, depth: usize) -> bool {
        depth.max(self.budget.depth()) >= MAX_NESTING
    }

    /// `Some` (a sealed value, with an anomaly) when the contents of a struct or list at `fpath` may
    /// not be decoded: below [`MAX_NESTING`] or [`ParseLimits::max_depth`].
    fn refuse_descent(&mut self, fpath: &str, what: &str, depth: usize) -> Option<DecodedValue> {
        if self.too_deep(depth) {
            self.anomalies.push(format!(
                "{fpath}: {what} nested more than {MAX_NESTING} levels deep; kept sealed"
            ));
            return Some(sealed_whole());
        }
        if let Err(err) = self.budget.check_child_depth() {
            self.anomalies
                .push(format!("{fpath}: {what} not decoded: {err}; kept sealed"));
            return Some(sealed_whole());
        }
        None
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
            // A field with a default is absent when it holds the default (the sender leaves it out).
            for fd in &def.fields {
                if !fd.optional
                    && !fd.repeated
                    && fd.default.is_none()
                    && !seen.contains_key(&fd.num)
                {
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

    fn mismatch(&mut self, fpath: &str, raw: &RawValue, kind: &str) -> DecodedValue {
        self.anomalies.push(format!(
            "{fpath}: wire {} does not fit kind {kind}",
            raw.wire()
        ));
        DecodedValue::Raw(raw.clone())
    }

    /// A float read as a double's eight bytes, or a result read as a length and bytes: the message was
    /// parsed without the hints its schema gives.
    fn unhinted(&mut self, fpath: &str, raw: &RawValue, kind: &str) -> DecodedValue {
        self.anomalies.push(format!(
            "{fpath}: kind {kind} on wire {} was parsed without hints",
            raw.wire()
        ));
        DecodedValue::Raw(raw.clone())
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
        let fpath = join(path, &fd.name);
        let shown = fd.sensitive == Sensitivity::None;
        let value = match &fd.kind {
            FieldKind::EnvelopePayload => match raw.value.as_bytes() {
                Some(b) if self.too_deep(depth) => {
                    self.anomalies.push(format!(
                        "{fpath}: nested more than {MAX_NESTING} levels deep; kept as bytes"
                    ));
                    seal(Sensitivity::Secret, DecodedValue::Bytes(b.clone()))
                }
                Some(b) => self.envelope(msg, b, siblings, &fpath, depth),
                None => self.mismatch(&fpath, &raw.value, fd.kind.name()),
            },
            kind => self.kind_value(
                kind,
                fd.const_value.as_ref(),
                shown,
                &raw.value,
                &fpath,
                depth,
            ),
        };
        seal_field(fd, value)
    }

    /// Decodes `raw` as `kind`: a field's value, or a list item (which has no constant). `shown` tells
    /// whether anomalies may quote the value.
    fn kind_value(
        &mut self,
        kind: &'s FieldKind,
        constant: Option<&ConstValue>,
        shown: bool,
        raw: &RawValue,
        fpath: &str,
        depth: usize,
    ) -> DecodedValue {
        let schema = self.schema;
        match kind {
            FieldKind::Int { ty, enum_name } => match int_of(raw, ty.is_signed()) {
                Some(v) => {
                    if !ty.contains(v) {
                        self.anomalies
                            .push(format!("{fpath}: value does not fit {ty}"));
                    }
                    if let Some(ConstValue::Int(c)) = constant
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
                None => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::Bool => match raw.as_int() {
                Some(v @ (0 | 1)) => {
                    let value = v == 1;
                    if let Some(ConstValue::Bool(c)) = constant
                        && *c != value
                    {
                        self.anomalies
                            .push(format!("{fpath}: expected the constant {c}"));
                    }
                    DecodedValue::Bool(value)
                }
                _ => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::String => match raw.as_bytes() {
                Some(b) => match std::str::from_utf8(b) {
                    Ok(text) => {
                        if let Some(ConstValue::Str(c)) = constant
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
                None => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::Bytes => match raw.as_bytes() {
                Some(b) => {
                    if let Some(ConstValue::Bytes(c)) = constant
                        && c.as_slice() != b.as_ref()
                    {
                        self.anomalies
                            .push(format!("{fpath}: expected the {}-byte constant", c.len()));
                    }
                    DecodedValue::Bytes(b.clone())
                }
                None => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::Blob { codec } => match raw.as_bytes() {
                Some(b) => self.blob(codec, b, fpath),
                None => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::Message { name } => match raw.as_bytes() {
                Some(b) if self.too_deep(depth) => {
                    self.anomalies.push(format!(
                        "{fpath}: nested more than {MAX_NESTING} levels deep; kept as bytes"
                    ));
                    seal(Sensitivity::Secret, DecodedValue::Bytes(b.clone()))
                }
                Some(b) => {
                    // Laid out as the type it names, by that type's id when it has one.
                    let nested = schema.message(name);
                    match self.parse_nested(b, nested.and_then(MessageDef::type_id)) {
                        Ok(fields) => {
                            let (named, unknown) = self
                                .deeper(|decoder| decoder.body(nested, &fields, fpath, depth + 1));
                            DecodedValue::Struct {
                                name: name.clone(),
                                fields: named,
                                unknown,
                            }
                        }
                        Err(err) => {
                            self.anomalies
                                .push(format!("{fpath}: nested {name} does not parse: {err}"));
                            let class = undecoded_class(schema, nested, b, &err);
                            seal(class, DecodedValue::Bytes(b.clone()))
                        }
                    }
                }
                None => self.mismatch(fpath, raw, kind.name()),
            },
            // Floats, doubles and bytes of 0 and 1 travel as wires 0 and 1.
            FieldKind::F32 => match raw {
                RawValue::F32(v) => DecodedValue::F32(v.to_f32()),
                RawValue::Zero => DecodedValue::F32(0.0),
                RawValue::One => DecodedValue::F32(1.0),
                RawValue::F64(_) => self.unhinted(fpath, raw, kind.name()),
                _ => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::F64 => match raw {
                RawValue::F64(v) => DecodedValue::F64(v.to_f64()),
                RawValue::Zero => DecodedValue::F64(0.0),
                RawValue::One => DecodedValue::F64(1.0),
                _ => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::Byte => match raw {
                RawValue::Byte(v) => DecodedValue::Byte(*v),
                RawValue::Zero => DecodedValue::Byte(0),
                RawValue::One => DecodedValue::Byte(1),
                _ => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::Result => match raw {
                RawValue::Result(result) => DecodedValue::Result {
                    code: result.code,
                    text: result.text.clone(),
                },
                RawValue::Bytes(_) => self.unhinted(fpath, raw, kind.name()),
                _ => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::Struct { message } => match raw.as_struct() {
                Some(embedded) => self.embedded(message.as_deref(), embedded, fpath, depth),
                None => self.mismatch(fpath, raw, kind.name()),
            },
            FieldKind::List { items } => match raw.as_list() {
                Some(list) => self.list(
                    Some(items.as_ref()),
                    Sensitivity::None,
                    shown,
                    list,
                    fpath,
                    depth,
                ),
                None => self.mismatch(fpath, raw, kind.name()),
            },
            // A struct or list without a schema decodes as in an unknown field; the rest stays raw.
            FieldKind::Any => match raw {
                RawValue::Struct(_) | RawValue::List(_) => {
                    self.unknown_value(Sensitivity::None, raw, fpath, fpath, "value", 0)
                }
                other => DecodedValue::Raw(other.clone()),
            },
            // trove-schema keeps envelope payloads out of lists, and `value` handles them as fields.
            FieldKind::EnvelopePayload => self.mismatch(fpath, raw, kind.name()),
        }
    }

    /// A blob: kept as bytes, or sealed whole when its layout marks parts of itself (see the module
    /// documentation).
    fn blob(&mut self, codec: &str, bytes: &Bytes, fpath: &str) -> DecodedValue {
        let marks = self.schema.blob_marks(codec);
        if marks.is_empty() {
            return DecodedValue::Blob {
                codec: codec.to_owned(),
                bytes: bytes.clone(),
            };
        }
        let class = marks.iter().fold(Sensitivity::None, |class, mark| {
            class.strongest(mark.sensitive)
        });
        let parts = match crate::blob::marked_parts(self.schema, codec, bytes) {
            Ok(found) => found.map_or_else(Vec::new, |found| {
                found
                    .parts()
                    .map(|(_, class, part)| {
                        let value = match std::str::from_utf8(part) {
                            Ok(text) => SensitiveValue::Text(Secret::new(text.to_owned())),
                            Err(_) => SensitiveValue::Bytes(Secret::new(part.to_vec())),
                        };
                        Sensitive::new(class, value)
                    })
                    .collect()
            }),
            Err(err) => {
                self.anomalies
                    .push(format!("{fpath}: {codec} sealed whole: {err}"));
                Vec::new()
            }
        };
        DecodedValue::Sensitive(Sensitive::new(
            class,
            SensitiveValue::Blob {
                len: bytes.len(),
                parts,
            },
        ))
    }

    /// An embedded struct: laid out as `named` when its type id is that message's, else as the type its
    /// id names in the schema set (or not at all), and then sealed with the strongest mark of `named`.
    fn embedded(
        &mut self,
        named: Option<&str>,
        embedded: &RawMessage,
        fpath: &str,
        depth: usize,
    ) -> DecodedValue {
        let schema = self.schema;
        let mut floor = Sensitivity::None;
        let def = match named.and_then(|name| schema.message(name)) {
            Some(def) if def.type_id() == Some(embedded.type_id) => Some(def),
            Some(def) => {
                self.anomalies.push(format!(
                    "{fpath}: embedded type 0x{:08X} is not {}",
                    embedded.type_id, def.name
                ));
                floor = schema.strongest_sensitivity(def);
                schema.embedded_message(embedded.type_id)
            }
            None => schema.embedded_message(embedded.type_id),
        };
        if let Some(sealed) = self.refuse_descent(fpath, "struct", depth) {
            return sealed;
        }
        let (fields, unknown) =
            self.deeper(|decoder| decoder.body(def, &embedded.fields, fpath, depth + 1));
        let value = DecodedValue::Embedded(Box::new(DecodedMessage {
            name: def.map(|d| d.name.clone()),
            type_id: embedded.type_id,
            fields,
            unknown,
            anomalies: Vec::new(),
        }));
        seal(floor, value)
    }

    /// A list: each item as `items` says, or (without a schema) as an unknown value of class `class`.
    fn list(
        &mut self,
        items: Option<&'s FieldKind>,
        class: Sensitivity,
        shown: bool,
        list: &[RawValue],
        fpath: &str,
        depth: usize,
    ) -> DecodedValue {
        if let Some(sealed) = self.refuse_descent(fpath, "list", depth) {
            return sealed;
        }
        let decoded = self.deeper(|decoder| {
            list.iter()
                .enumerate()
                .map(|(index, item)| {
                    let ipath = format!("{fpath}[{index}]");
                    match items {
                        Some(kind) => {
                            decoder.kind_value(kind, None, shown, item, &ipath, depth + 1)
                        }
                        None => decoder.unknown_value(
                            class,
                            item,
                            fpath,
                            &ipath,
                            &format!("item {index}"),
                            0,
                        ),
                    }
                })
                .collect()
        });
        DecodedValue::List(decoded)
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
        let type_id = siblings
            .iter()
            .find(|f| f.num == env.type_field)
            .and_then(|f| f.value.as_int())
            .and_then(|v| u32::try_from(v).ok());
        let inner_id = type_id.unwrap_or(0);
        let inner = schema.inner_message(env, inner_id);
        if inner.is_none() {
            self.anomalies.push(format!(
                "{fpath}: inner type 0x{inner_id:08X} is not carried by {} in this schema set",
                msg.name
            ));
        }
        // The payload is laid out as the type the type field names, listed for the envelope or not.
        match self.parse_nested(payload, type_id) {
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

    /// A field the schema does not name. `guess` counts the guessed nested sequences above it.
    fn unknown(
        &mut self,
        class: Sensitivity,
        raw: &RawField,
        path: &str,
        guess: usize,
    ) -> UnknownField {
        let fpath = join(path, &format!("#{}", raw.num));
        let label = format!("field {}", raw.num);
        let value = self.unknown_value(class, &raw.value, path, &fpath, &label, guess);
        UnknownField {
            num: raw.num,
            wire: raw.wire,
            value,
        }
    }

    /// A value without a schema (an unknown field's, or a list item's) in the sequence at `path`, sealed
    /// with `class`; a value that looks sensitive is sealed anyway. `fpath` locates the contents of a
    /// struct or list, `label` names the value in the anomalies of a guess.
    fn unknown_value(
        &mut self,
        class: Sensitivity,
        raw: &RawValue,
        path: &str,
        fpath: &str,
        label: &str,
        guess: usize,
    ) -> DecodedValue {
        // Without a schema the nesting is the budget's level, which counts every kind of it.
        let depth = self.budget.depth();
        let value = match raw {
            RawValue::Bytes(b) => {
                if is_printable(b) {
                    DecodedValue::Text(String::from_utf8_lossy(b).into_owned())
                } else {
                    match self.guess_fields(label, b, path, guess) {
                        Guess::Fields(fields) => DecodedValue::Fields(self.deeper(|decoder| {
                            fields
                                .iter()
                                .map(|f| decoder.unknown(class, f, path, guess + 1))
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
            RawValue::F64(v) => DecodedValue::F64(v.to_f64()),
            RawValue::Struct(embedded) => self.embedded(None, embedded, fpath, depth),
            RawValue::List(list) => self.list(None, class, true, list, fpath, depth),
            other => DecodedValue::Raw(other.clone()),
        };
        match value {
            // A guessed nested sequence of an unmarked field seals its fields one by one (above), so a single
            // sensitive-looking field does not hide its siblings.
            DecodedValue::Fields(fields) if class == Sensitivity::None => {
                DecodedValue::Fields(fields)
            }
            other => {
                let class = if class != Sensitivity::None {
                    class
                } else {
                    raw.as_bytes()
                        .and_then(|b| looks_sensitive(b))
                        .unwrap_or(Sensitivity::None)
                };
                seal(class, other)
            }
        }
    }

    /// P1-style plausibility test for a nested sequence in an unknown field: it parses completely, has a
    /// field, uses only known wires and small field numbers. The test allocates nothing; a plausible
    /// sequence is then parsed within the budget, and one that does not fit is an anomaly.
    fn guess_fields(&mut self, label: &str, bytes: &Bytes, path: &str, guess: usize) -> Guess {
        if guess >= GUESS_DEPTH || self.too_deep(0) || bytes.len() < 2 {
            return Guess::Bytes;
        }
        let plausible = raw::is_sequence_where(bytes, |num, wire| {
            num <= 255
                && matches!(
                    wire,
                    wires::ZERO
                        | wires::ONE
                        | wires::ZIGZAG
                        | wires::VARINT
                        | wires::F64
                        | wires::BYTES
                        | wires::STRUCT
                        | wires::LIST
                )
        });
        if !plausible {
            return Guess::Bytes;
        }
        // A guess has no type id to ask the hints under.
        match self.parse_nested(bytes, None) {
            Ok(fields) => Guess::Fields(fields),
            Err(err) => {
                self.anomalies.push(format!(
                    "{}{label}: not read as nested fields: {err}",
                    if path.is_empty() {
                        String::new()
                    } else {
                        format!("{path}: ")
                    },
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

/// A raw value's text. The contents of a struct or list are not shown: without a schema nothing tells
/// which of them are sensitive (the decoder lays them out as unknown fields instead).
fn write_raw(f: &mut fmt::Formatter<'_>, raw: &RawValue) -> fmt::Result {
    match raw {
        RawValue::Bytes(b) => write_bytes(f, b),
        RawValue::Byte(v) => write!(f, "{v} (wire {})", wire::wires::BYTE),
        RawValue::F32(v) => write!(f, "{:?} (wire {})", v.to_f32(), wire::wires::F64),
        RawValue::F64(v) => write!(f, "{:?} (wire {})", v.to_f64(), wire::wires::F64),
        // The text is not shown: without a schema nothing tells whether it is sensitive.
        RawValue::Result(r) => write!(
            f,
            "result {} with <{} bytes> of text (wire {})",
            r.code,
            r.text.len(),
            wire::wires::BYTES
        ),
        RawValue::Struct(m) => write!(
            f,
            "struct 0x{:08X} with {} field(s) (wire {})",
            m.type_id,
            m.fields.len(),
            wire::wires::STRUCT
        ),
        RawValue::List(items) => write!(
            f,
            "list of {} item(s) (wire {})",
            items.len(),
            wire::wires::LIST
        ),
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
        DecodedValue::F32(v) => writeln!(f, "{v:?}"),
        DecodedValue::F64(v) => writeln!(f, "{v:?}"),
        DecodedValue::Byte(v) => writeln!(f, "{v}"),
        DecodedValue::Result { code, text } => {
            write!(f, "result {code}, text ")?;
            match std::str::from_utf8(text) {
                Ok(text) => write_text(f, text)?,
                Err(_) => write_bytes(f, text)?,
            }
            writeln!(f)
        }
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
        DecodedValue::Embedded(m) => {
            writeln!(
                f,
                "embedded {} 0x{:08X}",
                m.name.as_deref().unwrap_or("UNKNOWN"),
                m.type_id
            )?;
            write_body(f, &m.fields, &m.unknown, indent + 1)
        }
        DecodedValue::List(items) => {
            writeln!(f, "list of {}", items.len())?;
            for (index, item) in items.iter().enumerate() {
                write!(f, "{:width$}[{index}]: ", "", width = (indent + 1) * 2)?;
                write_value(f, item, indent + 1)?;
            }
            Ok(())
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

/// A double as a JSON number; JSON has none for NaN and the infinities, which become the strings
/// `"NaN"`, `"inf"` and `"-inf"`.
fn serialize_f64<S: Serializer>(value: f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.is_finite() {
        serializer.serialize_f64(value)
    } else {
        serializer.serialize_str(&format!("{value:?}"))
    }
}

struct JsonF64(f64);

impl Serialize for JsonF64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_f64(self.0, serializer)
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
            // Exactly, as a double, like a raw float.
            Self::F32(v) => serialize_f64(f64::from(*v), serializer),
            Self::F64(v) => serialize_f64(*v, serializer),
            Self::Byte(v) => serializer.serialize_u8(*v),
            Self::Result { code, text } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("code", code)?;
                match std::str::from_utf8(text) {
                    Ok(text) => map.serialize_entry("text", text)?,
                    Err(_) => {
                        map.serialize_entry("len", &text.len())?;
                        map.serialize_entry("hex", &HexBytes(text))?;
                    }
                }
                map.end()
            }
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
            Self::Embedded(m) => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("embedded", &m.name)?;
                map.serialize_entry("type_id", &format!("0x{:08X}", m.type_id))?;
                map.serialize_entry("fields", &m.fields)?;
                map.serialize_entry("unknown", &m.unknown)?;
                map.end()
            }
            Self::List(items) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("list", items)?;
                map.end()
            }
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
                    RawValue::Byte(v) => map.serialize_entry("value", v)?,
                    RawValue::F32(v) => {
                        map.serialize_entry("value", &JsonF64(f64::from(v.to_f32())))?;
                    }
                    RawValue::F64(v) => map.serialize_entry("value", &JsonF64(v.to_f64()))?,
                    // The text unshown, as in the text output.
                    RawValue::Result(r) => {
                        map.serialize_entry("code", &JsonInt(i128::from(r.code)))?;
                        map.serialize_entry("text_len", &r.text.len())?;
                    }
                    // Contents unshown, as in the text output.
                    RawValue::Struct(m) => {
                        map.serialize_entry("type_id", &format!("0x{:08X}", m.type_id))?;
                        map.serialize_entry("fields", &m.fields.len())?;
                    }
                    RawValue::List(items) => map.serialize_entry("items", &items.len())?,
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
