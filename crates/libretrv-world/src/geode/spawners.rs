//! A cave's spawners and the creatures they bear (G7a; plan §2 G7a, gap-2-1 §0-§6, gap-1-6 §1-§2,
//! gap-1-9 §0, §5). data/geode/spawners.yaml holds the numbers ([`SpawnersData`]).
//!
//! - Each of the cave's spawner sites (G3's `CaveSites::spawners`) keeps a day stamp, 0 until a
//!   player first comes within `activation_r` of it (3D, from the feet). Today is 1 + the world
//!   day, `floor((w + offset_s) / s)`, w the cave's clock (`now − Cave::created`) less `lag_ms`.
//! - Every `check_ms`, and at once from a joining player's arrival ([`first_check`]), each
//!   spawner within reach of a player and stamped before today takes today's stamp; then, where no
//!   live creature (`creature_prefix`) stands within `exclusion_r` of it (3D), it rolls its
//!   family's chance, `first` for a spawner never stamped, else `reroll`. A blocked or failed roll
//!   waits for the next day. There is no cap.
//! - A birth stands on a random standable cell (a walkable block under `clearance` open cells)
//!   within `place.chebyshev` (x, z) and `place.dy` of the spawner's cell, at x + 0.5, the block's
//!   top + `y_above_top`, z + 0.5. A flower is born through G6's `flowers::spawn`, a critter by
//!   [`bear_critter`].
//! - A critter's birth: its prefab's stats with the data's birth stats over them (those that differ
//!   told), its most `critter.max_health`, the tag `tierN` of its place's tier (which the
//!   `gameplay_maxhealth_tN` requirements read), and its own effects (its prefab's 0x140) on it
//!   before its spawn: those the engine runs whole go on as they are; a random pick the engine
//!   does not run (its need, its polymorph) is drawn here and a list is opened, the draws kept
//!   ([`Critter`]). It is then at `critter.born_hp` (or what its effects healed it to), and the
//!   players who see it are shown it as a newcomer is (`Instance::shown_mob`): its own-prefab
//!   spawn, its activation and its effects. A joining player is shown the births of its arrival
//!   with the other live mobs (trvd's `show_mobs`), not twice.
//! - Creatures never despawn: the column view removes them at view exit and sends them whole again
//!   at entry (`Instance::shown_mob`), so [`first_sent`] and [`view_parts`] add nothing.
//!
//! Cost: the sites are indexed by 64-block slot at the first check; a check looks at the 27 slots
//! around each player and tests the stamp of each site there, and grids the live creatures once
//! only when some site is due.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{EffectDetail, Prefab, Readiness};
use serde::Deserialize;
use tracing::debug;

use super::tiers::SLOT_EDGE;
use crate::block_kinds::CellClass;
use crate::combat::CombatStats;
use crate::delves::births::DelveBirth;
use crate::delves::events::Part;
use crate::delves::types::SpawnForm;
use crate::effects::{SpawnRequest, Via};
use crate::events::{EntityId, Outgoing, SessionId};
use crate::geom::BlockPos;
use crate::instance::{Instance, Vitals};
use crate::mobs::MobSeed;
use crate::mobs::sheet::FIRST_EFFECT_KEY;
use crate::stats::{MAX_HEALTH, STAT_COUNT};

/// data/geode/spawners.yaml (G7a). Its file holds each value's source.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct SpawnersData {
    pub src: String,
    pub activation_r: f32,
    pub exclusion_r: f32,
    pub creature_prefix: String,
    pub check_ms: u64,
    pub day: Day,
    pub place: Place,
    pub chance: Chances,
    pub critter: CritterData,
}

/// spawners.yaml `day`: the world day and how late its change applies.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Day {
    pub s: f64,
    pub offset_s: f64,
    pub lag_ms: u64,
}

/// spawners.yaml `place`: where a birth stands.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Place {
    pub chebyshev: i32,
    pub dy: [i32; 2],
    pub y_above_top: f32,
    pub clearance: i32,
}

/// spawners.yaml `chance`: a family's chance at its first roll and at a later day's.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Chances {
    pub first: Family,
    pub reroll: Family,
}

