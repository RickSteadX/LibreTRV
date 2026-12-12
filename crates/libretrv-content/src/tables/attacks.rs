//! What the class abilities' attacks do to blocks: each ability's `DamageParameters`, the part the
//! client's block code reads (docs/research/protocol-map/mining.md sections 1 and 3).
//!
//! FACT, the 103-457 exe: every attack that damages blocks calls `FUN_140765c00` with its own
//! `DamageParameters` (the class at `0x140930e00`): a block takes a hit when the attack's power
//! (field 2) reaches the block's hardness, and the hit is field 31 (an int64), plus the hitter's
//! stat 14 × field 12 × 0.1 when the damage type (field 11) is 3, the mining type. The melee
//! component 0x6C carries its parameters in field 0 (`FUN_14076e410` hits the blocks of the
//! swing's shape with them), the projectile component 0xAE in field 3 (`FUN_140785650` hits the
//! one block the projectile strikes), both in the component's second section. OBSERVED on the rig
//! (gdb on the client's block-damage manager): the knight's basic attack hit the blocks
//! under its swing with power 100 and 12 a block, `abilities/knight/basic_melee`'s field 2 and 31.
//!
//! What the same `DamageParameters` do to a mob or a player is [`DamageInfo`] (FACT,
//! `FUN_140765e60`, the authority's hit; docs/research/gear-items.md section 9): a share of the
//! target's maximum health (field 5), a flat amount (field 32, an int64), the attacker's damage
//! stat of the damage type (field 26, or field 11 when field 26 is −1) times field 12, and a
//! critical hit's multiplier (field 25) and chance bonus (field 28). The knight's basic attack has
//! field 32 150, field 12 4.55 and field 11 0 (physical); the ice mage's shards field 32 350,
//! field 12 2.25 and field 11 1 (spell) (FACT, the install). [`DamageParameters`] also holds what
//! the ability engine reads, with the object's two effect prefabs, f16 and f20; a heal's object is
//! [`HealingParameters`].
//!
//! An ability that shoots (component 0xBA) names its projectile's prefab inside that component
//! (OBSERVED: `abilities/icemage/iceshards` names `abilities/icemage/iceshards_bullet`); its
//! attack is the projectile's. An ability hurts through whichever of its components holds
//! `DamageParameters` that deal damage ([`DAMAGE_PARAMETERS`]): the knight's `charge` through its
//! dash component 0x78, whose field 1 is its end hit (FACT, the exe). Most abilities hurt
//! through the prefabs they name: a spawner, an effect, a projectile or an explosion (the ice
//! mage's `freezeblast` names `freezeblast_effect_spawner` in its 0x10E, FACT the install); an
//! ability's hit is then the first of those, breadth first, whose `DamageParameters` deal damage
//! (ours: the official server runs each spawned part on its own). An ability that picks a variant
//! when used ([`VARIANT_COMPONENT`]) reaches its variants. One that reaches none hurts nothing (a
//! heal, a shield).

use std::collections::BTreeMap;

use crate::binfab::{Object, Value};

/// Where the class abilities' prefabs live.
pub const ABILITY_PREFABS: &str = "prefabs/abilities/";

/// [`ABILITY_PREFABS`] as a table's path ([`super::prefab_key`]) begins.
const ABILITY_DIR: &str = "abilities/";

/// The melee attack component; its `DamageParameters` are field 0 (FACT, `FUN_14076e410`).
pub const MELEE_COMPONENT: u64 = 0x6C;
/// The projectile component; its `DamageParameters` are field 3 (FACT, `FUN_140785650`).
pub const PROJECTILE_COMPONENT: u64 = 0xAE;

/// The returning projectile: 0xAE's fields in its first section, its turn in its second
/// ([`super::Returner`]).
pub const RETURNER_COMPONENT: u64 = 0x22A;
/// The shooter component of an ability that fires a projectile (OBSERVED, its prefab names the
/// projectile's).
pub const SHOOTER_COMPONENT: u64 = 0xBA;

/// The explosion component; its `DamageParameters` are field 1.
pub const EXPLOSION_COMPONENT: u64 = 0xB2;

/// The dash component (the knight's `charge`, a Titan's leap): its `DamageParameters` are field 1,
/// the hit about it at its end, a charge's or a leap's (`FUN_14075bfc0`, at `+0xE0`), and field
/// 12, a charge's hit on its way, each tick (`FUN_14075bd30`, at `+0x630`) (FACT, the exe).
pub const DASH_COMPONENT: u64 = 0x78;

/// Every place a component holds `DamageParameters` (component, field, in the component's second
/// section, or its first when it has one), in the order an ability's hit is taken from: melee and
/// projectile first, then the dash, the explosion and the rest (FACT, the exe's field visitors,
/// docs/research/protocol-map/components.md: the twelve component kinds with the nested type
/// `DamageParameters`; 0x22A holds one in its first section too, field 3).
pub const DAMAGE_PARAMETERS: [(u64, u64); 16] = [
    (MELEE_COMPONENT, 0),
    (PROJECTILE_COMPONENT, 3),
    (DASH_COMPONENT, 1),
    (DASH_COMPONENT, 12),
    (EXPLOSION_COMPONENT, 1),
    (0x8A, 0),
    (0x138, 1),
    (0x138, 2),
    (0x138, 3),
    (0x184, 6),
    (RETURNER_COMPONENT, 1),
    (RETURNER_COMPONENT, 3),
    (0x244, 4),
    (0x276, 0),
    (0x2FE, 0),
    (0x36A, 0),
];

