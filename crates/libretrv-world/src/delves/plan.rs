//! Tier selection: `TierPlan(n)`, the records and the forced entries (D2).
//!
//! A tier's plan is a pure draw of the run's seed, the tier's index, the gateway's forced entries
//! and the earlier tiers' plans ([`TierPlan::of`]; plan §1.2): the ground (D1a) and the world
//! compute the same plan apart. [`Plans`] keeps a run's plans made so far. The plan's wire is the
//! 0x3AC model's: [`announce`] writes the next tier's record and top-level fields, [`start_tier`]
//! its spawn rows, rooms and decos, [`requirement`] its objective (D3a sends it). Its numbers and
//! rules are data/delves/plan.yaml's ([`PlanData`]).

use std::collections::BTreeMap;

use serde::Deserialize;

use super::births;
use super::events::DelveEvent;
use super::service::{Requirement, Room, Rooms, SVal, SpawnRow, TierRecord};
use super::{DelveOrder, ForcedEntry};
use crate::DelveKind;
use crate::events::{Outgoing, WorldEvent};
use crate::instance::Instance;

/// A run's draws: a counter hashed ([`crate::worldgen::mix`]), one stream per tier.
struct Draw(u64);

impl Draw {
    /// Tier `n`'s stream of the run of `seed`.
    fn new(seed: i64, n: u32) -> Self {
        let tier = crate::worldgen::mix(u64::from(n).wrapping_add(0xD1E5));
        Self(crate::worldgen::mix(seed.cast_unsigned() ^ tier))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        crate::worldgen::mix(self.0)
    }

    /// A number in [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    /// A whole number in `low..=high`.
    fn between(&mut self, low: u32, high: u32) -> u32 {
        let span = u64::from(high.saturating_sub(low)) + 1;
        low + u32::try_from(self.next() % span).unwrap_or(0)
    }

    /// An index of `weights` by weight; `None` when none is above 0.
    fn weighted(&mut self, weights: &[f64]) -> Option<usize> {
        let total: f64 = weights.iter().filter(|w| **w > 0.0).sum();
        if total <= 0.0 {
            return None;
        }
        let mut at = self.unit() * total;
        let last = weights.iter().rposition(|w| *w > 0.0);
        for (index, weight) in weights.iter().enumerate() {
            if *weight > 0.0 {
                if at < *weight {
                    return Some(index);
                }
                at -= weight;
            }
        }
        last
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = usize::try_from(self.next() % (i as u64 + 1)).unwrap_or(0);
            items.swap(i, j);
        }
    }
}

/// What a run's plans are drawn from: its seed and its order's start depth, mode and forced
/// entries.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// The run's seed (the world's).
    pub seed: i64,
    /// Tier 0's depth.
    pub depth: u32,
    /// A Challenge Delve's, which alone takes Challenge-only mods.
    pub challenge: bool,
    /// The gateway's forced entries (WORLD_DATA f28 f1).
    pub forced: Vec<ForcedEntry>,
}

impl Run {
    /// The run of `order` drawn from `seed`.
    #[must_use]
    pub fn of(order: &DelveOrder, seed: i64) -> Self {
        Self {
            seed,
            depth: order.depth,
            challenge: order.mode == DelveKind::Challenge,
            forced: order.forced.clone(),
        }
    }
}

/// One creature type of a tier's path.
#[derive(Debug, Clone, PartialEq)]
pub struct PathType {
    /// Its prefab's name under `npc/delve/path/`.
    pub name: String,
    /// Its `$DelvePathCreature_` suffix.
    pub creature: String,
    /// Its creature mods' ids, in order (empty for none).
    pub mods: Vec<String>,
    /// How many a room of it holds.
    pub count: u32,
    /// The mini boss's (room 0 alone, count 1).
    pub mini_boss: bool,
}

impl PathType {
    /// Its prefab's path.
    #[must_use]
    pub fn prefab(&self) -> String {
        format!("npc/delve/path/{}", self.name)
    }
}

/// A tier's path objective, X of `setall` [X, crowd].
#[derive(Debug, Clone, PartialEq)]
pub enum Objective {
    /// Kill a share `f1` of the path's creatures, `target` of them.
    NpcKills {
        /// The share.
        f1: f32,
        /// How many.
        target: i64,
    },
    /// Empty `rooms` rooms.
    Checkpoints(i64),
    /// Defeat the four monoliths.
    Monoliths,
    /// Kill the mini boss of `prefab`, shown by `label`.
    KillMiniBoss {
        /// Its prefab.
        prefab: String,
        /// Its `$DelvePathCreature_` key.
        label: String,
    },
    /// Collect `per_player` of the goal `key` a player ([`super::collect`]).
    Loot {
        /// The goal's accomplishment key.
        key: String,
        /// Its shown name (a `$DelveRequirement_Goal_` key).
        name: String,
        /// How many a player.
        per_player: i64,
    },
}

impl Objective {
    fn kind(&self) -> u8 {
        match self {
            Self::NpcKills { .. } => 0,
            Self::Checkpoints(_) => 1,
            Self::Monoliths => 2,
            Self::KillMiniBoss { .. } => 3,
            Self::Loot { .. } => 4,
        }
    }
}

/// A forced entry's state after a tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForcedState {
    /// Not forced yet.
    Waiting,
    /// Forced this tier, maybe again.
    Live,
    /// Done with: never forced again.
    Spent,
}

/// One tier's plan (plan D2).
#[derive(Debug, Clone, PartialEq)]
pub struct TierPlan {
    /// Its index in the run.
    pub n: u32,
    /// Its depth, 0x3AC f7.
    pub depth: u32,
    /// Its zone level ([`births::level`]).
    pub level: u32,
    /// Whether its boss is the run's every third, the Shadowy Soul Vault's.
    pub vault: bool,
    /// Its biome's key (`$DelveTier_<key>`).
    pub biome: String,
    /// Its creature types.
    pub types: Vec<PathType>,
    /// The type of each path room, by room (0 the first).
    pub rooms: Vec<usize>,
    /// Its objective.
    pub objective: Objective,
    /// Its boss's row name.
    pub boss: String,
    /// Its boss's prefab, under `npc/delve/boss/`.
    pub boss_prefab: String,
    /// Its boss's creature mods.
    pub boss_mods: Vec<String>,
    /// Its lair mod's id.
    pub lair_mod: Option<String>,
    /// Its path mod's id.
    pub path_mod: Option<String>,
    /// Its mutator's id and deco.
    pub mutator: Option<(String, String)>,
    /// Each forced entry's state after it.
    pub forced: Vec<ForcedState>,
    /// The notices of the forced entries spent at its start (`$Delve_ModifierExpired_*`).
    pub expired: Vec<String>,
}