/// A chance by family.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Family {
    pub flower: f64,
    pub critter: f64,
}

/// spawners.yaml `critter`: a critter's birth.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CritterData {
    pub born_hp: f64,
    pub max_health: f64,
    #[serde(default)]
    pub max_health_of: BTreeMap<String, f64>,
    pub tier_tag: String,
    pub need: String,
}

fn data() -> &'static SpawnersData {
    &super::GeodeData::builtin().spawners
}

/// A critter a spawner bore, for the care and the loot that follow (G7b).
#[derive(Debug, Clone, PartialEq)]
pub struct Critter {
    /// Its prefab.
    pub prefab: String,
    /// Its place's tier at its birth, its `tierN` tag.
    pub tier: u8,
    /// Each random pick of its own effects drawn here: the pick's prefab and the entry drawn.
    pub draws: Vec<(String, String)>,
}

impl Critter {
    /// The entry drawn for the pick `chooser`, if it was drawn here.
    #[must_use]
    pub fn drawn(&self, chooser: &str) -> Option<&str> {
        let draw = self
            .draws
            .iter()
            .find(|(pick, _)| pick.eq_ignore_ascii_case(chooser));
        draw.map(|(_, entry)| entry.as_str())
    }

    /// Its need: what `critter.need` drew (`gameplay_hungry`, ...).
    #[must_use]
    pub fn need(&self) -> Option<&str> {
        self.drawn(&data().critter.need)
    }
}

/// A cave's spawners at run time (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spawners {
    /// Each site's day stamp, as `CaveSites::spawners` lists them; empty before the first check.
    stamps: Vec<u32>,
    /// The sites by 64-block slot.
    slots: HashMap<[i32; 3], Vec<usize>>,
    /// The draws' state (splitmix64 of a counter, from the cave's seed).
    dice: u64,
    /// When the next check is due.
    next: Option<Instant>,
    /// The critters born here that live, by entity.
    critters: BTreeMap<EntityId, Critter>,
}

impl Spawners {
    /// Each site's day stamp, in `CaveSites::spawners` order (empty before the first check).
    #[must_use]
    pub fn stamps(&self) -> &[u32] {
        &self.stamps
    }

    /// The critter `entity`, if one born here lives.
    #[must_use]
    pub fn critter(&self, entity: EntityId) -> Option<&Critter> {
        self.critters.get(&entity)
    }

    /// The critters born here that lived at the last check, by entity.
    pub fn critters(&self) -> impl Iterator<Item = (EntityId, &Critter)> {
        self.critters.iter().map(|(&id, critter)| (id, critter))
    }
}

/// Adds `sites` to the cave `world`'s spawner sites (a test's, a later unit's); `false` outside a
/// cave.
pub fn add_sites(
    registry: &mut crate::Registry,
    world: libretrv_store::WorldId,
    sites: Vec<super::ground::sites::SpawnerSite>,
) -> bool {
    let Some(cave) = registry.instance_mut(world).and_then(Instance::geode_mut) else {
        return false;
    };
    cave.sites.spawners.extend(sites);
    true
}

/// [`bear_critter`] in the cave `world` of `registry`.
pub fn bear_in(
    registry: &mut crate::Registry,
    world: libretrv_store::WorldId,
    prefab: &str,
    (at, yaw): ([f32; 3], f32),
    tier: u8,
    now: Instant,
) -> (Option<EntityId>, Vec<Outgoing>) {
    match registry.instance_mut(world) {
        Some(instance) => bear_critter(instance, prefab, (at, yaw), tier, now),
        None => (None, Vec::new()),
    }
}

