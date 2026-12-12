//! Identifiers, validated names and small value types shared by requests and results.
//!
//! Parameter types validate when they are constructed and when they are deserialized, so a
//! [`crate::Request`] that decoded successfully carries only well-formed names and references.
//! Result types use plain strings for names, so rows written by older versions still decode.

use std::fmt;
use std::str::FromStr;
use std::time::SystemTime;

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

/// Longest world name, display name, label or audit prefix, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// A value that failed validation. The message states the rule and never repeats the value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidValue(String);

impl InvalidValue {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    /// The violated rule.
    pub fn message(&self) -> &str {
        &self.0
    }
}

/// Parses `3` or `#3`.
fn parse_local_id(text: &str) -> Result<u64, InvalidValue> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(InvalidValue::new("expected a local id such as 3 or #3"));
    }
    digits
        .parse()
        .map_err(|_| InvalidValue::new("local id is out of range"))
}

/// Rules shared by display names, area labels and audit prefixes.
pub(crate) fn check_free_text(what: &str, text: &str) -> Result<(), InvalidValue> {
    if text.is_empty() {
        return Err(InvalidValue::new(format!("{what} is empty")));
    }
    if text.chars().count() > MAX_NAME_CHARS {
        return Err(InvalidValue::new(format!(
            "{what} is longer than {MAX_NAME_CHARS} characters"
        )));
    }
    if text.chars().any(char::is_control) {
        return Err(InvalidValue::new(format!(
            "{what} contains control characters"
        )));
    }
    Ok(())
}

macro_rules! local_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub u64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "#{}", self.0)
            }
        }

        impl FromStr for $name {
            type Err = InvalidValue;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                parse_local_id(text).map(Self)
            }
        }
    };
}

local_id! {
    /// Local account id assigned by trvd (never the Glyph id); displayed as `#<id>`.
    AccountId
}

local_id! {
    /// Local world id; displayed as `#<id>`.
    WorldId
}

local_id! {
    /// Protected-area id, unique across worlds; displayed as `#<id>`.
    AreaId
}

/// Visitor for wire ids: a non-negative integer or a `"#<digits>"` string.
struct LocalIdVisitor;

const LOCAL_ID_EXPECTED: &str = "a local id: a number or a \"#<number>\" string";

impl Visitor<'_> for LocalIdVisitor {
    type Value = u64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(LOCAL_ID_EXPECTED)
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<u64, E> {
        Ok(value)
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<u64, E> {
        u64::try_from(value).map_err(|_| E::custom("local ids are never negative"))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<u64, E> {
        if value.starts_with('#') {
            parse_local_id(value).map_err(E::custom)
        } else {
            Err(E::custom(format!("expected {LOCAL_ID_EXPECTED}")))
        }
    }
}

/// An account named in a request: by local id or, as a fallback, by display name.
///
/// A number (`3`) or a string that reads as a local id (`"3"`, `"#3"`) is an id, on the wire and on
/// the command line alike; any other string is a display name ([`DisplayName`]), which trvd
/// matches without regard to case and refuses when no account or more than one carries it. An id
/// is serialized as a number, a name as a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AccountRef {
    /// By local id.
    Id(AccountId),
    /// By display name.
    Name(DisplayName),
}

impl AccountRef {
    /// The referenced local account id, when the reference is one.
    pub fn id(&self) -> Option<AccountId> {
        match self {
            Self::Id(id) => Some(*id),
            Self::Name(_) => None,
        }
    }
}

impl From<AccountId> for AccountRef {
    fn from(id: AccountId) -> Self {
        Self::Id(id)
    }
}

impl fmt::Display for AccountRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => fmt::Display::fmt(id, f),
            Self::Name(name) => f.write_str(name.as_str()),
        }
    }
}

impl FromStr for AccountRef {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        match text.parse() {
            Ok(id) => Ok(Self::Id(id)),
            Err(_) if text.starts_with('#') => Err(InvalidValue::new(
                "expected a local id such as 3 or #3, or a display name",
            )),
            Err(_) => DisplayName::new(text).map(Self::Name),
        }
    }
}

impl Serialize for AccountRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Id(id) => serializer.serialize_u64(id.0),
            Self::Name(name) => serializer.serialize_str(name.as_str()),
        }
    }
}

impl<'de> Deserialize<'de> for AccountRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AccountRefVisitor;

        impl Visitor<'_> for AccountRefVisitor {
            type Value = AccountRef;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an account id (3 or \"#3\") or a display name")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<AccountRef, E> {
                Ok(AccountRef::Id(AccountId(value)))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<AccountRef, E> {
                LocalIdVisitor
                    .visit_i64(value)
                    .map(|id| AccountRef::Id(AccountId(id)))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<AccountRef, E> {
                value.parse().map_err(E::custom)
            }
        }

        deserializer.deserialize_any(AccountRefVisitor)
    }
}

/// An entity named in a request: by its id in a world or, as a fallback, by the name of the
/// player it is (`puppet.act` `follow`).
///
/// A number, or a string of digits, is an id; any other string a player's name ([`DisplayName`]),
/// which trvd matches without regard to case against the names the players of the world are
/// shown under. An id is serialized as a number, a name as a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EntityRef {
    /// By entity id.
    Id(u64),
    /// By player name.
    Name(DisplayName),
}

impl fmt::Display for EntityRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => write!(f, "{id}"),
            Self::Name(name) => f.write_str(name.as_str()),
        }
    }
}

impl FromStr for EntityRef {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
            text.parse()
                .map(Self::Id)
                .map_err(|_| InvalidValue::new("entity id is out of range"))
        } else {
            DisplayName::new(text).map(Self::Name)
        }
    }
}

impl Serialize for EntityRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Id(id) => serializer.serialize_u64(*id),
            Self::Name(name) => serializer.serialize_str(name.as_str()),
        }
    }
}