impl TierPlan {
    /// Tier `n`'s plan of `run`, `earlier` its tiers 0 to n − 1 (at least the last three).
    #[must_use]
    pub fn of(data: &PlanData, run: &Run, n: u32, earlier: &[TierPlan]) -> Self {
        let mut draw = Draw::new(run.seed, n);
        let depth = run.depth + n;
        let level = births::level_of(data, depth);
        let vault = (n + 1).is_multiple_of(data.vault.every);
        let vaults_before = earlier.iter().filter(|plan| plan.vault).count();
        let previous = earlier.last();
        let forced = forced_now(data, run, vault, vaults_before, previous, &mut draw);
        let biome = choose_biome(data, depth, earlier, &forced, &mut draw);
        let row = &data.biomes[biome];
        let mut types = choose_types(data, row, &mut draw);
        let objective_kind = choose_objective(data, row, earlier, &mut draw);
        for kind in &mut types {
            if !kind.mini_boss {
                kind.mods = choose_mods(data, run, level, vault, &[], &mut draw);
            }
        }
        if let Some(mini) = types.iter_mut().find(|kind| kind.mini_boss) {
            let mini_mod = data.mod_by(|m| m.tag.is_some()).map(|m| m.id.clone());
            let other = choose_mods(data, run, 1, false, &["placebo"], &mut draw);
            mini.mods = mini_mod.into_iter().chain(other).collect();
        }
        dark_mods(data, level, &mut types, &mut draw);
        counts(data, &mut types, &mut draw);
        let rooms = layout(data, objective_kind, &types, &mut draw);
        let objective = objective_of(data, objective_kind, level, vault, &types, &rooms);
        let (boss, boss_prefab) = choose_boss(data, row, vault, previous, &forced, &mut draw);
        let boss_mods = boss_mods(data, run, level, vault, &mut draw);
        let lair_mod = (depth >= data.lair_mods.from_depth)
            .then(|| pick_row(&data.lair_mods.rows, |row| row.weight, &mut draw))
            .flatten()
            .map(|row| row.id.clone());
        let path_mod = (draw.chance(step_value(&data.path_mods.chance, level)))
            .then(|| pick_row(&data.path_mods.rows, |row| row.weight, &mut draw))
            .flatten()
            .map(|row| row.id.clone());
        let mutator = draw
            .chance(data.mutators.chance)
            .then(|| pick_row(&data.mutators.rows, |row| row.weight, &mut draw))
            .flatten()
            .and_then(|row| {
                row.deco(level, &mut draw)
                    .map(|deco| (row.id.clone(), deco))
            });
        Self {
            n,
            depth,
            level,
            vault,
            biome: row.key.clone(),
            types,
            rooms,
            objective,
            boss,
            boss_prefab,
            boss_mods,
            lair_mod,
            path_mod,
            mutator,
            forced: forced.states,
            expired: forced.expired,
        }
    }

    /// Its biome's row.
    #[must_use]
    pub fn biome_row<'d>(&self, data: &'d PlanData) -> Option<&'d BiomeRow> {
        data.biomes.iter().find(|row| row.key == self.biome)
    }

    /// The path type of room `k` (0 to 11).
    #[must_use]
    pub fn type_of(&self, k: usize) -> Option<&PathType> {
        self.rooms.get(k).and_then(|&t| self.types.get(t))
    }

    /// The path's creatures in all, Σ of the rooms' counts.
    #[must_use]
    pub fn path_count(&self) -> u32 {
        (0..self.rooms.len())
            .filter_map(|k| self.type_of(k))
            .map(|kind| kind.count)
            .sum()
    }

    /// Its lair's spawn-row name and its quest's, `delve_boss_<boss row>` (OBSERVED
    /// `delve_boss_generic_plasmagreen_boss`, `delve_boss_prophet`; FACT plan.yaml's rows are the
    /// gateways' names, and the objectives name the Depths kraken and Catastrophe Fiona so, not by
    /// their prefabs).
    #[must_use]
    pub fn lair_entry(&self) -> String {
        lair_entry(&self.boss)
    }
}

/// The lair entry of the boss row `boss` ([`TierPlan::lair_entry`]).
#[must_use]
pub fn lair_entry(boss: &str) -> String {
    format!("delve_boss_{boss}")
}

/// A run's plans made so far, which [`Plans::get`] adds to in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Plans {
    run: Run,
    made: Vec<TierPlan>,
}

/// Region n's exit marker, from tier n's path mod (plan.yaml `path_mods` `marker`): the ground's
/// [`super::ground::Marks`] of `run`, its plans drawn as the world's own are.
#[must_use]
pub fn marks(data: &'static PlanData, run: Run) -> super::ground::Marks {
    let plans = std::sync::Mutex::new(Plans::new(run));
    std::sync::Arc::new(move |n| {
        let mut plans = plans
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path_mod = plans.get(data, n).path_mod.clone();
        let row = path_mod.and_then(|id| data.path_mods.rows.iter().find(|row| row.id == id));
        row.map_or_else(super::ground::Marker::default, |row| row.marker)
    })
}

impl Plans {
    /// No plan yet of `run`.
    #[must_use]
    pub fn new(run: Run) -> Self {
        Self {
            run,
            made: Vec::new(),
        }
    }

    /// Its run.
    #[must_use]
    pub fn run(&self) -> &Run {
        &self.run
    }

    /// Tier `n`'s plan, those before it made first.
    pub fn get(&mut self, data: &PlanData, n: u32) -> &TierPlan {
        while self.made.len() <= n as usize {
            let next = u32::try_from(self.made.len()).unwrap_or(u32::MAX);
            let plan = TierPlan::of(data, &self.run, next, &self.made);
            self.made.push(plan);
        }
        &self.made[n as usize]
    }

    /// Tier `n`'s plan if it was made.
    #[must_use]
    pub fn made(&self, n: u32) -> Option<&TierPlan> {
        self.made.get(n as usize)
    }

    /// Tier `plan.n`'s plan is `plan` from now on (D3a's tier start with a hand-built one), those
    /// before it made first and those after it dropped.
    pub fn set(&mut self, data: &PlanData, plan: TierPlan) {
        if let Some(before) = plan.n.checked_sub(1) {
            self.get(data, before);
        }
        self.made.truncate(plan.n as usize);
        self.made.push(plan);
    }
}

// the draws

/// What the forced entries steer at a tier.
struct Forced {
    states: Vec<ForcedState>,
    expired: Vec<String>,
    /// A TierDecor entry's name.
    decor: Option<String>,
    /// A LairMonsterPrefab entry's name.
    lair: Option<String>,
    /// Weight factors by name (MoreOften, LessOften).
    weights: Vec<(String, f64)>,
}

/// The forced entries at a tier (plan.yaml `forced`; FACT names, meanings ours).
fn forced_now(
    data: &PlanData,
    run: &Run,
    vault: bool,
    vaults_before: usize,
    previous: Option<&TierPlan>,
    draw: &mut Draw,
) -> Forced {
    let rules = &data.forced;
    let mut out = Forced {
        states: Vec::new(),
        expired: Vec::new(),
        decor: None,
        lair: None,
        weights: Vec::new(),
    };
    for (index, entry) in run.forced.iter().enumerate() {
        let was = previous
            .and_then(|plan| plan.forced.get(index).copied())
            .unwrap_or(ForcedState::Waiting);
        let first_vault = vault && vaults_before == 0;
        let (now, forced) = match (entry.frequency, was) {
            (_, ForcedState::Spent) => (ForcedState::Spent, false),
            (2, _) => (ForcedState::Live, true),
            (3 | 6, ForcedState::Waiting) => (ForcedState::Live, true),
            (7, ForcedState::Waiting) if vault => (ForcedState::Live, true),
            (8, ForcedState::Waiting) if first_vault => (ForcedState::Live, true),
            (9, ForcedState::Waiting) if vaults_before > 0 => (ForcedState::Live, true),
            (8 | 9, ForcedState::Live) if draw.chance(rules.many) => (ForcedState::Live, true),
            (10..=12, ForcedState::Waiting)
                if vault && vaults_before == usize::try_from(entry.frequency - 10).unwrap_or(9) =>
            {
                (ForcedState::Live, true)
            }
            (4, _) => {
                out.weights.push((entry.name.clone(), rules.less));
                (was, false)
            }
            (5, _) => {
                out.weights.push((entry.name.clone(), rules.more));
                (was, false)
            }
            (_, ForcedState::Live) => (ForcedState::Spent, false),
            (_, ForcedState::Waiting) => (ForcedState::Waiting, false),
        };
        if was == ForcedState::Live && now == ForcedState::Spent {
            out.expired.push(rules.expiry(entry.location).to_owned());
        }
        if forced && entry.location == rules.decor_location {
            out.decor.get_or_insert_with(|| entry.name.clone());
        }
        if forced && entry.location == rules.lair_location {
            out.lair.get_or_insert_with(|| entry.name.clone());
        }
        out.states.push(now);
    }
    out
}

/// Whether `name` (a gateway's) names `a` or `b`, case and a `prefix` aside.
fn names(name: &str, prefix: &str, a: &str, b: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let bare = lower.strip_prefix(prefix).unwrap_or(&lower);
    bare.eq_ignore_ascii_case(a) || bare.eq_ignore_ascii_case(b)
}