/// The prefabs the caves' spawners bear, every cave's flowers and critters (cave_x.yaml
/// `spawners`), for the content to read with their chains.
#[must_use]
pub fn creature_prefabs() -> Vec<String> {
    let caves = super::GeodeData::builtin().caves.iter();
    let mut paths: Vec<String> = caves
        .flat_map(|cave| {
            let rule = &cave.spawners;
            let critters = rule.critters.species.keys();
            let critters = critters.map(|name| format!("{}{name}", rule.critters.prefix));
            std::iter::once(rule.flowers.prefab.clone()).chain(critters)
        })
        .filter(|path| !path.is_empty())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// `session`'s player joined at `now`: the spawners near its arrival, before it moves. Its own
/// births go to it with the other live mobs (module docs).
pub fn first_check(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    let from = [player.position.to_array()];
    let mut events = check(instance, &from, now);
    events.retain(|out| out.to != session);
    events
}

/// `session`'s player moved to `to` at `now`: nothing until the next check.
pub fn moved(
    instance: &mut Instance,
    session: SessionId,
    to: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let _ = (instance, session, to, now);
    Vec::new()
}

/// `entity` first sent to `session`: nothing, a creature's send being whole (module docs).
pub fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) -> Vec<Outgoing> {
    let _ = (instance, entity, session);
    Vec::new()
}

/// The parts of a creature's device send: none (module docs).
#[must_use]
pub fn view_parts(instance: &Instance, entity: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let _ = (instance, entity, awake, woke);
    Vec::new()
}

/// The spawners' clock at `now`: every `check_ms`, a check from every player in play.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_mut() else {
        return Vec::new();
    };
    let state = &mut cave.spawners;
    if state.next.is_some_and(|next| now < next) {
        return Vec::new();
    }
    state.next = Some(now + Duration::from_millis(data().check_ms));
    let live = &instance.sim.ents;
    state
        .critters
        .retain(|id, _| live.brain.contains_key(id) && !live.dead(*id));
    let players = instance
        .sim
        .players
        .values()
        .filter(|player| player.in_play());
    let from: Vec<[f32; 3]> = players.map(|player| player.position.to_array()).collect();
    if from.is_empty() {
        return Vec::new();
    }
    check(instance, &from, now)
}

/// A site due its roll: where, what, whether never stamped before, and its tier.
struct Due {
    pos: [f32; 3],
    prefab: String,
    flower: bool,
    first: bool,
    tier: u8,
}

/// The check from the feet `from` at `now` (module docs): the stamps, then each due site's roll.
fn check(instance: &mut Instance, from: &[[f32; 3]], now: Instant) -> Vec<Outgoing> {
    let data = data();
    let Some(cave) = instance.geode.as_mut() else {
        return Vec::new();
    };
    let today = today(data, now.saturating_duration_since(cave.created));
    let state = &mut cave.spawners;
    if state.stamps.len() != cave.sites.spawners.len() {
        index(state, &cave.sites.spawners, cave.seed);
    }
    let reach = data.activation_r;
    let mut due = BTreeSet::new();
    for &feet in from {
        let slot = slot_of(feet);
        let around =
            (-1..=1).flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| [x, y, z])));
        for step in around {
            let at = [slot[0] + step[0], slot[1] + step[1], slot[2] + step[2]];
            for &site in state.slots.get(&at).map_or(&[][..], Vec::as_slice) {
                if state.stamps[site] < today
                    && distance(feet, cave.sites.spawners[site].pos) <= reach
                {
                    due.insert((site, state.stamps[site] == 0));
                    state.stamps[site] = today;
                }
            }
        }
    }
    if due.is_empty() {
        return Vec::new();
    }
    let due: Vec<Due> = (due.into_iter())
        .map(|(site, first)| {
            let site = &cave.sites.spawners[site];
            Due {
                pos: site.pos,
                prefab: site.prefab.clone(),
                flower: site.flower,
                first,
                tier: cave.tiers.tier_of(site.pos),
            }
        })
        .collect();
    let mut dice = Draws(state.dice);
    let mut near = Creatures::of(instance, data, now);
    let mut events = Vec::new();
    for site in due {
        if near.within(site.pos, data.exclusion_r) {
            continue;
        }
        let chances = if site.first {
            &data.chance.first
        } else {
            &data.chance.reroll
        };
        let chance = if site.flower {
            chances.flower
        } else {
            chances.critter
        };
        if dice.unit() >= chance {
            continue;
        }
        let Some(at) = place(instance, site.pos, &data.place, &mut dice) else {
            continue;
        };
        let yaw = (dice.unit() * std::f64::consts::TAU) as f32;
        let (born, told) = if site.flower {
            super::flowers::spawn(instance, &site.prefab, at, yaw, now)
        } else {
            bear(instance, &site.prefab, (at, yaw), site.tier, &mut dice, now)
        };
        if born.is_some() {
            near.add(at);
            events.extend(told);
        }
    }
    if let Some(cave) = instance.geode.as_mut() {
        cave.spawners.dice = dice.0;
    }
    events
}