impl<'de> Deserialize<'de> for EntityRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntityRefVisitor;

        impl Visitor<'_> for EntityRefVisitor {
            type Value = EntityRef;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an entity id or a player's name")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<EntityRef, E> {
                Ok(EntityRef::Id(value))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<EntityRef, E> {
                u64::try_from(value)
                    .map(EntityRef::Id)
                    .map_err(|_| E::custom("entity ids are never negative"))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<EntityRef, E> {
                value.parse().map_err(E::custom)
            }
        }

        deserializer.deserialize_any(EntityRefVisitor)
    }
}

/// A world named in a request: by local id or by name.
///
/// On the wire a number or a `"#3"` string is an id and any other string a name; on the command
/// line `3` and `#3` are ids. Names start with a letter, so the two never collide.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum WorldRef {
    /// By local id.
    Id(WorldId),
    /// By name.
    Name(WorldName),
}

impl fmt::Display for WorldRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => fmt::Display::fmt(id, f),
            Self::Name(name) => f.write_str(name.as_str()),
        }
    }
}

impl FromStr for WorldRef {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.starts_with('#') || text.starts_with(|c: char| c.is_ascii_digit()) {
            text.parse().map(Self::Id)
        } else {
            WorldName::new(text).map(Self::Name)
        }
    }
}

impl Serialize for WorldRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Id(id) => serializer.serialize_u64(id.0),
            Self::Name(name) => serializer.serialize_str(name.as_str()),
        }
    }
}

impl<'de> Deserialize<'de> for WorldRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct WorldRefVisitor;

        impl Visitor<'_> for WorldRefVisitor {
            type Value = WorldRef;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a world id (3 or \"#3\") or a world name")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<WorldRef, E> {
                Ok(WorldRef::Id(WorldId(value)))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<WorldRef, E> {
                LocalIdVisitor
                    .visit_i64(value)
                    .map(|id| WorldRef::Id(WorldId(id)))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<WorldRef, E> {
                if value.starts_with('#') {
                    LocalIdVisitor
                        .visit_str(value)
                        .map(|id| WorldRef::Id(WorldId(id)))
                } else {
                    WorldName::new(value).map(WorldRef::Name).map_err(E::custom)
                }
            }
        }

        deserializer.deserialize_any(WorldRefVisitor)
    }
}

/// `TryFrom<String>`, `From<T> for String` and `FromStr` for a validated string newtype with a
/// `new` constructor.
macro_rules! string_conversions {
    ($name:ident) => {
        impl TryFrom<String> for $name {
            type Error = InvalidValue;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl FromStr for $name {
            type Err = InvalidValue;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Self::new(text)
            }
        }
    };
}
pub(crate) use string_conversions;

/// A world name: 1–64 ASCII letters, digits, `-` or `_`, starting with a letter so that it can
/// never be mistaken for an id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WorldName(String);

