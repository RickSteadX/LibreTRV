//! Making a piece of gear (docs/gear-plan.md step 9a): its rarity, level, stats and look, each
//! given or rolled by the game's rules.
//!
//! The official server rolls gear, and the client holds only the primary stat of some prefabs
//! (docs/research/gear-items.md section 2.1). The rules below are what all 7,526 official pieces
//! of the goldens showed (OBSERVED, counts and forms; section 2.5 there):
//!
//! | Rule | |
//! |---|---|
//! | The primary stat, the first roll | maximum health on hats and faces; physical damage on melee weapons, bows, spears and fists; magic damage on pistols and staffs; each ring's own (health, lasermancy, physical or magic damage) |
//! | Light | the second roll of every Crystal and Mystic piece, and of no other |
//! | The secondary stats | 0 on a Common piece, 1 Uncommon and Rare, 2 Epic to Crystal5, 3 Mystic; 1 on a ring; 0x100 field 3 counts them, and another needs it below 3 (FACT, `FUN_14078a5e0` case 0), so a piece holds at most 3 |
//! | Which | they alternate between two groups of the piece's kind, the first and third from one, the second from the other ([`secondary_groups`]); a ring has one group; no stat twice on a piece |
//! | The rarity | rolled for a loot piece (a prefab whose name key is a `$prefabs_loot_` one), else its prefab's; 0x62 field 17 overrides it (FACT, `FUN_140768630`) |
//! | The level | 0 to 5 at every rarity |
//! | The look | a dropped piece's from the loot pool of its item type, every official piece carrying it in 0x1BA; troved draws one for a loot piece when it is given the pool's looks (`gear grant --random`), and a piece the admin names keeps its own |
//!
//! The values are troved's (the owner's decision 4, [`RANGES`]): a stat's tier-1 value, raised by
//! each tier (the rarity + 1) and each level (10 % a level), the top of its range; a roll lands in
//! the top tenth. Within a group the stats are drawn alike (INFERRED: the counts were uneven, and
//! the official weights are on the official server). What the admin gives is taken, checked
//! against these rules ([`PieceRefusal`]); the rest is rolled.

use std::fmt;

use trove_content::tables::{Appearance, ItemDef, Modifier, StatRoll, item_rarity, item_type};

use crate::WorldContent;
use crate::inventory::GearData;
use crate::stats::op;

/// A stat and the operation of its modifier: what a roll names (0x100 field 8's fields 0 and 3,
/// as 0x82 field 1's modifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StatKind {
    /// The stat (docs/research/gear-items.md section 7).
    pub stat: i64,
    /// The operation: [`op::ADD`], or [`op::MULTIPLY_SUM`] for a percent.
    pub op: i64,
}

impl StatKind {
    /// A stat added to.
    #[must_use]
    pub const fn add(stat: i64) -> Self {
        Self { stat, op: op::ADD }
    }

    /// A percent of a stat.
    #[must_use]
    pub const fn percent(stat: i64) -> Self {
        Self {
            stat,
            op: op::MULTIPLY_SUM,
        }
    }

    /// troved's name of it ([`STAT_NAMES`]), its numbers for a stat without one.
    #[must_use]
    pub fn name(self) -> String {
        STAT_NAMES
            .iter()
            .find(|(kind, _)| *kind == self)
            .map_or_else(
                || format!("stat {} (operation {})", self.stat, self.op),
                |(_, name)| (*name).to_owned(),
            )
    }

    /// The kind troved names `name` ([`STAT_NAMES`]).
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        STAT_NAMES
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(kind, _)| *kind)
    }
}

impl fmt::Display for StatKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// The stats gear and gems roll (the stat numbers FACT, `FUN_140873600`).
pub mod stat_kind {
    use super::StatKind;