/// 1 + the world day at the cave's clock `w`, its change `lag_ms` late.
fn today(data: &SpawnersData, w: Duration) -> u32 {
    let w = w
        .saturating_sub(Duration::from_millis(data.day.lag_ms))
        .as_secs_f64();
    let day = ((w + data.day.offset_s) / data.day.s).floor();
    1 + day.clamp(0.0, f64::from(u32::MAX - 1)) as u32
}

/// The sites `sites` indexed by slot, a new one stamped 0, and the draws seeded from `seed` at
/// the first.
fn index(state: &mut Spawners, sites: &[super::ground::sites::SpawnerSite], seed: u64) {
    if state.stamps.is_empty() {
        state.dice = crate::worldgen::mix(seed ^ 0x5EED_0F5B_A77E_2500);
    }
    state.stamps.resize(sites.len(), 0);
    state.slots.clear();
    for (k, site) in sites.iter().enumerate() {
        state.slots.entry(slot_of(site.pos)).or_default().push(k);
    }
}

/// The 64-block slot of `p`.
fn slot_of(p: [f32; 3]) -> [i32; 3] {
    p.map(|v| (v.floor() as i32).div_euclid(SLOT_EDGE))
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// The live creatures of the caves (`creature_prefix`), gridded by the exclusion's radius.
struct Creatures {
    edge: f32,
    cells: HashMap<[i32; 3], Vec<[f32; 3]>>,
}

impl Creatures {
    fn of(instance: &Instance, data: &SpawnersData, now: Instant) -> Self {
        let mut grid = Self {
            edge: data.exclusion_r.max(1.0),
            cells: HashMap::new(),
        };
        let prefix = data.creature_prefix.as_bytes();
        let ents = &instance.sim.ents;
        for (&id, mind) in &ents.brain {
            let kind = mind.view.kind.as_bytes();
            if !ents.dead(id)
                && kind.len() >= prefix.len()
                && kind[..prefix.len()].eq_ignore_ascii_case(prefix)
            {
                grid.add(mind.ai.position(now));
            }
        }
        grid
    }

    fn cell(&self, p: [f32; 3]) -> [i32; 3] {
        p.map(|v| (v / self.edge).floor() as i32)
    }

    fn add(&mut self, p: [f32; 3]) {
        self.cells.entry(self.cell(p)).or_default().push(p);
    }

    /// Whether one stands within `r` (at most the grid's edge) of `p`.
    fn within(&self, p: [f32; 3], r: f32) -> bool {
        let [x, y, z] = self.cell(p);
        let around = (-1..=1).flat_map(|dx| {
            (-1..=1).flat_map(move |dy| (-1..=1).map(move |dz| [x + dx, y + dy, z + dz]))
        });
        around
            .filter_map(|cell| self.cells.get(&cell))
            .flatten()
            .any(|&q| distance(p, q) <= r)
    }
}

/// The draws: splitmix64 of a counter (ours).
struct Draws(u64);

impl Draws {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        crate::worldgen::mix(self.0)
    }

    /// A number in 0 to 1.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The index of one of `weights` drawn by weight; `None` for no weight.
    fn weighted(&mut self, weights: &[f32]) -> Option<usize> {
        let total: f64 = weights.iter().map(|w| f64::from(w.max(0.0))).sum();
        if total <= 0.0 {
            return None;
        }
        let mut roll = self.unit() * total;
        for (k, w) in weights.iter().enumerate() {
            roll -= f64::from(w.max(0.0));
            if roll < 0.0 {
                return Some(k);
            }
        }
        weights.iter().rposition(|w| *w > 0.0)
    }
}

