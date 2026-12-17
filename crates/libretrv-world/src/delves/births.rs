//! Delve mob births, the health curve and the Dark placeholder (D2).
//!
//! A birth's numbers are its zone level's row times its prefab's delve tags and its creature
//! mods' factors (mobs.md §2): the level of the depth by [`level`], the row data/mob_tiers.yaml's
//! up to 15 and ×1.5 a level past it ([`row`]); a boss's from its own anchors ([`boss_numbers`]).
//! Its Dark ([`dark`]) is computed always and kept on its view ([`DelveBirth`]); it is sent and set
//! (stat 40) only with plan.yaml's `dark.apply` (§3 Q8). Its tags follow the official order
//! ([`tags`]), and its wire stats are the delta over its prefab's own (0x0E f0, [`MobView::told`]).
//! D3a, D3b and D5b bear their mobs through [`spawn`].
//!
//! [`MobView::told`]: crate::mobs::MobView::told

use std::collections::BTreeMap;
use std::time::Instant;

use libretrv_content::tables::Prefab;

use super::DelveData;
use super::plan::{BossAnchor, PlanData, TierPlan};
use super::types::SpawnForm;
use crate::combat::{CombatStats, INCOMING_DAMAGE};
use crate::content::WorldContent;
use crate::data::{Data, MobTiers};
use crate::effects::PLAYER_TEAM;
use crate::events::{EntityId, Outgoing};
use crate::instance::Instance;
use crate::mobs::{MobKind, MobRole, MobSeed, TierStats, base_stats};
use crate::stats::{MAX_HEALTH, STAT_COUNT};

/// Stability (stat 6).
const STABILITY: usize = crate::combat::STABILITY;
/// MovementSpeed (stat 8).
const SPEED: usize = 8;
/// Stat 12, the outgoing factor.
const OUTGOING: usize = crate::combat::OUTGOING_DAMAGE;
/// Dark (stat 40).
const DARK: usize = crate::combat::DARK;

/// What a delve birth adds to its mob's view (plan D2): its spawn's form, its tier, its Dark and
/// its context, and its spawn-frame effects. Its 0x0E f0 is the view's `told`, the stats that
/// differ from its prefab's own (a sparse vector of 47, no reset; gap-2-10 §4.1).
#[derive(Debug, Clone, PartialEq)]
pub struct DelveBirth {
    /// The form its spawn goes out in.
    pub form: SpawnForm,
    /// Its tier's index.
    pub tier: u32,
    /// Its Dark, stat 40, whether set or not ([`plan::Dark::apply`](super::plan::Dark)).
    pub dark: f32,
    /// 0x0E f5's context (OBSERVED 51).
    pub context: i64,
    /// The effects its spawn frame adds (plan.yaml `spawn_effects`), removed the next frame.
    pub effects: Vec<String>,
}

/// What a delve mob is born as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A path room's creature.
    Path,
    /// A path's mini boss (its `miniBoss` mod).
    MiniBoss,
    /// The lair's boss.
    Boss,
    /// A non-path NPC (the discovery NPC, the cannot-advance NPC): the adventure row.
    Npc,
    /// A creature mod's summon, a chicken, a turret or a mushroom (D5b, [`super::mods`]): a path
    /// creature's numbers, a clone's tags but `clone` (OBSERVED gap-2-10 §4).
    Summon,
}

/// One delve birth: what, where in the run, and with which mods.
#[derive(Debug, Clone, PartialEq)]
pub struct Birth {
    /// Its prefab.
    pub prefab: String,
    /// What it is born as.
    pub role: Role,
    /// A `spawnClone` clone of a birth of `role` (its numbers, its own tags).
    pub clone: bool,
    /// Its tier's depth.
    pub depth: u32,
    /// Its tier's index.
    pub tier: u32,
    /// Whether its tier is the vault's (`tier2`).
    pub vault: bool,
    /// Its creature mods' ids.
    pub mods: Vec<String>,
    /// Its biome's decor key (`delveDecorLoot_<decor>`).
    pub decor: String,
    /// Its room's id, depth·256 + k.
    pub room: Option<i64>,
    /// Its path mod's mob tag (`flaskRefiller`).
    pub path_tag: Option<String>,
    /// Its lair mod's tag (`dlv_lair_*`), a boss's.
    pub lair_tag: Option<String>,
}

impl Birth {
    /// A creature of path room `k` of `plan`.
    #[must_use]
    pub fn path(data: &PlanData, plan: &TierPlan, k: usize) -> Option<Self> {
        let kind = plan.type_of(k)?;
        let room = i64::from(plan.depth) * data.rooms.per_depth + k as i64;
        let path_mod = plan.path_mod.as_deref();
        let path_mod = path_mod.and_then(|id| data.path_mods.rows.iter().find(|row| row.id == id));
        Some(Self {
            prefab: kind.prefab(),
            role: if kind.mini_boss {
                Role::MiniBoss
            } else {
                Role::Path
            },
            mods: kind.mods.clone(),
            room: Some(room),
            path_tag: path_mod.and_then(|row| row.mob_tag.clone()),
            ..Self::of(data, plan)
        })
    }