/// The weight factor the MoreOften and LessOften entries give `a` or `b`.
fn weight_of(forced: &Forced, prefix: &str, a: &str, b: &str) -> f64 {
    (forced.weights.iter())
        .filter(|(name, _)| names(name, prefix, a, b))
        .map(|(_, factor)| factor)
        .product()
}

/// The biome's row index: a forced TierDecor's, else a draw of the enabled rows a random tier
/// may take at `depth` but the previous and the run's last few.
fn choose_biome(
    data: &PlanData,
    depth: u32,
    earlier: &[TierPlan],
    forced: &Forced,
    draw: &mut Draw,
) -> usize {
    if let Some(name) = &forced.decor {
        let found = (data.biomes.iter()).position(|row| names(name, "", &row.decor, &row.key));
        if let Some(found) = found {
            return found;
        }
    }
    let rules = &data.biome_rules;
    let eligible = |row: &BiomeRow| {
        row.enabled && !row.event && !row.stepper_only && row.random.is_some_and(|min| min <= depth)
    };
    let recent: Vec<&str> = (earlier.iter().rev().take(rules.exclude_last))
        .map(|plan| plan.biome.as_str())
        .collect();
    let previous = recent.first().copied();
    let open = |row: &BiomeRow, skip: &[&str]| eligible(row) && !skip.contains(&row.key.as_str());
    let any = |skip: &[&str]| data.biomes.iter().any(|row| open(row, skip));
    let skip: Vec<&str> = if any(&recent) {
        recent
    } else {
        previous
            .into_iter()
            .filter(|previous| any(&[previous]))
            .collect()
    };
    let weights: Vec<f64> = (data.biomes.iter())
        .map(|row| {
            if !open(row, &skip) {
                return 0.0;
            }
            let family = if row.family && depth >= rules.family_from {
                rules.family_weight
            } else {
                1.0
            };
            row.weight * family * weight_of(forced, "", &row.decor, &row.key)
        })
        .collect();
    draw.weighted(&weights).unwrap_or(0)
}

/// `count` creatures of `pool`, its rows graded O, W or T first (N only to fill), each at most
/// once.
fn draw_pool<'p>(pool: &'p [PoolRow], count: usize, draw: &mut Draw) -> Vec<&'p PoolRow> {
    let mut named: Vec<&PoolRow> = pool.iter().filter(|row| row.2 != "N").collect();
    let mut rest: Vec<&PoolRow> = pool.iter().filter(|row| row.2 == "N").collect();
    draw.shuffle(&mut named);
    draw.shuffle(&mut rest);
    named.into_iter().chain(rest).take(count).collect()
}

/// A path type of `row` at its defaults.
fn path_type(row: &PoolRow, mini_boss: bool) -> PathType {
    PathType {
        name: row.0.clone(),
        creature: row.1.clone(),
        mods: Vec::new(),
        count: 1,
        mini_boss,
    }
}

/// The tier's creature types: its biome's mini boss first where it has one, then from its pool;
/// a family biome's from four sources, its own pool and three other biomes' (ours, gap-1-7 §3.2).
fn choose_types(data: &PlanData, biome: &BiomeRow, draw: &mut Draw) -> Vec<PathType> {
    let want = data.counts.types;
    if biome.family {
        let mut sources: Vec<&BiomeRow> = (data.biomes.iter())
            .filter(|row| row.enabled && !row.family && !row.event && !row.stepper_only)
            .collect();
        draw.shuffle(&mut sources);
        let own = draw_pool(&biome.pool, 1, draw);
        let others = sources.iter().take(want.saturating_sub(own.len()));
        let others = others
            .flat_map(|row| draw_pool(&row.pool, 1, draw))
            .collect::<Vec<_>>();
        return (own.into_iter().chain(others))
            .map(|row| path_type(row, false))
            .collect();
    }
    let mini = biome.mini_boss.as_deref();
    let mini_row = mini.and_then(|name| biome.pool.iter().find(|row| row.0 == name));
    let rest: Vec<PoolRow> = (biome.pool.iter())
        .filter(|row| Some(row.0.as_str()) != mini)
        .cloned()
        .collect();
    let left = want - usize::from(mini_row.is_some());
    let picked = draw_pool(&rest, left, draw);
    (mini_row.map(|row| path_type(row, true)).into_iter())
        .chain(picked.into_iter().map(|row| path_type(row, false)))
        .collect()
}

/// X's kind (0 npckills, 1 checkpoints, 2 monoliths, 3 killMiniBoss).
fn choose_objective(
    data: &PlanData,
    biome: &BiomeRow,
    earlier: &[TierPlan],
    draw: &mut Draw,
) -> u8 {
    if biome.mini_boss.is_some() {
        return 3;
    }
    let mut last = earlier.iter().rev().map(|plan| plan.objective.kind());
    let (previous, before) = (last.next(), last.next());
    // The loot objective (kind 4) joins the draw only with a weight (plan.yaml `objectives.loot`).
    let loot = data.objectives.loot.weight;
    let kinds = [0u8, 1, 2].into_iter().chain((loot > 0.0).then_some(4));
    let kinds: Vec<u8> = kinds.collect();
    let weights: Vec<f64> = (kinds.iter())
        .map(|&kind| {
            let base = if kind == 4 { loot } else { 1.0 };
            if Some(kind) == previous {
                0.0
            } else if before.is_some() && Some(kind) != before {
                base * data.objectives.prefer_unused
            } else {
                base
            }
        })
        .collect();
    draw.weighted(&weights)
        .and_then(|i| kinds.get(i).copied())
        .unwrap_or(0)
}

/// A type's creature mods at `level` (plan.yaml `mods_per_type`): the pool's (`challenge` rows a
/// Challenge Delve's only) but `without`, none twice; placebo only alone.
fn choose_mods(
    data: &PlanData,
    run: &Run,
    level: u32,
    vault: bool,
    without: &[&str],
    draw: &mut Draw,
) -> Vec<String> {
    let rules = &data.mods_per_type;
    let wanted = if level >= rules.high_from {
        1 + u32::from(draw.chance(rules.high_two))
    } else if vault {
        draw.between(rules.vault[0], rules.vault[1])
    } else {
        rules.normal
    };
    let mut mods: Vec<String> = Vec::new();
    for _ in 0..wanted {
        let weights: Vec<f64> = (data.creature_mods.iter())
            .map(|row| {
                let usable = row.pool
                    && (!row.challenge || run.challenge)
                    && !without.contains(&row.id.as_str())
                    && !mods.contains(&row.id)
                    && (mods.is_empty() || row.id != PLACEBO);
                if usable { row.weight } else { 0.0 }
            })
            .collect();
        let Some(index) = draw.weighted(&weights) else {
            break;
        };
        mods.push(data.creature_mods[index].id.clone());
        if mods[0] == PLACEBO {
            break;
        }
    }
    mods
}

/// The no-mod mod's id.
const PLACEBO: &str = "placebo";

/// From the Dark level: one type antumbral, each other with P `antumbral_more`, another
/// tenebrous with P `tenebrous_chance`; each in a drawn slot of its list (a placebo's first).
fn dark_mods(data: &PlanData, level: u32, types: &mut [PathType], draw: &mut Draw) {
    let rules = &data.dark_mods;
    if level < rules.from_level {
        return;
    }
    let mut open: Vec<usize> = (0..types.len()).filter(|&t| !types[t].mini_boss).collect();
    draw.shuffle(&mut open);
    let Some((&first, others)) = open.split_first() else {
        return;
    };
    let mut plain = Vec::new();
    put(&mut types[first], &rules.antumbral, draw);
    for &other in others {
        if draw.chance(rules.antumbral_more) {
            put(&mut types[other], &rules.antumbral, draw);
        } else {
            plain.push(other);
        }
    }
    if let Some(&other) = plain.first()
        && draw.chance(rules.tenebrous_chance)
    {
        put(&mut types[other], &rules.tenebrous, draw);
    }
}