    /// `PhysicalDamage`.
    pub const PHYSICAL_DAMAGE: StatKind = StatKind::add(0);
    /// `SpellDamage`, the game's magic damage.
    pub const MAGIC_DAMAGE: StatKind = StatKind::add(1);
    /// `MaxHealth`.
    pub const MAXIMUM_HEALTH: StatKind = StatKind::add(2);
    /// `MaxHealth` as a percent.
    pub const MAXIMUM_HEALTH_PERCENT: StatKind = StatKind::percent(2);
    /// `HealthRegen`.
    pub const HEALTH_REGEN: StatKind = StatKind::add(4);
    /// `EnergyRegen`.
    pub const ENERGY_REGEN: StatKind = StatKind::add(5);
    /// `Stability`.
    pub const STABILITY: StatKind = StatKind::add(6);
    /// `CriticalHitChance`.
    pub const CRITICAL_HIT: StatKind = StatKind::add(7);
    /// `MovementSpeed`.
    pub const MOVEMENT_SPEED: StatKind = StatKind::add(8);
    /// `Jump`.
    pub const JUMP: StatKind = StatKind::add(9);
    /// `MagicFind`.
    pub const MAGIC_FIND: StatKind = StatKind::add(13);
    /// `Mining`, the game's lasermancy.
    pub const LASERMANCY: StatKind = StatKind::add(14);
    /// `AttackSpeed`.
    pub const ATTACK_SPEED: StatKind = StatKind::add(15);
    /// `CriticalHitDamage`.
    pub const CRITICAL_DAMAGE: StatKind = StatKind::add(22);
    /// `Light`.
    pub const LIGHT: StatKind = StatKind::add(39);
}

use stat_kind::{
    ATTACK_SPEED, CRITICAL_DAMAGE, CRITICAL_HIT, ENERGY_REGEN, HEALTH_REGEN, JUMP, LASERMANCY,
    LIGHT, MAGIC_DAMAGE, MAGIC_FIND, MAXIMUM_HEALTH, MAXIMUM_HEALTH_PERCENT, MOVEMENT_SPEED,
    PHYSICAL_DAMAGE, STABILITY,
};

/// troved's names of the stats gear and gems roll, as the admin gives them (`trovectl gear grant
/// --stat`); ours, after the game's own words.
pub const STAT_NAMES: [(StatKind, &str); 15] = [
    (PHYSICAL_DAMAGE, "physical_damage"),
    (MAGIC_DAMAGE, "magic_damage"),
    (MAXIMUM_HEALTH, "maximum_health"),
    (MAXIMUM_HEALTH_PERCENT, "maximum_health_percent"),
    (HEALTH_REGEN, "health_regen"),
    (ENERGY_REGEN, "energy_regen"),
    (STABILITY, "stability"),
    (CRITICAL_HIT, "critical_hit"),
    (MOVEMENT_SPEED, "movement_speed"),
    (JUMP, "jump"),
    (MAGIC_FIND, "magic_find"),
    (LASERMANCY, "lasermancy"),
    (ATTACK_SPEED, "attack_speed"),
    (CRITICAL_DAMAGE, "critical_damage"),
    (LIGHT, "light"),
];

/// troved's range of a rolled stat (module docs): its value at the rarity's tier 1, which each
/// tier (the rarity + 1) and each level (10 % a level) raise. Ours; the official values are on
/// the official server.
pub const RANGES: [(StatKind, f32); 15] = [
    (PHYSICAL_DAMAGE, 20.0),
    (MAGIC_DAMAGE, 20.0),
    (MAXIMUM_HEALTH, 100.0),
    (MAXIMUM_HEALTH_PERCENT, 0.01),
    (HEALTH_REGEN, 5.0),
    (ENERGY_REGEN, 1.0),
    (STABILITY, 2.0),
    (CRITICAL_HIT, 0.2),
    (MOVEMENT_SPEED, 0.5),
    (JUMP, 0.2),
    (MAGIC_FIND, 5.0),
    (LASERMANCY, 1.0),
    (ATTACK_SPEED, 1.0),
    (CRITICAL_DAMAGE, 1.0),
    (LIGHT, 5.0),
];

/// The tier-1 value of a stat without a range of its own ([`RANGES`]).
const DEFAULT_UNIT: f32 = 1.0;

/// Where a roll lands in its range: its top tenth (module docs).
const ROLL_FLOOR: f32 = 0.9;

/// The most secondary stats a piece holds (FACT, `FUN_14078a5e0` case 0).
pub const SECONDARIES_MAX: usize = 3;

/// The highest level of a piece (FACT, `FUN_14078a5e0` case 1).
pub const LEVEL_MAX: i64 = 5;

/// The highest rarity, Mystic5 (FACT, `KItemRarity`).
pub const RARITY_MAX: i64 = item_rarity::MYSTIC5;

