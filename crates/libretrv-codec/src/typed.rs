//! Typed messages: the traits and helper types the generated code (`crate::generated`) implements.
//!
//! Decoding is lenient where the protocol is: integers accept wires 0 to 3, floats, doubles and bytes
//! accept wires 0 and 1 for 0 and 1, constants are not enforced, fields the schema does not name (and
//! repeats of non-repeated fields) are kept in `unknown_fields`, and an absent field with a schema default
//! takes it. Encoding is canonical: schema order, value-rule wires unless the schema forces one, the exe's
//! rule for floats, doubles and bytes (0 as wire 0, 1 as wire 1, bit for bit), every field written even
//! when it holds its default, then the unknown fields in their original order.
//!
//! Decoding takes its fields from a [`FieldSource`]. An owned source keeps the unknown fields in the
//! vector they came in, without copying one: [`Message::from_raw_owned`], nested structs and envelope
//! inner messages decode this way. A borrowed source ([`Message::from_raw`], [`Message::from_raw_with`])
//! copies them into exactly as many slots, and so does an embedded struct (wire 23), whose fields stay in
//! the message that holds it. Nested sequences are parsed through a [`FieldBudget`], so [`ParseLimits`]
//! bound a whole message, its nested levels, structs and lists included (see `crate::limits`).

use std::fmt;

use bytes::Bytes;
use libretrv_schema::ParamKind;

use crate::limits::{FieldBudget, ParseLimits, field_vec};
use crate::raw::{
    FieldsError, RawField, RawMessage, WireHints, encode_fields, parse_fields, parse_fields_hinted,
    parse_fields_with,
};

/// The fields a typed value is decoded from: borrowed from a message the caller keeps, or owned.
#[derive(Debug)]
pub enum FieldSource<'a> {
    /// Fields of a message the caller keeps; unknown fields are copied.
    Borrowed(&'a [RawField]),
    /// Fields handed over; unknown fields stay where they are, in the same allocation.
    Owned(Vec<RawField>),
}

impl FieldSource<'_> {
    /// The fields, in wire order.
    pub fn fields(&self) -> &[RawField] {
        match self {
            Self::Borrowed(fields) => fields,
            Self::Owned(fields) => fields,
        }
    }

    /// The fields a type does not name, in wire order. `known` lists the field numbers the type names
    /// and whether each repeats. The type owns the first occurrence of a non-repeated number and every
    /// occurrence of a repeated one; the rest, repeats included, are unknown. Owned fields are kept in
    /// place; borrowed ones are counted, then copied into exactly that many slots.
    pub fn into_unknown(self, known: &[(u32, bool)]) -> Vec<RawField> {
        match self {
            Self::Owned(mut fields) => {
                let mut claims = Claims::new(known);
                fields.retain(|field| !claims.claims(field.num));
                if fields.is_empty() {
                    Vec::new()
                } else {
                    fields
                }
            }
            Self::Borrowed(fields) => {
                let mut claims = Claims::new(known);
                let count = fields.iter().filter(|f| !claims.claims(f.num)).count();
                if count == 0 {
                    return Vec::new();
                }
                let mut claims = Claims::new(known);
                let mut unknown = field_vec(count);
                unknown.extend(fields.iter().filter(|f| !claims.claims(f.num)).cloned());
                unknown
            }
        }
    }
}

/// Which occurrences of a field number a type decodes itself.
struct Claims<'k> {
    known: &'k [(u32, bool)],
    seen: Vec<bool>,
}

impl<'k> Claims<'k> {
    fn new(known: &'k [(u32, bool)]) -> Self {
        Self {
            known,
            seen: vec![false; known.len()],
        }
    }

    /// Whether this occurrence of `num` belongs to the type (and records it).
    fn claims(&mut self, num: u32) -> bool {
        let Some(index) = self.known.iter().position(|(n, _)| *n == num) else {
            return false;
        };
        if self.known.get(index).is_some_and(|(_, repeated)| *repeated) {
            return true;
        }
        match self.seen.get_mut(index) {
            Some(seen) if !*seen => {
                *seen = true;
                true
            }
            _ => false,
        }
    }
}

/// A typed view of a field sequence (a message body, an inner message or a nested struct).
pub trait FieldSet: Sized {
    /// Builds the value from fields in wire order, parsing nested sequences within `budget` (one level
    /// below `budget`'s current one). Fields the type does not name end up in `unknown_fields`, moved
    /// from an owned source and copied from a borrowed one.
    fn from_source(fields: FieldSource<'_>, budget: &mut FieldBudget) -> Result<Self, TypedError>;

    /// The fields in canonical order.
    fn to_fields(&self) -> Vec<RawField>;

    /// Builds the value from fields in wire order, without limits (unknown fields are copied).
    fn from_fields(fields: &[RawField]) -> Result<Self, TypedError> {
        Self::from_source(FieldSource::Borrowed(fields), &mut FieldBudget::unlimited())
    }
}

/// A message type with an id: top-level, or inner (carried by an envelope).
pub trait Message: FieldSet {
    /// Schema name, e.g. `AUTH_LOGIN`.
    const NAME: &'static str;
    /// Type id.
    const TYPE_ID: u32;

