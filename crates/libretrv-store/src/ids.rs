//! Local row identifiers. Unlike Glyph account ids these are safe to log and display.

use std::fmt;

use rusqlite::ToSql;
use rusqlite::types::{FromSql, FromSqlResult, ToSqlOutput, ValueRef};

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub i64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::from(self.0))
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                i64::column_result(value).map(Self)
            }
        }
    };
}

id_type!(
    /// Local id of an account (`accounts.id`).
    AccountId
);

id_type!(
    /// Id of a world instance (`worlds.id`).
    WorldId
);

id_type!(
    /// Id of a protected area (`protected_areas.id`).
    AreaId
);

id_type!(
    /// Id of a placed object (`placed_objects.id`).
    ObjectId
);

id_type!(
    /// Id of a club (`clubs.id`): 1 and up; 0 is "none" on the wire.
    ClubId
);

impl AccountId {
    /// Audit-log target naming this account.
    pub(crate) fn audit_target(self) -> String {
        format!("account:{}", self.0)
    }
}

impl ClubId {
    /// Audit-log target naming this club.
    pub(crate) fn audit_target(self) -> String {
        format!("club:{}", self.0)
    }
}

impl WorldId {
    /// Audit-log target naming this world.
    pub(crate) fn audit_target(self) -> String {
        format!("world:{}", self.0)
    }
}
