//! What a class may equip, where its gear hangs, what each level adds to its stats, what its
//! armor stat follows, the damage type its hits of type 4 take, what it gives as another class's
//! subclass and what its Paragon levels pay: the class prefab's fields 3, 9, 7, 29, 18, 20 and 21,
//! and 24 to 26 and 28 ([`ParagonRewards`]).
//!
//! FACT, the 103-457 install and the exe (docs/research/gear-items.md sections 2.1, 3.2 and 7.2):
//!
//! - Field 3 lists `{0: item type}` the class may equip besides the types any class may (its weapon
//!   types; the knight's `[{0: Weapon_Melee}]`), which the equip check reads (`FUN_1407c1910`).
//! - Field 9 lists `{0: part attach point, 1: effects attach point, 2: item type, 3: int}`. For an
//!   item of the entry's type the authority sets a rig 0x50 part at field 0 with field 3 as the
//!   part's field 4, and when field 1 is not empty the weapon's effects (its 0x100 field 9) at field
//!   1 (`FUN_1407c0c20`, `FUN_14077d8b0`). The knight lists `AP_r_prop` for its sword; the
//!   gunslinger `prop_r_JNT` and `prop_l_JNT`, with effects at `VFX_weapon_r` and `VFX_weapon_l`,
//!   for its pistols; every class `AP_hat` and `AP_face`.
//! - Field 7, the level map ([`super::ClassLook`]), gives in each entry's field 2 the stat records
//!   of the level, `ModData` objects. The class progression writes those of every level up to the
//!   class's level under the label `classmods` (`FUN_140645890`, `FUN_140644b20`; 19 of the 20
//!   class prefabs list levels 1 to 30, `dinotamer_ultimate` none).
//! - Field 29's field 0 lists `{0: kind, 1: profession, 2: stat, 3: mode, 4: factor, 5: weapon
//!   types}`. `FUN_140647fc0` replaces the `ArmorMods` modifiers with one Add on stat 44 per entry
//!   that gives more than 0: an `EquippedStats` entry the player's stat (with mode 1 its square
//!   root) times the factor, a `Profession` entry the profession's level times it, each only while
//!   a weapon of one of the listed types is equipped when it lists any. The knight's: two
//!   professions at 0.1, the square root of its maximum health at 0.125, health regeneration at
//!   0.003125 and stat 6 at 0.0625. That the field is the one the exe reads (the class definition's
//!   +0x1470) is INFERRED from the kinds' names, which the exe compares.
//! - Field 18 is the class's preferred damage type: a hit of damage type 4 (ClassPreferred) takes
//!   the attacker's class's (FACT, `FUN_140765e60` replaces type 4 through `FUN_140931d80`, class
//!   definition +0x1390, the field table at `0x140810036` putting f18 at +0x1368;
//!   docs/research/abilities-icemage.md section 1.1). The ice mage's is 1, Spell.
//! - Field 20 is the subclass's level map, keyed 1, 10, 15, 20, 25 and 30, each entry of the same
//!   form as field 7's: its field 2 the stat records the class gives as a subclass at that level of
//!   its own, which the authority adds for every level up to it (`FUN_140645dc0`), and level 1's
//!   field 1 the passive item (`abilities/subclass/<dir>/<dir>`), which field 21 names again. On all
//!   18 classes of 103-457 field 1 is empty above level 1 and fields 0 and 3 to 7 are empty at every
//!   level; the reader takes fields 1 and 2 and logs any other it finds filled. The Fae
//!   Trickster's rows are op 3 (Nullify) MovementSpeed labelled `UsedForUIOnly`, kept as they are.

use std::collections::BTreeMap;

use serde::Serialize;

use super::Modifier;
use super::catalog::{float, int, objects, strings, text};
use super::class::CLASS_DIR;
use super::effects::paths;
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// One entry of field 9 (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttachPoint {
    /// Field 0: the attach point of the item's part in the rig.
    pub part: String,
    /// Field 1: the attach point of a weapon's effects, empty for none.
    pub effects: String,
    /// Field 2: the item type ([`super::item_type`]).
    pub item_type: i64,
    /// Field 3: the part's field 4, an enum (UNKNOWN; 3 for the gunslinger's left pistol, 1 and 2
    /// for the two halves of a bow, else 0).
    pub part_mode: i64,
}