    /// Decodes a raw message of this type, without limits (unknown fields are copied).
    fn from_raw(raw: &RawMessage) -> Result<Self, TypedError> {
        Self::from_raw_with(raw, ParseLimits::UNLIMITED)
    }

    /// Decodes a raw message of this type within `limits`: its own field slots (top level, structs and
    /// lists) and those of every nested sequence decoded count against [`ParseLimits::max_fields`], nested
    /// sequences, structs and lists against [`ParseLimits::max_depth`]. Unknown fields are copied (at most
    /// as many as the top level holds).
    ///
    /// # Errors
    ///
    /// [`TypedError::TooManyFields`] when the message itself holds more field slots than the limit, and
    /// the errors of [`Message::from_raw`].
    fn from_raw_with(raw: &RawMessage, limits: ParseLimits) -> Result<Self, TypedError> {
        check_type(Self::TYPE_ID, raw.type_id)?;
        let mut budget = message_budget(raw.type_id, raw.slots(), limits)?;
        Self::from_source(FieldSource::Borrowed(&raw.fields), &mut budget)
    }

    /// [`Message::from_raw_with`] taking the message: unknown fields stay in the message's own vector, so
    /// decoding copies no field.
    ///
    /// # Errors
    ///
    /// As [`Message::from_raw_with`].
    fn from_raw_owned(raw: RawMessage, limits: ParseLimits) -> Result<Self, TypedError> {
        check_type(Self::TYPE_ID, raw.type_id)?;
        let mut budget = message_budget(raw.type_id, raw.slots(), limits)?;
        Self::from_source(FieldSource::Owned(raw.fields), &mut budget)
    }

    /// Encodes this message canonically.
    fn to_raw(&self) -> RawMessage {
        RawMessage {
            type_id: Self::TYPE_ID,
            fields: self.to_fields(),
        }
    }
}

fn check_type(expected: u32, got: u32) -> Result<(), TypedError> {
    if expected == got {
        Ok(())
    } else {
        Err(TypedError::WrongType { expected, got })
    }
}

/// A budget for a message that holds `slots` field slots, those charged.
fn message_budget(
    type_id: u32,
    slots: usize,
    limits: ParseLimits,
) -> Result<FieldBudget, TypedError> {
    let mut budget = FieldBudget::new(limits);
    budget
        .charge(slots)
        .map_err(|_| TypedError::TooManyFields {
            type_id,
            limit: limits.max_fields,
        })?;
    Ok(budget)
}

/// A typed blob kept as bytes, labelled with its codec from `blobs.yaml`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Blob {
    /// Codec name, e.g. `NetEventParams`.
    pub codec: &'static str,
    /// The blob bytes.
    pub bytes: Bytes,
}

impl Blob {
    /// A blob with these bytes.
    pub fn new(codec: &'static str, bytes: impl Into<Bytes>) -> Self {
        Self {
            codec,
            bytes: bytes.into(),
        }
    }
}

impl fmt::Debug for Blob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Blob({}, <{} bytes>)", self.codec, self.bytes.len())
    }
}

/// The payload of an envelope: an encoded inner field sequence, its `0x0F` included.
///
/// Kept as bytes so that an envelope decodes even when its payload does not parse; the generated
/// `inner()` method of each envelope decodes it according to the type field.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct EnvelopePayload(pub Bytes);

impl EnvelopePayload {
    /// An empty inner sequence (just `0x0F`).
    pub fn empty() -> Self {
        Self(Bytes::from_static(&[crate::wire::END_MARKER]))
    }

    /// Encodes inner fields.
    pub fn from_fields(fields: &[RawField]) -> Self {
        Self(Bytes::from(encode_fields(fields)))
    }

    /// Parses the inner fields without hints: every wire 5 a double, every wire 6 bytes
    /// ([`EnvelopePayload::parse_hinted`] reads the inner type's Floats and Results).
    pub fn parse(&self) -> Result<Vec<RawField>, FieldsError> {
        parse_fields(&self.0)
    }

    /// [`EnvelopePayload::parse`] within `limits` ([`parse_fields_with`]): a sequence over them
    /// is refused before its fields are allocated.
    pub fn parse_with(&self, limits: ParseLimits) -> Result<Vec<RawField>, FieldsError> {
        parse_fields_with(&self.0, limits)
    }

    /// Parses the inner fields laid out as type `type_id`, the inner type the envelope's type field
    /// names, asking `hints` which of its fields, and of its structs', are Floats and Results.
    pub fn parse_hinted(
        &self,
        type_id: u32,
        hints: &dyn WireHints,
    ) -> Result<Vec<RawField>, FieldsError> {
        parse_fields_hinted(&self.0, type_id, hints)
    }

    /// Payload size in bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the payload has no bytes at all (not even the end marker).
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Default for EnvelopePayload {
    fn default() -> Self {
        Self::empty()
    }
}

impl fmt::Debug for EnvelopePayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EnvelopePayload(<{} bytes>)", self.0.len())
    }
}