impl WorldName {
    /// Validates a world name.
    pub fn new(name: impl Into<String>) -> Result<Self, InvalidValue> {
        let name = name.into();
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return Err(InvalidValue::new(
                "world name must start with an ASCII letter",
            ));
        }
        if name.len() > MAX_NAME_CHARS {
            return Err(InvalidValue::new(format!(
                "world name is longer than {MAX_NAME_CHARS} characters"
            )));
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(InvalidValue::new(
                "world name may contain only ASCII letters, digits, '-' and '_'",
            ));
        }
        Ok(Self(name))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(WorldName);

impl fmt::Display for WorldName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A display name for an account: 1–64 characters after trimming, no control characters, and no
/// `@` (an email address is never used as a name).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DisplayName(String);

impl DisplayName {
    /// Trims and validates a display name.
    pub fn new(name: impl Into<String>) -> Result<Self, InvalidValue> {
        let name = name.into();
        let trimmed = name.trim();
        check_free_text("display name", trimmed)?;
        if trimmed.contains('@') {
            return Err(InvalidValue::new(
                "display name must not contain '@' (an email is never used as a name)",
            ));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(DisplayName);

impl fmt::Display for DisplayName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Longest mob name `puppet.act` takes, in characters (as an admin's `!spawn`).
pub const MAX_MOB_NAME_CHARS: usize = 32;

/// A mob for a puppet to spawn (`puppet.act` `spawn`), as an admin's `!spawn` names it: 1–32
/// lower-case ASCII letters, digits or `_`, such as `tortoise_small`. trvd knows which names
/// exist.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MobName(String);

impl MobName {
    /// Validates a mob name.
    pub fn new(name: impl Into<String>) -> Result<Self, InvalidValue> {
        let name = name.into();
        if name.is_empty() || name.len() > MAX_MOB_NAME_CHARS {
            return Err(InvalidValue::new(format!(
                "a mob name has 1 to {MAX_MOB_NAME_CHARS} characters"
            )));
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(InvalidValue::new(
                "a mob name contains only lower-case ASCII letters, digits and '_'",
            ));
        }
        Ok(Self(name))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(MobName);

impl fmt::Display for MobName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Longest item prefab path the item methods take, in characters; ours.
pub const MAX_PREFAB_CHARS: usize = 160;

/// An item's prefab path below `prefabs/`, without the extension, as the game's item catalog names
/// it (`placeable/block/primal/yellow`): 1 to [`MAX_PREFAB_CHARS`] ASCII letters, digits, `_`, `-`,
/// `.` and `/`, with no empty part and no `.` or `..` part. trvd knows which items exist.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PrefabPath(String);

impl PrefabPath {
    /// Validates a prefab path.
    pub fn new(path: impl Into<String>) -> Result<Self, InvalidValue> {
        let path = path.into();
        if path.is_empty() || path.len() > MAX_PREFAB_CHARS {
            return Err(InvalidValue::new(format!(
                "a prefab path has 1 to {MAX_PREFAB_CHARS} characters"
            )));
        }
        if !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/'))
        {
            return Err(InvalidValue::new(
                "a prefab path contains only ASCII letters, digits, '_', '-', '.' and '/'",
            ));
        }
        if path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(InvalidValue::new(
                "a prefab path has no empty, '.' or '..' part",
            ));
        }
        Ok(Self(path))
    }

    /// The path as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(PrefabPath);

impl fmt::Display for PrefabPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A collection kind trvd fills, as the collection methods name it, with the game's
/// `KCollectionType` (FACT, the exe's enum; docs/research/gear-items.md section 6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionKindName {
    /// Recipes (1): those a player unlocked, beyond the ones every player knows.
    Recipe,
    /// Mounts (2).
    Mount,
    /// Allies (3).
    Ally,
    /// Magriders (5).
    Magrider,
    /// Flasks (6).
    Flask,
    /// Wings (7).
    Wings,
    /// Tomes (8).
    Tome,
    /// Boats (9).
    Boat,
    /// Sails (10).
    Sail,
    /// Fishing poles (11).
    FishingPole,
    /// Fish (12), by their item paths (`item/fish/...`): a fish joins at the Loot Collector.
    Fish,
    /// The flask's emblems (13).
    Emblem,
    /// Badges (14).
    Badge,
    /// Auras (15).
    Aura,
    /// Styles over gear (0), by the blueprint name the loot pools give them.
    Style,
    /// Costumes (4), by the skin's file stem.
    Costume,
    /// Secondary skins (17), by the skin's file stem.
    SecondarySkin,
    /// Geode companions (16), by their item paths (`item/companion/...`).
    GeodeCompanion,
    /// Mementos (18), by their unlockers' item paths (`item/unlocker/delve/...`).
    Memento,
}

impl CollectionKindName {
    /// Every kind, in this order.
    pub const ALL: [Self; 19] = [
        Self::Recipe,
        Self::Mount,
        Self::Ally,
        Self::Magrider,
        Self::Flask,
        Self::Wings,
        Self::Tome,
        Self::Boat,
        Self::Sail,
        Self::FishingPole,
        Self::Fish,
        Self::Emblem,
        Self::Badge,
        Self::Aura,
        Self::Style,
        Self::Costume,
        Self::SecondarySkin,
        Self::GeodeCompanion,
        Self::Memento,
    ];

    /// The game's `KCollectionType`.
    #[must_use]
    pub fn kind(self) -> i64 {
        match self {
            Self::Recipe => 1,
            Self::Mount => 2,
            Self::Ally => 3,
            Self::Magrider => 5,
            Self::Flask => 6,
            Self::Wings => 7,
            Self::Tome => 8,
            Self::Boat => 9,
            Self::Sail => 10,
            Self::FishingPole => 11,
            Self::Fish => 12,
            Self::Emblem => 13,
            Self::Badge => 14,
            Self::Aura => 15,
            Self::Style => 0,
            Self::Costume => 4,
            Self::SecondarySkin => 17,
            Self::GeodeCompanion => 16,
            Self::Memento => 18,
        }
    }

    /// The kind of `KCollectionType` `kind`, when trvd fills it.
    #[must_use]
    pub fn of(kind: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|name| name.kind() == kind)
    }

    /// Its name as the wire and trvctl write it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recipe => "recipe",
            Self::Mount => "mount",
            Self::Ally => "ally",
            Self::Magrider => "magrider",
            Self::Flask => "flask",
            Self::Wings => "wings",
            Self::Tome => "tome",
            Self::Boat => "boat",
            Self::Sail => "sail",
            Self::FishingPole => "fishing_pole",
            Self::Fish => "fish",
            Self::Emblem => "emblem",
            Self::Badge => "badge",
            Self::Aura => "aura",
            Self::Style => "style",
            Self::Costume => "costume",
            Self::SecondarySkin => "secondary_skin",
            Self::GeodeCompanion => "geode_companion",
            Self::Memento => "memento",
        }
    }
}

impl FromStr for CollectionKindName {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|name| name.as_str() == text)
            .ok_or_else(|| InvalidValue::new("not a collection kind trvd fills"))
    }
}

impl fmt::Display for CollectionKindName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Longest collectable key [`CollectableKey`] takes, in characters; ours.
pub const MAX_COLLECTABLE_KEY_CHARS: usize = 200;

/// A collectable as the collection methods name it: a prefab path below `prefabs/`
/// (`collections/mount/...`, `recipes/<id>`), a style's blueprint name
/// (`equipment_weapon_bow_001[Destral].blueprint`) or a skin's stem; 1 to
/// [`MAX_COLLECTABLE_KEY_CHARS`] printable ASCII characters other than a space. trvd knows
/// which collectables exist.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CollectableKey(String);

impl CollectableKey {
    /// Validates a collectable key.
    pub fn new(key: impl Into<String>) -> Result<Self, InvalidValue> {
        let key = key.into();
        if key.is_empty()
            || key.len() > MAX_COLLECTABLE_KEY_CHARS
            || !key.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(InvalidValue::new(format!(
                "a collectable has 1 to {MAX_COLLECTABLE_KEY_CHARS} printable ASCII characters and no space"
            )));
        }
        Ok(Self(key))
    }

    /// The key as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(CollectableKey);

impl fmt::Display for CollectableKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One of a player's containers, as the item methods name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerName {
    /// The adventure bag.
    Bag,
    /// The build bag.
    Build,
    /// The class inventory: six slots for each class.
    Class,
    /// The currency bag.
    Currency,
    /// The geode bag.
    Geode,
    /// The discovery bag.
    Discovery,
    /// The equipped modules.
    Modules,
    /// The socketed gems: twelve slots for each class.
    Gems,
    /// Personal chest 1.
    Chest1,
    /// Personal chest 2.
    Chest2,
    /// Personal chest 3.
    Chest3,
    /// Personal chest 4.
    Chest4,
    /// Personal chest 5.
    Chest5,
    /// Personal chest 6.
    Chest6,
    /// The items trashed last.
    Deleted,
    /// The overflow.
    Overflow,
}