/// The kinds of gear the rules know (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GearKind {
    /// A hat.
    Hat,
    /// A face.
    Face,
    /// A weapon.
    Weapon,
    /// A ring.
    Ring,
}

impl GearKind {
    /// The kind of a piece of `item_type`, `None` for an item type the rules do not cover.
    #[must_use]
    pub fn of(item_type: i64) -> Option<Self> {
        match item_type {
            item_type::HAT => Some(Self::Hat),
            item_type::FACE => Some(Self::Face),
            4..=6 | 8 | 9 | item_type::WEAPON_MELEE => Some(Self::Weapon),
            15..=18 => Some(Self::Ring),
            _ => None,
        }
    }

    fn noun(self, rarity: i64) -> String {
        let kind = match self {
            Self::Hat => "hat",
            Self::Face => "face",
            Self::Weapon => "weapon",
            Self::Ring => "ring",
        };
        let rarity = rarity_name(rarity);
        let article = if rarity.starts_with(['A', 'E', 'I', 'O', 'U']) {
            "an"
        } else {
            "a"
        };
        format!("{article} {rarity} {kind}")
    }
}

/// The primary stat of a piece of `item_type` (module docs), `None` for an item type the rules do
/// not cover.
#[must_use]
pub fn primary(item_type: i64) -> Option<StatKind> {
    match item_type {
        item_type::HAT | item_type::FACE | 15 => Some(MAXIMUM_HEALTH),
        5 | 8 | 9 | item_type::WEAPON_MELEE | 17 => Some(PHYSICAL_DAMAGE),
        4 | 6 | 18 => Some(MAGIC_DAMAGE),
        16 => Some(LASERMANCY),
        _ => None,
    }
}

/// Whether a piece of `rarity` rolls light second: Crystal and Mystic ones (module docs).
#[must_use]
pub fn has_light(rarity: i64) -> bool {
    rarity >= item_rarity::CRYSTAL1
}

/// How many secondary stats a piece of `kind` and `rarity` drops with (module docs).
#[must_use]
pub fn dropped_secondaries(kind: GearKind, rarity: i64) -> usize {
    if kind == GearKind::Ring {
        return 1;
    }
    match rarity {
        item_rarity::COMMON => 0,
        1 | 2 => 1,
        3..=26 => 2,
        _ => 3,
    }
}

const HAT_FIRST: [StatKind; 4] = [ATTACK_SPEED, CRITICAL_DAMAGE, HEALTH_REGEN, MOVEMENT_SPEED];
const HAT_SECOND: [StatKind; 5] = [
    MAGIC_FIND,
    LASERMANCY,
    MAXIMUM_HEALTH_PERCENT,
    STABILITY,
    JUMP,
];
const FACE_SECOND: [StatKind; 5] = [
    PHYSICAL_DAMAGE,
    MAGIC_DAMAGE,
    MAXIMUM_HEALTH_PERCENT,
    STABILITY,
    JUMP,
];
const FACE_SECOND_CRYSTAL: [StatKind; 6] = [
    PHYSICAL_DAMAGE,
    MAGIC_DAMAGE,
    MAXIMUM_HEALTH_PERCENT,
    STABILITY,
    JUMP,
    MAGIC_FIND,
];
const WEAPON_FIRST: [StatKind; 5] = [
    ATTACK_SPEED,
    MAXIMUM_HEALTH,
    CRITICAL_DAMAGE,
    ENERGY_REGEN,
    MOVEMENT_SPEED,
];
const WEAPON_SECOND: [StatKind; 4] = [HEALTH_REGEN, STABILITY, CRITICAL_HIT, JUMP];
const WEAPON_SECOND_CRYSTAL: [StatKind; 5] =
    [HEALTH_REGEN, STABILITY, CRITICAL_HIT, JUMP, MAGIC_FIND];
const RING: [StatKind; 6] = [
    HEALTH_REGEN,
    ENERGY_REGEN,
    STABILITY,
    CRITICAL_HIT,
    JUMP,
    MAGIC_FIND,
];
const RING_CRYSTAL: [StatKind; 4] = [ENERGY_REGEN, CRITICAL_HIT, JUMP, MAGIC_FIND];