/// One net event as a generated module lists it (`net_events::SIGNATURES`, from the schema set's
/// `netevents.yaml`, [`libretrv_schema::NetEventDef`]): the name, the handling component where known,
/// and the parameter lists the client's handlers read and its senders write.
///
/// The lists describe events; they are not for refusing one. Where the exe extraction could not finish
/// a list it is empty, or holds [`ParamKind::UintOrBool`] for a kind-1 read it cannot name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetEventSignature {
    /// The event name, the string the client compares.
    pub name: &'static str,
    /// The handling component, field 4 of `WORLD_NET_EVENT`: its registry index (INFERRED,
    /// docs/research/protocol-map/net-events.md).
    pub component: Option<u32>,
    /// The parameter lists the client's handlers read, one per distinct list.
    pub handled: &'static [&'static [ParamKind]],
    /// The parameter lists the client's senders write, one per distinct list.
    pub sent: &'static [&'static [ParamKind]],
}

/// Why a raw message does not fit its typed form. Never contains field values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TypedError {
    /// The raw message has another type id.
    #[error("expected type 0x{expected:08X}, got 0x{got:08X}")]
    WrongType {
        /// Id of the typed message.
        expected: u32,
        /// Id of the raw message.
        got: u32,
    },
    /// A required field is absent.
    #[error("{message}: required field `{field}` is missing")]
    MissingField {
        /// Message name.
        message: &'static str,
        /// Field name.
        field: &'static str,
    },
    /// A field arrived with a wire that cannot carry its kind.
    #[error("{message}.{field}: wire {wire} does not carry {kind}")]
    WireMismatch {
        /// Message name.
        message: &'static str,
        /// Field name.
        field: &'static str,
        /// The wire seen.
        wire: u8,
        /// The kind expected.
        kind: &'static str,
    },
    /// An integer does not fit the field's type.
    #[error("{message}.{field}: value does not fit {ty}")]
    OutOfRange {
        /// Message name.
        message: &'static str,
        /// Field name.
        field: &'static str,
        /// The field type.
        ty: &'static str,
    },
    /// A string field is not UTF-8.
    #[error("{message}.{field}: text is not valid UTF-8")]
    InvalidUtf8 {
        /// Message name.
        message: &'static str,
        /// Field name.
        field: &'static str,
    },
    /// A nested field sequence does not parse.
    #[error("{message}.{field}: nested field sequence does not parse: {error}")]
    Nested {
        /// Message name.
        message: &'static str,
        /// Field name.
        field: &'static str,
        /// The parse error.
        error: FieldsError,
    },
    /// A nested message does not fit its typed form.
    #[error("{message}.{field}: {inner}")]
    NestedField {
        /// Message name.
        message: &'static str,
        /// Field name.
        field: &'static str,
        /// The nested error.
        inner: Box<TypedError>,
    },
    /// The message itself holds more field slots than [`ParseLimits::max_fields`] (its fields and the
    /// contents of their structs and lists); a nested sequence over the limit is a [`TypedError::Nested`]
    /// holding [`FieldsError::TooManyFields`] instead.
    #[error("message 0x{type_id:08X} holds more fields than the parse limit of {limit}")]
    TooManyFields {
        /// Type id of the message.
        type_id: u32,
        /// The limit.
        limit: usize,
    },
}

/// Helpers called by generated code. Not a stable API.
#[doc(hidden)]
pub mod rt {
    use std::fmt;

    use bytes::Bytes;
    use libretrv_schema::{ForceWire, Sensitivity};

    use super::{
        Blob, EnvelopePayload, FieldSet, FieldSource, Message, NetEventSignature, TypedError,
        message_budget,
    };
    use crate::limits::{FieldBudget, ParseLimits, field_vec};
    use crate::raw::{
        F32Bits, F64Bits, RawField, RawMessage, RawValue, ResultValue, encode_fields,
    };
    use crate::secret::Secret;

    /// Integer types a field can have.
    pub trait IntValue: Copy {
        /// Schema spelling.
        const TY: &'static str;
        /// Whether the type is signed.
        const SIGNED: bool;
        /// Narrows, `None` when out of range.
        fn from_wide(value: i128) -> Option<Self>;
        /// Widens.
        fn to_wide(self) -> i128;
    }

    macro_rules! int_value {
        ($($t:ty => $signed:expr),* $(,)?) => {$(
            impl IntValue for $t {
                const TY: &'static str = stringify!($t);
                const SIGNED: bool = $signed;
                fn from_wide(value: i128) -> Option<Self> {
                    <$t>::try_from(value).ok()
                }
                fn to_wide(self) -> i128 {
                    i128::from(self)
                }
            }
        )*};
    }

    int_value!(u8 => false, u16 => false, u32 => false, u64 => false, i8 => true, i16 => true, i32 => true, i64 => true);