/// The damage type whose hits add the hitter's mining stat (FACT, `FUN_140765c00`).
pub const MINING_DAMAGE_TYPE: i64 = 3;

/// What one hit of an attack does to a block (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockAttack {
    /// Field 2: a block harder than this takes no damage.
    pub power: u32,
    /// Field 31: the damage of one hit, before the mining stat's part.
    pub damage: u32,
    /// Field 12 when field 11 is the mining type: the hit adds the hitter's stat 14 times it,
    /// times 0.1.
    pub mining_factor: Option<f32>,
    /// Field 11, the damage type ([`DamageInfo::damage_type`]), which a cornerstone plot's
    /// policy reads (FACT, `FUN_140754bb0`).
    pub damage_type: i64,
}

impl BlockAttack {
    /// The damage of one hit by a hitter whose stat 14 is `mining`: field 31, plus `mining` ×
    /// the factor × 0.1 for a mining attack, truncated as the client truncates it (FACT).
    #[must_use]
    pub fn hit(&self, mining: f64) -> u32 {
        let extra = self
            .mining_factor
            .map_or(0.0, |factor| mining * f64::from(factor) * 0.1);
        let total = f64::from(self.damage) + extra;
        if total.is_finite() && total > 0.0 {
            // Truncated, as the client's `(longlong)` cast does; bounded to u32.
            total.min(f64::from(u32::MAX)) as u32
        } else {
            0
        }
    }
}

/// What one hit of an attack does to a mob or a player, the part of its `DamageParameters` the
/// authority's hit reads (FACT, `FUN_140765e60`, the field offsets in the object as the exe reads
/// them; module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DamageInfo {
    /// Field 5 (`+0xF8`): the share of the target's maximum health every hit takes.
    pub health_share: f32,
    /// Field 32 (`+0x98`): the flat amount.
    pub flat: i64,
    /// Field 11 (`+0x278`): the damage type, 0 physical, 1 spell, 3 mining (module docs of
    /// [`MINING_DAMAGE_TYPE`]); −1 for none.
    pub damage_type: i64,
    /// Field 26 (`+0x2D8`): the stat whose value the hit adds, −1 for the damage type's.
    pub stat: i64,
    /// Field 12 (`+0x308`): the factor of that stat.
    pub factor: f32,
    /// Field 25 (`+0x338`): the critical hit's multiplier; 0 or less, the hit is never critical.
    pub critical: f32,
    /// Field 28 (`+0x368`): what the hit adds to the attacker's critical hit chance.
    pub critical_chance: f32,
    /// Field 18 (`+0x488`): flags; bit 2 leaves the outgoing and incoming damage factors out
    /// (FACT, `FUN_1408bfb90`).
    pub flags: i64,
    /// Field 22 (default 1): the kind its number shows over the target, a critical one showing 3
    /// (INFERRED; OBSERVED it fits every kind seen: 1 a bullet's, 2 an explosion's, 0 a cyclone's,
    /// 4 a minion's and a plant's).
    pub text: i64,
    /// Field 2: the power; a block harder than it takes no damage ([`BlockAttack::power`], FACT
    /// `FUN_140765c00`); `None` when left out, a hit of no block attack.
    pub power: Option<i64>,
    /// Field 9: the multiplier on the knockback's base, f10 (FACT, the editor texts of
    /// `FUN_140932140`; the push `FUN_1408c0d70` reads it; 0.5 on the ice mage's basic bullet).
    pub knockback: f32,
    /// Field 10: the knockback's base strength (FACT, as [`DamageInfo::knockback`]).
    pub knockback_factor: f32,
    /// Field 14: the knockback's least strength, whatever the target's stability (FACT, as
    /// [`DamageInfo::knockback`]).
    pub knockback_min: f32,
    /// Field 23: the knockback's base knock-up (FACT, as [`DamageInfo::knockback`]).
    pub knockup: f32,
    /// Field 21: whether the hit names its attacker in the record's `+0x38`, which decides between
    /// the hit forms `(0, P, P, 0)` and `(0, P, 0, 1)` (FACT, the note's section 3.8: the 0x138
    /// path sets it to "the attacker is the holder"). Not used yet.
    pub names_attacker: bool,
    /// Field 24: whether the hit passes a shield's clamp (FACT, `FUN_14078c120`, the note's
    /// section 4.4: a 0x106 shield intercepts only hits with it false) and the death save (FACT
    /// `FUN_1408bfb90`).
    pub passes_shields: bool,
    /// Field 27: the damage a hit must reach for its knockback to apply (FACT, `FUN_1408bfb90`,
    /// the note's section 3.8).
    pub knockback_from: i64,
    /// Field 31: what one hit does to a block ([`BlockAttack::damage`]).
    pub block_damage: i64,
    /// Field 33: the share of the target's stability the knockback ignores (FACT, its editor
    /// text), which no hit is given: `FUN_140765e60` never reads it (FACT). Not used.
    pub stability_ignored: f32,
    /// Field 17: the fuel type a landing fills for its dealer, 0 for none (INFERRED, the order of
    /// the exe's editor texts).
    pub fuel_type: u32,
    /// Field 15: the amount it fills ([`DamageInfo::fuel_gain`]).
    pub fuel_amount: f32,
    /// Field 19: the energy a player it lands on loses (INFERRED: the install's one holder of it,
    /// `plasma_energy_drain`, a damage over time named so with no health damage, whose
    /// requirement spares the two classes without energy).
    pub energy: i64,
}