/// The two groups the secondary stats of a piece of `kind` and `rarity` alternate between, the
/// first and third secondary from the first group, the second from the other; a ring's two are
/// its one group (OBSERVED, module docs). Magic find joins a face's and a weapon's second group
/// from Crystal on, and a ring's group loses health regeneration and stability there.
#[must_use]
pub fn secondary_groups(kind: GearKind, rarity: i64) -> [&'static [StatKind]; 2] {
    let crystal = rarity >= item_rarity::CRYSTAL1;
    match (kind, crystal) {
        (GearKind::Hat, _) => [&HAT_FIRST, &HAT_SECOND],
        (GearKind::Face, false) => [&HAT_FIRST, &FACE_SECOND],
        (GearKind::Face, true) => [&HAT_FIRST, &FACE_SECOND_CRYSTAL],
        (GearKind::Weapon, false) => [&WEAPON_FIRST, &WEAPON_SECOND],
        (GearKind::Weapon, true) => [&WEAPON_FIRST, &WEAPON_SECOND_CRYSTAL],
        (GearKind::Ring, false) => [&RING, &RING],
        (GearKind::Ring, true) => [&RING_CRYSTAL, &RING_CRYSTAL],
    }
}

/// The game's name of `rarity`.
fn rarity_name(rarity: i64) -> String {
    item_rarity::name(rarity).unwrap_or("Unknown").to_owned()
}

/// Whether `def` is a loot piece, one the loot system makes at any rarity: its name key is a
/// `$prefabs_loot_` one (FACT, the install's 826 equipment prefabs; STUB the reading,
/// `captures/source_py/loot.py`, whose other pieces exist at one rarity).
#[must_use]
pub fn is_loot(def: &ItemDef) -> bool {
    def.name_key.starts_with("$prefabs_loot_")
}

impl WorldContent {
    /// A loot piece ([`is_loot`]) of `item_type`, or of any item type the rules cover
    /// ([`primary`]), drawn from `seed`: an item type first, then a piece of it; `None` when the
    /// install has none.
    #[must_use]
    pub fn pick_piece(&self, item_type: Option<i64>, seed: u64) -> Option<&ItemDef> {
        let mut dice = Dice(seed);
        let loot: Vec<&ItemDef> = self
            .items
            .under("equipment/")
            .filter(|def| def.gear.is_some() && is_loot(def) && primary(def.item_type).is_some())
            .filter(|def| item_type.is_none_or(|wanted| def.item_type == wanted))
            .collect();
        let mut types: Vec<i64> = loot.iter().map(|def| def.item_type).collect();
        types.sort_unstable();
        types.dedup();
        let at = dice.below(i64::try_from(types.len()).unwrap_or_default());
        let kind = *types.get(usize::try_from(at).ok()?)?;
        let pieces: Vec<&ItemDef> = loot
            .into_iter()
            .filter(|def| def.item_type == kind)
            .collect();
        let at = dice.below(i64::try_from(pieces.len()).unwrap_or_default());
        pieces.get(usize::try_from(at).ok()?).copied()
    }
}

/// troved's range of `kind` at `rarity` and `level` (module docs): where a roll lands, the top
/// tenth up to the top.
#[must_use]
pub fn range(kind: StatKind, rarity: i64, level: i64) -> (f32, f32) {
    let unit = RANGES
        .iter()
        .find(|(known, _)| *known == kind)
        .map_or(DEFAULT_UNIT, |(_, unit)| *unit);
    // The tier times ten plus the level, a tenth taken last so whole values stay whole.
    #[allow(clippy::cast_precision_loss)]
    let scale = ((rarity.max(0) + 1) * (10 + level.clamp(0, LEVEL_MAX))) as f32;
    let top = unit * scale / 10.0;
    (top * ROLL_FLOOR, top)
}

/// A stat the admin gives: its kind and, when given, its amount.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GivenStat {
    /// The stat.
    pub kind: StatKind,
    /// Its amount; rolled when absent.
    pub amount: Option<f32>,
}

/// What the admin gives of a piece; the rest is rolled ([`make`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PieceSpec {
    /// The rarity.
    pub rarity: Option<i64>,
    /// The level, 0 to [`LEVEL_MAX`].
    pub level: Option<i64>,
    /// Stats, primary or secondary, each at most once.
    pub stats: Vec<GivenStat>,
    /// The look, a style of the piece's item type.
    pub look: Option<Appearance>,
    /// An admin's override: the rules are not checked (a fixed rarity, stats the piece does not
    /// roll, light below Crystal, more secondaries than it holds, amounts outside the ranges);
    /// what is given is taken, the rest rolled as usual.
    pub unchecked: bool,
}