    /// Decodes an integer from wires 0 to 3. A wire-3 value above `i64::MAX` in a signed field is read as
    /// its 64-bit two's complement (the protobuf convention for negative int fields).
    pub fn int<T: IntValue>(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<T, TypedError> {
        int_from(message, field, &raw.value)
    }

    /// [`int`] for a value without its tag (a list item).
    pub fn int_from<T: IntValue>(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<T, TypedError> {
        let wide = match value {
            RawValue::Varint(v) if T::SIGNED && *v > i64::MAX as u64 => i128::from(*v as i64),
            other => other.as_int().ok_or(TypedError::WireMismatch {
                message,
                field,
                wire: value.wire(),
                kind: "an integer",
            })?,
        };
        T::from_wide(wide).ok_or(TypedError::OutOfRange {
            message,
            field,
            ty: T::TY,
        })
    }

    /// Decodes a boolean (wire 0 or 1, or 0/1 on wires 2 and 3).
    pub fn boolean(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<bool, TypedError> {
        boolean_from(message, field, &raw.value)
    }

    /// [`boolean`] for a value without its tag.
    pub fn boolean_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<bool, TypedError> {
        match value.as_int() {
            Some(0) => Ok(false),
            Some(1) => Ok(true),
            Some(_) => Err(TypedError::OutOfRange {
                message,
                field,
                ty: "bool",
            }),
            None => Err(TypedError::WireMismatch {
                message,
                field,
                wire: value.wire(),
                kind: "a bool",
            }),
        }
    }

    /// The bytes of a wire-6 field.
    pub fn bytes(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<Bytes, TypedError> {
        bytes_from(message, field, &raw.value)
    }

    /// [`bytes`] for a value without its tag.
    pub fn bytes_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<Bytes, TypedError> {
        value.as_bytes().cloned().ok_or(TypedError::WireMismatch {
            message,
            field,
            wire: value.wire(),
            kind: "a length-delimited value",
        })
    }

    /// A wire-6 field as UTF-8 text.
    pub fn text(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<String, TypedError> {
        text_from(message, field, &raw.value)
    }

    /// [`text`] for a value without its tag.
    pub fn text_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<String, TypedError> {
        let bytes = bytes_from(message, field, value)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| TypedError::InvalidUtf8 { message, field })
    }

    /// A wire-6 field as secret UTF-8 text.
    pub fn secret_text(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<Secret<String>, TypedError> {
        secret_text_from(message, field, &raw.value)
    }

    /// [`secret_text`] for a value without its tag.
    pub fn secret_text_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<Secret<String>, TypedError> {
        text_from(message, field, value).map(Secret::new)
    }

    /// A wire-6 field as secret bytes.
    pub fn secret_bytes(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<Secret<Vec<u8>>, TypedError> {
        secret_bytes_from(message, field, &raw.value)
    }

    /// [`secret_bytes`] for a value without its tag.
    pub fn secret_bytes_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<Secret<Vec<u8>>, TypedError> {
        bytes_from(message, field, value).map(|b| Secret::new(b.to_vec()))
    }

    /// A wire-6 field as a blob.
    pub fn blob(
        message: &'static str,
        field: &'static str,
        codec: &'static str,
        raw: &RawField,
    ) -> Result<Blob, TypedError> {
        blob_from(message, field, codec, &raw.value)
    }

    /// [`blob`] for a value without its tag.
    pub fn blob_from(
        message: &'static str,
        field: &'static str,
        codec: &'static str,
        value: &RawValue,
    ) -> Result<Blob, TypedError> {
        bytes_from(message, field, value).map(|bytes| Blob { codec, bytes })
    }

    /// A wire-6 field as an envelope payload (not parsed here).
    pub fn envelope_payload(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<EnvelopePayload, TypedError> {
        bytes(message, field, raw).map(EnvelopePayload)
    }

    /// A wire-6 field as a nested typed struct, parsed one level below `budget`'s current one and
    /// charged to it. The parsed fields are handed over, so the struct's unknown fields are not copied.
    pub fn nested<T: FieldSet>(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
        budget: &mut FieldBudget,
    ) -> Result<T, TypedError> {
        nested_from(message, field, &raw.value, budget)
    }

    /// [`nested`] for a value without its tag.
    pub fn nested_from<T: FieldSet>(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
        budget: &mut FieldBudget,
    ) -> Result<T, TypedError> {
        let bytes = value.as_bytes().ok_or(TypedError::WireMismatch {
            message,
            field,
            wire: value.wire(),
            kind: "a length-delimited value",
        })?;
        let fields = budget
            .parse_nested(bytes)
            .map_err(|error| TypedError::Nested {
                message,
                field,
                error,
            })?;
        budget
            .descend(|budget| T::from_source(FieldSource::Owned(fields), budget))
            .map_err(|inner| TypedError::NestedField {
                message,
                field,
                inner: Box::new(inner),
            })
    }

    /// A double: eight bytes on wire 5, or 0.0 and 1.0 on wires 0 and 1, as the exe's writers send them
    /// (FACT, docs/research/protocol-map/encoding.md section 2).
    pub fn f64_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<F64Bits, TypedError> {
        match value {
            RawValue::F64(v) => Ok(*v),
            RawValue::Zero => Ok(F64Bits::from_f64(0.0)),
            RawValue::One => Ok(F64Bits::from_f64(1.0)),
            other => Err(TypedError::WireMismatch {
                message,
                field,
                wire: other.wire(),
                kind: "an f64",
            }),
        }
    }

    /// A float: four bytes on wire 5, as a parse under [`crate::Hint::Float`] reads them, or 0.0 and 1.0
    /// on wires 0 and 1 (FACT, as [`f64_from`]). A wire-5 double, an unhinted parse's eight bytes, does
    /// not fit.
    pub fn f32_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<F32Bits, TypedError> {
        match value {
            RawValue::F32(v) => Ok(*v),
            RawValue::Zero => Ok(F32Bits::from_f32(0.0)),
            RawValue::One => Ok(F32Bits::from_f32(1.0)),
            other => Err(TypedError::WireMismatch {
                message,
                field,
                wire: other.wire(),
                kind: "a four-byte f32",
            }),
        }
    }

    /// A byte: one byte on wire 4, or 0 and 1 on wires 0 and 1 (FACT, as [`f64_from`]).
    pub fn byte_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<u8, TypedError> {
        match value {
            RawValue::Byte(v) => Ok(*v),
            RawValue::Zero => Ok(0),
            RawValue::One => Ok(1),
            other => Err(TypedError::WireMismatch {
                message,
                field,
                wire: other.wire(),
                kind: "a byte",
            }),
        }
    }

    /// A result: a code and a text on wire 6, as a parse under [`crate::Hint::Result`] reads them. The
    /// exe writes a Result on wire 6 only (FACT, as [`f64_from`]), so wires 0 and 1 do not fit, and
    /// neither does an unhinted parse's length and bytes.
    pub fn result_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<ResultValue, TypedError> {
        match value {
            RawValue::Result(result) => Ok(ResultValue::clone(result)),
            other => Err(TypedError::WireMismatch {
                message,
                field,
                wire: other.wire(),
                kind: "a result",
            }),
        }
    }

    /// A wire-23 value as the typed message `T`, whose type id it must carry. Its fields were charged
    /// with the sequence that holds them; they are decoded one level below `budget`'s current one, and
    /// its unknown fields are copied.
    pub fn embedded_from<T: Message>(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
        budget: &mut FieldBudget,
    ) -> Result<T, TypedError> {
        let embedded = value.as_struct().ok_or(TypedError::WireMismatch {
            message,
            field,
            wire: value.wire(),
            kind: "an embedded struct",
        })?;
        let nested = |inner: TypedError| TypedError::NestedField {
            message,
            field,
            inner: Box::new(inner),
        };
        if embedded.type_id != T::TYPE_ID {
            return Err(nested(TypedError::WrongType {
                expected: T::TYPE_ID,
                got: embedded.type_id,
            }));
        }
        budget
            .check_child_depth()
            .map_err(|error| TypedError::Nested {
                message,
                field,
                error,
            })?;
        budget
            .descend(|budget| T::from_source(FieldSource::Borrowed(&embedded.fields), budget))
            .map_err(nested)
    }

    /// A wire-23 value of a type the schema does not name, kept as it came.
    pub fn raw_struct_from(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
    ) -> Result<RawMessage, TypedError> {
        value.as_struct().cloned().ok_or(TypedError::WireMismatch {
            message,
            field,
            wire: value.wire(),
            kind: "an embedded struct",
        })
    }

    /// A wire-31 value, each item decoded by `item` one level below `budget`'s current one. The items
    /// were charged with the sequence that holds the list.
    pub fn list_from<T>(
        message: &'static str,
        field: &'static str,
        value: &RawValue,
        budget: &mut FieldBudget,
        mut item: impl FnMut(&RawValue, &mut FieldBudget) -> Result<T, TypedError>,
    ) -> Result<Vec<T>, TypedError> {
        let items = value.as_list().ok_or(TypedError::WireMismatch {
            message,
            field,
            wire: value.wire(),
            kind: "a list",
        })?;
        budget
            .check_child_depth()
            .map_err(|error| TypedError::Nested {
                message,
                field,
                error,
            })?;
        budget.descend(|budget| {
            let mut out = Vec::with_capacity(items.len());
            for value in items {
                out.push(item(value, budget)?);
            }
            Ok(out)
        })
    }

    /// An envelope's inner message, whose fields `budget` already charged at the level below the
    /// envelope's body: decoded one level deeper, its fields handed over.
    pub fn inner<T: FieldSet>(raw: RawMessage, budget: &mut FieldBudget) -> Result<T, TypedError> {
        budget.descend(|budget| T::from_source(FieldSource::Owned(raw.fields), budget))
    }

    /// The budget of an envelope's inner message: the envelope's own `slots` charged first.
    pub fn envelope_budget(
        type_id: u32,
        slots: usize,
        limits: ParseLimits,
    ) -> Result<FieldBudget, TypedError> {
        message_budget(type_id, slots, limits)
    }

    /// Field slots of fields kept as they came (unknown fields), structs and lists included.
    pub fn slots(fields: &[RawField]) -> usize {
        fields.iter().map(RawField::slots).sum()
    }

    /// A message of a type the schema set does not name, kept as it came, within `limits`.
    pub fn unknown_message(raw: RawMessage, limits: ParseLimits) -> Result<RawMessage, TypedError> {
        message_budget(raw.type_id, raw.slots(), limits)?;
        Ok(raw)
    }

    /// A copy of a message of a type the schema set does not name, within `limits`; the copy's top
    /// level takes exactly as many slots as the message has fields.
    pub fn copy_unknown_message(
        raw: &RawMessage,
        limits: ParseLimits,
    ) -> Result<RawMessage, TypedError> {
        message_budget(raw.type_id, raw.slots(), limits)?;
        let mut fields = field_vec(raw.fields.len());
        fields.extend(raw.fields.iter().cloned());
        Ok(RawMessage {
            type_id: raw.type_id,
            fields,
        })
    }

    /// A required field's value.
    pub fn required<T>(
        message: &'static str,
        field: &'static str,
        value: Option<T>,
    ) -> Result<T, TypedError> {
        value.ok_or(TypedError::MissingField { message, field })
    }

    /// An integer field, by the value rule or on a forced wire.
    pub fn int_field<T: IntValue>(num: u32, value: T, force: Option<ForceWire>) -> RawField {
        RawField::new(num, int_raw(value, force))
    }

    /// An integer value, by the value rule or on a forced wire.
    pub fn int_raw<T: IntValue>(value: T, force: Option<ForceWire>) -> RawValue {
        let wide = value.to_wide();
        let raw = match force {
            Some(force) => RawValue::forced(wide, force),
            None => None,
        };
        // Every u8..u64 and i8..i64 value fits the value rule.
        raw.or_else(|| RawValue::from_int(wide)).unwrap_or_default()
    }

    /// A boolean field (wire 0 or 1).
    pub fn bool_field(num: u32, value: bool) -> RawField {
        RawField::new(num, bool_raw(value))
    }

    /// A boolean value (wire 0 or 1).
    pub fn bool_raw(value: bool) -> RawValue {
        if value { RawValue::One } else { RawValue::Zero }
    }

    /// A wire-6 field holding a copy of `bytes`.
    pub fn bytes_field(num: u32, bytes: &[u8]) -> RawField {
        RawField::new(num, bytes_raw(bytes))
    }

    /// A wire-6 value holding a copy of `bytes`.
    pub fn bytes_raw(bytes: &[u8]) -> RawValue {
        RawValue::Bytes(Bytes::copy_from_slice(bytes))
    }

    /// A wire-6 field sharing `bytes`.
    pub fn shared_bytes_field(num: u32, bytes: &Bytes) -> RawField {
        RawField::bytes(num, bytes.clone())
    }

    /// A wire-6 value sharing `bytes`.
    pub fn shared_bytes_raw(bytes: &Bytes) -> RawValue {
        RawValue::Bytes(bytes.clone())
    }

    /// A wire-6 field holding a nested struct.
    pub fn nested_field<T: FieldSet>(num: u32, value: &T) -> RawField {
        RawField::new(num, nested_raw(value))
    }

    /// A wire-6 value holding a nested struct.
    pub fn nested_raw<T: FieldSet>(value: &T) -> RawValue {
        RawValue::Bytes(Bytes::from(encode_fields(&value.to_fields())))
    }

    /// A wire-23 value embedding a typed message.
    pub fn embedded_raw<T: Message>(value: &T) -> RawValue {
        RawValue::Struct(value.to_raw())
    }

    /// A double by the exe's rule: 0.0 as wire 0, 1.0 as wire 1, anything else as wire 5 (FACT,
    /// docs/research/protocol-map/encoding.md section 2). The comparison is of the bits, so negative zero
    /// stays wire 5.
    pub fn f64_raw(value: F64Bits) -> RawValue {
        match value.to_bits() {
            0 => RawValue::Zero,
            bits if bits == 1.0f64.to_bits() => RawValue::One,
            _ => RawValue::F64(value),
        }
    }

    /// A float by the exe's rule, as [`f64_raw`]: 0.0 as wire 0, 1.0 as wire 1, else four bytes on wire 5.
    pub fn f32_raw(value: F32Bits) -> RawValue {
        match value.to_bits() {
            0 => RawValue::Zero,
            bits if bits == 1.0f32.to_bits() => RawValue::One,
            _ => RawValue::F32(value),
        }
    }

    /// A byte by the exe's rule: 0 as wire 0, 1 as wire 1, else one byte on wire 4 (FACT, as
    /// [`f64_raw`]).
    pub fn byte_raw(value: u8) -> RawValue {
        match value {
            0 => RawValue::Zero,
            1 => RawValue::One,
            v => RawValue::Byte(v),
        }
    }

    /// A result on wire 6: its code, then its text.
    pub fn result_raw(value: &ResultValue) -> RawValue {
        RawValue::Result(Box::new(value.clone()))
    }

    /// The event named `name` in `table`, a generated `net_events::SIGNATURES` (sorted by name).
    pub fn net_event<'t>(
        table: &'t [NetEventSignature],
        name: &str,
    ) -> Option<&'t NetEventSignature> {
        table
            .binary_search_by(|event| event.name.cmp(name))
            .ok()
            .and_then(|at| table.get(at))
    }

    /// A field with a raw value of any wire.
    pub fn any_field(num: u32, value: &RawValue) -> RawField {
        RawField::new(num, value.clone())
    }

    /// `Debug` adapter that prints a sensitive field as a placeholder.
    pub struct Masked<'a, T: ?Sized>(pub &'a T, pub Sensitivity);

    /// `Debug` placeholder for a sensitive struct or list, whatever it holds: `<personal>`, ...
    pub struct Hidden(pub Sensitivity);

    impl fmt::Debug for Hidden {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(self.0, None, f)
        }
    }

    /// `Debug` placeholders for a repeated sensitive struct or list field: one [`Hidden`] per element.
    pub struct HiddenEach(pub usize, pub Sensitivity);

    impl fmt::Debug for HiddenEach {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_list()
                .entries((0..self.0).map(|_| Hidden(self.1)))
                .finish()
        }
    }

    /// Values that can print themselves masked.
    pub trait MaskedDebug {
        /// Writes the placeholder for this value.
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result;
    }

    fn placeholder(
        class: Sensitivity,
        len: Option<usize>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let label = match class {
            Sensitivity::AccountId => "account_id",
            Sensitivity::Personal => "personal",
            Sensitivity::Secret | Sensitivity::None => "secret",
        };
        match len {
            Some(len) => write!(f, "<{label} {len} bytes>"),
            None => write!(f, "<{label}>"),
        }
    }

    impl<T: MaskedDebug + ?Sized> fmt::Debug for Masked<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.0.fmt_masked(self.1, f)
        }
    }