/// One entry of field 29's field 0, a source of the armor stat (module docs).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArmorStat {
    /// Field 0: `EquippedStats` (a stat of the player's) or `Profession` (a profession's level).
    pub kind: String,
    /// Field 1: the profession, for `Profession`.
    pub profession: String,
    /// Field 2: the stat, for `EquippedStats`.
    pub stat: i64,
    /// Field 3: 0 the value, 1 its square root; any other gives nothing.
    pub mode: i64,
    /// Field 4: the factor.
    pub factor: f32,
    /// Field 5: the weapon item types one of which must be equipped; none for any.
    pub weapon_types: Vec<i64>,
}

impl ArmorStat {
    /// The kind of an entry on the player's own stats.
    pub const EQUIPPED_STATS: &'static str = "EquippedStats";
    /// The kind of an entry on a profession's level.
    pub const PROFESSION: &'static str = "Profession";
}

/// A class prefab's gear, level stats and armor sources (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ClassGear {
    /// Field 3: the item types the class may equip besides those of any class.
    pub item_types: Vec<i64>,
    /// Field 9: where each item type hangs, in file order.
    pub attach_points: Vec<AttachPoint>,
    /// Field 7: per level, its stat records (levels without any are left out).
    pub level_stats: BTreeMap<u64, Vec<Modifier>>,
    /// Field 29's field 0: what the armor stat follows, in file order.
    pub armor: Vec<ArmorStat>,
    /// Field 18: the damage type a hit of type 4 takes (module docs); `None` when the prefab
    /// leaves it out.
    pub preferred_damage_type: Option<i64>,
    /// Field 20: per subclass level, the stat records the class gives as a subclass (levels
    /// without any are left out).
    pub subclass_stats: BTreeMap<u64, Vec<Modifier>>,
    /// The subclass's passive item: field 20 level 1's field 1, else field 21 (module docs).
    pub subclass_item: Option<String>,
    /// Fields 24 to 26 and 28: the claims of its Paragon levels ([`ParagonRewards`]).
    pub paragon: ParagonRewards,
}

/// What a class's Paragon levels pay (FACT, the 103-457 exe's `PlayerClassData` field table
/// `FUN_14080ff40`: field 24 at +0x438, 25 at +0x598, 26 at +0x518, 28 at +0x6f8; the install's 18
/// classes alike). Each reward is a `PlayerClassPrestigeLevelData` `{0: text, 1: claim keys, 2: int}`.
///
/// - Field 24 maps a level to its own reward and field 25 is every other level's:
///   `FUN_14080fba0` looks the level up in 24 and falls back to 25. On every class 24 lists the 168
///   primes below 1000, each with 25's `prestige_levelup_reward_basic` (a Trovian Loop).
/// - Field 28 is `prestige_levelup_reward_prime_<class>` (a Primal Loop). That it is paid at the
///   levels field 24 lists is INFERRED: its texts name a PRIME Paragon level, and 24's keys are the
///   primes.
/// - Field 26 lists `{0: experience, 1: claim}`, the `prestige_xp_cap_<class>_*` claims for "past
///   service" from 12,119,649 experience (level 30) up: the one-time grant of the patch that brought
///   Paragon levels (WIKI, Polished Paragon), of the experience a class held.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ParagonRewards {
    /// Field 24: the levels with a reward of their own.
    pub levels: BTreeMap<u64, Vec<String>>,
    /// Field 25: every other level's claims.
    pub every: Vec<String>,
    /// Field 28: a prime level's claims, besides its own.
    pub prime: Vec<String>,
    /// Field 26: the past-service claims, each with the experience it asks, in file order.
    pub past_service: Vec<(u64, String)>,
}

impl ParagonRewards {
    /// Whether `level` (shown modulo 1,000, as the HUD shows it) is one field 24 lists: a prime.
    #[must_use]
    pub fn is_prime(&self, level: u64) -> bool {
        self.levels.contains_key(&level)
    }