    /// `plan`'s boss.
    #[must_use]
    pub fn boss(data: &PlanData, plan: &TierPlan) -> Self {
        let room = i64::from(plan.depth) * data.rooms.per_depth + data.rooms.path as i64;
        let lair = plan.lair_mod.as_deref();
        let lair = lair.and_then(|id| data.lair_mods.rows.iter().find(|row| row.id == id));
        Self {
            prefab: format!("npc/delve/boss/{}", plan.boss_prefab),
            role: Role::Boss,
            mods: plan.boss_mods.clone(),
            room: Some(room),
            lair_tag: lair.and_then(|row| row.tag.clone()),
            ..Self::of(data, plan)
        }
    }

    /// A non-path NPC of `prefab` in `plan`'s tier.
    #[must_use]
    pub fn npc(data: &PlanData, plan: &TierPlan, prefab: &str) -> Self {
        Self {
            prefab: prefab.to_owned(),
            ..Self::of(data, plan)
        }
    }

    /// This birth's `spawnClone` clone.
    #[must_use]
    pub fn clone_of(&self) -> Self {
        Self {
            clone: true,
            ..self.clone()
        }
    }

    fn of(data: &PlanData, plan: &TierPlan) -> Self {
        Self {
            prefab: String::new(),
            role: Role::Npc,
            clone: false,
            depth: plan.depth,
            tier: plan.n,
            vault: plan.vault,
            mods: Vec::new(),
            decor: plan
                .biome_row(data)
                .map(|row| row.decor.clone())
                .unwrap_or_default(),
            room: None,
            path_tag: None,
            lair_tag: None,
        }
    }
}

/// A delve's zone level at `depth` with the built-in data ([`level_of`]).
#[must_use]
pub fn level(depth: u32) -> u32 {
    level_of(&DelveData::builtin().plan, depth)
}

/// The zone level at `depth`: floor(a·√depth − b) within 0 and `max` (plan.yaml `levels`;
/// INFERRED, 10 of 10 observed depths).
#[must_use]
pub fn level_of(data: &PlanData, depth: u32) -> u32 {
    let levels = &data.levels;
    let level = (levels.a * f64::from(depth).sqrt() - levels.b).floor();
    (level.max(0.0) as u32).min(levels.max)
}

/// The zone label 0x3AC f6 tells at `level`: the adventure table's below `delve_from`, else
/// `$DelveZAD_<level>`.
#[must_use]
pub fn zone_key(data: &PlanData, level: u32) -> String {
    if level >= data.zone_keys.delve_from {
        return format!("{}{level}", data.zone_keys.prefix);
    }
    let zone = crate::worlds::ZoneLevel::clamped(i64::from(level));
    zone.name_key().to_owned()
}

/// A path creature's row at `level`: health, outgoing and stability, mob_tiers.yaml's up to its
/// last row and `curve.step` times a level past `curve.from` for health and outgoing (ours).
#[must_use]
pub fn row(data: &PlanData, tiers: &MobTiers, level: u32) -> (f64, f64, f32) {
    let top = level.min(data.curve.from);
    let zone = crate::worlds::ZoneLevel::clamped(i64::from(top));
    let row = tiers.level(zone);
    let grow = data
        .curve
        .step
        .powi(i32::try_from(level - top).unwrap_or(0));
    (
        row.health * grow,
        f64::from(row.outgoing) * grow,
        row.stability,
    )
}

/// The Dark of a birth at `level` with `mods`, and its tag: none and `delvePreDark` below the
/// Dark level; `delveDark<L>`, `Less` with an antumbral mod, `Great` with a tenebrous one
/// (plan.yaml `dark`; OBSERVED 12 and 13, ours past them).
#[must_use]
pub fn dark(data: &PlanData, level: u32, mods: &[String]) -> (f32, String) {
    let rules = &data.dark;
    if level < rules.from_level {
        return (0.0, rules.pre_tag.clone());
    }
    let step = |table: &BTreeMap<u32, f32>, step: f32| {
        let (&last, &value) = table.range(..=level).next_back()?;
        Some(value + step * (level - last) as f32)
    };
    let base = step(&rules.by_level, rules.step_above).unwrap_or(0.0);
    let grade = (mods.iter())
        .filter_map(|id| data.creature_mod(id))
        .find_map(|row| row.dark.as_deref());
    let tag = format!("{}{level}", rules.tag);
    match grade {
        Some("less") => {
            let value = rules.less.get(&level).copied();
            let value = value.unwrap_or(base - rules.step_less_great);
            (value, format!("{tag}Less"))
        }
        Some("great") => {
            let value = rules.great.get(&level).copied();
            let value = value.unwrap_or(base + rules.step_less_great);
            (value, format!("{tag}Great"))
        }
        _ => (base, tag),
    }
}

/// A birth's numbers: its level, health, the stats its sheet sets, its Dark and its scale.
#[derive(Debug, Clone, PartialEq)]
pub struct Numbers {
    /// Its zone level.
    pub level: u32,
    /// Its MaxHealth.
    pub health: f64,
    /// The stats it sets over its prefab's own, by index (its MaxHealth's among them).
    pub sheet: BTreeMap<usize, f32>,
    /// Its Dark ([`dark`]), in `sheet` only when applied.
    pub dark: f32,
    /// Its Dark tag.
    pub dark_tag: String,
    /// How much larger than its prefab it is drawn.
    pub scale: f32,
}