    impl MaskedDebug for Secret<String> {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(class, Some(self.len()), f)
        }
    }

    impl MaskedDebug for Secret<Vec<u8>> {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(class, Some(self.len()), f)
        }
    }

    impl MaskedDebug for String {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(class, Some(self.len()), f)
        }
    }

    impl MaskedDebug for Bytes {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(class, Some(self.len()), f)
        }
    }

    impl MaskedDebug for Blob {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(class, Some(self.bytes.len()), f)
        }
    }

    /// A marked result prints as one placeholder with the size of its text, its code hidden too.
    impl MaskedDebug for ResultValue {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(class, Some(self.text.len()), f)
        }
    }

    impl MaskedDebug for RawValue {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            placeholder(class, self.as_bytes().map(Bytes::len), f)
        }
    }

    macro_rules! masked_scalar {
        ($($t:ty),*) => {$(
            impl MaskedDebug for $t {
                fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    placeholder(class, None, f)
                }
            }
        )*};
    }

    masked_scalar!(u8, u16, u32, u64, i8, i16, i32, i64, bool);

    impl<T: MaskedDebug> MaskedDebug for Option<T> {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Some(value) => f.debug_tuple("Some").field(&Masked(value, class)).finish(),
                None => f.write_str("None"),
            }
        }
    }

    impl<T: MaskedDebug> MaskedDebug for Vec<T> {
        fn fmt_masked(&self, class: Sensitivity, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_list()
                .entries(self.iter().map(|v| Masked(v, class)))
                .finish()
        }
    }
}