/// `id` in a drawn slot of `kind`'s mods, a placebo's first.
fn put(kind: &mut PathType, id: &str, draw: &mut Draw) {
    let slot = match kind.mods.iter().position(|m| m == PLACEBO) {
        Some(slot) => Some(slot),
        None if kind.mods.is_empty() => None,
        None => Some(usize::try_from(draw.next() % kind.mods.len() as u64).unwrap_or(0)),
    };
    match slot {
        Some(slot) => kind.mods[slot] = id.to_owned(),
        None => kind.mods.push(id.to_owned()),
    }
}

/// Each type's count: B uniform in `base`, × `mini_boss_tier` on a mini boss's tier, × its mods'
/// count factors, rounded within `clamp`; the mini boss 1.
fn counts(data: &PlanData, types: &mut [PathType], draw: &mut Draw) {
    let rules = &data.counts;
    let mini_tier = types.iter().any(|kind| kind.mini_boss);
    for kind in types.iter_mut() {
        let base = f64::from(draw.between(rules.base[0], rules.base[1]));
        if kind.mini_boss {
            kind.count = 1;
            continue;
        }
        let tier = if mini_tier { rules.mini_boss_tier } else { 1.0 };
        let factor: f64 = (kind.mods.iter())
            .filter_map(|id| data.creature_mod(id))
            .map(|row| row.count)
            .product();
        let count = (base * tier * factor).round();
        kind.count = (count as u32).clamp(rules.clamp[0], rules.clamp[1]);
    }
}

/// The type of each path room: a mini boss's tier in blocks (room 0 the mini boss, then 3, 5 and
/// 3 rooms; OBSERVED T115), a monolith tier one type in each monolith room and two more rooms each,
/// any other each type in `rooms_each` rooms; the order drawn.
fn layout(data: &PlanData, objective: u8, types: &[PathType], draw: &mut Draw) -> Vec<usize> {
    let path = data.rooms.path;
    if types.iter().any(|kind| kind.mini_boss) {
        let blocks = [(0usize, 1usize), (1, 3), (2, 5), (3, 3)];
        return (blocks.iter())
            .flat_map(|&(t, rooms)| std::iter::repeat_n(t, rooms))
            .take(path)
            .collect();
    }
    let each = data.counts.rooms_each;
    let mut order: Vec<usize> = (0..types.len()).collect();
    draw.shuffle(&mut order);
    if objective == 2 {
        let monoliths = &data.objectives.monoliths.rooms;
        let mut rest: Vec<usize> = (order.iter())
            .flat_map(|&t| std::iter::repeat_n(t, each.saturating_sub(1)))
            .collect();
        draw.shuffle(&mut rest);
        let mut rest = rest.into_iter();
        let mut lead = order.iter();
        return (0..path)
            .map(|k| {
                let next = if monoliths.contains(&k) {
                    lead.next()
                } else {
                    None
                };
                next.copied().or_else(|| rest.next()).unwrap_or(0)
            })
            .collect();
    }
    let mut rooms: Vec<usize> = (order.iter())
        .flat_map(|&t| std::iter::repeat_n(t, each))
        .collect();
    draw.shuffle(&mut rooms);
    rooms.truncate(path);
    rooms
}

/// X's parameters (plan.yaml `objectives`).
fn objective_of(
    data: &PlanData,
    kind: u8,
    level: u32,
    vault: bool,
    types: &[PathType],
    rooms: &[usize],
) -> Objective {
    let rules = &data.objectives;
    match kind {
        0 => {
            let f1 = if vault {
                rules.npckills.f1_vault
            } else {
                rules.npckills.f1
            };
            let total: u32 = rooms
                .iter()
                .filter_map(|&t| types.get(t))
                .map(|t| t.count)
                .sum();
            Objective::NpcKills {
                f1,
                target: (f64::from(f1) * f64::from(total) + 0.5).floor() as i64,
            }
        }
        1 => Objective::Checkpoints(if level >= rules.checkpoints.high_from {
            rules.checkpoints.high_rooms
        } else {
            rules.checkpoints.rooms
        }),
        2 => Objective::Monoliths,
        4 => {
            let goal = rules.loot.goals.first();
            Objective::Loot {
                key: goal.map(|goal| goal.key.clone()).unwrap_or_default(),
                name: goal.map(|goal| goal.name.clone()).unwrap_or_default(),
                per_player: goal.map_or(1, |goal| goal.per_player),
            }
        }
        _ => {
            let mini = types.iter().find(|kind| kind.mini_boss);
            Objective::KillMiniBoss {
                prefab: mini.map(PathType::prefab).unwrap_or_default(),
                label: mini
                    .map(|kind| creature_key(&kind.creature))
                    .unwrap_or_default(),
            }
        }
    }
}

/// The boss's row name and prefab: a forced LairMonsterPrefab's, else a draw (plan.yaml
/// `bosses`) but the previous tier's.
fn choose_boss(
    data: &PlanData,
    biome: &BiomeRow,
    vault: bool,
    previous: Option<&TierPlan>,
    forced: &Forced,
    draw: &mut Draw,
) -> (String, String) {
    let rows = &data.bosses.rows;
    let derived = |row: &BossRow| row.1.replace('/', "_");
    if let Some(name) = &forced.lair {
        let found = rows
            .iter()
            .find(|row| names(name, "delve_boss_", &row.0, &derived(row)));
        if let Some(row) = found {
            return (row.0.clone(), row.1.clone());
        }
    }
    let themed_anywhere = |name: &str| {
        data.biomes
            .iter()
            .any(|b| b.themed.iter().any(|t| t == name))
    };
    let own = |row: &BossRow| biome.themed.contains(&row.0);
    let generic = |row: &BossRow| row.2 == "generic";
    let guardian = |row: &BossRow| row.2 == "guardian";
    let rules = &data.bosses;
    // Each group's share split among its rows.
    let groups: Vec<(f64, Vec<&BossRow>)> = if biome.family {
        vec![
            (rules.generic, rows.iter().filter(|r| generic(r)).collect()),
            (rules.themed, rows.iter().filter(|r| guardian(r)).collect()),
        ]
    } else if vault {
        vec![
            (rules.vault_themed, rows.iter().filter(|r| own(r)).collect()),
            (
                1.0 - rules.vault_themed,
                (rows.iter())
                    .filter(|r| guardian(r) && !themed_anywhere(&r.0))
                    .collect(),
            ),
        ]
    } else {
        vec![
            (rules.generic, rows.iter().filter(|r| generic(r)).collect()),
            (rules.themed, rows.iter().filter(|r| own(r)).collect()),
        ]
    };
    let previous = previous.map(|plan| plan.boss.as_str());
    let mut weights = vec![0.0; rows.len()];
    for (share, group) in &groups {
        let open: Vec<&&BossRow> = group
            .iter()
            .filter(|r| Some(r.0.as_str()) != previous)
            .collect();
        for row in &open {
            if let Some(at) = rows.iter().position(|r| r.0 == row.0) {
                let factor = weight_of(forced, "delve_boss_", &row.0, &derived(row));
                weights[at] += share / open.len() as f64 * factor;
            }
        }
    }
    let at = draw.weighted(&weights).unwrap_or(0);
    rows.get(at)
        .map(|row| (row.0.clone(), row.1.clone()))
        .unwrap_or_default()
}

/// The boss's creature mods: `normal` or a vault's `vault` of the pool, antumbral in one slot
/// from the Dark level.
fn boss_mods(data: &PlanData, run: &Run, level: u32, vault: bool, draw: &mut Draw) -> Vec<String> {
    let rules = &data.bosses.mods;
    let wanted = if vault { rules.vault } else { rules.normal };
    let mut mods = Vec::new();
    for _ in 0..wanted {
        let without: Vec<&str> = mods.iter().map(String::as_str).chain([PLACEBO]).collect();
        mods.extend(
            choose_mods(data, run, 0, false, &without, draw)
                .into_iter()
                .take(1),
        );
    }
    if level >= data.dark_mods.from_level && !mods.is_empty() {
        let slot = usize::try_from(draw.next() % mods.len() as u64).unwrap_or(0);
        mods[slot].clone_from(&data.dark_mods.antumbral);
    }
    mods
}