/// Why a piece cannot be made as given; each message names what the rules allow.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PieceRefusal {
    /// The item has no gear rolls (0x100).
    #[error("that item is not gear")]
    NotGear,
    /// The rarity is outside the game's.
    #[error("the rarity must be from 0 to {RARITY_MAX}")]
    Rarity,
    /// The piece exists at one rarity only.
    #[error("this piece exists only at {0}")]
    FixedRarity(String),
    /// The level is outside 0 to 5.
    #[error("the level must be from 0 to {LEVEL_MAX}")]
    Level,
    /// A stat given twice.
    #[error("{0} is given twice")]
    Twice(StatKind),
    /// Light below Crystal.
    #[error("light rolls only on Crystal and Mystic pieces")]
    Light,
    /// A stat the piece does not roll.
    #[error("{noun} does not roll {stat}; it rolls {allowed}")]
    NotRolled {
        /// The piece's kind and rarity, `a Crystal2 hat`.
        noun: String,
        /// The stat.
        stat: StatKind,
        /// What it rolls.
        allowed: String,
    },
    /// More secondary stats than the piece holds, or more of one group than its places.
    #[error("{noun} holds at most {SECONDARIES_MAX} secondary stats: {places}")]
    TooMany {
        /// The piece's kind and rarity.
        noun: String,
        /// Its places, by group.
        places: String,
    },
    /// The piece's stats are its prefab's.
    #[error("this piece's stats are fixed: {0}")]
    Fixed(String),
    /// An amount outside the stat's range.
    #[error("{stat} must be from {low} to {high} at {rarity} and level {level} (troved's ranges)")]
    Amount {
        /// The stat.
        stat: StatKind,
        /// The lowest.
        low: f32,
        /// The highest.
        high: f32,
        /// The piece's rarity, its name.
        rarity: String,
        /// The piece's level.
        level: i64,
    },
    /// A look of another item type.
    #[error("that style is not one for this piece's item type")]
    Look,
}

/// A piece of `def` made by `spec`, what it leaves out rolled from `seed` by the rules (module
/// docs); a loot piece without a look given takes one of `looks`, the styles of its item type.
///
/// # Errors
///
/// The first [`PieceRefusal`] that applies.
pub fn make(
    def: &ItemDef,
    spec: &PieceSpec,
    looks: &[Appearance],
    seed: u64,
) -> Result<GearData, PieceRefusal> {
    let gear = def.gear.as_ref().ok_or(PieceRefusal::NotGear)?;
    let mut dice = Dice(seed);
    let rarity = rarity_of(def, spec.rarity, spec.unchecked, &mut dice)?;
    let level = match spec.level {
        Some(level) if !(0..=LEVEL_MAX).contains(&level) => return Err(PieceRefusal::Level),
        Some(level) => level,
        None => dice.below(LEVEL_MAX + 1),
    };
    for (index, given) in spec.stats.iter().enumerate() {
        if spec.stats[..index]
            .iter()
            .any(|other| other.kind == given.kind)
        {
            return Err(PieceRefusal::Twice(given.kind));
        }
    }
    let kinds = kinds_of(def, gear, rarity, spec, &mut dice)?;
    let mut rolls = Vec::with_capacity(kinds.len());
    for kind in &kinds {
        let (low, high) = range(*kind, rarity, level);
        let value = match spec.stats.iter().find(|given| given.kind == *kind) {
            Some(GivenStat {
                amount: Some(amount),
                ..
            }) => {
                if !spec.unchecked && !(low..=high).contains(amount) {
                    return Err(PieceRefusal::Amount {
                        stat: *kind,
                        low,
                        high,
                        rarity: rarity_name(rarity),
                        level,
                    });
                }
                *amount
            }
            _ => low + (high - low) * dice.unit(),
        };
        rolls.push(StatRoll {
            stat: kind.stat,
            op: kind.op,
            boosts: 0,
            value,
            top: high,
        });
    }
    let look = match &spec.look {
        Some(look) => Some(look.clone()),
        None if is_loot(def) && !looks.is_empty() => {
            let at = usize::try_from(dice.below(i64::try_from(looks.len()).unwrap_or(i64::MAX)))
                .unwrap_or_default();
            looks.get(at).cloned()
        }
        None => None,
    };
    let leading = 1 + usize::from(has_light(rarity) && kinds.contains(&LIGHT));
    let secondaries = i64::try_from(kinds.len().saturating_sub(leading)).unwrap_or_default();
    Ok(GearData {
        rarity,
        level,
        secondaries,
        stats: rolls.iter().map(modifier).collect(),
        rolls,
        look,
    })
}