#[cfg(test)]
mod tests {
    use libretrv_schema::{ForceWire, Sensitivity};

    use super::rt;
    use super::*;
    use crate::raw::RawValue;
    use crate::secret::Secret;

    #[test]
    fn int_wires_and_ranges() {
        let f = |value| RawField::new(0, value);
        assert_eq!(rt::int::<u32>("M", "f", &f(RawValue::Zero)), Ok(0));
        assert_eq!(rt::int::<u32>("M", "f", &f(RawValue::One)), Ok(1));
        assert_eq!(rt::int::<i32>("M", "f", &f(RawValue::Zigzag(-5))), Ok(-5));
        assert_eq!(
            rt::int::<i32>("M", "f", &f(RawValue::Varint(u64::MAX - 4))),
            Ok(-5)
        );
        assert!(matches!(
            rt::int::<u32>("M", "f", &f(RawValue::Zigzag(-1))),
            Err(TypedError::OutOfRange { .. })
        ));
        assert!(matches!(
            rt::int::<u8>("M", "f", &f(RawValue::Varint(256))),
            Err(TypedError::OutOfRange { .. })
        ));
        assert!(matches!(
            rt::int::<u64>("M", "f", &f(RawValue::Bytes(Bytes::new()))),
            Err(TypedError::WireMismatch { wire: 6, .. })
        ));
        assert_eq!(
            rt::int_field(2, 1u64, Some(ForceWire::Varint)).value,
            RawValue::Varint(1)
        );
        assert_eq!(rt::int_field(2, 1u64, None).value, RawValue::One);
        assert_eq!(rt::int_field(2, -7i32, None).value, RawValue::Zigzag(-7));
    }