impl DamageInfo {
    /// The constructor's values of the fields that a prefab leaves out (ours where the schema's
    /// default is not known: 0, and −1 for the two enums, as the install's prefabs write them;
    /// the schema's defaults, protocol/components/p1-103-457.yaml, for the fields the ability
    /// engine reads: f9 1, f21 true, f27 1, the rest 0 or false).
    pub const DEFAULT: Self = Self {
        health_share: 0.0,
        flat: 0,
        damage_type: -1,
        stat: -1,
        factor: 0.0,
        critical: 0.0,
        critical_chance: 0.0,
        flags: 0,
        text: 1,
        power: None,
        knockback: 1.0,
        knockback_factor: 0.0,
        knockback_min: 0.0,
        knockup: 0.0,
        names_attacker: true,
        passes_shields: false,
        knockback_from: 1,
        block_damage: 0,
        stability_ignored: 0.0,
        fuel_type: 0,
        fuel_amount: 0.0,
        energy: 0,
    };

    /// What one hit of it does to a block ([`BlockAttack`]); `None` without a power, or for one
    /// below 0.
    #[must_use]
    pub fn block_attack(&self) -> Option<BlockAttack> {
        block_attack(*self)
    }

    /// The fuel a landing on a mob or a player fills for its dealer, f17's type by f15 (OBSERVED,
    /// the ninja's sword in the goldens, one gain a target); `None` without a type or for an
    /// amount of 0. One below 0 spends its size (FACT `FUN_1406dc000`, the knight's buffed swings).
    #[must_use]
    pub fn fuel_gain(&self) -> Option<(u32, f32)> {
        (self.fuel_type != 0 && self.fuel_amount != 0.0)
            .then_some((self.fuel_type, self.fuel_amount))
    }

    /// Whether a hit of it deals anything before the attacker's critical hit: a share, a flat
    /// amount or a damage stat.
    #[must_use]
    pub fn deals_damage(&self) -> bool {
        self.health_share > 0.0
            || self.flat > 0
            || (self.factor != 0.0 && (self.stat != -1 || matches!(self.damage_type, 0 | 1)))
    }
}

/// The attacks of the install's abilities, by prefab path relative to `prefabs/`, without the
/// extension, ASCII case folded: what each does to blocks and to mobs and players.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockAttacks {
    by_path: BTreeMap<String, BlockAttack>,
    damage: BTreeMap<String, DamageInfo>,
    /// The ability prefabs that reach no `DamageParameters` that deal damage.
    harmless: std::collections::BTreeSet<String>,
    /// The melee volume of each ability that has one, its own or its first variant's.
    melee: BTreeMap<String, super::MeleeVolume>,
    /// The variant whose melee volume a picker took ([`BlockAttacks::melee_source`]).
    melee_from: BTreeMap<String, String>,
}