/// A random standable place near the spawner at `site` (module docs); `None` for none.
fn place(instance: &Instance, site: [f32; 3], place: &Place, dice: &mut Draws) -> Option<[f32; 3]> {
    let [x, y, z] = site.map(|v| v.floor() as i32);
    let blocks = instance.blocks();
    let mut reader = blocks.class_reader();
    let open = |class: CellClass| matches!(class, CellClass::Free | CellClass::BulletsOnly);
    let (c, [low, high]) = (place.chebyshev, place.dy);
    let mut cells = Vec::new();
    for dx in -c..=c {
        for dz in -c..=c {
            for dy in low..=high {
                let feet = BlockPos::new(x + dx, y + dy, z + dz);
                let below = BlockPos::new(feet.x, feet.y - 1, feet.z);
                if reader.class_at(below) != CellClass::WalkSolid {
                    continue;
                }
                let clear = (0..place.clearance.max(1))
                    .all(|k| open(reader.class_at(BlockPos::new(feet.x, feet.y + k, feet.z))));
                if clear {
                    cells.push(feet);
                }
            }
        }
    }
    let pick = cells.get(usize::try_from(dice.next() % (cells.len().max(1) as u64)).ok()?)?;
    Some([
        pick.x as f32 + 0.5,
        pick.y as f32 + place.y_above_top,
        pick.z as f32 + 0.5,
    ])
}

/// A critter of `prefab` born at `at` facing `yaw` (radians) in `instance`, a cave's world, its
/// place's tier `tier`, at `now` (module docs): its entity and what the players who see it are
/// told. `None` outside a cave or for a prefab the content lacks.
pub fn bear_critter(
    instance: &mut Instance,
    prefab: &str,
    (at, yaw): ([f32; 3], f32),
    tier: u8,
    now: Instant,
) -> (Option<EntityId>, Vec<Outgoing>) {
    let Some(cave) = instance.geode.as_mut() else {
        return (None, Vec::new());
    };
    let mut dice = Draws(cave.spawners.dice);
    let born = bear(instance, prefab, (at, yaw), tier, &mut dice, now);
    if let Some(cave) = instance.geode.as_mut() {
        cave.spawners.dice = dice.0;
    }
    born
}

/// [`bear_critter`] with the draws `dice`.
fn bear(
    instance: &mut Instance,
    prefab: &str,
    (at, yaw): ([f32; 3], f32),
    tier: u8,
    dice: &mut Draws,
    now: Instant,
) -> (Option<EntityId>, Vec<Outgoing>) {
    let content = Arc::clone(instance.content());
    let Some(own) = content
        .prefabs
        .get(prefab)
        .filter(|_| instance.geode.is_some())
    else {
        return (None, Vec::new());
    };
    let critter = &data().critter;
    let most = critter
        .max_health_of
        .get(&own.path)
        .copied()
        .unwrap_or(critter.max_health);
    let kind = crate::delves::births::kind(&content, own);
    let mut seed = MobSeed::new(own.path.clone(), &content.data, most).with_kind(&kind);
    // Its prefab's stats with the birth stats over them, those that differ told (as a delve
    // birth's, `delves::births::seed`).
    let held = |stat: usize| {
        own.stats
            .as_deref()
            .and_then(|own| own.get(stat).copied())
            .unwrap_or(0.0)
    };
    let mut values: [f32; STAT_COUNT] = std::array::from_fn(held);
    let born_stats = content.data.birth_stats().iter();
    let born_stats =
        born_stats.filter_map(|(&stat, &value)| Some((usize::try_from(stat).ok()?, value)));
    for (stat, value) in born_stats.filter(|(stat, _)| *stat < STAT_COUNT) {
        values[stat] = value;
    }
    values[MAX_HEALTH] = most as f32;
    seed.told = (0..STAT_COUNT)
        .filter(|&stat| values[stat] != held(stat))
        .collect();
    seed.stats = CombatStats::from_values(values);
    seed.health = Some(critter.born_hp.min(most));
    seed.tags = vec![format!("{}{tier}", critter.tier_tag)];
    seed.delve = Some(Box::new(own_prefab_birth()));
    // It stands where it is placed, the block's top + `y_above_top` (gap-1-6 §2.3).
    (seed.ai.birth_rise, seed.ai.birth_drop) = (0.0, 0.0);
    let home = at.map(|v| v.floor() as i32);
    let view = instance.born(&seed, at, home, yaw, now);
    let id = view.entity;
    let (draws, spawns) = own_effects(instance, id, own, dice, now);
    // At its birth's health, or what its effects healed it to; its effects' mods in its spawn.
    let sim = &mut instance.sim;
    if let (Some(mind), Some(vitals)) = (sim.ents.brain.get_mut(&id), sim.ents.vitals.get_mut(&id))
    {
        let health = vitals.now().max(critter.born_hp).min(vitals.max);
        *vitals = Vitals::born(health, vitals.max).unwrap_or(*vitals);
        mind.view.health = critter.born_hp.min(vitals.max);
        let mods = mind.sheet.entries().range(FIRST_EFFECT_KEY..);
        mind.view.mods = mods.map(|(key, entry)| (*key, entry.clone())).collect();
    }
    sim.admit_near(id, view.position);
    let seers: Vec<SessionId> = (sim.players.keys().copied())
        .filter(|&session| sim.sights.sees(session, id))
        .collect();
    let shown = instance.shown_mob(id, now);
    let mut events: Vec<Outgoing> = (seers.iter())
        .flat_map(|&to| {
            shown
                .iter()
                .map(move |event| Outgoing::new(to, event.clone()))
        })
        .collect();
    events.extend(instance.run_spawns(spawns, now));
    if let Some(cave) = instance.geode.as_mut() {
        let born = Critter {
            prefab: own.path.clone(),
            tier,
            draws,
        };
        cave.spawners.critters.insert(id, born);
    }
    (Some(id), events)
}