impl ContainerName {
    /// Every container, in this order.
    pub const ALL: [Self; 16] = [
        Self::Bag,
        Self::Build,
        Self::Class,
        Self::Currency,
        Self::Geode,
        Self::Discovery,
        Self::Modules,
        Self::Gems,
        Self::Chest1,
        Self::Chest2,
        Self::Chest3,
        Self::Chest4,
        Self::Chest5,
        Self::Chest6,
        Self::Deleted,
        Self::Overflow,
    ];

    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bag => "bag",
            Self::Build => "build",
            Self::Class => "class",
            Self::Currency => "currency",
            Self::Geode => "geode",
            Self::Discovery => "discovery",
            Self::Modules => "modules",
            Self::Gems => "gems",
            Self::Chest1 => "chest1",
            Self::Chest2 => "chest2",
            Self::Chest3 => "chest3",
            Self::Chest4 => "chest4",
            Self::Chest5 => "chest5",
            Self::Chest6 => "chest6",
            Self::Deleted => "deleted",
            Self::Overflow => "overflow",
        }
    }
}

impl fmt::Display for ContainerName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ContainerName {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|name| name.as_str().eq_ignore_ascii_case(text))
            .ok_or_else(|| {
                let names: Vec<&str> = Self::ALL.iter().map(|name| name.as_str()).collect();
                InvalidValue::new(format!("a container is one of {}", names.join(", ")))
            })
    }
}

/// Longest chat line `puppet.act` `say` takes, in characters; ours.
pub const MAX_CHAT_CHARS: usize = 200;

/// A chat line for a puppet to say (`puppet.act` `say`): 1 to [`MAX_CHAT_CHARS`] characters after
/// trimming, no control characters.
///
/// It is free text: `Debug` prints its length only, and trvd never logs it.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ChatText(String);

impl ChatText {
    /// Trims and validates a chat line.
    pub fn new(text: impl Into<String>) -> Result<Self, InvalidValue> {
        let text = text.into();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(InvalidValue::new("a chat line is empty"));
        }
        if trimmed.chars().count() > MAX_CHAT_CHARS {
            return Err(InvalidValue::new(format!(
                "a chat line is longer than {MAX_CHAT_CHARS} characters"
            )));
        }
        if trimmed.chars().any(char::is_control) {
            return Err(InvalidValue::new("a chat line contains control characters"));
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// The line as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(ChatText);

impl fmt::Debug for ChatText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChatText({} chars)", self.0.chars().count())
    }
}

/// The chat channel a puppet says a line on (`puppet.act` `say`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatChannel {
    /// The world's local channel: the line shows over the puppet's head too, for the players
    /// within 40 blocks of it, and only for them.
    #[default]
    Say,
    /// The world's channel: in the chat of every player of the world, never over a head.
    World,
}

impl FromStr for ChatChannel {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "say" => Ok(Self::Say),
            "world" => Ok(Self::World),
            _ => Err(InvalidValue::new("a chat channel is say or world")),
        }
    }
}

impl fmt::Display for ChatChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Say => "say",
            Self::World => "world",
        })
    }
}

/// A Shadow Tower floor's difficulty (`mob.titan`, `puppet.act` `titan`), as `!titan` names it.
#[allow(missing_docs)] // the client's names
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TowerDifficulty {
    #[default]
    Normal,
    Hard,
    Ultra,
}

impl FromStr for TowerDifficulty {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "normal" => Ok(Self::Normal),
            "hard" => Ok(Self::Hard),
            "ultra" => Ok(Self::Ultra),
            _ => Err(InvalidValue::new("a difficulty is normal, hard or ultra")),
        }
    }
}

impl fmt::Display for TowerDifficulty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Normal => "normal",
            Self::Hard => "hard",
            Self::Ultra => "ultra",
        })
    }
}

/// The role a spawned mob is born as (`mob.spawn`), which its tier's health and stat 12 scale by
/// (libretrv-world's `MobRole`, data/mob_tiers.yaml's `roles`).
#[allow(missing_docs)] // mob_tiers.yaml's role names
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobRole {
    #[default]
    Normal,
    Wave,
    MiniBoss,
    Boss,
    DungeonBoss,
    WorldBoss,
    Clone,
}

/// An emote the client plays (`puppet.act` `emote`), by the name its animation has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Emote {
    /// `sit`.
    Sit,
    /// `stand`.
    Stand,
    /// `wave`.
    Wave,
    /// `sleep`.
    Sleep,
    /// `dance`.
    Dance,
    /// `laugh`.
    Laugh,
    /// `shrug`.
    Shrug,
    /// `cry`.
    Cry,
    /// `pose`.
    Pose,
    /// `bow`.
    Bow,
}

impl Emote {
    /// Every emote, in the client's order.
    pub const ALL: [Self; 10] = [
        Self::Sit,
        Self::Stand,
        Self::Wave,
        Self::Sleep,
        Self::Dance,
        Self::Laugh,
        Self::Shrug,
        Self::Cry,
        Self::Pose,
        Self::Bow,
    ];

    /// The emote's name, as the wire and the command line give it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sit => "sit",
            Self::Stand => "stand",
            Self::Wave => "wave",
            Self::Sleep => "sleep",
            Self::Dance => "dance",
            Self::Laugh => "laugh",
            Self::Shrug => "shrug",
            Self::Cry => "cry",
            Self::Pose => "pose",
            Self::Bow => "bow",
        }
    }
}

impl FromStr for Emote {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|emote| emote.name() == text)
            .ok_or_else(|| {
                InvalidValue::new(
                    "an emote is sit, stand, wave, sleep, dance, laugh, shrug, cry, pose or bow",
                )
            })
    }
}

