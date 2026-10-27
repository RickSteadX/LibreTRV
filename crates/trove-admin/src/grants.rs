//! The values the gear and gem grants take (`gear.grant`, `gem.grant`; docs/gear-plan.md step
//! 9a): stats by name, with or without an amount, the kinds of gear a random piece is drawn from,
//! a gem's element, size and ability, and the rarities by name.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::types::InvalidValue;

/// A stat a piece of gear or a gem rolls, by troved's name of it (after the game's words; the
/// stat numbers are the exe's, docs/research/gear-items.md section 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatName {
    /// Physical damage.
    PhysicalDamage,
    /// Magic damage.
    MagicDamage,
    /// Maximum health.
    MaximumHealth,
    /// Maximum health as a percent.
    MaximumHealthPercent,
    /// Health regeneration.
    HealthRegen,
    /// Energy regeneration.
    EnergyRegen,
    /// Stability.
    Stability,
    /// Critical hit chance.
    CriticalHit,
    /// Movement speed.
    MovementSpeed,
    /// Jump.
    Jump,
    /// Magic find.
    MagicFind,
    /// Lasermancy.
    Lasermancy,
    /// Attack speed.
    AttackSpeed,
    /// Critical damage.
    CriticalDamage,
    /// Light.
    Light,
}

impl StatName {
    /// Every stat, in the order of their numbers.
    pub const ALL: [Self; 15] = [
        Self::PhysicalDamage,
        Self::MagicDamage,
        Self::MaximumHealth,
        Self::MaximumHealthPercent,
        Self::HealthRegen,
        Self::EnergyRegen,
        Self::Stability,
        Self::CriticalHit,
        Self::MovementSpeed,
        Self::Jump,
        Self::MagicFind,
        Self::Lasermancy,
        Self::AttackSpeed,
        Self::CriticalDamage,
        Self::Light,
    ];

    /// Short names the command line takes too.
    const ALIASES: [(&'static str, Self); 6] = [
        ("physical", Self::PhysicalDamage),
        ("magic", Self::MagicDamage),
        ("health", Self::MaximumHealth),
        ("health_percent", Self::MaximumHealthPercent),
        ("crit", Self::CriticalHit),
        ("crit_damage", Self::CriticalDamage),
    ];

    /// The name, as the wire gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::PhysicalDamage => "physical_damage",
            Self::MagicDamage => "magic_damage",
            Self::MaximumHealth => "maximum_health",
            Self::MaximumHealthPercent => "maximum_health_percent",
            Self::HealthRegen => "health_regen",
            Self::EnergyRegen => "energy_regen",
            Self::Stability => "stability",
            Self::CriticalHit => "critical_hit",
            Self::MovementSpeed => "movement_speed",
            Self::Jump => "jump",
            Self::MagicFind => "magic_find",
            Self::Lasermancy => "lasermancy",
            Self::AttackSpeed => "attack_speed",
            Self::CriticalDamage => "critical_damage",
            Self::Light => "light",
        }
    }
}

impl FromStr for StatName {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim().to_ascii_lowercase().replace('-', "_");
        Self::ALL
            .into_iter()
            .find(|stat| stat.name() == text)
            .or_else(|| {
                Self::ALIASES
                    .into_iter()
                    .find(|(alias, _)| *alias == text)
                    .map(|(_, stat)| stat)
            })
            .ok_or_else(|| {
                let names: Vec<&str> = Self::ALL.iter().map(|stat| stat.name()).collect();
                InvalidValue::new(format!("a stat is one of {}", names.join(", ")))
            })
    }
}

impl fmt::Display for StatName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A stat given to a grant (`{"stat": "critical_damage", "amount": 45}`), its amount rolled when
/// absent; the command line's `NAME` or `NAME=AMOUNT`. The amount is a finite number above 0;
/// troved checks it against the stat's range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatGiven {
    /// The stat.
    pub stat: StatName,
    /// Its amount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f32>,
}

impl StatGiven {
    /// Whether the amount, if any, is a finite number above 0.
    pub(crate) fn check(&self) -> Result<(), InvalidValue> {
        match self.amount {
            Some(amount) if !amount.is_finite() || amount <= 0.0 => Err(InvalidValue::new(
                format!("the amount of {} must be a number above 0", self.stat),
            )),
            _ => Ok(()),
        }
    }
}

impl FromStr for StatGiven {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (name, amount) = match text.split_once('=') {
            Some((name, amount)) => (name, Some(amount)),
            None => (text, None),
        };
        let stat = name.parse()?;
        let amount = amount
            .map(|amount| {
                amount.trim().parse::<f32>().map_err(|_| {
                    InvalidValue::new("a stat is NAME or NAME=AMOUNT, the amount a number")
                })
            })
            .transpose()?;
        let given = Self { stat, amount };
        given.check()?;
        Ok(given)
    }
}