/// The own-prefab asset form a cave creature's spawn goes out in (trvd's `delve_mob_birth`): the
/// delves' asset birth, with no tier, Dark or spawn effects of a delve's.
#[must_use]
pub fn own_prefab_birth() -> DelveBirth {
    DelveBirth {
        form: SpawnForm::Asset,
        tier: 0,
        dark: 0.0,
        context: 0,
        effects: Vec::new(),
    }
}

/// The mob `id`'s own effects, its prefab `own`'s 0x140, on it before its spawn (module docs):
/// the picks drawn and the spawns they asked for.
fn own_effects(
    instance: &mut Instance,
    id: EntityId,
    own: &Prefab,
    dice: &mut Draws,
    now: Instant,
) -> (Vec<(String, String)>, Vec<SpawnRequest>) {
    let content = Arc::clone(instance.content());
    let mut todo: Vec<String> = own
        .at_spawn
        .as_ref()
        .map_or_else(Vec::new, |at| at.effects.clone());
    todo.reverse();
    let (mut draws, mut spawns) = (Vec::new(), Vec::new());
    // Depth first, in order, a bounded walk.
    let mut steps = 0;
    while let Some(path) = todo.pop() {
        steps += 1;
        if steps > 256 {
            break;
        }
        if Readiness::of_chain(&path, &content.prefabs).chain_ready() {
            let applied = instance.sim.apply((id, id, None), &path, Via::Applier, now);
            spawns.extend(applied.spawns);
            continue;
        }
        let Some(prefab) = content.prefabs.get(&path) else {
            continue;
        };
        let meets = (prefab.requirements.as_ref())
            .is_none_or(|needs| instance.sim.meets_all(id, needs, now));
        let detail = prefab.effect.as_ref().map(|effect| &effect.detail);
        match detail {
            Some(EffectDetail::Random(random)) if meets => {
                let weights: Vec<f32> = random.entries.iter().map(|(_, w)| *w).collect();
                if let Some(k) = dice.weighted(&weights) {
                    let entry = random.entries[k].0.clone();
                    draws.push((path.clone(), entry.clone()));
                    todo.push(entry);
                }
            }
            Some(EffectDetail::Apply(list)) if meets && list.delay <= 0.0 && !list.to_owner => {
                todo.extend(list.effects.iter().rev().cloned());
            }
            _ => debug!(effect = %path, "a cave creature's own effect the engine does not run"),
        }
    }
    (draws, spawns)
}
