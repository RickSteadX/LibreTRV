//! Builders of binfab trees for the crate's tests.

use super::{Element, Field, Object, Value};
use crate::varint::zigzag;

pub(crate) fn field(number: u64, value: Value<'static>) -> Field<'static> {
    Field { number, value }
}

pub(crate) fn int(number: u64, value: i64) -> Field<'static> {
    field(number, Value::Varint(zigzag(value)))
}

pub(crate) fn string(number: u64, value: &'static str) -> Field<'static> {
    field(number, Value::Bytes(value.as_bytes()))
}

pub(crate) fn float(number: u64, value: f32) -> Field<'static> {
    field(number, Value::Fixed32(value.to_bits()))
}

/// An object of `fields`.
pub(crate) fn object(fields: Vec<Field<'static>>) -> Object<'static> {
    Object { fields }
}

/// An object of `fields`, as a value.
pub(crate) fn obj(fields: Vec<Field<'static>>) -> Value<'static> {
    Value::Object(Object { fields })
}

pub(crate) fn list(items: Vec<Value<'static>>, element: Element) -> Value<'static> {
    Value::Vector {
        items,
        element,
        header_extra: 0,
    }
}