impl fmt::Display for Emote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Longest item query (`item.search`, trvctl's item arguments), in characters; ours.
pub const MAX_ITEM_QUERY_CHARS: usize = 100;

/// Words to find an item by (`item.search`): a part of its display name or of its prefab path
/// (`party hat`, `hat_party`, `equipment/hat_party`), 1 to [`MAX_ITEM_QUERY_CHARS`] characters,
/// not only spaces, no control characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ItemQuery(String);

impl ItemQuery {
    /// Validates an item query.
    pub fn new(query: impl Into<String>) -> Result<Self, InvalidValue> {
        let query = query.into();
        if query.trim().is_empty() || query.chars().count() > MAX_ITEM_QUERY_CHARS {
            return Err(InvalidValue::new(format!(
                "an item query has 1 to {MAX_ITEM_QUERY_CHARS} characters, not only spaces"
            )));
        }
        if query.chars().any(char::is_control) {
            return Err(InvalidValue::new(
                "an item query contains no control characters",
            ));
        }
        Ok(Self(query))
    }

    /// The query as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(ItemQuery);

impl fmt::Display for ItemQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Longest style name `puppet.act` `style` takes, in characters; ours.
pub const MAX_STYLE_CHARS: usize = 160;

/// A style's name, as the game's loot pools name it (`puppet.act` `style`): the blueprint of its
/// look (`zq_hat[Zq].blueprint`), or a banner's prefab path; also a costume's, a skin prefab's
/// stem (`puppet.act` `costume`); 1 to [`MAX_STYLE_CHARS`] printable
/// ASCII characters other than a space (the pools' names use `_ - . / [ ] & , \` besides letters
/// and digits). trvd knows which styles exist.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StyleName(String);

impl StyleName {
    /// Validates a style name.
    pub fn new(name: impl Into<String>) -> Result<Self, InvalidValue> {
        let name = name.into();
        if name.is_empty()
            || name.len() > MAX_STYLE_CHARS
            || !name.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(InvalidValue::new(format!(
                "a style name has 1 to {MAX_STYLE_CHARS} printable ASCII characters and no space"
            )));
        }
        Ok(Self(name))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(StyleName);

impl fmt::Display for StyleName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Longest class name `puppet.act` `class` takes, in characters.
pub const MAX_CLASS_NAME_CHARS: usize = 32;

/// A class for a puppet to switch to (`puppet.act` `class`), by its file stem: 1–32 lower-case
/// ASCII letters, such as `knight`. trvd knows which classes exist.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ClassName(String);

impl ClassName {
    /// Validates a class name.
    pub fn new(name: impl Into<String>) -> Result<Self, InvalidValue> {
        let name = name.into();
        if name.is_empty()
            || name.len() > MAX_CLASS_NAME_CHARS
            || !name.bytes().all(|b| b.is_ascii_lowercase())
        {
            return Err(InvalidValue::new(format!(
                "a class name has 1 to {MAX_CLASS_NAME_CHARS} lower-case ASCII letters"
            )));
        }
        Ok(Self(name))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(ClassName);

impl fmt::Display for ClassName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A Glyph account id, as carried by the login ticket: 1–64 ASCII letters, digits, `-`, `_` or
/// `.`; an email address is rejected.
///
/// Sensitive: `Debug` and `Display` print only [`GlyphAccountId::masked`]. The full value is
/// reachable through [`GlyphAccountId::expose`] (for the allow-list lookup) and through
/// serialization (so `account.allow` can carry it); never serialize it into a log.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct GlyphAccountId(String);

impl GlyphAccountId {
    /// Validates a Glyph account id.
    pub fn new(id: impl Into<String>) -> Result<Self, InvalidValue> {
        let id = id.into();
        if id.contains('@') {
            return Err(InvalidValue::new(
                "this looks like an email address; use the Glyph account id instead",
            ));
        }
        if id.is_empty() || id.len() > MAX_NAME_CHARS {
            return Err(InvalidValue::new(format!(
                "a Glyph account id has 1 to {MAX_NAME_CHARS} characters"
            )));
        }
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(InvalidValue::new(
                "a Glyph account id contains only ASCII letters, digits, '-', '_' and '.'",
            ));
        }
        Ok(Self(id))
    }

    /// The full id. Use it for comparisons and storage only, never for output.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The id in the masked form used for display (see [`mask_identifier`]).
    pub fn masked(&self) -> String {
        mask_identifier(&self.0)
    }
}

string_conversions!(GlyphAccountId);

impl fmt::Debug for GlyphAccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GlyphAccountId")
            .field(&self.masked())
            .finish()
    }
}

impl fmt::Display for GlyphAccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.masked())
    }
}

/// Masks an identifier for display: a fixed `***` followed by at most its last three characters
/// (two for values of 5–7 characters, none for shorter ones).
pub fn mask_identifier(value: &str) -> String {
    let count = value.chars().count();
    let keep = match count {
        0..=4 => 0,
        5..=7 => 2,
        _ => 3,
    };
    let tail: String = value.chars().skip(count - keep).collect();
    format!("***{tail}")
}

/// Handle that trvd gives a login refused because its account is unknown (see
/// `account.pending`): 1–64 ASCII letters, digits, `-` or `_`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PendingToken(String);

impl PendingToken {
    /// Validates a pending-login token.
    pub fn new(token: impl Into<String>) -> Result<Self, InvalidValue> {
        let token = token.into();
        if token.is_empty()
            || token.len() > MAX_NAME_CHARS
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(InvalidValue::new(format!(
                "a pending-login token has 1 to {MAX_NAME_CHARS} ASCII letters, digits, '-' or '_'"
            )));
        }
        Ok(Self(token))
    }

    /// The token as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(PendingToken);