/// A boss's value at `level` from `anchors`: geometric between two, a row ratio beyond them
/// (ours).
fn anchored(
    anchors: &[BossAnchor],
    level: u32,
    value: impl Fn(&BossAnchor) -> f64,
    row: impl Fn(u32) -> f64,
) -> f64 {
    let below = anchors.iter().rev().find(|a| a.level <= level);
    let above = anchors.iter().find(|a| a.level >= level);
    match (below, above) {
        (Some(below), Some(above)) if below.level == above.level => value(below),
        (Some(below), Some(above)) => {
            let t = f64::from(level - below.level) / f64::from(above.level - below.level);
            value(below) * (value(above) / value(below)).powf(t)
        }
        (Some(near), None) | (None, Some(near)) => value(near) * row(level) / row(near.level),
        (None, None) => 0.0,
    }
}

/// A boss's health, outgoing, stability and speed at `level` (plan.yaml `boss`).
#[must_use]
pub fn boss_numbers(data: &PlanData, tiers: &MobTiers, level: u32) -> (f64, f64, f32, f32) {
    let boss = &data.boss;
    let anchors = &boss.anchors;
    let health = anchored(anchors, level, |a| a.health, |l| row(data, tiers, l).0);
    let outgoing = if level >= boss.row_from {
        f64::from(boss.row_factor) * row(data, tiers, level).1
    } else {
        anchored(anchors, level, |a| a.outgoing, |l| row(data, tiers, l).1)
    };
    let stability = anchored(anchors, level, |a| a.stability, |_| 1.0) as f32;
    let speed = (anchors.iter().rev().find(|a| a.level <= level))
        .or(anchors.first())
        .map_or(0.0, |a| a.speed);
    (health, outgoing, stability, speed)
}

/// `birth`'s numbers with `prefab`, its prefab's delve tags and own stats (plan D2 "Births").
#[must_use]
pub fn numbers(data: &PlanData, mobs: &Data, prefab: Option<&Prefab>, birth: &Birth) -> Numbers {
    let tiers = mobs.mob_tiers();
    let level = level_of(data, birth.depth);
    let tags = prefab.map_or(&[][..], |prefab| &prefab.tags[..]);
    let has = |tag: &str| tags.iter().any(|held| held.eq_ignore_ascii_case(tag));
    let own = |stat: usize| {
        (prefab.and_then(|prefab| prefab.stats.as_deref()))
            .and_then(|stats| stats.get(stat).copied())
            .unwrap_or(0.0)
    };
    let (mut dark_value, dark_tag) = dark(data, level, &birth.mods);
    let mut sheet = data.fixed_stats.stats.clone();
    let mut scale = 1.0;
    let (mut health, mut outgoing) = match birth.role {
        // The adventure row, its Dark mob_tiers' (OBSERVED 7,620 at 13).
        Role::Npc => {
            let zone = u8::try_from(level).unwrap_or(u8::MAX);
            let tier = TierStats::of(mobs, zone, MobRole::Normal, prefab);
            sheet = (tier.told())
                .map(|stat| (stat, tier.stats.stat(stat)))
                .collect();
            sheet.remove(&DARK);
            dark_value = tier.stats.stat(DARK);
            (tier.max_health, 0.0)
        }
        Role::Boss => {
            let (health, outgoing, stability, speed) = boss_numbers(data, tiers, level);
            let factors = data
                .boss
                .tag_factors
                .iter()
                .filter(|factor| has(&factor.tag));
            let health = health * factors.map(|factor| factor.health).product::<f64>();
            for &stat in &data.boss.untold {
                sheet.remove(&stat);
            }
            // Its lair mod's Vulnerable (D5b, mods.yaml).
            let lair = (birth.lair_tag.as_deref()).and_then(|tag| {
                data.lair_mods
                    .rows
                    .iter()
                    .find(|row| row.tag.as_deref() == Some(tag))
            });
            let incoming = lair.and_then(|row| super::mods::incoming(&row.id));
            sheet.insert(STABILITY, stability);
            sheet.insert(SPEED, speed);
            if let Some(incoming) = incoming {
                sheet.insert(INCOMING_DAMAGE, incoming);
            } else if own(INCOMING_DAMAGE) <= 0.0 {
                sheet.insert(INCOMING_DAMAGE, 1.0);
            }
            (health, outgoing)
        }
        Role::Path | Role::MiniBoss | Role::Summon => {
            let (mut health, mut outgoing, stability) = row(data, tiers, level);
            for row in data.prefab_tags.iter().filter(|row| has(&row.tag)) {
                health *= row.health;
                outgoing *= row.outgoing;
                sheet.extend(row.set.iter().map(|(&stat, &value)| (stat, value)));
            }
            sheet.insert(STABILITY, stability);
            (health, outgoing)
        }
    };
    let boss = birth.role == Role::Boss;
    for row in birth.mods.iter().filter_map(|id| data.creature_mod(id)) {
        health *= row.health;
        let factor = if boss {
            row.boss_outgoing.unwrap_or(row.outgoing)
        } else {
            row.outgoing
        };
        outgoing *= factor;
        if let Some(speed) = sheet.get_mut(&SPEED) {
            *speed *= row.speed;
        }
        for (&stat, &add) in &row.add {
            let held = sheet.get(&stat).copied().unwrap_or_else(|| own(stat));
            sheet.insert(stat, held + add);
        }
        scale *= row.scale;
    }
    sheet.insert(MAX_HEALTH, health as f32);
    if birth.role != Role::Npc {
        sheet.insert(OUTGOING, outgoing as f32);
    }
    if data.dark.apply && dark_value > 0.0 {
        sheet.insert(DARK, dark_value);
    }
    Numbers {
        level,
        health,
        sheet,
        dark: dark_value,
        dark_tag,
        scale,
    }
}

