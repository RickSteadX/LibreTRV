//! Value encodings shared by the table modules: JSON columns, canonical JSON, digests, hex blobs.

use rusqlite::ToSql;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSqlOutput, ValueRef};
use serde::Deserializer as _;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// SQL adapter writing a JSON value as compact JSON text.
pub(crate) struct JsonRef<'a>(pub &'a Value);

impl ToSql for JsonRef<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        serde_json::to_string(self.0)
            .map(ToSqlOutput::from)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))
    }
}

/// SQL adapter reading a JSON text column.
pub(crate) struct JsonText(pub Value);

impl FromSql for JsonText {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(JsonText)
            .map_err(|err| FromSqlError::Other(Box::new(err)))
    }
}

/// Writes an optional JSON value; `None` and a JSON `null` both become SQL NULL. Staged rows
/// serialise both as `null` too, so a value reads back the same whichever path wrote it.
pub(crate) fn json_param(value: Option<&Value>) -> Option<JsonRef<'_>> {
    value.filter(|value| !value.is_null()).map(JsonRef)
}

/// Reads an optional JSON column; SQL NULL (or a stored JSON `null`) reads as `None`.
pub(crate) fn json_column(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<Value>> {
    Ok(row
        .get::<_, Option<JsonText>>(index)?
        .map(|json| json.0)
        .filter(|value| !value.is_null()))
}

/// The value under `key` of the JSON object `text`; `None` when it has none or is no object. The
/// other values are checked but not built, which is most of the work on a large object.
pub(crate) fn json_field(text: &str, key: &str) -> serde_json::Result<Option<Value>> {
    struct Field<'k>(&'k str);

    impl<'de> Visitor<'de> for Field<'_> {
        type Value = Option<Value>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a JSON object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut found = None;
            while let Some(key) = map.next_key::<String>()? {
                if key == self.0 {
                    found = Some(map.next_value()?);
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(found)
        }
    }

    if !text.trim_start().starts_with('{') {
        return Ok(None);
    }
    let mut json = serde_json::Deserializer::from_str(text);
    let found = json.deserialize_map(Field(key))?;
    json.end()?;
    Ok(found)
}

/// Canonical JSON text: object keys sorted bytewise at every level, no insignificant whitespace.
pub(crate) fn canonical_json(value: &Value) -> String {
    sorted(value).to_string()
}

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key.clone(), sorted(value)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        scalar => scalar.clone(),
    }
}

/// Lower-case hex SHA-256 of `data`.
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// True when `err` is a foreign key violation (the referenced account or world does not exist).
pub(crate) fn is_foreign_key_violation(err: &rusqlite::Error) -> bool {
    err.sqlite_extended_error_code() == Some(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY)
}

/// True when `err` is a unique constraint violation (a row with the same key exists).
pub(crate) fn is_unique_violation(err: &rusqlite::Error) -> bool {
    err.sqlite_extended_error_code() == Some(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

/// Serde adapter for `Vec<u8>` as a hex string.
pub(crate) mod hex_bytes {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(value: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(value))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        hex::decode(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// Serde adapter for `Option<Vec<u8>>` as an optional hex string.
pub(crate) mod hex_bytes_opt {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        value: &Option<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(bytes) => serializer.serialize_some(&hex::encode(bytes)),
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| hex::decode(text).map_err(D::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn canonical_json_sorts_nested_keys() {
        let value = json!({"b": 1, "a": {"z": [ {"y": 2, "x": 1} ], "c": null}});
        assert_eq!(
            canonical_json(&value),
            r#"{"a":{"c":null,"z":[{"x":1,"y":2}]},"b":1}"#
        );
    }

    #[test]
    fn json_field_reads_one_key() {
        let text = r#"{"a":{"x":[1.5,"}"]},"b":null,"c\u0064":"last"}"#;
        assert_eq!(
            json_field(text, "a").unwrap(),
            Some(json!({"x": [1.5, "}"]}))
        );
        assert_eq!(json_field(text, "b").unwrap(), Some(Value::Null));
        assert_eq!(json_field(text, "cd").unwrap(), Some(json!("last")));
        assert_eq!(json_field(text, "x").unwrap(), None);
        assert_eq!(json_field("[1]", "x").unwrap(), None);
        assert!(json_field(r#"{"a":1,"b":}"#, "a").is_err());
        assert!(json_field(r#"{"a":1} x"#, "a").is_err());
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