    /// Wires 0 and 1 read as 0 and 1 for floats, doubles and bytes, and writing follows the exe's rule:
    /// 0 and 1 (bit for bit) as wires 0 and 1, anything else on the kind's own wire.
    #[test]
    fn floats_doubles_bytes_and_results() {
        use crate::raw::{F32Bits, F64Bits, ResultValue};

        let f32_of = |value: &RawValue| rt::f32_from("M", "f", value).map(F32Bits::to_f32);
        let f64_of = |value: &RawValue| rt::f64_from("M", "f", value).map(F64Bits::to_f64);
        assert_eq!(f32_of(&RawValue::Zero), Ok(0.0));
        assert_eq!(f32_of(&RawValue::One), Ok(1.0));
        assert_eq!(f32_of(&RawValue::F32(F32Bits::from_f32(2.5))), Ok(2.5));
        assert_eq!(f64_of(&RawValue::Zero), Ok(0.0));
        assert_eq!(f64_of(&RawValue::One), Ok(1.0));
        assert_eq!(rt::byte_from("M", "f", &RawValue::Zero), Ok(0));
        assert_eq!(rt::byte_from("M", "f", &RawValue::One), Ok(1));
        assert_eq!(rt::byte_from("M", "f", &RawValue::Byte(200)), Ok(200));
        // An unhinted parse reads a float's wire 5 as eight bytes and a result as a length and bytes.
        assert!(matches!(
            f32_of(&RawValue::F64(F64Bits::from_f64(2.5))),
            Err(TypedError::WireMismatch {
                wire: 5,
                kind: "a four-byte f32",
                ..
            })
        ));
        assert!(matches!(
            rt::result_from("M", "f", &RawValue::Bytes(Bytes::from_static(b"\x06ab"))),
            Err(TypedError::WireMismatch { wire: 6, .. })
        ));
        // A Result travels on wire 6 only.
        assert!(rt::result_from("M", "f", &RawValue::Zero).is_err());
        assert!(rt::byte_from("M", "f", &RawValue::Varint(2)).is_err());
        let result = ResultValue {
            code: -2,
            text: Bytes::from_static(b"no"),
        };
        assert_eq!(
            rt::result_from("M", "f", &rt::result_raw(&result)),
            Ok(result)
        );

        assert_eq!(rt::f32_raw(F32Bits::from_f32(0.0)), RawValue::Zero);
        assert_eq!(rt::f32_raw(F32Bits::from_f32(1.0)), RawValue::One);
        assert_eq!(rt::f64_raw(F64Bits::from_f64(0.0)), RawValue::Zero);
        assert_eq!(rt::f64_raw(F64Bits::from_f64(1.0)), RawValue::One);
        for value in [-0.0f32, -1.0, 0.5, f32::NAN] {
            let bits = F32Bits::from_f32(value);
            assert_eq!(rt::f32_raw(bits), RawValue::F32(bits), "{value}");
        }
        for value in [-0.0f64, 1.0 + f64::EPSILON, f64::INFINITY] {
            let bits = F64Bits::from_f64(value);
            assert_eq!(rt::f64_raw(bits), RawValue::F64(bits), "{value}");
        }
        assert_eq!(
            [0u8, 1, 2, 255].map(rt::byte_raw),
            [
                RawValue::Zero,
                RawValue::One,
                RawValue::Byte(2),
                RawValue::Byte(255)
            ]
        );
    }