/// A row of `rows` drawn by `weight`.
fn pick_row<'r, T>(rows: &'r [T], weight: impl Fn(&T) -> f64, draw: &mut Draw) -> Option<&'r T> {
    let weights: Vec<f64> = rows.iter().map(weight).collect();
    draw.weighted(&weights).map(|index| &rows[index])
}

/// The value of the last step of `steps` at or below `level`.
fn step_value(steps: &[(u32, f64)], level: u32) -> f64 {
    (steps.iter().rev())
        .find(|(from, _)| *from <= level)
        .map_or(0.0, |(_, value)| *value)
}

// the wire

/// A creature's `$DelvePathCreature_` key.
fn creature_key(creature: &str) -> String {
    format!("$DelvePathCreature_{creature}")
}

/// A deco's prefab (OBSERVED `placeable/deco/delve/flaskrefiller`).
pub(crate) fn deco_path(deco: &str) -> String {
    format!("placeable/deco/delve/{deco}")
}

/// The `$DelveCreatureMod_` labels of `mods`' first two ('' for none).
fn labels(data: &PlanData, mods: &[String]) -> (String, String) {
    let label = |at: usize| {
        (mods.get(at).and_then(|id| data.creature_mod(id)))
            .map(|row| format!("$DelveCreatureMod_{}", row.label))
            .unwrap_or_default()
    };
    (label(0), label(1))
}

/// A path room's box from the ground (D1a's index): its least and greatest cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RoomBox {
    /// Its least corner.
    pub min: [i32; 3],
    /// Its greatest corner.
    pub max: [i32; 3],
}

/// f0's 13 rows of `plan`: one per path room, then the lair's (plan D2; OBSERVED dsvc).
#[must_use]
pub fn spawn_rows(plan: &TierPlan) -> Vec<SpawnRow> {
    let tier = i64::from(plan.n);
    let path = (0..plan.rooms.len())
        .filter_map(|k| plan.type_of(k))
        .map(|kind| SpawnRow {
            prefab: kind.prefab(),
            tags: kind.mods.clone(),
            tier,
            total: i64::from(kind.count),
            ..SpawnRow::default()
        });
    let lair = SpawnRow {
        prefab: plan.lair_entry(),
        tags: plan.boss_mods.clone(),
        tier,
        total: 1,
        boss: true,
        ..SpawnRow::default()
    };
    path.chain(std::iter::once(lair)).collect()
}

/// f17 of `plan` over the ground's 13 room boxes `boxes` (the lair's last).
#[must_use]
pub fn rooms(data: &PlanData, plan: &TierPlan, boxes: &[RoomBox]) -> Rooms {
    let ids = &data.rooms;
    let path = i64::try_from(ids.path).unwrap_or(12);
    let rooms = (boxes.iter().enumerate())
        .map(|(k, room)| {
            let k = k as i64;
            let id = i64::from(plan.depth) * ids.per_depth + k;
            let (creature, mods) = match plan.type_of(k as usize) {
                Some(kind) if k < path => (creature_key(&kind.creature), &kind.mods),
                _ => (String::new(), &plan.boss_mods),
            };
            let (modifier, f6) = labels(data, mods);
            Room {
                min: room.min,
                max: room.max,
                id,
                distance: path - k,
                creature,
                modifier,
                f6,
                cleared: false,
            }
        })
        .collect();
    Rooms { rooms, count: path }
}

/// f9 at the tier's start: a deco per distinct creature mod of its path, then its path mod's,
/// its mutator's and a vault's `lootlevel` (modifiers §4).
#[must_use]
pub fn decos(data: &PlanData, plan: &TierPlan) -> Vec<String> {
    let mut decos: Vec<String> = Vec::new();
    let mut add = |deco: Option<&str>| {
        if let Some(path) = deco.map(deco_path)
            && !decos.contains(&path)
        {
            decos.push(path);
        }
    };
    for id in plan.types.iter().flat_map(|kind| &kind.mods) {
        add(data.creature_mod(id).and_then(|row| row.deco.as_deref()));
    }
    let path_mod = plan.path_mod.as_deref();
    let path_mod = path_mod.and_then(|id| data.path_mods.rows.iter().find(|row| row.id == id));
    add(path_mod.and_then(|row| row.deco.as_deref()));
    add(plan.mutator.as_ref().map(|(_, deco)| deco.as_str()));
    add(plan.vault.then_some(data.vault.deco.as_str()));
    decos
}

/// f3 of `plan`: `setall` [X, crowd] (exe.md "Objectives"; OBSERVED npckills {f0 2, f1, f2 [],
/// f3 [], f4 1, f5 target}, killMiniBoss {f0 prefab, f1 label}).
#[must_use]
pub fn requirement(data: &PlanData, plan: &TierPlan) -> Requirement {
    let rules = &data.objectives;
    let x = match &plan.objective {
        Objective::NpcKills { f1, target } => Requirement::leaf(
            "npckills",
            vec![
                (0, SVal::Int(rules.npckills.f0)),
                (1, SVal::F32(*f1)),
                (2, SVal::Strs(Vec::new())),
                (3, SVal::Strs(Vec::new())),
                (4, SVal::Int(rules.npckills.f4)),
                (5, SVal::Int(*target)),
            ],
        ),
        Objective::Checkpoints(rooms) => Requirement::checkpoints(*rooms),
        Objective::Monoliths => Requirement::monoliths(),
        Objective::KillMiniBoss { prefab, label } => Requirement::leaf(
            "killMiniBoss",
            vec![
                (0, SVal::Str(prefab.clone())),
                (1, SVal::Str(label.clone())),
            ],
        ),
        Objective::Loot {
            key,
            name,
            per_player,
        } => super::collect::leaf(key, name, *per_player, (false, *per_player, 0)),
    };
    let crowd = Requirement::crowd(rules.crowd.fraction, rules.crowd.radius);
    Requirement::set_all(vec![x, crowd])
}

/// Tier `n`'s plan of `instance`'s delve, made with the built-in data; `None` outside a delve.
pub fn plan_of(instance: &mut Instance, n: u32) -> Option<TierPlan> {
    let data = &super::DelveData::builtin().plan;
    Some(instance.delve.as_mut()?.plans.get(data, n).clone())
}

/// Tier `n` is announced: its record appended to f1 (in place for a record the entry made), its
/// music T.f11 and the top-level f2 index, f5 `$DelveTier_<key>`, f6 zone label and f7 depth;
/// the players' sheets take the depth ([`set_depth`]). The next flush tells what changed.
pub fn announce(instance: &mut Instance, n: u32) {
    let data = &super::DelveData::builtin().plan;
    let Some(plan) = plan_of(instance, n) else {
        return;
    };
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let music = plan
        .biome_row(data)
        .map(|row| row.music.clone())
        .unwrap_or_default();
    let state = delve.service_mut().state_mut();
    let at = n as usize;
    if state.tiers.len() <= at {
        state.tiers.resize_with(at, TierRecord::default);
        state.tiers.push(TierRecord {
            tier: i64::from(n),
            ..TierRecord::default()
        });
    }
    state.tiers[at].music = music;
    let scalars = &mut state.scalars;
    scalars.index = i64::from(n);
    scalars.tier_name = format!("$DelveTier_{}", plan.biome);
    scalars.zone_level = births::zone_key(data, plan.level);
    scalars.depth = i64::from(plan.depth);
    set_depth(instance, i64::from(plan.depth));
}