impl fmt::Display for StatGiven {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.amount {
            Some(amount) => write!(f, "{}={amount}", self.stat),
            None => write!(f, "{}", self.stat),
        }
    }
}

/// The kinds of gear a random piece is drawn from (`gear.grant` without a prefab): the game's
/// item types of the loot pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GearType {
    /// `Hat`.
    Hat,
    /// `Face`.
    Face,
    /// `Weapon_Melee`, swords and axes.
    Melee,
    /// `Weapon_Pistol`, guns.
    Pistol,
    /// `Weapon_Staff`.
    Staff,
    /// `Weapon_Bow`.
    Bow,
    /// `Weapon_Spear`.
    Spear,
    /// `Weapon_Fist`.
    Fist,
}

impl GearType {
    /// Every kind.
    pub const ALL: [Self; 8] = [
        Self::Hat,
        Self::Face,
        Self::Melee,
        Self::Pistol,
        Self::Staff,
        Self::Bow,
        Self::Spear,
        Self::Fist,
    ];

    /// The name, as the wire gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Hat => "hat",
            Self::Face => "face",
            Self::Melee => "melee",
            Self::Pistol => "pistol",
            Self::Staff => "staff",
            Self::Bow => "bow",
            Self::Spear => "spear",
            Self::Fist => "fist",
        }
    }

    /// The game's item type (`KItemType`, FACT, the table at `0x1413526B0`).
    pub fn item_type(self) -> i64 {
        match self {
            Self::Hat => 12,
            Self::Face => 13,
            Self::Melee => 14,
            Self::Pistol => 4,
            Self::Staff => 6,
            Self::Bow => 5,
            Self::Spear => 8,
            Self::Fist => 9,
        }
    }
}

impl FromStr for GearType {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim().to_ascii_lowercase();
        let text = match text.as_str() {
            "sword" => "melee",
            "gun" => "pistol",
            other => other,
        };
        Self::ALL
            .into_iter()
            .find(|kind| kind.name() == text)
            .ok_or_else(|| {
                InvalidValue::new(
                    "a gear type is hat, face, melee (sword), pistol (gun), staff, bow, spear or \
                     fist",
                )
            })
    }
}

impl fmt::Display for GearType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A gem's element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GemElement {
    /// Fire, the red gems.
    Fire,
    /// Water, the blue gems.
    Water,
    /// Air, the yellow gems.
    Air,
    /// Cosmic, the opal gems.
    Cosmic,
}

impl GemElement {
    /// The name, as the wire gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Fire => "fire",
            Self::Water => "water",
            Self::Air => "air",
            Self::Cosmic => "cosmic",
        }
    }
}

impl FromStr for GemElement {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "fire" | "red" => Ok(Self::Fire),
            "water" | "blue" => Ok(Self::Water),
            "air" | "yellow" => Ok(Self::Air),
            "cosmic" | "opal" => Ok(Self::Cosmic),
            _ => Err(InvalidValue::new(
                "a gem's element is fire, water, air or cosmic",
            )),
        }
    }
}

impl fmt::Display for GemElement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A gem's size: a plain gem, or an empowered one, which has an ability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GemSize {
    /// A plain gem, `item/gem/small`.
    Small,
    /// An empowered gem, `item/gem/large`.
    Big,
}

impl FromStr for GemSize {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "small" | "plain" | "lesser" => Ok(Self::Small),
            "big" | "large" | "empowered" => Ok(Self::Big),
            _ => Err(InvalidValue::new("a gem's size is small or big")),
        }
    }
}

impl fmt::Display for GemSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Small => "small",
            Self::Big => "big",
        })
    }
}

/// A gem named by its element and, optionally, its size: `water`, `water_big`, `fire-small`,
/// `air small`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GemShorthand {
    /// The element.
    pub element: GemElement,
    /// The size; rolled when absent.
    pub size: Option<GemSize>,
}

impl FromStr for GemShorthand {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        let (element, size) = match text.split_once(['_', '-', ' ']) {
            Some((element, size)) => (element, Some(size.parse()?)),
            None => (text, None),
        };
        Ok(Self {
            element: element.parse()?,
            size,
        })
    }
}

/// Longest gem ability name, in characters; ours.
pub const MAX_GEM_ABILITY_CHARS: usize = 64;

/// An empowered gem's ability as its prefabs name it (`nova_stun` of
/// `item/gem/large/blue_nova_stun_t110`): 1 to [`MAX_GEM_ABILITY_CHARS`] lowercase ASCII letters,
/// digits and `_`. troved knows which exist.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct GemAbility(String);

