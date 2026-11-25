//! Timestamps as stored: RFC 3339 in UTC with a fixed six-digit fraction
//! (`2026-10-18T19:23:00.000000Z`), so lexical order of the TEXT columns is time order.

use rusqlite::ToSql;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSqlOutput, ValueRef};
use time::format_description::StaticFormatDescription;
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

const STORAGE_FORMAT: StaticFormatDescription =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6]Z");

/// Why a timestamp could not be converted.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TimestampError {
    #[error("timestamp is outside the storable range (UTC years 0000 to 9999)")]
    OutOfRange,
    #[error(transparent)]
    Format(#[from] time::error::Format),
    #[error(transparent)]
    Parse(#[from] time::error::Parse),
}

/// Current time in UTC, truncated to the stored precision so values round-trip exactly.
pub(crate) fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc().truncate_to_microsecond()
}

/// Formats `value` in the storage format (converted to UTC, truncated to microseconds).
///
/// Only UTC years 0000 to 9999 are accepted: other years would be written with a sign and could
/// not be parsed back as RFC 3339, leaving a row that can never be read again.
pub(crate) fn format(value: OffsetDateTime) -> Result<String, TimestampError> {
    let utc = value
        .checked_to_offset(UtcOffset::UTC)
        .filter(|utc| (0..=9999).contains(&utc.year()))
        .ok_or(TimestampError::OutOfRange)?;
    Ok(utc.format(STORAGE_FORMAT)?)
}

/// Parses any RFC 3339 timestamp and normalises it to UTC.
pub(crate) fn parse(text: &str) -> Result<OffsetDateTime, TimestampError> {
    OffsetDateTime::parse(text, &Rfc3339)?
        .checked_to_offset(UtcOffset::UTC)
        .ok_or(TimestampError::OutOfRange)
}

/// SQL adapter for timestamp columns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ts(pub OffsetDateTime);

impl ToSql for Ts {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        format(self.0)
            .map(ToSqlOutput::from)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))
    }
}

impl FromSql for Ts {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        parse(value.as_str()?)
            .map(Ts)
            .map_err(|err| FromSqlError::Other(Box::new(err)))
    }
}

/// Serde adapter for `Option<OffsetDateTime>` fields in staged rows and canonical JSON.
pub(crate) mod serde_opt {
    use serde::de::Error as _;
    use serde::ser::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};
    use time::OffsetDateTime;

    pub(crate) fn serialize<S: Serializer>(
        value: &Option<OffsetDateTime>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => {
                serializer.serialize_some(&super::format(*value).map_err(S::Error::custom)?)
            }
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<OffsetDateTime>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| super::parse(&text).map_err(D::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn storage_format_is_fixed_width_utc() {
        let value = datetime!(2026-10-18 21:23:00.5 +02:00);
        assert_eq!(format(value).unwrap(), "2026-10-18T19:23:00.500000Z");
        assert_eq!(
            format(datetime!(2026-01-02 03:04:05 UTC)).unwrap(),
            "2026-01-02T03:04:05.000000Z"
        );
    }

    #[test]
    fn parse_accepts_any_rfc3339_and_normalises_to_utc() {
        let parsed = parse("2026-10-18T21:23:00+02:00").unwrap();
        assert_eq!(parsed, datetime!(2026-10-18 19:23:00 UTC));
        assert_eq!(parsed.offset(), UtcOffset::UTC);
    }

    #[test]
    fn now_round_trips_exactly() {
        let value = now();
        assert_eq!(parse(&format(value).unwrap()).unwrap(), value);
    }

    #[test]
    fn only_years_that_parse_back_are_formatted() {
        for value in [
            datetime!(-0001-06-01 0:00 UTC),
            datetime!(-9999-01-01 0:00 UTC),
            datetime!(9999-12-31 23:00 -02:00),
        ] {
            assert!(
                matches!(format(value), Err(TimestampError::OutOfRange)),
                "{value}"
            );
        }
        for value in [
            datetime!(0000-01-01 0:00 UTC),
            datetime!(9999-12-31 23:59:59.999999 UTC),
            datetime!(0000-01-01 1:00 +01:00),
        ] {
            let text = format(value).unwrap();
            assert_eq!(parse(&text).unwrap(), value, "{text}");
        }
    }

    #[test]
    fn text_order_is_time_order() {
        let earlier = format(datetime!(2026-10-18 19:23:00 UTC)).unwrap();
        let later = format(datetime!(2026-10-18 19:23:00.5 UTC)).unwrap();
        assert!(earlier < later);
    }
}