    #[test]
    fn net_events_are_found_by_name() {
        const TABLE: &[NetEventSignature] = &[
            NetEventSignature {
                name: "Alpha",
                component: Some(3),
                handled: &[&[]],
                sent: &[],
            },
            NetEventSignature {
                name: "Beta",
                component: None,
                handled: &[],
                sent: &[&[ParamKind::Int64, ParamKind::ListIntString]],
            },
        ];
        assert_eq!(
            rt::net_event(TABLE, "Beta").map(|e| e.sent),
            Some(&[&[ParamKind::Int64, ParamKind::ListIntString][..]][..])
        );
        assert_eq!(
            rt::net_event(TABLE, "Alpha").and_then(|e| e.component),
            Some(3)
        );
        assert!(rt::net_event(TABLE, "Gamma").is_none());
        assert!(rt::net_event(&[], "Alpha").is_none());
    }

    #[test]
    fn masked_debug() {
        let secret = Secret::new(String::from("ticket"));
        assert_eq!(
            format!("{:?}", rt::Masked(&secret, Sensitivity::Secret)),
            "<secret 6 bytes>"
        );
        assert_eq!(
            format!("{:?}", rt::Masked(&42u64, Sensitivity::AccountId)),
            "<account_id>"
        );
        assert_eq!(
            format!("{:?}", rt::Masked(&Some(7i32), Sensitivity::Secret)),
            "Some(<secret>)"
        );
        assert_eq!(
            format!("{:?}", EnvelopePayload::empty()),
            "EnvelopePayload(<1 bytes>)"
        );
        let result = crate::raw::ResultValue {
            code: 7,
            text: Bytes::from_static(b"hush"),
        };
        assert_eq!(
            format!("{:?}", rt::Masked(&result, Sensitivity::Personal)),
            "<personal 4 bytes>"
        );
    }
}