/// `birth`'s 0xD4 f1 tags, in the official order (plan D2 "Tags"; OBSERVED conn 6 fr 5710).
#[must_use]
pub fn tags(data: &PlanData, birth: &Birth, numbers: &Numbers) -> Vec<String> {
    let names = &data.tags;
    let grade = if birth.vault {
        data.vault.tier_tag
    } else {
        data.vault.plain_tag
    };
    let tier = format!("{}{grade}", names.tier);
    if birth.clone || birth.role == Role::Summon {
        let clone = birth.clone.then_some(&names.clone);
        let tags = [&numbers.dark_tag, &names.affixes, &names.no_kill_credit];
        let tags = tags.into_iter().chain(clone).cloned();
        return tags
            .chain([names.objective.clone(), tier, names.no_loot.clone()])
            .collect();
    }
    if birth.role == Role::Npc {
        return vec![names.objective.clone(), tier];
    }
    let level = numbers.level;
    let mut tags = birth.mods.clone();
    match birth.role {
        Role::Boss => tags.push(format!("{}{level}", names.lair_boss)),
        _ => tags.extend(
            (birth.mods.iter())
                .filter_map(|id| data.creature_mod(id)?.tag.as_deref())
                .map(|tag| format!("{tag}{level}")),
        ),
    }
    tags.extend([numbers.dark_tag.clone(), names.affixes.clone()]);
    tags.extend(birth.path_tag.iter().chain(&birth.lair_tag).cloned());
    tags.push(format!("{}{}", names.decor, birth.decor));
    tags.extend(birth.room.map(|room| format!("{}{room}", names.room)));
    if birth.role == Role::Boss {
        tags.extend([names.quest.clone(), names.boss.clone()]);
    }
    tags.extend([names.objective.clone(), tier]);
    tags
}

/// The roster row an off-roster delve prefab stands as: its brain's first ability (plan.yaml
/// `kind.ability` for none) and its attack state by its brain (`shooterBasic`, `throwerBasic`,
/// else melee). trvd's birth of a delve mob reads the same (D3a).
#[must_use]
pub fn mob_of(prefab: &Prefab) -> crate::data::Mob {
    let defaults = &DelveData::builtin().plan.kind;
    let brain = prefab.behaviour.as_ref();
    let state = if brain.is_some_and(|brain| brain.is("shooterBasic")) {
        &defaults.shoot_state
    } else if brain.is_some_and(|brain| brain.is("throwerBasic")) {
        &defaults.throw_state
    } else {
        &defaults.melee_state
    };
    let abilities = prefab.brain_abilities();
    crate::data::Mob {
        name: prefab.path.clone(),
        prefab: prefab.path.clone(),
        own_health: false,
        ability: abilities
            .first()
            .map_or_else(|| defaults.ability.clone(), |a| (*a).to_owned()),
        attack_state: state.clone(),
        shot: None,
        name_key: None,
        large_name_key: None,
        xp: true,
    }
}

/// The kind of a delve `prefab` outside mobs.yaml's roster ([`MobKind::of`]): its brain's first
/// ability, its attack state by its brain (plan.yaml `kind`).
#[must_use]
pub fn kind(content: &WorldContent, prefab: &Prefab) -> MobKind {
    let mob = mob_of(prefab);
    let tables = (
        &content.attacks,
        &content.swings,
        &content.keys,
        &content.shots,
    );
    MobKind::of(&mob, prefab, &content.prefabs, tables, &content.data)
}