impl BlockAttacks {
    /// A table of `entries` (path, attack), for tests and fixtures.
    pub fn from_entries<'a>(entries: impl IntoIterator<Item = (&'a str, BlockAttack)>) -> Self {
        Self {
            by_path: entries
                .into_iter()
                .map(|(path, attack)| (path.to_ascii_lowercase(), attack))
                .collect(),
            damage: BTreeMap::new(),
            harmless: std::collections::BTreeSet::new(),
            melee: BTreeMap::new(),
            melee_from: BTreeMap::new(),
        }
    }

    /// The table with `entries` (path, volume) as the abilities' melee volumes, for tests and
    /// fixtures.
    #[must_use]
    pub fn with_melee<'a>(
        mut self,
        entries: impl IntoIterator<Item = (&'a str, super::MeleeVolume)>,
    ) -> Self {
        self.melee.extend(
            entries
                .into_iter()
                .map(|(path, volume)| (path.to_ascii_lowercase(), volume)),
        );
        self
    }

    /// The volume a melee hit of the ability prefab at `path` covers (named as for
    /// [`BlockAttacks::get`]): its own melee component's ([`super::Prefab::melee`]), else that of
    /// the first of the variants it picks, in path order.
    #[must_use]
    pub fn melee(&self, path: &str) -> Option<&super::MeleeVolume> {
        self.melee.get(&path.to_ascii_lowercase())
    }

    /// The ability prefab whose melee component [`BlockAttacks::melee`] gives for `path`: the
    /// variant a picker took its volume from, else `path` itself, folded.
    #[must_use]
    pub fn melee_source(&self, path: &str) -> String {
        let path = path.to_ascii_lowercase();
        self.melee_from.get(&path).cloned().unwrap_or(path)
    }

    /// The table with `paths` as abilities that hurt nothing, for tests and fixtures.
    #[must_use]
    pub fn with_harmless<'a>(mut self, paths: impl IntoIterator<Item = &'a str>) -> Self {
        self.harmless
            .extend(paths.into_iter().map(str::to_ascii_lowercase));
        self
    }

    /// Whether the ability prefab at `path` hurts nothing: neither its `DamageParameters`
    /// ([`DAMAGE_PARAMETERS`]) nor those of the prefabs it names, followed (module docs), deal
    /// damage (a heal, a shield; named as for [`BlockAttacks::get`]).
    #[must_use]
    pub fn is_harmless(&self, path: &str) -> bool {
        self.harmless.contains(&path.to_ascii_lowercase())
    }

    /// The table with `entries` (path, damage) as the abilities' damage to mobs and players, for
    /// tests and fixtures.
    #[must_use]
    pub fn with_damage<'a>(
        mut self,
        entries: impl IntoIterator<Item = (&'a str, DamageInfo)>,
    ) -> Self {
        self.damage.extend(
            entries
                .into_iter()
                .map(|(path, damage)| (path.to_ascii_lowercase(), damage)),
        );
        self
    }

    /// The attacks of every ability prefab of `prefabs` (those under [`ABILITY_PREFABS`]): its own
    /// melee or projectile attack, else the attack of the projectile its shooter names; and its
    /// hit (module docs), which a reach takes through no ability of `bar`, the class bars'. One
    /// that does not parse hurts nothing.
    pub fn of<'a>(prefabs: &super::Prefabs, bar: impl IntoIterator<Item = &'a str>) -> Self {
        let mut own = BTreeMap::new();
        let mut damage = BTreeMap::new();
        let mut shoots = BTreeMap::new();
        let mut refs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut paths = Vec::new();
        let mut pickers = Vec::new();
        let mut melee = BTreeMap::new();
        let ability = |path: &str| path.starts_with(ABILITY_DIR);
        for prefab in prefabs.iter().filter(|prefab| ability(&prefab.path)) {
            let (read, path) = (attack_of(prefab), prefab.path.clone());
            if let Some(volume) = &prefab.melee {
                melee.insert(path.clone(), volume.clone());
            }
            if let Some(attack) = read.attack {
                own.insert(path.clone(), attack);
            }
            if let Some(hit) = read.damage {
                damage.insert(path.clone(), hit);
            }
            if read.picks_variant {
                pickers.push(path.clone());
            }
            if !read.refs.is_empty() {
                refs.insert(path.clone(), read.refs);
            }
            if !read.named.is_empty() {
                shoots.insert(path.clone(), read.named);
            }
            paths.push(path);
        }
        paths.extend(
            prefabs
                .unreadable()
                .filter(|path| ability(path))
                .map(str::to_owned),
        );
        let bar: std::collections::BTreeSet<String> =
            bar.into_iter().map(super::prefab_key).collect();
        // An ability that picks a variant names the prefabs beside it named after it.
        let mut picks = BTreeMap::new();
        for picker in pickers {
            let stem = format!("{picker}_");
            let mut variants: Vec<String> = paths
                .iter()
                .filter(|path| path.starts_with(&stem) && !path[stem.len()..].contains('/'))
                .cloned()
                .collect();
            variants.sort();
            // A delegate (`basic_melee_delegate`) has none beside it: it picks the ability named
            // as it is without `_delegate` (INFERRED from the names and S1, whose lancer's
            // interaction began on `revamp/basic_melee_delegate` and ended on `basic_melee`,
            // docs/research/s8-combat.md section 3.2).
            let variants = if variants.is_empty()
                && let Some(stem) = picker.strip_suffix("_delegate")
                && paths.iter().any(|path| path == stem)
            {
                vec![stem.to_owned()]
            } else {
                variants
            };
            picks.insert(picker, variants);
        }
        // A picker's melee volume is its first variant's.
        let mut melee_from = BTreeMap::new();
        for (picker, variants) in &picks {
            if !melee.contains_key(picker)
                && let Some((variant, volume)) = variants
                    .iter()
                    .find_map(|variant| melee.get(variant).map(|volume| (variant, volume)))
            {
                melee.insert(picker.clone(), volume.clone());
                melee_from.insert(picker.clone(), variant.clone());
            }
        }
        // Each ability's hit and whether it hurts: its own, else what it spawns, shoots or
        // applies (module docs).
        let mut hits = BTreeMap::new();
        let mut harmless = std::collections::BTreeSet::new();
        for path in paths {
            match reach(&path, &damage, &refs, &picks, &bar) {
                Some(hit) => {
                    hits.insert(path, hit);
                }
                None => {
                    if let Some(hit) = damage.get(&path) {
                        hits.insert(path.clone(), *hit);
                    }
                    harmless.insert(path);
                }
            }
        }
        Self {
            by_path: link(own, &shoots),
            damage: hits,
            harmless,
            melee,
            melee_from,
        }
    }

    /// The attack of the ability prefab at `path` (relative to `prefabs/`, as
    /// `BeginOrQueueInteraction` names it, ASCII case ignored).
    #[must_use]
    pub fn get(&self, path: &str) -> Option<BlockAttack> {
        self.by_path.get(&path.to_ascii_lowercase()).copied()
    }

    /// What one hit of the ability prefab at `path` does to a mob or a player (named as for
    /// [`BlockAttacks::get`]).
    #[must_use]
    pub fn damage(&self, path: &str) -> Option<DamageInfo> {
        self.damage.get(&path.to_ascii_lowercase()).copied()
    }

    /// How many abilities have an attack on blocks.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    /// Whether no ability has an attack on blocks.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }
}