impl fmt::Display for PendingToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A point in time (UTC), serialized as an RFC 3339 string such as `"2026-10-18T19:23:00Z"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp(OffsetDateTime);

impl Timestamp {
    /// The current time.
    pub fn now() -> Self {
        Self(OffsetDateTime::now_utc())
    }

    /// From seconds since the Unix epoch; `None` when out of range.
    pub fn from_unix_seconds(seconds: i64) -> Option<Self> {
        OffsetDateTime::from_unix_timestamp(seconds).ok().map(Self)
    }

    /// From a [`SystemTime`]; `None` when out of range.
    pub fn from_system_time(time: SystemTime) -> Option<Self> {
        let nanos = match time.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(after) => i128::try_from(after.as_nanos()).ok()?,
            Err(before) => -i128::try_from(before.duration().as_nanos()).ok()?,
        };
        OffsetDateTime::from_unix_timestamp_nanos(nanos)
            .ok()
            .map(Self)
    }
}

impl fmt::Display for Timestamp {
    /// Whole seconds in UTC, e.g. `2026-10-18T19:23:00Z`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
        )) {
            Ok(text) => f.write_str(&text),
            Err(_) => write!(f, "@{}", self.0.unix_timestamp()),
        }
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let text = self.0.format(&Rfc3339).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(&text)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let parsed = OffsetDateTime::parse(&text, &Rfc3339).map_err(de::Error::custom)?;
        parsed
            .checked_to_offset(UtcOffset::UTC)
            .map(Self)
            .ok_or_else(|| de::Error::custom("timestamp out of range"))
    }
}

/// An axis-aligned box in block coordinates; both corners are inclusive and `min <= max` on
/// every axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "AabbFields")]
pub struct Aabb {
    min: [i32; 3],
    max: [i32; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AabbFields {
    min: [i32; 3],
    max: [i32; 3],
}

impl TryFrom<AabbFields> for Aabb {
    type Error = InvalidValue;

    fn try_from(fields: AabbFields) -> Result<Self, Self::Error> {
        Self::new(fields.min, fields.max)
    }
}

impl Aabb {
    /// A box from its two inclusive corners.
    pub fn new(min: [i32; 3], max: [i32; 3]) -> Result<Self, InvalidValue> {
        if min.iter().zip(&max).any(|(lo, hi)| lo > hi) {
            return Err(InvalidValue::new("box min must not exceed max on any axis"));
        }
        Ok(Self { min, max })
    }

    /// The corner with the smallest coordinates.
    pub fn min(&self) -> [i32; 3] {
        self.min
    }

    /// The corner with the largest coordinates.
    pub fn max(&self) -> [i32; 3] {
        self.max
    }
}

impl fmt::Display for Aabb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [x0, y0, z0] = self.min;
        let [x1, y1, z1] = self.max;
        write!(f, "{x0},{y0},{z0}..{x1},{y1},{z1}")
    }
}

/// What a world is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorldKind {
    /// The shared hub.
    Hub,
    /// An adventure world reached through a portal.
    Adventure,
    /// A world trvd made for one Shadow Tower run; it goes when the run ends.
    Run,
    /// The Shadow Tower's lobby, which trvd makes.
    TowerLobby,
    /// A club's world, of a club or a vault club, which its club makes.
    Club,
    /// The Sky Realm, the Radiant Ruins, which trvd makes on a join.
    SkyRealm,
    /// The geode hub, which trvd makes on its first visit.
    GeodeHub,
    /// A tutorial world, which trvd makes for new accounts.
    Tutorial,
    /// A Geode cave's instance, which trvd makes when a cave portal finds none to join.
    GeodeCave,
}

impl WorldKind {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hub => "hub",
            Self::Adventure => "adventure",
            Self::Run => "run",
            Self::TowerLobby => "tower_lobby",
            Self::Club => "club",
            Self::SkyRealm => "sky_realm",
            Self::GeodeHub => "geode_hub",
            Self::Tutorial => "tutorial",
            Self::GeodeCave => "geode_cave",
        }
    }
}

impl fmt::Display for WorldKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How `import.apply` treats rows that exist both locally and in staging.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMode {
    /// Staged rows replace local rows only where the local row was not modified locally;
    /// cornerstones, world state and local unlocks are never overwritten.
    Merge,
    /// Staged rows replace local rows; cornerstones only when explicitly included.
    RemoteWins,
}

impl MergeMode {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::RemoteWins => "remote_wins",
        }
    }
}

impl fmt::Display for MergeMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where an account stands in the one-time profile import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportState {
    /// Never imported: the first login is relayed and imported automatically.
    Never,
    /// Re-import armed by an admin: the next login is relayed into staging.
    Armed,
    /// Decoded profile rows wait in staging for `import.apply`.
    Staged,
    /// Imported: logins use the local copy.
    Imported,
}

impl ImportState {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Armed => "armed",
            Self::Staged => "staged",
            Self::Imported => "imported",
        }
    }
}

impl fmt::Display for ImportState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn account_ref_takes_an_id_or_else_a_display_name() {
        let parse = |value| serde_json::from_value::<AccountRef>(value);
        let id = AccountRef::Id(AccountId(3));
        let name = |text: &str| AccountRef::Name(DisplayName::new(text).unwrap());
        assert_eq!(parse(json!(3)).unwrap(), id);
        assert_eq!(parse(json!("#3")).unwrap(), id);
        assert_eq!(parse(json!("3")).unwrap(), id);
        assert_eq!(parse(json!("Rick")).unwrap(), name("Rick"));
        assert_eq!(parse(json!("3rd Rick")).unwrap(), name("3rd Rick"));
        for bad in [
            json!("#"),
            json!(-1),
            json!(1.5),
            json!("#+3"),
            json!(""),
            json!("a@b"),
        ] {
            assert!(parse(bad.clone()).is_err(), "{bad} accepted");
        }
        assert_eq!(serde_json::to_value(&id).unwrap(), json!(3));
        assert_eq!(serde_json::to_value(name("Rick")).unwrap(), json!("Rick"));
        assert_eq!(id.id(), Some(AccountId(3)));
        assert_eq!(name("Rick").id(), None);
    }

    #[test]
    fn account_ref_parses_command_line_forms() {
        let id = AccountRef::Id(AccountId(3));
        assert_eq!("3".parse::<AccountRef>().unwrap(), id);
        assert_eq!("#3".parse::<AccountRef>().unwrap(), id);
        assert_eq!(
            "Rick".parse::<AccountRef>().unwrap(),
            AccountRef::Name(DisplayName::new("Rick").unwrap())
        );
        for bad in ["", "#", "#abc", "#+3", "   ", "me@example.com"] {
            let error = bad.parse::<AccountRef>().unwrap_err();
            assert!(!error.message().contains("example"), "{bad:?}");
        }
        assert_eq!(id.to_string(), "#3");
    }

    #[test]
    fn entity_ref_takes_an_id_or_else_a_player_name() {
        let parse = |value| serde_json::from_value::<EntityRef>(value);
        assert_eq!(parse(json!(70_001)).unwrap(), EntityRef::Id(70_001));
        assert_eq!(parse(json!("70001")).unwrap(), EntityRef::Id(70_001));
        assert_eq!(
            parse(json!("Rick")).unwrap(),
            EntityRef::Name(DisplayName::new("Rick").unwrap())
        );
        assert!(parse(json!(-2)).is_err());
        assert!(parse(json!("")).is_err());
        assert_eq!("7".parse::<EntityRef>().unwrap(), EntityRef::Id(7));
        assert_eq!(
            serde_json::to_value(EntityRef::Name(DisplayName::new("Rick").unwrap())).unwrap(),
            json!("Rick")
        );
    }

    #[test]
    fn world_ref_wire_forms() {
        let parse = |value| serde_json::from_value::<WorldRef>(value);
        assert_eq!(parse(json!(2)).unwrap(), WorldRef::Id(WorldId(2)));
        assert_eq!(parse(json!("#2")).unwrap(), WorldRef::Id(WorldId(2)));
        assert_eq!(
            parse(json!("hub")).unwrap(),
            WorldRef::Name(WorldName::new("hub").unwrap())
        );
        assert!(parse(json!("2")).is_err(), "a digit string is not a name");
        assert!(parse(json!("9lives")).is_err());
        assert!(parse(json!(-2)).is_err());
        assert_eq!(
            serde_json::to_value(WorldRef::Name(WorldName::new("hub").unwrap())).unwrap(),
            json!("hub")
        );
        assert_eq!(
            serde_json::to_value(WorldRef::Id(WorldId(4))).unwrap(),
            json!(4)
        );
    }

    #[test]
    fn world_ref_command_line_forms() {
        assert_eq!("2".parse::<WorldRef>().unwrap(), WorldRef::Id(WorldId(2)));
        assert_eq!("#2".parse::<WorldRef>().unwrap(), WorldRef::Id(WorldId(2)));
        assert_eq!(
            "hub-2".parse::<WorldRef>().unwrap(),
            WorldRef::Name(WorldName::new("hub-2").unwrap())
        );
        assert!("2x".parse::<WorldRef>().is_err());
        assert!("".parse::<WorldRef>().is_err());
    }

    #[test]
    fn world_name_rules() {
        assert!(WorldName::new("hub").is_ok());
        assert!(WorldName::new("Adventure_01-b").is_ok());
        assert!(WorldName::new("a".repeat(MAX_NAME_CHARS)).is_ok());
        for bad in ["", "1hub", "-hub", "hub world", "hüb", "hub!"] {
            assert!(WorldName::new(bad).is_err(), "{bad:?} accepted");
        }
        assert!(WorldName::new("a".repeat(MAX_NAME_CHARS + 1)).is_err());
        assert!(serde_json::from_value::<WorldName>(json!("no spaces")).is_err());
    }

    #[test]
    fn display_name_rules() {
        assert_eq!(DisplayName::new("  Rick ").unwrap().as_str(), "Rick");
        assert!(DisplayName::new("Ríck the 2nd").is_ok());
        for bad in ["", "   ", "rick@example.com", "a\nb", "\u{1b}[31mred"] {
            assert!(DisplayName::new(bad).is_err(), "{bad:?} accepted");
        }
        assert!(DisplayName::new("é".repeat(MAX_NAME_CHARS)).is_ok());
        assert!(DisplayName::new("é".repeat(MAX_NAME_CHARS + 1)).is_err());
    }

    #[test]
    fn glyph_id_is_masked_in_debug_and_display() {
        let id = GlyphAccountId::new("12345678").unwrap();
        assert_eq!(id.to_string(), "***678");
        let debug = format!("{id:?}");
        assert!(!debug.contains("12345678"), "{debug}");
        assert_eq!(debug, "GlyphAccountId(\"***678\")");
        assert_eq!(id.expose(), "12345678");
        assert_eq!(serde_json::to_value(&id).unwrap(), json!("12345678"));

        let params = crate::request::AccountAllowParams {
            glyph_account_id: id,
            display_name: None,
        };
        assert!(!format!("{params:?}").contains("12345678"));
    }

    #[test]
    fn glyph_id_rules_never_echo_the_value() {
        for bad in [
            "",
            "someone@example.com",
            "123 456",
            "12345678\n",
            "x".repeat(65).as_str(),
        ] {
            let err = GlyphAccountId::new(bad).unwrap_err();
            if !bad.is_empty() {
                assert!(!err.message().contains(bad), "{err} echoes the value");
            }
        }
        assert!(GlyphAccountId::new("ab-12_3.x").is_ok());
    }

    #[test]
    fn masking_keeps_a_short_tail_only() {
        assert_eq!(mask_identifier(""), "***");
        assert_eq!(mask_identifier("1234"), "***");
        assert_eq!(mask_identifier("12345"), "***45");
        assert_eq!(mask_identifier("1234567"), "***67");
        assert_eq!(mask_identifier("12345678"), "***678");
        assert_eq!(mask_identifier("123456789012"), "***012");
    }

    #[test]
    fn mob_name_rules() {
        assert_eq!(
            MobName::new("tortoise_small").unwrap().as_str(),
            "tortoise_small"
        );
        assert!(MobName::new("trex2").is_ok());
        assert!(MobName::new("a".repeat(MAX_MOB_NAME_CHARS)).is_ok());
        for bad in ["", "Trex", "t-rex", "t rex", "trëx", "trex\n"] {
            assert!(MobName::new(bad).is_err(), "{bad:?} accepted");
        }
        assert!(MobName::new("a".repeat(MAX_MOB_NAME_CHARS + 1)).is_err());
        assert_eq!(
            serde_json::from_value::<MobName>(json!("spider")).unwrap(),
            MobName::new("spider").unwrap()
        );
        assert!(serde_json::from_value::<MobName>(json!("Spider")).is_err());
        assert_eq!(
            serde_json::to_value(MobName::new("fae").unwrap()).unwrap(),
            json!("fae")
        );
    }

    #[test]
    fn pending_token_rules() {
        assert!(PendingToken::new("p-1a2b_C").is_ok());
        for bad in ["", "p 1", "p/1", "é"] {
            assert!(PendingToken::new(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn timestamps_are_rfc3339_in_utc() {
        let ts = Timestamp::from_unix_seconds(1_000_000_000).unwrap();
        assert_eq!(
            serde_json::to_value(ts).unwrap(),
            json!("2001-09-09T01:46:40Z")
        );
        assert_eq!(ts.to_string(), "2001-09-09T01:46:40Z");
        let shifted: Timestamp =
            serde_json::from_value(json!("2001-09-09T03:46:40+02:00")).unwrap();
        assert_eq!(shifted, ts);
        assert!(serde_json::from_value::<Timestamp>(json!(1_000_000_000)).is_err());
        assert!(serde_json::from_value::<Timestamp>(json!("yesterday")).is_err());

        let precise: Timestamp = serde_json::from_value(json!("2001-09-09T01:46:40.25Z")).unwrap();
        assert_eq!(precise.to_string(), "2001-09-09T01:46:40Z");
        let back: Timestamp =
            serde_json::from_value(serde_json::to_value(precise).unwrap()).unwrap();
        assert_eq!(back, precise);
    }

    #[test]
    fn timestamps_from_system_time() {
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        assert_eq!(
            Timestamp::from_system_time(at),
            Timestamp::from_unix_seconds(1_000_000_000)
        );
        let before = SystemTime::UNIX_EPOCH - std::time::Duration::from_secs(60);
        assert_eq!(
            Timestamp::from_system_time(before),
            Timestamp::from_unix_seconds(-60)
        );
    }

    #[test]
    fn aabb_rules() {
        let aabb = Aabb::new([-8, 0, -8], [8, 64, 8]).unwrap();
        assert_eq!(aabb.to_string(), "-8,0,-8..8,64,8");
        assert!(Aabb::new([0, 0, 1], [0, 0, 0]).is_err());
        assert!(Aabb::new([3, 3, 3], [3, 3, 3]).is_ok());

        let wire = json!({"min": [-8, 0, -8], "max": [8, 64, 8]});
        assert_eq!(serde_json::to_value(aabb).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Aabb>(wire).unwrap(), aabb);
        assert!(
            serde_json::from_value::<Aabb>(json!({"min": [1, 0, 0], "max": [0, 0, 0]})).is_err()
        );
        assert!(
            serde_json::from_value::<Aabb>(json!({"min": [0, 0, 0], "max": [0, 0, 0], "x": 1}))
                .is_err()
        );
        assert!(serde_json::from_value::<Aabb>(json!({"min": [0, 0], "max": [0, 0, 0]})).is_err());
    }

    #[test]
    fn prefab_paths_and_container_names() {
        for good in ["placeable/block/primal/yellow", "item/zq-potion.v2", "A"] {
            assert!(PrefabPath::new(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "/item/zq",
            "item//zq",
            "item/zq/",
            "item/../zq",
            "./zq",
            "item zq",
            "item/zq\\x",
            "item/\u{e9}",
        ] {
            assert!(PrefabPath::new(bad).is_err(), "{bad:?}");
        }
        assert!(PrefabPath::new("a".repeat(MAX_PREFAB_CHARS)).is_ok());
        assert!(PrefabPath::new("a".repeat(MAX_PREFAB_CHARS + 1)).is_err());
        for good in [
            "ZQ_HAT_Style.blueprint",
            "equipment/banner/zq-flag",
            "zq_axe[Zq,Qz&Co].blueprint",
        ] {
            assert!(StyleName::new(good).is_ok(), "{good}");
        }
        for bad in ["", "zq hat.blueprint", "zq\u{e9}.blueprint"] {
            assert!(StyleName::new(bad).is_err(), "{bad:?}");
        }
        assert!(StyleName::new("a".repeat(MAX_STYLE_CHARS + 1)).is_err());
        for good in ["party hat", "hat_party", "equipment/hat_party", "Zq's Hat"] {
            assert!(ItemQuery::new(good).is_ok(), "{good}");
        }
        for bad in ["", "   ", "zq\nhat"] {
            assert!(ItemQuery::new(bad).is_err(), "{bad:?}");
        }
        assert!(ItemQuery::new("a".repeat(MAX_ITEM_QUERY_CHARS + 1)).is_err());
        assert_eq!(
            serde_json::to_value(ContainerName::Chest3).unwrap(),
            json!("chest3")
        );
        for name in ContainerName::ALL {
            assert_eq!(name.as_str().parse::<ContainerName>().unwrap(), name);
            assert_eq!(
                serde_json::from_value::<ContainerName>(json!(name.as_str())).unwrap(),
                name
            );
        }
        assert_eq!("BAG".parse::<ContainerName>().unwrap(), ContainerName::Bag);
        assert!("chest7".parse::<ContainerName>().is_err());
    }

    #[test]
    fn enums_use_snake_case_wire_names() {
        assert_eq!(
            serde_json::to_value(MergeMode::RemoteWins).unwrap(),
            json!("remote_wins")
        );
        assert_eq!(
            serde_json::to_value(WorldKind::Adventure).unwrap(),
            json!("adventure")
        );
        assert_eq!(
            serde_json::to_value(ImportState::Staged).unwrap(),
            json!("staged")
        );
        for mode in [MergeMode::Merge, MergeMode::RemoteWins] {
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(mode.as_str()));
        }
        for state in [
            ImportState::Never,
            ImportState::Armed,
            ImportState::Staged,
            ImportState::Imported,
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), json!(state.as_str()));
        }
    }
}