    /// The claims of Paragon level `level` (modulo 1,000): field 24's or 25's, then 28's at a prime
    /// (type docs).
    #[must_use]
    pub fn claims_at(&self, level: u64) -> Vec<&str> {
        let own = self.levels.get(&level).unwrap_or(&self.every);
        let prime = self.prime.iter().filter(|_| self.is_prime(level));
        own.iter().chain(prime).map(String::as_str).collect()
    }

    /// The past-service claim of the most experience `total` reaches; `None` below them all.
    #[must_use]
    pub fn past_service_at(&self, total: u64) -> Option<&str> {
        let reached = self.past_service.iter().filter(|(asks, _)| total >= *asks);
        reached
            .max_by_key(|(asks, _)| *asks)
            .map(|(_, claim)| claim.as_str())
    }
}

impl ClassGear {
    /// The attach points of an item type, in file order.
    pub fn attach_points_of(&self, item_type: i64) -> impl Iterator<Item = &AttachPoint> {
        self.attach_points
            .iter()
            .filter(move |point| point.item_type == item_type)
    }

    /// The stat records of every level up to `level`, in level order.
    pub fn stats_at(&self, level: u64) -> impl Iterator<Item = &Modifier> {
        self.level_stats.range(..=level).flat_map(|(_, mods)| mods)
    }

    /// The subclass stat records of every subclass level up to `level`, in level order.
    pub fn subclass_stats_at(&self, level: u64) -> impl Iterator<Item = &Modifier> {
        self.subclass_stats
            .range(..=level)
            .flat_map(|(_, mods)| mods)
    }

    /// How many subclass levels up to `level` give stat records: the authority's subclass power
    /// rank is 15 times it (FACT, `FUN_140814d10`).
    #[must_use]
    pub fn subclass_levels_at(&self, level: u64) -> usize {
        self.subclass_stats.range(..=level).count()
    }
}

/// The entries of a level map field (fields 7 and 20): each level with its record, the first
/// section of its value.
fn levels<'v, 'a>(root: &'v Object<'a>, number: u64) -> Vec<(u64, &'v Object<'a>)> {
    let Some(Value::Map { entries, .. }) = root.get(number) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|(level, entry)| Some((*level, entry.as_sections()?.first()?)))
        .collect()
}