impl GemAbility {
    /// Validates an ability name.
    pub fn new(name: impl Into<String>) -> Result<Self, InvalidValue> {
        let name = name.into();
        let fits = !name.is_empty()
            && name.len() <= MAX_GEM_ABILITY_CHARS
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !fits {
            return Err(InvalidValue::new(format!(
                "a gem ability has 1 to {MAX_GEM_ABILITY_CHARS} lowercase letters, digits or _"
            )));
        }
        Ok(Self(name))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for GemAbility {
    type Error = InvalidValue;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<GemAbility> for String {
    fn from(value: GemAbility) -> Self {
        value.0
    }
}

impl FromStr for GemAbility {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::new(text)
    }
}

impl fmt::Display for GemAbility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The rarities' names by number (FACT, `KItemRarity`, the table at `0x1413543D0`).
pub const RARITY_NAMES: [&str; 32] = [
    "Common",
    "Uncommon",
    "Rare",
    "Epic",
    "Legendary",
    "Relic",
    "Resplendent",
    "Shadow1",
    "Shadow2",
    "Shadow3",
    "Shadow4",
    "Shadow5",
    "Radiant1",
    "Stellar1",
    "Radiant2",
    "Stellar2",
    "Radiant3",
    "Stellar3",
    "Radiant4",
    "Stellar4",
    "Radiant5",
    "Stellar5",
    "Crystal1",
    "Crystal2",
    "Crystal3",
    "Crystal4",
    "Crystal5",
    "Mystic1",
    "Mystic2",
    "Mystic3",
    "Mystic4",
    "Mystic5",
];

/// A rarity by its number or its name, case aside (`7`, `shadow1`, `Crystal3`).
pub fn parse_rarity(text: &str) -> Result<u32, InvalidValue> {
    let text = text.trim();
    let by_name = RARITY_NAMES
        .iter()
        .position(|name| name.eq_ignore_ascii_case(text));
    by_name
        .and_then(|at| u32::try_from(at).ok())
        .or_else(|| {
            text.parse::<u32>()
                .ok()
                .filter(|&number| usize::try_from(number).is_ok_and(|at| at < RARITY_NAMES.len()))
        })
        .ok_or_else(|| {
            InvalidValue::new(
                "a rarity is 0 to 31 or a name: common, uncommon, rare, epic, legendary, relic, \
                 resplendent, shadow1 to 5, radiant1 to 5, stellar1 to 5, crystal1 to 5, \
                 mystic1 to 5",
            )
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn stats_parse_by_name_or_alias_with_an_amount() {
        assert_eq!(
            "critical_damage=45".parse::<StatGiven>().unwrap(),
            StatGiven {
                stat: StatName::CriticalDamage,
                amount: Some(45.0)
            }
        );
        assert_eq!(
            "Crit-Damage".parse::<StatGiven>().unwrap(),
            StatGiven {
                stat: StatName::CriticalDamage,
                amount: None
            }
        );
        assert_eq!(
            "health_percent=0.2".parse::<StatGiven>().unwrap().stat,
            StatName::MaximumHealthPercent
        );
        for bad in [
            "zq",
            "light=",
            "light=x",
            "light=-1",
            "light=0",
            "light=inf",
        ] {
            assert!(bad.parse::<StatGiven>().is_err(), "{bad}");
        }
        assert_eq!(
            serde_json::to_value(StatGiven {
                stat: StatName::Light,
                amount: None
            })
            .unwrap(),
            json!({"stat": "light"})
        );
        let back: StatGiven =
            serde_json::from_value(json!({"stat": "jump", "amount": 2.5})).unwrap();
        assert_eq!(back.to_string(), "jump=2.5");
    }

    #[test]
    fn gear_types_gems_and_rarities_parse() {
        assert_eq!("sword".parse::<GearType>().unwrap(), GearType::Melee);
        assert_eq!("Gun".parse::<GearType>().unwrap().item_type(), 4);
        assert!("ring".parse::<GearType>().is_err());
        assert_eq!(
            "water_big".parse::<GemShorthand>().unwrap(),
            GemShorthand {
                element: GemElement::Water,
                size: Some(GemSize::Big)
            }
        );
        assert_eq!(
            "Fire small".parse::<GemShorthand>().unwrap().size,
            Some(GemSize::Small)
        );
        assert_eq!(
            "opal".parse::<GemShorthand>().unwrap(),
            GemShorthand {
                element: GemElement::Cosmic,
                size: None
            }
        );
        for bad in ["stunburst", "water_huge", "big"] {
            assert!(bad.parse::<GemShorthand>().is_err(), "{bad}");
        }
        assert!(GemAbility::new("nova_stun").is_ok());
        for bad in ["", "Nova", "nova stun"] {
            assert!(GemAbility::new(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse_rarity("crystal3").unwrap(), 24);
        assert_eq!(parse_rarity("Shadow1").unwrap(), 7);
        assert_eq!(parse_rarity("31").unwrap(), 31);
        for bad in ["32", "shadow6", ""] {
            assert!(parse_rarity(bad).is_err(), "{bad:?}");
        }
    }
}