/// Tier `n` starts at Unix ms `now_ms` over the ground's 13 room boxes `boxes` (the lair's
/// last): f20 its origin, its 13 spawn rows appended to f0, f17 and f9 replaced, its record's f0
/// and f9 (the lair cell's centre); the forced entries it spent told (`#INFO`); the players'
/// sheets at its depth. D3a's `path::start_tier` calls it beside f3 ([`requirement`]).
pub fn start_tier(
    instance: &mut Instance,
    n: u32,
    boxes: &[RoomBox],
    now_ms: i64,
) -> Vec<Outgoing> {
    let data = &super::DelveData::builtin().plan;
    let Some(plan) = plan_of(instance, n) else {
        return Vec::new();
    };
    announce(instance, n);
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let state = delve.service_mut().state_mut();
    state.scalars.tier_origin = i64::from(n) * super::types::REGION_WIDTH as i64;
    state.spawns.extend(spawn_rows(&plan));
    state.rooms = rooms(data, &plan, boxes);
    state.deltaliths = decos(data, &plan);
    let lair = boxes
        .get(data.rooms.path)
        .map(|room| room.min.map(|v| v + data.rooms.lair_centre));
    if let Some(record) = state.tiers.get_mut(n as usize) {
        record.path_start_ms = now_ms;
        record.f9 = lair.unwrap_or_default();
    }
    let notices = plan.expired.iter().map(|key| {
        WorldEvent::Delve(DelveEvent::Info {
            key: key.clone(),
            args: Vec::new(),
        })
    });
    notices.flat_map(|event| instance.to_all(&event)).collect()
}

/// Every player's sheet in `instance`, a delve's world, at Delve depth `depth`
/// ([`crate::stats::StatSheet::set_depth`]), its most health following stat 2; nothing in any
/// other world. [`crate::Registry::set_delve_depth`] is this.
pub fn set_depth(instance: &mut Instance, depth: i64) {
    let kind = crate::converters::world_type(instance.world().kind);
    if crate::stats::world_bits(kind) != crate::stats::DELVE_CONTEXT {
        return;
    }
    let sessions: Vec<_> = instance.sessions().collect();
    for session in sessions {
        if let Some(player) = instance.player_mut(session) {
            player.stats.set_depth(Some(depth));
        }
        instance.sim.follow_max_health(session);
    }
}

// the data

/// data/delves/plan.yaml (D2). Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PlanData {
    pub src: String,
    pub levels: Levels,
    pub zone_keys: ZoneKeys,
    pub curve: Curve,
    pub fixed_stats: FixedStats,
    pub prefab_tags: Vec<PrefabTag>,
    pub creature_mods: Vec<CreatureMod>,
    pub mods_per_type: ModsPerType,
    pub dark_mods: DarkMods,
    pub dark: Dark,
    pub tags: Tags,
    pub rooms: RoomIds,
    pub counts: Counts,
    pub objectives: Objectives,
    pub path_mods: PathMods,
    pub lair_mods: LairMods,
    pub mutators: Mutators,
    pub vault: Vault,
    pub biome_rules: BiomeRules,
    pub biomes: Vec<BiomeRow>,
    pub bosses: Bosses,
    pub boss: BossNumbers,
    pub kind: KindDefaults,
    pub birth_rise: f32,
    pub spawn_effects: Vec<SpawnEffect>,
    pub forced: ForcedRules,
}

impl PlanData {
    /// The creature mod of id `id`.
    #[must_use]
    pub fn creature_mod(&self, id: &str) -> Option<&CreatureMod> {
        self.creature_mods.iter().find(|row| row.id == id)
    }

    /// Every path creature's and boss's prefab its biomes and bosses name.
    #[must_use]
    pub fn prefabs(&self) -> Vec<String> {
        let pools = self.biomes.iter().flat_map(|biome| &biome.pool);
        let paths = pools.map(|row| format!("npc/delve/path/{}", row.0));
        let bosses = (self.bosses.rows.iter()).map(|row| format!("npc/delve/boss/{}", row.1));
        let mut prefabs: Vec<String> = paths.chain(bosses).collect();
        prefabs.sort_unstable();
        prefabs.dedup();
        prefabs
    }

    /// Every deco a tier can name: its creature mods', path mods', lair mods', mutators' (each
    /// level's and each drawn one) and the vault's.
    pub fn every_deco(&self) -> impl Iterator<Item = &str> {
        let creatures = self
            .creature_mods
            .iter()
            .filter_map(|row| row.deco.as_deref());
        let paths = self
            .path_mods
            .rows
            .iter()
            .filter_map(|row| row.deco.as_deref());
        let lairs = self.lair_mods.rows.iter().map(|row| row.deco.as_str());
        let mutators = (self.mutators.rows.iter()).flat_map(|row| {
            let stepped = row.by_level.iter().map(|(_, deco)| deco.as_str());
            row.decos.iter().map(String::as_str).chain(stepped)
        });
        let vault = std::iter::once(self.vault.deco.as_str());
        creatures
            .chain(paths)
            .chain(lairs)
            .chain(mutators)
            .chain(vault)
    }

    /// The first creature mod that `fits`.
    fn mod_by(&self, fits: impl Fn(&CreatureMod) -> bool) -> Option<&CreatureMod> {
        self.creature_mods.iter().find(|row| fits(row))
    }
}

fn one() -> f64 {
    1.0
}