/// The seed of `birth` spawned in `form`, of `kind` where its prefab is known: its numbers on its
/// sheet over its prefab's own stats, those that differ told (its 0x0E f0), its tags, its level
/// (past 15 too), its side, and its [`DelveBirth`]. A prefab on the players' side, an NPC's,
/// keeps it (FACT: the 15 `npc/delve` creatures of team 1 are its NPCs, every one `immobile` and
/// `noaggro`; OBSERVED: Pell's and the cannot-advance NPC's births carry no 0x0C); any other is on
/// the mobs' (MobSeed::team).
#[must_use]
pub fn seed(
    content: &WorldContent,
    kind: Option<&MobKind>,
    birth: &Birth,
    form: SpawnForm,
) -> MobSeed {
    let data = &DelveData::builtin().plan;
    let prefab = kind
        .map(|kind| &*kind.prefab)
        .or_else(|| content.prefabs.get(&birth.prefab));
    let numbers = numbers(data, &content.data, prefab, birth);
    let mut seed = MobSeed::new(birth.prefab.clone(), &content.data, numbers.health);
    if let Some(kind) = kind {
        seed = seed.with_kind(kind);
    }
    let own = prefab.and_then(|prefab| prefab.stats.as_deref());
    let held = |stat: usize| own.and_then(|own| own.get(stat).copied()).unwrap_or(0.0);
    let base = base_stats();
    let mut values: [f32; STAT_COUNT] = std::array::from_fn(|stat| {
        if own.is_some() {
            held(stat)
        } else {
            base.stat(stat)
        }
    });
    seed.told.clear();
    for (&stat, &value) in numbers.sheet.iter().filter(|(stat, _)| **stat < STAT_COUNT) {
        values[stat] = value;
        if value != held(stat) {
            seed.told.insert(stat);
        }
    }
    seed.stats = CombatStats::from_values(values);
    seed.max_health = numbers.health;
    seed.tags = tags(data, birth, &numbers);
    seed.level = (numbers.level > 0).then(|| i32::try_from(numbers.level).unwrap_or(i32::MAX));
    seed.boss = birth.role == Role::Boss;
    if prefab.and_then(|prefab| prefab.team) == Some(PLAYER_TEAM) {
        seed.team = PLAYER_TEAM;
    }
    // It stands where it is born (plan.yaml `birth_rise`).
    seed.ai.birth_rise = data.birth_rise;
    if let Some(&speed) = numbers.sheet.get(&SPEED)
        && speed > 0.0
        && seed.ai.speed > 0.0
    {
        seed.ai.walk_speed *= speed / seed.ai.speed;
        seed.ai.speed = speed;
    }
    if numbers.scale != 1.0 {
        seed = seed.drawn(numbers.scale);
    }
    let effects = (data.spawn_effects.iter())
        .filter(|row| {
            row.prefabs
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&birth.prefab))
        })
        .map(|row| row.effect.clone())
        .collect();
    seed.delve = Some(Box::new(DelveBirth {
        form,
        tier: birth.tier,
        dark: numbers.dark,
        context: data.fixed_stats.context,
        effects,
    }));
    seed
}

/// `birth` born in `instance`, a delve's world, at `at` facing `yaw` (radians) at `now`, its
/// spawn in `form`: its entity and what its birth tells. The one way D3a, D3b and D5b bear a
/// delve mob; its kind is made once per prefab and kept on the run.
pub fn spawn(
    instance: &mut Instance,
    birth: &Birth,
    at: [f32; 3],
    yaw: f32,
    form: SpawnForm,
    now: Instant,
) -> (EntityId, Vec<Outgoing>) {
    spawn_as(
        instance,
        birth,
        (at, yaw, form),
        &super::mods::Summoned::default(),
        now,
    )
}

