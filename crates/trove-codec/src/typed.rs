//! Typed messages: the traits and helper types the generated code (`crate::generated`) implements.
//!
//! Decoding is lenient where the protocol is: integers accept wires 0 to 3, constants are not enforced,
//! fields the schema does not name (and repeats of non-repeated fields) are kept in `unknown_fields`.
//! Encoding is canonical: schema order, value-rule wires unless the schema forces one, then the unknown
//! fields in their original order.
//!
//! Decoding takes its fields from a [`FieldSource`]. An owned source keeps the unknown fields in the
//! vector they came in, without copying one: [`Message::from_raw_owned`], nested structs and envelope
//! inner messages decode this way. A borrowed source ([`Message::from_raw`], [`Message::from_raw_with`])
//! copies them into exactly as many slots. Nested sequences are parsed through a [`FieldBudget`], so
//! [`ParseLimits`] bound a whole message, its nested levels included (see `crate::limits`).

use std::fmt;

use bytes::Bytes;

use crate::limits::{FieldBudget, ParseLimits, field_vec};
use crate::raw::{FieldsError, RawField, RawMessage, encode_fields, parse_fields};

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

    /// Decodes a raw message of this type within `limits`: its top-level fields and those of every nested
    /// sequence decoded count against [`ParseLimits::max_fields`], nested sequences against
    /// [`ParseLimits::max_depth`]. Unknown fields are copied (at most as many as the top level holds).
    ///
    /// # Errors
    ///
    /// [`TypedError::TooManyFields`] when the message itself holds more fields than the limit, and the
    /// errors of [`Message::from_raw`].
    fn from_raw_with(raw: &RawMessage, limits: ParseLimits) -> Result<Self, TypedError> {
        check_type(Self::TYPE_ID, raw.type_id)?;
        let mut budget = message_budget(raw.type_id, raw.fields.len(), limits)?;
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
        let mut budget = message_budget(raw.type_id, raw.fields.len(), limits)?;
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

/// A budget for a message whose top level holds `fields` fields, those charged.
fn message_budget(
    type_id: u32,
    fields: usize,
    limits: ParseLimits,
) -> Result<FieldBudget, TypedError> {
    let mut budget = FieldBudget::new(limits);
    budget
        .charge(fields)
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

    /// Parses the inner fields.
    pub fn parse(&self) -> Result<Vec<RawField>, FieldsError> {
        parse_fields(&self.0)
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
    /// The message itself holds more fields than [`ParseLimits::max_fields`]; a nested sequence over the
    /// limit is a [`TypedError::Nested`] holding [`FieldsError::TooManyFields`] instead.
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
    use trove_schema::{ForceWire, Sensitivity};

    use super::{Blob, EnvelopePayload, FieldSet, FieldSource, TypedError, message_budget};
    use crate::limits::{FieldBudget, ParseLimits, field_vec};
    use crate::raw::{RawField, RawMessage, RawValue, encode_fields};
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
        let wide = match &raw.value {
            RawValue::Varint(v) if T::SIGNED && *v > i64::MAX as u64 => i128::from(*v as i64),
            other => other.as_int().ok_or(TypedError::WireMismatch {
                message,
                field,
                wire: raw.value.wire(),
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
        match raw.value.as_int() {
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
                wire: raw.value.wire(),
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
        raw.value
            .as_bytes()
            .cloned()
            .ok_or(TypedError::WireMismatch {
                message,
                field,
                wire: raw.value.wire(),
                kind: "a length-delimited value",
            })
    }

    /// A wire-6 field as UTF-8 text.
    pub fn text(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<String, TypedError> {
        let bytes = bytes(message, field, raw)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| TypedError::InvalidUtf8 { message, field })
    }

    /// A wire-6 field as secret UTF-8 text.
    pub fn secret_text(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<Secret<String>, TypedError> {
        text(message, field, raw).map(Secret::new)
    }

    /// A wire-6 field as secret bytes.
    pub fn secret_bytes(
        message: &'static str,
        field: &'static str,
        raw: &RawField,
    ) -> Result<Secret<Vec<u8>>, TypedError> {
        bytes(message, field, raw).map(|b| Secret::new(b.to_vec()))
    }

    /// A wire-6 field as a blob.
    pub fn blob(
        message: &'static str,
        field: &'static str,
        codec: &'static str,
        raw: &RawField,
    ) -> Result<Blob, TypedError> {
        bytes(message, field, raw).map(|bytes| Blob { codec, bytes })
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
        let bytes = raw.value.as_bytes().ok_or(TypedError::WireMismatch {
            message,
            field,
            wire: raw.value.wire(),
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

    /// An envelope's inner message, whose fields `budget` already charged at the level below the
    /// envelope's body: decoded one level deeper, its fields handed over.
    pub fn inner<T: FieldSet>(raw: RawMessage, budget: &mut FieldBudget) -> Result<T, TypedError> {
        budget.descend(|budget| T::from_source(FieldSource::Owned(raw.fields), budget))
    }

    /// The budget of an envelope's inner message: the envelope's own `fields` charged first.
    pub fn envelope_budget(
        type_id: u32,
        fields: usize,
        limits: ParseLimits,
    ) -> Result<FieldBudget, TypedError> {
        message_budget(type_id, fields, limits)
    }

    /// A message of a type the schema set does not name, kept as it came, within `limits`.
    pub fn unknown_message(raw: RawMessage, limits: ParseLimits) -> Result<RawMessage, TypedError> {
        message_budget(raw.type_id, raw.fields.len(), limits)?;
        Ok(raw)
    }

    /// A copy of a message of a type the schema set does not name, within `limits`; the copy takes
    /// exactly as many slots as the message has fields.
    pub fn copy_unknown_message(
        raw: &RawMessage,
        limits: ParseLimits,
    ) -> Result<RawMessage, TypedError> {
        message_budget(raw.type_id, raw.fields.len(), limits)?;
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
        let wide = value.to_wide();
        let raw = match force {
            Some(force) => RawValue::forced(wide, force),
            None => None,
        };
        // Every u8..u64 and i8..i64 value fits the value rule.
        let raw = raw.or_else(|| RawValue::from_int(wide)).unwrap_or_default();
        RawField::new(num, raw)
    }

    /// A boolean field (wire 0 or 1).
    pub fn bool_field(num: u32, value: bool) -> RawField {
        RawField::new(num, if value { RawValue::One } else { RawValue::Zero })
    }

    /// A wire-6 field holding a copy of `bytes`.
    pub fn bytes_field(num: u32, bytes: &[u8]) -> RawField {
        RawField::bytes(num, Bytes::copy_from_slice(bytes))
    }

    /// A wire-6 field sharing `bytes`.
    pub fn shared_bytes_field(num: u32, bytes: &Bytes) -> RawField {
        RawField::bytes(num, bytes.clone())
    }

    /// A wire-6 field holding a nested struct.
    pub fn nested_field<T: FieldSet>(num: u32, value: &T) -> RawField {
        RawField::bytes(num, encode_fields(&value.to_fields()))
    }

    /// A field with a raw value of any wire.
    pub fn any_field(num: u32, value: &RawValue) -> RawField {
        RawField::new(num, value.clone())
    }

    /// `Debug` adapter that prints a sensitive field as a placeholder.
    pub struct Masked<'a, T: ?Sized>(pub &'a T, pub Sensitivity);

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
    use trove_schema::{ForceWire, Sensitivity};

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
    }
}