fn one_f32() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Levels {
    pub a: f64,
    pub b: f64,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ZoneKeys {
    pub delve_from: u32,
    pub prefix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Curve {
    pub from: u32,
    pub step: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct FixedStats {
    pub stats: BTreeMap<usize, f32>,
    pub context: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PrefabTag {
    pub tag: String,
    #[serde(default = "one")]
    pub health: f64,
    #[serde(default = "one")]
    pub outgoing: f64,
    #[serde(default)]
    pub set: BTreeMap<usize, f32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CreatureMod {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub deco: Option<String>,
    pub count: f64,
    #[serde(default = "one")]
    pub health: f64,
    #[serde(default = "one")]
    pub outgoing: f64,
    /// A boss's outgoing factor where it differs (OBSERVED agile 810 of 660).
    #[serde(default)]
    pub boss_outgoing: Option<f64>,
    #[serde(default = "one_f32")]
    pub speed: f32,
    #[serde(default)]
    pub add: BTreeMap<usize, f32>,
    #[serde(default = "one")]
    pub weight: f64,
    #[serde(default = "yes")]
    pub pool: bool,
    #[serde(default)]
    pub challenge: bool,
    /// `less` (antumbral) or `great` (tenebrous).
    #[serde(default)]
    pub dark: Option<String>,
    /// The tag a birth takes with its zone level after it (`delveMiniBoss<L>`).
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default = "one_f32")]
    pub scale: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ModsPerType {
    pub high_from: u32,
    pub high_two: f64,
    pub vault: [u32; 2],
    pub normal: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct DarkMods {
    pub from_level: u32,
    pub antumbral: String,
    pub tenebrous: String,
    pub antumbral_more: f64,
    pub tenebrous_chance: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Dark {
    /// Whether a birth's Dark is sent and set (stat 40); else only kept (§3 Q8).
    pub apply: bool,
    pub from_level: u32,
    pub pre_tag: String,
    pub tag: String,
    pub by_level: BTreeMap<u32, f32>,
    pub step_above: f32,
    pub less: BTreeMap<u32, f32>,
    pub great: BTreeMap<u32, f32>,
    pub step_less_great: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Tags {
    pub affixes: String,
    pub decor: String,
    pub room: String,
    pub lair_boss: String,
    pub quest: String,
    pub boss: String,
    pub objective: String,
    pub tier: String,
    pub no_kill_credit: String,
    pub clone: String,
    pub no_loot: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RoomIds {
    pub per_depth: i64,
    pub path: usize,
    pub lair_centre: i32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Counts {
    pub base: [u32; 2],
    pub mini_boss_tier: f64,
    pub clamp: [u32; 2],
    pub types: usize,
    pub rooms_each: usize,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Objectives {
    pub prefer_unused: f64,
    pub npckills: NpcKills,
    pub checkpoints: Checkpoints,
    pub monoliths: Monoliths,
    pub crowd: Crowd,
    #[serde(default)]
    pub loot: Loot,
}

/// `objectives.loot`: the loot objective's draw weight and goals.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Loot {
    pub weight: f64,
    pub goals: Vec<LootGoal>,
}

/// A goal of the loot objective.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LootGoal {
    pub key: String,
    pub name: String,
    pub per_player: i64,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct NpcKills {
    pub f0: i64,
    pub f4: i64,
    pub f1: f32,
    pub f1_vault: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Checkpoints {
    pub rooms: i64,
    pub high_from: u32,
    pub high_rooms: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Monoliths {
    pub count: i64,
    pub rooms: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Crowd {
    pub fraction: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PathMods {
    pub chance: Vec<(u32, f64)>,
    pub rows: Vec<PathMod>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PathMod {
    pub id: String,
    #[serde(default)]
    pub deco: Option<String>,
    pub weight: f64,
    #[serde(default)]
    pub mob_tag: Option<String>,
    /// How the tier's exits are marked ([`super::ground::Marker`]).
    #[serde(default)]
    pub marker: super::ground::Marker,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LairMods {
    pub from_depth: u32,
    pub rows: Vec<LairMod>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LairMod {
    pub id: String,
    pub deco: String,
    #[serde(default)]
    pub tag: Option<String>,
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Mutators {
    pub chance: f64,
    pub rows: Vec<Mutator>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Mutator {
    pub id: String,
    pub weight: f64,
    #[serde(default)]
    pub decos: Vec<String>,
    #[serde(default)]
    pub by_level: Vec<(u32, String)>,
}

impl Mutator {
    /// Its deco at `level`: its `by_level` step's, else one of its `decos` drawn.
    fn deco(&self, level: u32, draw: &mut Draw) -> Option<String> {
        let stepped = (self.by_level.iter().rev()).find(|(from, _)| *from <= level);
        if let Some((_, deco)) = stepped {
            return Some(deco.clone());
        }
        if self.decos.is_empty() {
            return None;
        }
        let at = usize::try_from(draw.next() % self.decos.len() as u64).unwrap_or(0);
        Some(self.decos[at].clone())
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Vault {
    pub every: u32,
    pub deco: String,
    pub tier_tag: u32,
    pub plain_tag: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BiomeRules {
    pub exclude_last: usize,
    pub family_weight: f64,
    pub family_from: u32,
}

/// A pool row: the prefab's name under `npc/delve/path/`, its `$DelvePathCreature_` suffix, its
/// grade (O, W, T or N).
pub type PoolRow = (String, String, String);

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BiomeRow {
    pub key: String,
    pub decor: String,
    #[serde(default)]
    pub random: Option<u32>,
    #[serde(default)]
    pub stepper: Option<u32>,
    #[serde(default = "one")]
    pub weight: f64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub family: bool,
    #[serde(default)]
    pub stepper_only: bool,
    #[serde(default)]
    pub event: bool,
    pub music: String,
    pub pool: Vec<PoolRow>,
    #[serde(default)]
    pub themed: Vec<String>,
    #[serde(default)]
    pub mini_boss: Option<String>,
}

/// A boss row: its name (the gateways'), its prefab under `npc/delve/boss/`, its class.
pub type BossRow = (String, String, String);

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Bosses {
    pub vault_themed: f64,
    pub generic: f64,
    pub themed: f64,
    pub mods: BossMods,
    pub rows: Vec<BossRow>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BossMods {
    pub normal: u32,
    pub vault: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BossNumbers {
    pub anchors: Vec<BossAnchor>,
    pub row_from: u32,
    pub row_factor: f32,
    pub untold: Vec<usize>,
    pub tag_factors: Vec<TagFactor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BossAnchor {
    pub level: u32,
    pub health: f64,
    pub outgoing: f64,
    pub stability: f64,
    pub speed: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct TagFactor {
    pub tag: String,
    pub health: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct KindDefaults {
    pub ability: String,
    pub melee_state: String,
    pub shoot_state: String,
    pub throw_state: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct SpawnEffect {
    pub effect: String,
    pub prefabs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ForcedRules {
    pub decor_location: i64,
    pub lair_location: i64,
    pub more: f64,
    pub less: f64,
    pub many: f64,
    pub expired_monster: String,
    pub expired_decor: String,
    pub expired_other: String,
    pub monster_locations: Vec<i64>,
}

impl ForcedRules {
    /// The notice of an entry of `location` spent.
    fn expiry(&self, location: i64) -> &str {
        if self.monster_locations.contains(&location) {
            &self.expired_monster
        } else if location == self.decor_location {
            &self.expired_decor
        } else {
            &self.expired_other
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use libretrv_store::{Store, WorldKind};

    use super::*;
    use crate::delves::DelveData;
    use crate::delves::births::{self, Birth};
    use crate::delves::service::ServiceChange;
    use crate::delves::types::SpawnForm;
    use crate::events::{EntityId, SessionId};
    use crate::test_rig::{account, class, flat_hub, palette, registry};
    use crate::{BlockCatalog, ClassCatalog, PlayerSeed, WorldContent, WorldFactory, WorldSpec};

    /// The 13 rooms of a tier at x `origin`: twelve 64-block cells, then the lair's.
    fn boxes(origin: i32) -> Vec<RoomBox> {
        (0..13)
            .map(|k| RoomBox {
                min: [origin + 64 * k, 0, 128],
                max: [origin + 64 * k + 64, 64, 192],
            })
            .collect()
    }

    /// A seeded private run from 23: the vault every third tier, the objective rotation, the mods
    /// per zone, 4 types × 3 rooms; its tier starts append f0 (`reset@13n`), replace f17 (f1 12)
    /// and f9, tell f2, f5, f6, f7 and f20 beside the record's music and lair cell, and move the
    /// players' depth; a plan is the same however it is reached; a path creature is born through
    /// `births::spawn`.
    #[test]
    fn a_seeded_run_plans_its_tiers_and_writes_them_to_its_service() {
        let data = &DelveData::builtin().plan;
        let run = Run {
            seed: 7,
            depth: 23,
            challenge: false,
            forced: Vec::new(),
        };
        let mut in_order = Plans::new(run.clone());
        let plans: Vec<TierPlan> = (0..9).map(|n| in_order.get(data, n).clone()).collect();
        assert_eq!(TierPlan::of(data, &run, 5, &plans[..5]), plans[5]);
        let vaults: Vec<u32> = plans
            .iter()
            .filter(|plan| plan.vault)
            .map(|plan| plan.n)
            .collect();
        assert_eq!(vaults, [2, 5, 8]);
        let other = Run {
            seed: 8,
            ..run.clone()
        };
        let mut other = Plans::new(other);
        assert!((0..9).any(|n| *other.get(data, n) != plans[n as usize]));
        // The ground's exit markers follow each tier's path mod: Chromacycled, NoChevrons, else
        // chevrons.
        let marks = marks(data, run.clone());
        let mut marked = Plans::new(run.clone());
        for n in 0..40 {
            let marker = match marked.get(data, n).path_mod.as_deref() {
                Some("SpeedBlocks") => crate::delves::ground::Marker::Chroma,
                Some("noChevrons") => crate::delves::ground::Marker::NoChevrons,
                _ => crate::delves::ground::Marker::Chevrons,
            };
            assert_eq!(marks(n), marker, "tier {n}");
        }
        for pair in plans.windows(2) {
            let mini = |plan: &TierPlan| matches!(plan.objective, Objective::KillMiniBoss { .. });
            assert!(mini(&pair[1]) || pair[0].objective.kind() != pair[1].objective.kind());
            assert_ne!(pair[0].biome, pair[1].biome);
            assert_ne!(pair[0].boss, pair[1].boss);
        }
        // Zones 1 and 2: one mod a type, a vault's 0 to 2, no Dark; zone 12 and up: 1 or 2, an
        // antumbral type and boss.
        let deep = Run {
            depth: 114,
            ..run.clone()
        };
        let mut deep = Plans::new(deep);
        let deep: Vec<TierPlan> = (0..6).map(|n| deep.get(data, n).clone()).collect();
        for plan in plans.iter().chain(&deep) {
            let dark = plan.level >= 12;
            for kind in plan.types.iter().filter(|kind| !kind.mini_boss) {
                let mods = kind.mods.len();
                let allowed = match (dark, plan.vault) {
                    (true, _) => (1..=2).contains(&mods),
                    (false, true) => mods <= 2,
                    (false, false) => mods == 1,
                };
                assert!(allowed, "{} at {}: {:?}", kind.name, plan.depth, kind.mods);
                assert!((3..=25).contains(&kind.count));
            }
            let antumbral = |mods: &[String]| mods.iter().any(|id| id == "delveAntumbral");
            assert_eq!(plan.types.iter().any(|kind| antumbral(&kind.mods)), dark);
            assert_eq!(antumbral(&plan.boss_mods), dark);
            assert_eq!(plan.types.len(), 4);
            assert_eq!(plan.rooms.len(), 12);
            if plan.types.iter().any(|kind| kind.mini_boss) {
                assert!(plan.types[0].mini_boss && plan.rooms[0] == 0 && plan.types[0].count == 1);
                continue;
            }
            for t in 0..4 {
                assert_eq!(plan.rooms.iter().filter(|&&r| r == t).count(), 3);
            }
            match plan.objective {
                Objective::Monoliths => {
                    let mut lead: Vec<usize> = [2, 5, 8, 11].map(|k| plan.rooms[k]).to_vec();
                    lead.sort_unstable();
                    assert_eq!(lead, [0, 1, 2, 3]);
                }
                Objective::NpcKills { f1, target } => {
                    let share = if plan.vault { 0.75 } else { 0.5 };
                    assert_eq!(f1, share);
                    assert_eq!(
                        target,
                        (f64::from(share) * f64::from(plan.path_count())).round() as i64
                    );
                }
                _ => {}
            }
        }

        // The run's world: its join takes f7, its tier starts write the plan.
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let content = Arc::new(WorldContent::new(blocks, classes));
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let alice = account(&mut store, 1);
        let mut order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice]);
        order.forced.clear();
        let world = registry
            .open_delve(&mut store, &order, 7, (0.0, 1_000))
            .unwrap();
        let joined = registry.join(&mut store, world, SessionId(1), PlayerSeed::new(alice));
        joined.unwrap();
        assert_eq!(registry.stats(SessionId(1)).unwrap().depth(), Some(23));
        let instance = registry.instance_mut(world).unwrap();
        let service = instance.delve.as_mut().unwrap().service_mut();
        service.set_entity(EntityId(41));
        let _ = service.take_deltas();

        start_tier(instance, 0, &boxes(0), 2_000);
        let delve = instance.delve.as_mut().unwrap();
        let state = delve.service().state().clone();
        let first = &plans[0];
        let row = first.biome_row(data).unwrap();
        assert_eq!(state.spawns, spawn_rows(first));
        assert_eq!(state.spawns[12].prefab, first.lair_entry());
        assert_eq!((state.rooms.count, state.rooms.rooms.len()), (12, 13));
        for (k, room) in state.rooms.rooms.iter().enumerate() {
            assert_eq!(
                (room.id, room.distance),
                (23 * 256 + k as i64, 12 - k as i64)
            );
            let creature = first
                .type_of(k)
                .map(|kind| format!("$DelvePathCreature_{}", kind.creature));
            assert_eq!(room.creature, creature.unwrap_or_default());
        }
        assert_eq!(state.deltaliths, decos(data, first));
        let scalars = &state.scalars;
        assert_eq!(scalars.tier_name, format!("$DelveTier_{}", first.biome));
        assert_eq!(
            (scalars.zone_level.as_str(), scalars.depth, scalars.index),
            ("$ZoneLevel_Adept", 23, 0)
        );
        let record = &state.tiers[0];
        assert_eq!(
            (record.path_start_ms, record.f9, &record.music),
            (2_000, [800, 32, 160], &row.music)
        );
        let told = delve.service_mut().take_deltas();
        let told: Vec<&ServiceChange> = told.iter().flat_map(|delta| &delta.changes).collect();
        assert!(told.iter().any(|change| matches!(change,
            ServiceChange::SpawnsAppended { count: 13, from: 0, rows } if rows.len() == 13)));

        for n in 1..=2 {
            start_tier(instance, n, &boxes(832 * n as i32), 3_000);
            let delve = instance.delve.as_mut().unwrap();
            let changes = delve.service_mut().take_deltas();
            let changes: Vec<&ServiceChange> =
                changes.iter().flat_map(|delta| &delta.changes).collect();
            let plan = &plans[n as usize];
            let count = 13 * (u64::from(n) + 1);
            assert!(changes.iter().any(|change| matches!(change,
                ServiceChange::SpawnsAppended { count: c, from, .. } if *c == count && *from == count - 13)));
            assert!(changes.iter().any(|change| matches!(change,
                ServiceChange::TiersAppended { count: c, from, .. } if *c == u64::from(n) + 1 && *from == u64::from(n))));
            assert!(changes.iter().any(|change| matches!(change,
                ServiceChange::Rooms(rooms) if rooms.count == 12 && rooms.rooms[0].id == i64::from(plan.depth) * 256)));
            assert!(
                changes
                    .iter()
                    .any(|change| matches!(change, ServiceChange::Deltaliths(_)))
            );
            let scalars = changes.iter().find_map(|change| match change {
                ServiceChange::Scalars(fields) => Some(fields),
                _ => None,
            });
            let scalars = scalars.unwrap();
            for field in [
                (2, SVal::Int(i64::from(n))),
                (5, SVal::Str(format!("$DelveTier_{}", plan.biome))),
                (7, SVal::Int(i64::from(plan.depth))),
                (20, SVal::Int(832 * i64::from(n))),
            ] {
                assert!(scalars.contains(&field), "{field:?} in {scalars:?}");
            }
            // f6 goes again only when the zone level changes (1 at 24 and 25).
            assert!(!scalars.iter().any(|(num, _)| *num == 6));
            let state = delve.service().state();
            let record = &state.tiers[n as usize];
            let music = &plan.biome_row(data).unwrap().music;
            assert_eq!(
                (record.tier, &record.music, record.path_start_ms),
                (i64::from(n), music, 3_000)
            );
            let vault = state
                .deltaliths
                .iter()
                .any(|deco| deco.ends_with("/lootlevel"));
            assert_eq!(vault, plan.vault);
        }
        assert_eq!(plan_of(instance, 5).as_ref(), Some(&plans[5]));

        // A path creature of tier 2 (the vault's), born through births::spawn.
        let vault = &plans[2];
        let birth = Birth::path(data, vault, 4).unwrap();
        let at = [32.5, 217.0, 31.5];
        let (mob, told) =
            births::spawn(instance, &birth, at, 0.0, SpawnForm::Asset, Instant::now());
        let view = told.iter().find_map(|out| match &out.event {
            WorldEvent::MobSpawned(view) if view.entity == mob => Some(view),
            _ => None,
        });
        let view = view.unwrap();
        let room = format!("delveRoom{}", 25 * 256 + 4);
        assert!(
            view.tags
                .ends_with(&[room, "Delve Objective".to_owned(), "tier2".to_owned()])
        );
        assert_eq!(view.level, Some(1));
        assert!(
            view.told
                .iter()
                .all(|&(stat, _)| stat != crate::combat::DARK)
        );
        let delve = view.delve.as_ref().unwrap();
        assert_eq!(
            (delve.form, delve.tier, delve.context),
            (SpawnForm::Asset, 2, 51)
        );
        let _ = registry
            .delve(world)
            .map(|delve| assert_eq!(delve.depth(), 25));
        assert_eq!(registry.stats(SessionId(1)).unwrap().depth(), Some(25));
    }
}