/// Reads a class prefab's gear; `None` when it has no root.
#[must_use]
pub fn class_gear(data: &[u8]) -> Option<ClassGear> {
    let doc = binfab::parse_sections(data);
    let root = doc.root()?;
    let item_types = objects(root, 3).filter_map(|entry| int(entry, 0)).collect();
    let attach_points = objects(root, 9)
        .map(|entry| AttachPoint {
            part: text(entry, 0),
            effects: text(entry, 1),
            item_type: int(entry, 2).unwrap_or(-1),
            part_mode: int(entry, 3).unwrap_or_default(),
        })
        .collect();
    let mut level_stats = BTreeMap::new();
    for (level, entry) in levels(root, 7) {
        let mods = Modifier::read_list(entry, 2);
        if !mods.is_empty() {
            level_stats.insert(level, mods);
        }
    }
    let mut subclass_stats = BTreeMap::new();
    let mut subclass_item = None;
    for (level, entry) in levels(root, 20) {
        let mods = Modifier::read_list(entry, 2);
        if !mods.is_empty() {
            subclass_stats.insert(level, mods);
        }
        if level == 1 {
            subclass_item = paths(entry, 1).into_iter().next();
        }
        let unread = [0, 1, 3, 4, 5, 6, 7]
            .into_iter()
            .filter(|field| *field != 1 || level != 1)
            .filter(|field| entry.get(*field).is_some_and(filled));
        for field in unread {
            tracing::warn!(
                level,
                field,
                "a subclass level holds a field trvd does not read"
            );
        }
    }
    let subclass_item = subclass_item.or_else(|| paths(root, 21).into_iter().next());
    let armor = root
        .get(29)
        .and_then(Value::as_object)
        .map(|armor| {
            objects(armor, 0)
                .map(|entry| ArmorStat {
                    kind: text(entry, 0),
                    profession: text(entry, 1),
                    stat: int(entry, 2).unwrap_or(-1),
                    mode: int(entry, 3).unwrap_or_default(),
                    factor: float(entry, 4).unwrap_or_default(),
                    weapon_types: entry
                        .items(5)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Value::as_zigzag)
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(ClassGear {
        item_types,
        attach_points,
        level_stats,
        armor,
        preferred_damage_type: int(root, 18),
        subclass_stats,
        subclass_item,
        paragon: paragon_rewards(root),
    })
}

/// Fields 24 to 26 and 28 ([`ParagonRewards`]).
fn paragon_rewards(root: &Object<'_>) -> ParagonRewards {
    let claims = |number| {
        let reward = root.get(number).and_then(Value::as_object);
        reward.map(|reward| strings(reward, 1)).unwrap_or_default()
    };
    let levels = levels(root, 24).into_iter();
    let past_service = objects(root, 26).filter_map(|entry| {
        let asks = u64::try_from(int(entry, 0)?).ok()?;
        Some((asks, text(entry, 1)))
    });
    ParagonRewards {
        levels: levels
            .map(|(level, entry)| (level, strings(entry, 1)))
            .collect(),
        every: claims(25),
        prime: claims(28),
        past_service: past_service.collect(),
    }
}

/// Whether a field holds anything but its default: a list or map with entries, a non-empty
/// string or object, a number other than 0.
fn filled(value: &Value<'_>) -> bool {
    match value {
        Value::Vector { items, .. } | Value::FixedArray { items, .. } => !items.is_empty(),
        Value::Map { entries, .. } => !entries.is_empty(),
        Value::Bytes(bytes) => !bytes.is_empty(),
        Value::Object(object) => !object.fields.is_empty(),
        Value::Varint(n) | Value::Fixed64(n) => *n != 0,
        Value::Signed(n) => *n != 0,
        Value::Fixed32(n) => *n != 0,
        _ => true,
    }
}

/// Reads the gear of every binfab directly in [`CLASS_DIR`], by file stem; a prefab without a
/// root has none.
///
/// # Errors
///
/// [`Error`] when an archive entry cannot be read.
pub fn load_class_gear(install: &Install) -> Result<BTreeMap<String, ClassGear>, Error> {
    let selected = install
        .entries_in_dir(CLASS_DIR)
        .filter(|entry| entry.extension() == Some("binfab"));
    let mut classes = BTreeMap::new();
    for (entry, data) in install.scan(selected) {
        let id = entry.name().strip_suffix(".binfab").unwrap_or(entry.name());
        classes.insert(id.to_owned(), class_gear(&data?).unwrap_or_default());
    }
    Ok(classes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{field, int};
    use crate::binfab::{Element, Object, encode_sections};
    use crate::varint::zigzag;

    fn objects_of(items: Vec<Value<'static>>) -> Value<'static> {
        Value::Vector {
            items,
            element: Element::Composite(2),
            header_extra: 0,
        }
    }

    fn point(part: &'static str, effects: &'static str, kind: i64, mode: i64) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                field(0, Value::Bytes(part.as_bytes())),
                field(1, Value::Bytes(effects.as_bytes())),
                int(2, kind),
                int(3, mode),
            ],
        })
    }

    fn record(stat: i64, op: i64, amount: f32) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                int(0, stat),
                int(1, op),
                field(2, Value::Fixed32(amount.to_bits())),
                field(3, Value::Bytes(b"")),
                int(5, 3),
            ],
        })
    }

    fn armor(
        kind: &'static str,
        profession: &'static str,
        stat: i64,
        mode: i64,
        factor: f32,
        weapons: Vec<i64>,
    ) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                field(0, Value::Bytes(kind.as_bytes())),
                field(1, Value::Bytes(profession.as_bytes())),
                int(2, stat),
                int(3, mode),
                field(4, Value::Fixed32(factor.to_bits())),
                field(
                    5,
                    Value::Vector {
                        items: weapons
                            .into_iter()
                            .map(|w| Value::Varint(zigzag(w)))
                            .collect(),
                        element: Element::Scalar(0),
                        header_extra: 0,
                    },
                ),
            ],
        })
    }

    fn level(records: Vec<Value<'static>>) -> Value<'static> {
        Value::Object(Object {
            fields: vec![field(2, objects_of(records)), field(4, Value::Bytes(b""))],
        })
    }

    fn passive(records: Vec<Value<'static>>) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                field(
                    1,
                    Value::Vector {
                        items: vec![Value::Bytes(b"abilities/subclass/zq/zq.binfab")],
                        element: Element::Scalar(8),
                        header_extra: 0,
                    },
                ),
                field(2, objects_of(records)),
            ],
        })
    }

    #[test]
    fn a_class_lists_its_weapon_types_attach_points_and_level_stats() {
        let class = encode_sections(&[Object {
            fields: vec![
                field(0, Value::Bytes(b"$DisplayName_Zq")),
                int(18, 5),
                field(
                    3,
                    objects_of(vec![Value::Object(Object {
                        fields: vec![int(0, 4)],
                    })]),
                ),
                field(
                    7,
                    Value::Map {
                        entries: vec![
                            (1, level(vec![record(2, 0, 0.3)])),
                            (2, level(Vec::new())),
                            (3, level(vec![record(0, 1, 20.0), record(2, 1, 40.0)])),
                        ],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                ),
                field(
                    20,
                    Value::Map {
                        entries: vec![
                            (1, passive(vec![record(39, 1, 5.0)])),
                            (10, level(vec![record(39, 1, 10.0)])),
                        ],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                ),
                field(
                    9,
                    objects_of(vec![
                        point("zq_r_JNT", "VFX_zq_r", 4, 0),
                        point("zq_l_JNT", "VFX_zq_l", 4, 3),
                        point("AP_hat", "AP_hat", 12, 0),
                    ]),
                ),
                field(
                    29,
                    Value::Object(Object {
                        fields: vec![field(
                            0,
                            objects_of(vec![
                                armor("Profession", "Zqcraft", 0, 0, 0.1, Vec::new()),
                                armor("EquippedStats", "", 2, 1, 0.125, vec![4]),
                            ]),
                        )],
                    }),
                ),
            ],
        }]);
        let gear = class_gear(&class).expect("gear");
        assert_eq!(gear.item_types, [4]);
        assert_eq!(gear.preferred_damage_type, Some(5));
        assert_eq!(gear.armor.len(), 2);
        assert_eq!(gear.armor[0].kind, ArmorStat::PROFESSION);
        assert_eq!(gear.armor[0].profession, "Zqcraft");
        let health = &gear.armor[1];
        assert_eq!(
            (
                health.kind.as_str(),
                health.stat,
                health.mode,
                health.factor
            ),
            (ArmorStat::EQUIPPED_STATS, 2, 1, 0.125)
        );
        assert_eq!(health.weapon_types, [4]);
        let pistols: Vec<_> = gear.attach_points_of(4).collect();
        assert_eq!(pistols.len(), 2);
        assert_eq!(
            (pistols[1].part.as_str(), pistols[1].effects.as_str()),
            ("zq_l_JNT", "VFX_zq_l")
        );
        assert_eq!(pistols[1].part_mode, 3);
        assert_eq!(gear.attach_points_of(13).count(), 0);
        assert_eq!(gear.level_stats.len(), 2);
        assert_eq!(gear.stats_at(1).count(), 1);
        let all: Vec<_> = gear.stats_at(30).collect();
        assert_eq!(all.len(), 3);
        assert_eq!((all[1].stat, all[1].op, all[1].amount), (0, 1, 20.0));
        assert_eq!(all[1].flags, 3);
        assert_eq!(gear.subclass_stats_at(9).count(), 1);
        assert_eq!(gear.subclass_levels_at(30), 2);
        assert_eq!(
            gear.subclass_item.as_deref(),
            Some("abilities/subclass/zq/zq")
        );
        // An empty prefab has no gear but parses.
        assert_eq!(
            class_gear(&encode_sections(&[Object::default()])),
            Some(ClassGear::default())
        );
        assert_eq!(class_gear(&[]), None);
    }
}