/// [`spawn`] of a summon (D5b): owned by `summoned`'s owner, thrown at its velocity, its
/// effects cast by the owner on it in its birth's frame; then its mods' effects (D5b,
/// [`super::mods::born`]).
pub(crate) fn spawn_as(
    instance: &mut Instance,
    birth: &Birth,
    (at, yaw, form): ([f32; 3], f32, SpawnForm),
    summoned: &super::mods::Summoned,
    now: Instant,
) -> (EntityId, Vec<Outgoing>) {
    let content = std::sync::Arc::clone(instance.content());
    let kind = instance.delve.as_mut().and_then(|delve| {
        let made = delve.kinds.entry(birth.prefab.clone()).or_insert_with(|| {
            let prefab = content.prefabs.get(&birth.prefab);
            prefab.map(|prefab| std::sync::Arc::new(kind(&content, prefab)))
        });
        made.clone()
    });
    let mut seed = seed(&content, kind.as_deref(), birth, form);
    seed.owner = summoned.owner;
    let home = at.map(|v| v.floor() as i32);
    let mut view = instance.born(&seed, at, home, yaw, now);
    if let Some(velocity) = summoned.velocity
        && let Some(mind) = instance.sim.ents.brain.get_mut(&view.entity)
    {
        let _ = mind.ai.launch(now, velocity);
        view.velocity = velocity;
    }
    // A summon's own effects (D5b) go on with its birth, cast by its owner; then its mods; then
    // its spawn frame's effects (plan.yaml `spawn_effects`) through the effects engine, cast by
    // itself, as a zone spawn's attached ones (D3a): the mods' ids come first (OBSERVED delves
    // conn 10, each monolith pack mob's mutator the id before its chancetoapply).
    let spawned = (view.delve.as_ref()).map_or_else(Vec::new, |birth| birth.effects.clone());
    let caster = summoned.owner.unwrap_or(view.entity);
    let (sim, blocks) = instance.sim_and_blocks();
    let mut events = sim.birth_told(&blocks, &view, (&summoned.effects, caster), now);
    events.extend(super::mods::born(instance, view.entity, birth, now));
    if !spawned.is_empty() {
        let (sim, blocks) = instance.sim_and_blocks();
        events.extend(sim.mob_born(&blocks, view.entity, (&spawned, view.entity), now));
    }
    (view.entity, events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{Dealt, damage_taken};

    /// A made-up prefab at `path` holding `tags` (FACT: the install's delve tags of the prefab
    /// of that name, mobs.md §2) and, for a boss, the boss prefabs' 0x0E f0 (11, 12, 24, 45 and
    /// 46 at 1; FACT).
    fn prefab(path: &str, tags: &[&str]) -> Prefab {
        let boss = path.starts_with("npc/delve/boss/");
        let stats = boss.then(|| {
            let mut stats = vec![0.0; STAT_COUNT];
            for stat in [11, 12, 24, 45, 46] {
                stats[stat] = 1.0;
            }
            stats
        });
        Prefab {
            path: path.to_owned(),
            tags: tags.iter().map(|&tag| tag.to_owned()).collect(),
            stats,
            ..Prefab::default()
        }
    }

    fn birth(prefab: &str, role: Role, depth: u32, mods: &[&str]) -> Birth {
        Birth {
            prefab: prefab.to_owned(),
            role,
            clone: false,
            depth,
            tier: 0,
            vault: false,
            mods: mods.iter().map(|&id| id.to_owned()).collect(),
            decor: "graveyard".to_owned(),
            room: Some(i64::from(depth) * 256),
            path_tag: None,
            lair_tag: None,
        }
    }

    /// The observed births (mobs.md §2, §4, §7; capture 20261208T181912Z) come out of the level fit,
    /// the curve, the prefab tags and the mod factors; a level past 15 grows ×1.5 a level; the tags
    /// go in the official order; and with `dark.apply` off no Dark reaches the sheet or the hit.
    #[test]
    fn delve_births_match_the_capture_and_keep_their_dark_aside() {
        let data = &DelveData::builtin().plan;
        let mobs = Data::builtin();
        let melee = prefab("npc/delve/path/biped_candy_lollipop_red", &["delveMelee"]);
        let weak = prefab("npc/delve/path/bat_brown", &["delveWeak"]);
        let shooter = prefab("npc/delve/path/biped_pirate_cannoneer", &["delveShooter"]);
        let weak_shooter = prefab(
            "npc/delve/path/robot_cannon_flying",
            &["delveWeak", "delveShooter"],
        );
        let tank = prefab("npc/delve/path/trog_ape", &["delveTank"]);
        let king = prefab("npc/delve/boss/generic/wight_king_boss", &["delveBoss"]);
        let queen = prefab("npc/delve/boss/fae_wildfae_queen", &["delveBoss", "ranged"]);
        let born = |prefab: &Prefab, role, depth, mods: &[&str]| {
            numbers(
                data,
                mobs,
                Some(prefab),
                &birth(&prefab.path, role, depth, mods),
            )
        };
        let stat = |numbers: &Numbers, stat: usize| numbers.sheet.get(&stat).copied();

        // The level: floor(2·√depth − 8.56), b pinned to (8.54066, 8.59166] by the observed depths.
        let seen = [
            (23, 1),
            (24, 1),
            (25, 1),
            (26, 1),
            (63, 7),
            (64, 7),
            (65, 7),
            (66, 7),
        ];
        let seen = seen.into_iter().chain([(114, 12), (115, 12), (116, 12)]);
        let seen: Vec<(u32, u32)> = seen.chain([(117, 13), (126, 13), (127, 13)]).collect();
        let fits = |b: f64| {
            let mut data = data.clone();
            data.levels.b = b;
            seen.iter()
                .all(|&(depth, level)| level_of(&data, depth) == level)
        };
        assert!(fits(8.56) && fits(8.5407) && fits(8.5916));
        assert!(!fits(8.5406) && !fits(8.5917));
        assert_eq!((level(1), level(164), level(10_000)), (0, 17, 20));
        assert_eq!(zone_key(data, 1), "$ZoneLevel_Adept");
        assert_eq!(zone_key(data, 7), "$ZoneLevel_Uber_4");
        assert_eq!(zone_key(data, 12), "$ZoneLevel_Uber_9");
        assert_eq!(zone_key(data, 13), "$DelveZAD_13");

        // Path rows at 23, 63, 114 and 126 (OBSERVED MaxHealth 3,794 / 93,000 / 13e6 / 19.5e6).
        for (depth, health, outgoing, stability) in [
            (23, 3_794.0, 1.5, 26.0),
            (63, 93_000.0, 130.0, 123.0),
            (114, 13e6, 6_000.0, 212.0),
            (126, 19.5e6, 9_000.0, 212.0),
        ] {
            let plain = born(&melee, Role::Path, depth, &["placebo"]);
            assert_eq!(plain.health, health);
            assert_eq!(stat(&plain, OUTGOING), Some(outgoing));
            assert_eq!(stat(&plain, STABILITY), Some(stability));
            for (index, value) in [(0, 12.0), (1, 12.0), (8, 68.0), (11, 1.0), (18, 100.0)] {
                assert_eq!(stat(&plain, index), Some(value));
            }
            for index in [24, 27, 45, 46] {
                assert_eq!(stat(&plain, index), Some(1.0));
            }
        }
        // Prefab tags: weak ×0.5, shooter 36 and outgoing ×0.5, the two stacked, tank 0.65.
        assert_eq!(born(&weak, Role::Path, 23, &[]).health, 1_897.0);
        assert_eq!(born(&weak, Role::Path, 65, &[]).health, 46_500.0);
        let cannoneer = born(&shooter, Role::Path, 63, &[]);
        assert_eq!(cannoneer.health, 93_000.0);
        assert_eq!(stat(&cannoneer, 0), Some(36.0));
        assert_eq!(stat(&cannoneer, OUTGOING), Some(65.0));
        let cannon = born(&weak_shooter, Role::Path, 114, &["delveAntumbral"]);
        assert_eq!((cannon.health, stat(&cannon, 1)), (6.5e6, Some(36.0)));
        assert_eq!(stat(&born(&tank, Role::Path, 114, &[]), 11), Some(0.65));
        // Mod factors: fragile, weak, agile; fragile on a tank 1.65.
        let fragile = born(&melee, Role::Path, 24, &["fragile"]);
        assert_eq!((fragile.health, stat(&fragile, 11)), (2_845.5, Some(2.0)));
        let weakened = born(&melee, Role::Path, 63, &["weak"]);
        assert_eq!(
            (weakened.health, stat(&weakened, OUTGOING)),
            (69_750.0, Some(65.0))
        );
        let agile = born(&melee, Role::Path, 64, &["agile"]);
        assert_eq!(
            (stat(&agile, SPEED), stat(&agile, OUTGOING)),
            (Some(102.0), Some(162.5))
        );
        let fragile = born(&tank, Role::Path, 126, &["fragile", "delveAntumbral"]);
        assert_eq!((fragile.health, stat(&fragile, 11)), (14.625e6, Some(1.65)));
        // The mini boss: f32 1,553,400,064 of 13e6, outgoing 8,500, drawn 1.2 times larger.
        let mini = born(
            &melee,
            Role::MiniBoss,
            115,
            &["miniBoss", "spawnShadowChickens"],
        );
        assert_eq!(
            stat(&mini, MAX_HEALTH).map(f32::to_bits),
            Some(1_553_400_064f32.to_bits())
        );
        assert_eq!((stat(&mini, OUTGOING), mini.scale), (Some(8_500.0), 1.2));
        // Past level 15 ×1.5 a level: level 17 at depth 164.
        let deep = born(&melee, Role::Path, 164, &[]);
        assert_eq!(deep.health, 43_875_000.0 * 2.25);
        assert_eq!(stat(&deep, OUTGOING), Some(45_562.5));

        // Bosses: their anchors (OBSERVED), the fae queen's ranged 11/12, the agile one's 810.
        for (depth, health, outgoing, stability, speed) in [
            (23, 990_990.0f32, 21.01, 10_199.99, 64.0),
            (63, 1e8, 660.0, 21_409.88, 68.0),
            (114, 7.8e9, 13_200.0, 21_409.88, 68.0),
            (126, 1.245e10, 19_800.0, 21_409.88, 68.0),
        ] {
            let boss = born(&king, Role::Boss, depth, &["spitsFire"]);
            assert_eq!(stat(&boss, MAX_HEALTH), Some(health));
            assert_eq!(stat(&boss, OUTGOING), Some(outgoing));
            assert_eq!(
                (stat(&boss, STABILITY), stat(&boss, SPEED)),
                (Some(stability), Some(speed))
            );
            assert_eq!(stat(&boss, 11), None);
        }
        let fae = born(&queen, Role::Boss, 115, &["delveAntumbral"]);
        assert_eq!(stat(&fae, MAX_HEALTH), Some(7.15e9));
        let agile = born(&king, Role::Boss, 64, &["agile"]);
        assert_eq!(
            (stat(&agile, OUTGOING), stat(&agile, SPEED)),
            (Some(810.0), Some(102.0))
        );

        // Dark: none below 12; 6,000 / 8,000, Less 5,000 / 7,333, Great 6,667; +2,000 past 13.
        let darks = [
            (1, &[][..], 0.0, "delvePreDark"),
            (12, &[][..], 6_000.0, "delveDark12"),
            (12, &["delveAntumbral"][..], 5_000.0, "delveDark12Less"),
            (
                12,
                &["spawnClone", "delveTenebrous"][..],
                6_667.0,
                "delveDark12Great",
            ),
            (13, &[][..], 8_000.0, "delveDark13"),
            (13, &["delveAntumbral"][..], 7_333.0, "delveDark13Less"),
            (14, &[][..], 10_000.0, "delveDark14"),
        ];
        for (level, mods, value, tag) in darks {
            let mods: Vec<String> = mods.iter().map(|&id| id.to_owned()).collect();
            assert_eq!(dark(data, level, &mods), (value, tag.to_owned()));
        }

        // Tags in order: a path mob, a vault's, a mini boss, the run 1 boss (conn 6 fr 5710), a clone.
        let tags_of = |birth: &Birth, prefab: &Prefab| {
            tags(data, birth, &numbers(data, mobs, Some(prefab), birth))
        };
        let mut path = birth(&melee.path, Role::Path, 126, &["fragile", "delveAntumbral"]);
        (path.decor, path.room) = ("colorful".to_owned(), Some(126 * 256 + 4));
        path.path_tag = Some("flaskRefiller".to_owned());
        let expected = "fragile delveAntumbral delveDark13Less taggedaffixes flaskRefiller \
                        delveDecorLoot_colorful delveRoom32260 @ tier1";
        assert_eq!(
            tags_of(&path, &melee).join(" "),
            expected.replace('@', "Delve Objective")
        );
        let mut vault = birth(&weak.path, Role::Path, 25, &[]);
        (vault.vault, vault.decor, vault.room) = (true, "volcano".to_owned(), Some(6405));
        let expected = [
            "delvePreDark",
            "taggedaffixes",
            "delveDecorLoot_volcano",
            "delveRoom6405",
        ];
        let expected: Vec<&str> = expected
            .into_iter()
            .chain(["Delve Objective", "tier2"])
            .collect();
        assert_eq!(tags_of(&vault, &weak), expected);
        let mut mini = birth(
            &melee.path,
            Role::MiniBoss,
            115,
            &["miniBoss", "spawnShadowChickens"],
        );
        (mini.decor, mini.path_tag) = ("faeWild".to_owned(), Some("flaskRefiller".to_owned()));
        let expected = "miniBoss spawnShadowChickens delveMiniBoss12 delveDark12 taggedaffixes \
                        flaskRefiller delveDecorLoot_faeWild delveRoom29440 @ tier1";
        assert_eq!(
            tags_of(&mini, &melee).join(" "),
            expected.replace('@', "Delve Objective")
        );
        let mut boss = birth(&king.path, Role::Boss, 23, &["spitsFire"]);
        boss.room = Some(5900);
        let expected = "spitsFire delveLairBoss1 delvePreDark taggedaffixes delveDecorLoot_graveyard \
                        delveRoom5900 quest boss @ tier1";
        assert_eq!(
            tags_of(&boss, &king).join(" "),
            expected.replace('@', "Delve Objective")
        );
        let clone = birth(
            &melee.path,
            Role::Path,
            114,
            &["berserkerHard", "spawnClone"],
        )
        .clone_of();
        let expected = "delveDark12 taggedaffixes nokillcredit clone @ tier1 noloot";
        assert_eq!(
            tags_of(&clone, &melee).join(" "),
            expected.replace('@', "Delve Objective")
        );
        assert_eq!(born(&melee, Role::Path, 114, &[]).health, 13e6);

        // The wire's stats: the delta over the prefab's own (a boss's 24, 45, 46 and 11 left out),
        // no Dark while `apply` is off, so a hit is the plain one; with it on the Dark cuts it.
        let content = WorldContent::new(
            crate::BlockCatalog::from_palette(&crate::test_rig::palette()).unwrap(),
            crate::ClassCatalog::from_classes(&[crate::test_rig::class("knight")]).unwrap(),
        )
        .with_prefabs(libretrv_content::tables::Prefabs::from_prefabs([
            king.clone(),
            melee.clone(),
        ]));
        let boss = seed(
            &content,
            None,
            &birth(&king.path, Role::Boss, 114, &[]),
            SpawnForm::Asset,
        );
        let told: Vec<usize> = boss.told.iter().copied().collect();
        assert_eq!(told, [0, 1, 2, 6, 8, 12, 18, 27]);
        let mob = seed(
            &content,
            None,
            &birth(&melee.path, Role::Path, 114, &[]),
            SpawnForm::Asset,
        );
        assert!(!mob.told.contains(&DARK) && mob.stats.stat(DARK) == 0.0);
        assert_eq!(
            mob.delve.as_ref().map(|delve| (delve.dark, delve.context)),
            Some((6_000.0, 51))
        );
        assert_eq!((mob.level, mob.max_health), (Some(12), 13e6));
        // Both stand where they are born, never lifted out of the blocks they meet.
        assert_eq!((boss.ai.birth_rise, mob.ai.birth_rise), (0.0, 0.0));
        // An NPC keeps its prefab's side, the players', and its brain's stance; a path mob is on
        // the mobs' side.
        let npc = Prefab {
            team: Some(PLAYER_TEAM),
            behaviour: Some(libretrv_content::tables::Behaviour {
                class: "immobile".into(),
                ..libretrv_content::tables::Behaviour::DEFAULT
            }),
            ..prefab("npc/delve/discovery_caverns", &["noaggro"])
        };
        let made = kind(&content, &npc);
        let npc_birth = birth(&npc.path, Role::Npc, 114, &[]);
        let npc = seed(&content, Some(&made), &npc_birth, SpawnForm::Asset);
        let side = (npc.team, npc.stance, npc.walks);
        assert_eq!(side, (PLAYER_TEAM, crate::mobs::Stance::Immobile, false));
        assert_eq!(
            (mob.team, mob.stance),
            (crate::effects::MOB_TEAM, crate::mobs::Stance::Walks)
        );
        let attacker = base_stats();
        let hit =
            |target: &CombatStats| damage_taken(&Dealt::flat(1_000), Some(&attacker), Some(target));
        assert_eq!(hit(&mob.stats), 1_000);
        let mut lit = data.clone();
        lit.dark.apply = true;
        let applied = numbers(
            &lit,
            mobs,
            Some(&melee),
            &birth(&melee.path, Role::Path, 114, &[]),
        );
        assert_eq!(applied.sheet.get(&DARK), Some(&6_000.0));
        let mut values = [0.0; STAT_COUNT];
        applied
            .sheet
            .iter()
            .for_each(|(&stat, &value)| values[stat] = value);
        assert!(hit(&CombatStats::from_values(values)) < 1_000);
    }
}