/// `own` (path, attack), each shooter in `shoots` given the first projectile it names that `own`
/// has, unless it has its own.
fn link<T: Copy>(
    mut own: BTreeMap<String, T>,
    shoots: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, T> {
    for (path, named) in shoots {
        if own.contains_key(path) {
            continue;
        }
        if let Some(attack) = named.iter().find_map(|name| own.get(name).copied()) {
            own.insert(path.clone(), attack);
        }
    }
    own
}

/// What one ability prefab says of its attack.
#[derive(Debug, Default, PartialEq)]
struct PrefabAttack {
    /// Its own melee or projectile attack on blocks.
    attack: Option<BlockAttack>,
    /// What the same attack does to a mob or a player.
    damage: Option<DamageInfo>,
    /// The prefab paths its shooter component names (folded).
    named: Vec<String>,
    /// Every ability prefab path it names anywhere (folded): what it spawns, shoots or applies.
    refs: Vec<String>,
    /// Whether it picks one of its variants ([`VARIANT_COMPONENT`]).
    picks_variant: bool,
}

/// What the ability `prefab` says of its attack.
fn attack_of(prefab: &super::Prefab) -> PrefabAttack {
    // The block attack: the melee's or the projectile's, as the client's block code reads them.
    let melee_or_projectile = prefab
        .hits
        .iter()
        .find(|(kind, field, _)| {
            [(MELEE_COMPONENT, 0), (PROJECTILE_COMPONENT, 3)].contains(&(*kind, *field))
        })
        .map(|(_, _, parameters)| parameters.hit);
    // The hit on mobs and players: the first that deals damage, else the melee's or projectile's.
    let damage = prefab
        .hits
        .iter()
        .map(|(_, _, parameters)| parameters.hit)
        .find(DamageInfo::deals_damage)
        .or(melee_or_projectile);
    PrefabAttack {
        attack: melee_or_projectile.and_then(block_attack),
        damage,
        named: prefab
            .shooter
            .as_ref()
            .map(|shooter| shooter.bullets.clone())
            .unwrap_or_default(),
        refs: prefab.names.clone(),
        picks_variant: prefab.has(VARIANT_COMPONENT),
    }
}

/// The component of an ability that picks one of its variants when used (its net event
/// `VerifySlot`; the boomeranger's, bard's, neon ninja's and others' `basic_attack`, the
/// gunslinger's `charge_shot`). It names no prefab (FACT, the install); the variants it picks lie
/// beside it, named after it (`basic_attack_normal`, `charge_shot_full_charge`; INFERRED from the
/// names and the class files, which list both).
pub const VARIANT_COMPONENT: u64 = 0x144;

/// How deep [`reach`] follows the prefabs an ability names (ours: the install's deepest chain of
/// spawners, effects and projectiles is shorter).
const REACH_DEPTH: usize = 8;

/// The hit of the ability at `path`: its own when it deals damage, else the first that deals
/// damage among the prefabs it names (`refs`) and the variants it picks (`variants`), breadth
/// first, up to [`REACH_DEPTH`] steps, never through a named ability of the class bars (`bar`).
fn reach(
    path: &str,
    own: &BTreeMap<String, DamageInfo>,
    refs: &BTreeMap<String, Vec<String>>,
    variants: &BTreeMap<String, Vec<String>>,
    bar: &std::collections::BTreeSet<String>,
) -> Option<DamageInfo> {
    let mut seen = std::collections::BTreeSet::from([path.to_owned()]);
    let mut level = vec![path.to_owned()];
    for _ in 0..=REACH_DEPTH {
        let mut next = Vec::new();
        for at in &level {
            if let Some(hit) = own.get(at).filter(|hit| hit.deals_damage()) {
                return Some(*hit);
            }
            // Another ability of a class bar is not spawned but changed (a buff naming it); a
            // variant is picked.
            let named = refs
                .get(at)
                .into_iter()
                .flatten()
                .filter(|named| !bar.contains(*named))
                .chain(variants.get(at).into_iter().flatten());
            for named in named {
                if seen.insert(named.clone()) {
                    next.push(named.clone());
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    None
}

/// The hit part of a `DamageParameters` object (module docs), each field left out at
/// [`DamageInfo::DEFAULT`]'s.
fn damage_info(object: &Object<'_>) -> DamageInfo {
    let float = |field| object.get(field).and_then(Value::as_f32);
    let default = DamageInfo::DEFAULT;
    DamageInfo {
        health_share: float(5).unwrap_or(default.health_share),
        flat: object.get(32).and_then(integer).unwrap_or(default.flat),
        damage_type: object
            .get(11)
            .and_then(integer)
            .unwrap_or(default.damage_type),
        stat: object.get(26).and_then(integer).unwrap_or(default.stat),
        factor: float(12).unwrap_or(default.factor),
        critical: float(25).unwrap_or(default.critical),
        critical_chance: float(28).unwrap_or(default.critical_chance),
        flags: object.get(18).and_then(integer).unwrap_or(default.flags),
        text: object.get(22).and_then(integer).unwrap_or(default.text),
        power: object.get(2).and_then(integer),
        knockback: float(9).unwrap_or(default.knockback),
        knockback_factor: float(10).unwrap_or(default.knockback_factor),
        knockback_min: float(14).unwrap_or(default.knockback_min),
        knockup: float(23).unwrap_or(default.knockup),
        names_attacker: object
            .get(21)
            .and_then(integer)
            .map_or(default.names_attacker, |v| v != 0),
        passes_shields: object
            .get(24)
            .and_then(integer)
            .map_or(default.passes_shields, |v| v != 0),
        knockback_from: object
            .get(27)
            .and_then(integer)
            .unwrap_or(default.knockback_from),
        block_damage: object
            .get(31)
            .and_then(integer)
            .unwrap_or(default.block_damage),
        stability_ignored: float(33).unwrap_or(default.stability_ignored),
        fuel_type: (object.get(17).and_then(integer))
            .and_then(|kind| u32::try_from(kind).ok())
            .unwrap_or(default.fuel_type),
        fuel_amount: float(15).unwrap_or(default.fuel_amount),
        energy: object.get(19).and_then(integer).unwrap_or(default.energy),
    }
}

/// A whole `DamageParameters` object as the ability engine reads it: the hit's [`DamageInfo`] and its two effect prefabs, kept beside it so that
/// [`DamageInfo`] stays a plain copyable value for the hit code (ours).
#[derive(Debug, Clone, PartialEq)]
pub struct DamageParameters {
    /// The hit.
    pub hit: DamageInfo,
    /// Field 16: the effect prefab each target of the hit gets (FACT, `FUN_1406c21c0`; the note's
    /// section 3.6: such an effect lands in the holder's map f0), folded, relative to `prefabs/`;
    /// empty for none.
    pub on_hit: String,
    /// Field 20: a second effect prefab ([`super::prefab_key`]), empty for none. FACT, the
    /// install: 26 prefabs on 103-457 (the gunslinger's bullets, the crime fighter's
    /// `fast_attack_*`, the revenant's and tomb raiser's splitters, a flask, world bosses' hits,
    /// ...), none of the ice mage's. The hit's owner gets it, the root of its attacker's 0x0C
    /// chain, at each landing that puts f16 on a target (FACT `FUN_140765e60`).
    pub second_effect: String,
}

impl DamageParameters {
    /// Reads a `DamageParameters` object, each field left out at [`DamageInfo::DEFAULT`]'s.
    pub(super) fn read(object: &Object<'_>) -> Self {
        Self {
            hit: damage_info(object),
            on_hit: object
                .str(16)
                .map(super::effects::prefab_key)
                .unwrap_or_default(),
            second_effect: object
                .str(20)
                .map(super::effects::prefab_key)
                .unwrap_or_default(),
        }
    }
}

/// A `HealingParameters` object, a 0x1D6 heal's s1.f9 or a projectile's 0xAE f17 (FACT, the
/// 0x1D6 start `FUN_1406e5e90` and the heal's record `FUN_140765970`, role 0 only), each field left out at 0 or none. Not read: f4,
/// the heal type (5 in every one of the install), and f8, a flag the restore takes (UNKNOWN).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HealingParameters {
    /// Field 1: the share of the target's maximum health it restores.
    pub health_share: f32,
    /// Field 7 (an int64): the flat health it restores.
    pub health: i64,
    /// Field 3: the share of the target's maximum energy it restores.
    pub energy_share: f32,
    /// Field 2: the flat energy it restores.
    pub energy: i64,
    /// Field 5: the effect the target gets ([`super::prefab_key`]), empty for none.
    pub on_target: String,
    /// Field 6: the effect the healer gets, empty for none.
    pub on_healer: String,
}

impl HealingParameters {
    /// Reads a `HealingParameters` object.
    pub(super) fn read(object: &Object<'_>) -> Self {
        let float = |field| object.get(field).and_then(Value::as_f32).unwrap_or(0.0);
        let int = |field| object.get(field).and_then(integer).unwrap_or(0);
        let path = |field| {
            object
                .str(field)
                .map(super::effects::prefab_key)
                .unwrap_or_default()
        };
        Self {
            health_share: float(1),
            health: int(7),
            energy_share: float(3),
            energy: int(2),
            on_target: path(5),
            on_healer: path(6),
        }
    }

    /// Whether it does anything: restores some health or energy, or puts an effect on (ours: a
    /// projectile's f17 makes a friendly hit only then, and 584 of the install's 585 projectiles
    /// hold one that does nothing).
    #[must_use]
    pub fn heals(&self) -> bool {
        self.health_share != 0.0
            || self.health != 0
            || self.energy_share != 0.0
            || self.energy != 0
            || !self.on_target.is_empty()
            || !self.on_healer.is_empty()
    }
}

/// An integer field as the binfab writes it: a zigzag varint, a signed varint or eight bytes.
fn integer(value: &Value<'_>) -> Option<i64> {
    match value {
        Value::Varint(_) => value.as_zigzag(),
        Value::Signed(n) => Some(*n),
        Value::Fixed64(bits) => Some(i64::from_le_bytes(bits.to_le_bytes())),
        _ => None,
    }
}

/// The block part of the `DamageParameters` `object` ([`block_attack`]): the omni tool's
/// (`super::omni`).
pub(super) fn block_attack_of(object: &Object<'_>) -> Option<BlockAttack> {
    block_attack(damage_info(object))
}

/// The block part of a hit (module docs); `None` without a power, or for one below 0.
fn block_attack(hit: DamageInfo) -> Option<BlockAttack> {
    Some(BlockAttack {
        power: u32::try_from(hit.power?).ok()?,
        damage: u32::try_from(hit.block_damage).unwrap_or(0),
        mining_factor: (hit.damage_type == MINING_DAMAGE_TYPE).then_some(hit.factor),
        damage_type: hit.damage_type,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::field;
    use crate::binfab::{Entity, Field, assemble_entity, encode_sections};
    use crate::varint::zigzag;

    fn parameters(power: i64, damage: i64, kind: i64, factor: f32) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                field(2, Value::Varint(zigzag(power))),
                field(11, Value::Varint(zigzag(kind))),
                field(12, Value::Fixed32(factor.to_bits())),
                field(25, Value::Fixed32(1.0f32.to_bits())),
                field(31, Value::Fixed64(u64::from_le_bytes(damage.to_le_bytes()))),
                field(32, Value::Fixed64(u64::from_le_bytes(150i64.to_le_bytes()))),
            ],
        })
    }

    /// A component body of an empty first section and a second holding `fields`.
    fn body(fields: Vec<Field<'static>>) -> Vec<u8> {
        encode_sections(&[Object::default(), Object { fields }])
    }

    fn prefab(components: Vec<(u64, Vec<u8>)>) -> Vec<u8> {
        assemble_entity(&Entity {
            kind: 0x36,
            id: 0,
            components,
        })
    }

    /// What the ability prefab `data` says of its attack, read as the table reads it.
    fn read_prefab(data: &[u8]) -> PrefabAttack {
        attack_of(&crate::tables::Prefab::read("abilities/zq/attack", data).unwrap_or_default())
    }

    #[test]
    fn reads_a_melee_and_a_projectile_attack() {
        // The knight's basic attack: power 100, 12 a block.
        let melee = prefab(vec![(
            MELEE_COMPONENT,
            body(vec![field(0, parameters(100, 12, 0, 4.55))]),
        )]);
        assert_eq!(
            read_prefab(&melee).attack,
            Some(BlockAttack {
                power: 100,
                damage: 12,
                mining_factor: None,
                damage_type: 0,
            })
        );
        let bullet = prefab(vec![(
            PROJECTILE_COMPONENT,
            body(vec![field(3, parameters(200, 20, 1, 1.0))]),
        )]);
        assert_eq!(read_prefab(&bullet).attack.map(|a| a.power), Some(200));
        // A mining attack keeps its factor.
        let laser = prefab(vec![(
            MELEE_COMPONENT,
            body(vec![field(0, parameters(300, 0, 3, 1.5))]),
        )]);
        let laser = read_prefab(&laser).attack.unwrap();
        assert_eq!(laser.mining_factor, Some(1.5));
        assert_eq!(laser.hit(1000.0), 150);
        assert_eq!(
            BlockAttack {
                mining_factor: None,
                ..laser
            }
            .hit(1000.0),
            0
        );
        // What the knight's basic attack does to a mob: its flat 150 and 4.55 × physical damage.
        let knight = read_prefab(&melee).damage.unwrap();
        assert_eq!(
            (knight.flat, knight.damage_type, knight.factor),
            (150, 0, 4.55)
        );
        assert_eq!(knight.stat, -1, "field 26 left out");
        assert!((knight.critical - 1.0).abs() < f32::EPSILON);
        assert_eq!(knight.health_share, 0.0);
        // A prefab without `DamageParameters` hurts nothing; one that does not read is not known
        // to.
        assert_eq!(read_prefab(&prefab(vec![])), PrefabAttack::default());
        assert_eq!(read_prefab(b"not a prefab"), PrefabAttack::default());
    }

    #[test]
    fn a_dash_or_an_explosion_hurts_through_its_own_damage_parameters() {
        // The knight's charge: no melee, its dash's field 1 (made-up values).
        let charge = prefab(vec![(
            DASH_COMPONENT,
            body(vec![
                field(1, parameters(400, 0, 0, 6.5)),
                field(12, parameters(200, 0, 0, 5.0)),
            ]),
        )]);
        let read = read_prefab(&charge);
        assert_eq!(read.attack, None, "the dash's blocks are not the melee's");
        let hit = read.damage.unwrap();
        assert_eq!((hit.flat, hit.damage_type, hit.factor), (150, 0, 6.5));
        // An explosion's field 1.
        let blast = prefab(vec![(
            EXPLOSION_COMPONENT,
            body(vec![field(1, parameters(100, 0, 1, 2.0))]),
        )]);
        let read = read_prefab(&blast);
        assert_eq!(read.damage.unwrap().damage_type, 1);
        // A melee that deals nothing gives way to a dash that does.
        let nothing = Value::Object(Object {
            fields: vec![field(2, Value::Varint(zigzag(100)))],
        });
        let both = prefab(vec![
            (MELEE_COMPONENT, body(vec![field(0, nothing.clone())])),
            (
                DASH_COMPONENT,
                body(vec![field(1, parameters(400, 0, 0, 6.5))]),
            ),
        ]);
        let read = read_prefab(&both);
        assert_eq!(read.damage.unwrap().factor, 6.5);
        assert_eq!(
            read.attack.unwrap().power,
            100,
            "the melee still breaks blocks"
        );
        // A heal whose parameters deal nothing deals nothing itself.
        let heal = prefab(vec![(0x8A, body(vec![field(0, nothing)]))]);
        assert!(!read_prefab(&heal).damage.is_some_and(|d| d.deals_damage()));
    }

    #[test]
    fn an_ability_hurts_through_what_it_names_and_a_heal_through_nothing() {
        // The ice mage's freezeblast names its spawner in its 0x10E; the spawner names the blast.
        let spawner = prefab(vec![(
            0x10E,
            body(vec![field(1, Value::Bytes(b"abilities/icemage/Blast"))]),
        )]);
        assert_eq!(read_prefab(&spawner).refs, ["abilities/icemage/blast"]);
        let blast = DamageInfo {
            flat: 70,
            factor: 3.0,
            damage_type: 1,
            ..DamageInfo::DEFAULT
        };
        let own = BTreeMap::from([("abilities/icemage/blast".to_owned(), blast)]);
        let refs = BTreeMap::from([
            (
                "abilities/icemage/freezeblast".to_owned(),
                vec!["abilities/icemage/spawner".to_owned()],
            ),
            (
                "abilities/icemage/spawner".to_owned(),
                vec!["abilities/icemage/blast".to_owned()],
            ),
            // A heal names its effect, which deals nothing; a loop ends.
            (
                "abilities/knight/heal".to_owned(),
                vec!["abilities/knight/heal_effect".to_owned()],
            ),
            (
                "abilities/knight/heal_effect".to_owned(),
                vec!["abilities/knight/heal".to_owned()],
            ),
        ]);
        // A variant is picked, even one on a bar.
        let normal = BTreeMap::from([("abilities/ninja/basic_attack_normal".to_owned(), blast)]);
        let picks = BTreeMap::from([(
            "abilities/ninja/basic_attack".to_owned(),
            vec!["abilities/ninja/basic_attack_normal".to_owned()],
        )]);
        let bar_variant =
            std::collections::BTreeSet::from(["abilities/ninja/basic_attack_normal".to_owned()]);
        assert_eq!(
            reach(
                "abilities/ninja/basic_attack",
                &normal,
                &BTreeMap::new(),
                &picks,
                &bar_variant
            ),
            Some(blast)
        );
        let bar = std::collections::BTreeSet::new();
        assert_eq!(
            reach(
                "abilities/icemage/freezeblast",
                &own,
                &refs,
                &BTreeMap::new(),
                &bar
            ),
            Some(blast)
        );
        assert_eq!(
            reach("abilities/knight/heal", &own, &refs, &BTreeMap::new(), &bar),
            None
        );
        // A buff naming another bar ability does not take its hit.
        let bar = std::collections::BTreeSet::from(["abilities/icemage/spawner".to_owned()]);
        assert_eq!(
            reach(
                "abilities/icemage/freezeblast",
                &own,
                &refs,
                &BTreeMap::new(),
                &bar
            ),
            None
        );
        let bar = std::collections::BTreeSet::new();
        // Its own damage comes first.
        let own_hit = DamageInfo {
            flat: 5,
            ..DamageInfo::DEFAULT
        };
        let mut both = own.clone();
        both.insert("abilities/icemage/freezeblast".to_owned(), own_hit);
        assert_eq!(
            reach(
                "abilities/icemage/freezeblast",
                &both,
                &refs,
                &BTreeMap::new(),
                &bar
            ),
            Some(own_hit)
        );
    }

    #[test]
    fn a_shooter_takes_its_projectiles_attack() {
        let shooter = prefab(vec![(
            SHOOTER_COMPONENT,
            body(vec![crate::tables::effects::tests::strings_of(
                8,
                &["abilities/icemage/IceShards_Bullet"],
            )]),
        )]);
        let read = read_prefab(&shooter);
        assert_eq!(read.attack, None);
        assert_eq!(read.named, ["abilities/icemage/iceshards_bullet"]);
        let bullet = BlockAttack {
            power: 200,
            damage: 20,
            mining_factor: None,
            damage_type: 1,
        };
        let shoots = BTreeMap::from([("abilities/icemage/iceshards".to_owned(), read.named)]);
        let hit = DamageInfo {
            flat: 350,
            ..DamageInfo::DEFAULT
        };
        let table = BlockAttacks {
            harmless: std::collections::BTreeSet::new(),
            melee: BTreeMap::new(),
            melee_from: BTreeMap::new(),
            by_path: link(
                BTreeMap::from([("abilities/icemage/iceshards_bullet".to_owned(), bullet)]),
                &shoots,
            ),
            damage: link(
                BTreeMap::from([("abilities/icemage/iceshards_bullet".to_owned(), hit)]),
                &shoots,
            ),
        };
        assert_eq!(table.get("Abilities/IceMage/IceShards"), Some(bullet));
        assert_eq!(table.damage("Abilities/IceMage/IceShards"), Some(hit));
        assert_eq!(table.len(), 2);
        assert_eq!(table.get("abilities/icemage/other"), None);
    }

    #[test]
    fn a_whole_damage_parameters_object_reads_the_fields_the_ability_engine_needs() {
        let object = Object {
            fields: vec![
                field(2, Value::Varint(zigzag(120))),
                field(9, Value::Fixed32(0.75f32.to_bits())),
                field(10, Value::Fixed32(1.5f32.to_bits())),
                field(14, Value::Fixed32(0.2f32.to_bits())),
                field(16, Value::Bytes(b"abilities/zq/Chill")),
                field(20, Value::Bytes(b"abilities/zq/Echo")),
                field(21, Value::Varint(zigzag(0))),
                field(23, Value::Fixed32(0.3f32.to_bits())),
                field(24, Value::Varint(zigzag(1))),
                field(27, Value::Varint(zigzag(3))),
                field(31, Value::Fixed64(u64::from_le_bytes(7i64.to_le_bytes()))),
                field(33, Value::Fixed32(0.4f32.to_bits())),
            ],
        };
        let read = DamageParameters::read(&object);
        assert_eq!(read.on_hit, "abilities/zq/chill");
        assert_eq!(read.second_effect, "abilities/zq/echo");
        let hit = read.hit;
        assert_eq!(
            (hit.power, hit.knockback_from, hit.block_damage),
            (Some(120), 3, 7)
        );
        assert_eq!(
            (
                hit.knockback,
                hit.knockback_factor,
                hit.knockback_min,
                hit.knockup,
                hit.stability_ignored
            ),
            (0.75, 1.5, 0.2, 0.3, 0.4)
        );
        assert!(!hit.names_attacker && hit.passes_shields);
        // The fields read before keep their meaning; a hit of none of them deals nothing.
        assert_eq!((hit.flat, hit.damage_type, hit.factor), (0, -1, 0.0));
        assert!(!hit.deals_damage());
        // Left out, every field takes the default.
        let empty = DamageParameters::read(&Object::default());
        assert_eq!(empty.hit, DamageInfo::DEFAULT);
        assert!(empty.on_hit.is_empty() && empty.second_effect.is_empty());
        assert_eq!(
            (
                DamageInfo::DEFAULT.knockback,
                DamageInfo::DEFAULT.names_attacker,
                DamageInfo::DEFAULT.knockback_from
            ),
            (1.0, true, 1)
        );
    }
}