/// A rolled piece of `def` at `rarity` and `level`, the rest rolled from `seed` (as [`make`]);
/// `None` for an item that is no gear or values the rules refuse.
#[must_use]
pub fn roll(def: &ItemDef, rarity: i64, level: i64, seed: u64) -> Option<GearData> {
    let spec = PieceSpec {
        rarity: Some(rarity),
        level: Some(level.clamp(0, LEVEL_MAX)),
        ..PieceSpec::default()
    };
    make(def, &spec, &[], seed).ok()
}

/// The modifier a roll gives: its value added to its stat, or its percent, with the `ModData`
/// class's default flags, as the prefabs' own modifiers.
fn modifier(roll: &StatRoll) -> Modifier {
    Modifier {
        stat: roll.stat,
        op: roll.op,
        amount: roll.value,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// The piece's rarity (module docs): its prefab's override always, a loot piece's given or
/// rolled, any other piece's its prefab's.
fn rarity_of(
    def: &ItemDef,
    given: Option<i64>,
    unchecked: bool,
    dice: &mut Dice,
) -> Result<i64, PieceRefusal> {
    if given.is_some_and(|rarity| !(0..=RARITY_MAX).contains(&rarity)) {
        return Err(PieceRefusal::Rarity);
    }
    let fixed = if def.rarity_override != -1 {
        Some(def.rarity_override)
    } else if is_loot(def) {
        None
    } else {
        Some(def.rarity)
    };
    match (fixed, given) {
        (Some(_), Some(given)) if unchecked => Ok(given),
        (Some(fixed), Some(given)) if given != fixed => {
            Err(PieceRefusal::FixedRarity(rarity_name(fixed)))
        }
        (Some(fixed), _) => Ok(fixed),
        (None, Some(given)) => Ok(given),
        (None, None) => Ok(dice.below(RARITY_MAX + 1)),
    }
}

/// The kinds of the piece's rolls, in order: the primary, light from Crystal on, then the
/// secondaries, the prefab's own when its roll definitions name more than the primary and light,
/// else the given ones in their groups' places and the rest rolled (module docs).
fn kinds_of(
    def: &ItemDef,
    gear: &trove_content::tables::Gear,
    rarity: i64,
    spec: &PieceSpec,
    dice: &mut Dice,
) -> Result<Vec<StatKind>, PieceRefusal> {
    let defined: Vec<StatKind> = gear
        .rolls
        .iter()
        .map(|roll| StatKind {
            stat: roll.stat,
            op: roll.op,
        })
        .collect();
    let Some(first) = primary(def.item_type).or_else(|| defined.first().copied()) else {
        // An item type the rules do not cover and no definitions: nothing to roll.
        if spec.stats.is_empty() {
            return Ok(Vec::new());
        }
        return Err(PieceRefusal::Fixed(String::from("none")));
    };
    let light = has_light(rarity);
    let mut kinds = vec![first];
    if light {
        kinds.push(LIGHT);
    }
    let mut fixed = defined.clone();
    if let Some(at) = fixed.iter().position(|kind| *kind == first) {
        fixed.remove(at);
    }
    fixed.retain(|kind| !(light && *kind == LIGHT));
    let given: Vec<StatKind> = spec
        .stats
        .iter()
        .map(|given| given.kind)
        .filter(|kind| *kind != first && !(light && *kind == LIGHT))
        .collect();
    if spec.unchecked {
        // The given ones as they come, then, up to the dropped count, rolled ones of the groups.
        kinds.extend(&given);
        if let Some(kind) = GearKind::of(def.item_type) {
            let groups = secondary_groups(kind, rarity);
            for place in given.len()..dropped_secondaries(kind, rarity) {
                let group = if kind == GearKind::Ring {
                    groups[0]
                } else {
                    groups[place % 2]
                };
                let free: Vec<StatKind> = group
                    .iter()
                    .copied()
                    .filter(|stat| !kinds.contains(stat))
                    .collect();
                let at = dice.below(i64::try_from(free.len()).unwrap_or_default());
                if let Some(stat) = usize::try_from(at).ok().and_then(|at| free.get(at)) {
                    kinds.push(*stat);
                }
            }
        }
        return Ok(kinds);
    }
    if given.contains(&LIGHT) {
        return Err(PieceRefusal::Light);
    }
    let Some(kind) = GearKind::of(def.item_type).filter(|_| fixed.is_empty()) else {
        // The prefab's own secondaries, or an item type without groups: as the prefab defines.
        if given.iter().any(|kind| !fixed.contains(kind)) {
            let names: Vec<String> = kinds.iter().chain(&fixed).map(|kind| kind.name()).collect();
            return Err(PieceRefusal::Fixed(names.join(", ")));
        }
        kinds.extend(fixed);
        return Ok(kinds);
    };
    let [first_group, second_group] = secondary_groups(kind, rarity);
    let ring = kind == GearKind::Ring;
    let mut of_first = Vec::new();
    let mut of_second = Vec::new();
    for stat in &given {
        if first_group.contains(stat) {
            of_first.push(*stat);
        } else if second_group.contains(stat) {
            of_second.push(*stat);
        } else {
            return Err(PieceRefusal::NotRolled {
                noun: kind.noun(rarity),
                stat: *stat,
                allowed: allowed(kind, first, light, first_group, second_group),
            });
        }
    }
    // The fewest secondaries that give every given one its place, at least the dropped count.
    let needed = if ring {
        of_first.len()
    } else {
        (2 * of_first.len())
            .saturating_sub(1)
            .max(2 * of_second.len())
    };
    let count = needed.max(dropped_secondaries(kind, rarity));
    if count > SECONDARIES_MAX {
        return Err(PieceRefusal::TooMany {
            noun: kind.noun(rarity),
            places: places(ring, first_group, second_group),
        });
    }
    for place in 0..count {
        let (group, wanted) = if ring || place % 2 == 0 {
            (first_group, &mut of_first)
        } else {
            (second_group, &mut of_second)
        };
        let next = if wanted.is_empty() {
            // Not a stat the piece has, nor one given for a later place.
            let free: Vec<StatKind> = group
                .iter()
                .copied()
                .filter(|stat| !kinds.contains(stat) && !given.contains(stat))
                .collect();
            let at = dice.below(i64::try_from(free.len()).unwrap_or_default());
            let Some(stat) = usize::try_from(at).ok().and_then(|at| free.get(at)) else {
                break;
            };
            *stat
        } else {
            wanted.remove(0)
        };
        kinds.push(next);
    }
    Ok(kinds)
}

/// What a piece rolls, for a refusal's message.
fn allowed(
    kind: GearKind,
    primary: StatKind,
    light: bool,
    first: &[StatKind],
    second: &[StatKind],
) -> String {
    let mut names = vec![format!("{primary} (primary)")];
    if light {
        names.push(String::from("light"));
    }
    names.extend(first.iter().map(|stat| stat.name()));
    if kind != GearKind::Ring {
        names.extend(second.iter().map(|stat| stat.name()));
    }
    names.join(", ")
}

/// A piece's places for secondary stats, for a refusal's message.
fn places(ring: bool, first: &[StatKind], second: &[StatKind]) -> String {
    let names = |group: &[StatKind]| {
        group
            .iter()
            .map(|stat| stat.name())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if ring {
        format!("any of {}", names(first))
    } else {
        format!("two of {} and one of {}", names(first), names(second))
    }
}

/// The dice of a roll (splitmix64).
pub(crate) struct Dice(pub(crate) u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The next value in `[0, 1)`.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The next value in `0..bound`, 0 for a bound of 0 or less.
    pub(crate) fn below(&mut self, bound: i64) -> i64 {
        let Ok(bound) = u64::try_from(bound) else {
            return 0;
        };
        if bound == 0 {
            return 0;
        }
        i64::try_from(self.next() % bound).unwrap_or_default()
    }
}
