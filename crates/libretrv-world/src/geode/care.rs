//! Critter care (G7b; plan §2 G7b, gap-1-9 §2-§4, gap-2-9 §6): what a cave critter does after its
//! birth (G7a) that the engine does not run whole. data/geode/care.yaml holds the omni tool's hit
//! and the server's loot tables ([`CareData`]).
//!
//! The engine runs every chain it can ([`Readiness::chain_ready`]): the cures' aoe, periodic,
//! splitter and heal, the killself delays, the dance, the omni tool's fuel delays. At a critter's
//! first tick care walks its own effects (its prefab's 0x140, the picks G7a drew, the lists in
//! them) for what G7a left off ([`CritterCare`]):
//! - an on-heal trigger (0x12C f15, the need's `gameplay_eventspawner_<need>`): when a heal takes
//!   its health from below f7 × its most to at least that, its list opens at the next tick
//!   (OBSERVED its killself 0.017-0.045 s after the heal); the tend;
//! - fuel tiers (0x1CE) whose chain drops from a server table (`plentiful_fuel_manager_tN`, fuel
//!   12): a level the pool's amount crossed up since the last tick opens its list (the last such
//!   level, or each with s1 f2; FACT `FUN_1406dea80`); the treasure. A fall puts nothing back;
//! - other fuel tiers (`gameplay_subduable_fuel_tN`, fuel 11) go on the engine, which follows each
//!   change of the pool, a rise and its fall in one frame too (OBSERVED B2 0→99→10000→0); their
//!   sound and the recovery the install lacks do nothing. The subdue stuns and kills nothing.
//!
//! Opening a list: each entry whose 0x1DE the critter meets, a ready chain through the engine
//! (cast by the critter, at the list's time), a 0x5C list in place or after its f10 (one running
//! delay of a path at a time, as the engine's held delay), and a drop naming no item (a 0x1D4 +
//! 0x4E, the server's table, FACT) rolled from care.yaml by its 0xD4 tags. Its cubes go to the
//! carer through G5's queue (`gather::drop_untagged`) at the list's time, its value tags'
//! `charge.points` (gathering.yaml) with them (`timed_loot::reliquary_xp`); a drop at once lands
//! at the next tick (the queue's). The rest is skipped (debug). The carer is the player whose chain
//! cast the critter's latest held effect (a cure's periodic, the omni's delay) or last pulsed it.
//!
//! The omni tool's pulse on a critter ([`omni_hit`]): `OnDamageDealt (critter, 0)` to its player,
//! care.yaml `omni_hit` on the critter as the player's hit (the engine adds no second while one is
//! pending), and the pulse's N-Charge cost. On another creature of the cave (a blastflower) the
//! pulse is the same `OnDamageDealt (0)` and cost, with no care (OBSERVED A1: a flower's 10 pulses
//! each answered with 0 damage and no health change; FACT the exe's entity hit, then the use's
//! cost). A critter that dies after its care began tells `CritterDied` to its carer ([`died`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{EffectDetail, Prefab, Prefabs, Readiness};
use libretrv_store::WorldId;
use serde::Deserialize;
use tracing::debug;

use super::events::{CareCause, CaveEvent};
use super::gather::DropRequest;
use crate::ability_entities::{EntitySpawn, root_of};
use crate::effects::Via;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::registry::Registry;

/// care.yaml (module docs).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CareData {
    /// Where the values come from.
    pub src: String,
    /// What an omni pulse applies to a critter.
    pub omni_hit: String,
    /// The server's tables, by the 0xD4 tag (`*` any text) of a lootspawn.
    pub tables: BTreeMap<String, Table>,
}

/// One server table (care.yaml `tables`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// Where its values come from.
    pub src: String,
    /// Its drops.
    #[serde(default)]
    pub drops: Vec<Row>,
    /// Its drops by the tier its tag's `*` names, in place of `drops`.
    #[serde(default)]
    pub tiers: BTreeMap<u8, Vec<Row>>,
}

/// One drop of a table.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// The item, its `*` the tag's.
    pub item: String,
    /// How many cubes, by weight.
    #[serde(default = "one_cube")]
    pub cubes: BTreeMap<u32, f64>,
    /// Each cube's count.
    #[serde(default = "one")]
    pub count: u32,
    /// The chance it drops at all.
    #[serde(default = "always")]
    pub chance: f64,
    /// What the cave is told of each cube.
    #[serde(default)]
    pub event: Option<Told>,
}

/// What the cave is told of a drop's cube.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Told {
    /// `CaveEvent::CacheSpawned`.
    Cache,
    /// `CaveEvent::EggFound`.
    Egg,
}

fn one_cube() -> BTreeMap<u32, f64> {
    BTreeMap::from([(1, 1.0)])
}

fn one() -> u32 {
    1
}

fn always() -> f64 {
    1.0
}

impl CareData {
    /// The table the tag `tag` names, with the text its key's `*` stood for.
    fn table(&self, tag: &str) -> Option<(&Table, String)> {
        let tag = tag.to_ascii_lowercase();
        self.tables.iter().find_map(|(key, table)| {
            let key = key.to_ascii_lowercase();
            let Some((head, tail)) = key.split_once('*') else {
                return (key == tag).then(|| (table, String::new()));
            };
            let wild = tag.strip_prefix(head)?.strip_suffix(tail)?;
            (!wild.is_empty()).then(|| (table, wild.to_owned()))
        })
    }
}

fn data() -> &'static CareData {
    &super::GeodeData::builtin().care
}

/// An on-heal trigger care holds for its critter.
#[derive(Debug, Clone, PartialEq)]
struct Heal {
    applies: String,
    share: f64,
    below: bool,
}

/// Fuel tiers care follows for its critter.
#[derive(Debug, Clone, PartialEq)]
struct Tiers {
    kind: u32,
    levels: Vec<(f32, Vec<String>)>,
    cumulative: bool,
    amount: f32,
}

/// What care holds of one critter (`Ents::critter_care`; module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CritterCare {
    /// Its prefab.
    prefab: String,
    heals: Vec<Heal>,
    tiers: Vec<Tiers>,
    /// The lists a heal crossing opens at the next tick, with the crossing's time.
    heard: Vec<(Instant, String)>,
    /// The delayed lists running, by path, with their ends.
    delays: Vec<(String, Instant)>,
    /// The ready chains a delayed list applies at their due.
    later: Vec<(Instant, String)>,
    /// Its carer.
    by: Option<SessionId>,
    /// How its care began.
    cause: Option<CareCause>,
    /// The rolls drawn for it.
    rolls: u64,
}

impl CritterCare {
    /// Its carer: the player whose chain cast its latest held effect, or who last pulsed it.
    #[must_use]
    pub fn by(&self) -> Option<SessionId> {
        self.by
    }

    /// How its care began, `None` before it did.
    #[must_use]
    pub fn cause(&self) -> Option<CareCause> {
        self.cause
    }
}

/// The mob `mob` died at `now`, `killer`'s player credited: a cared critter's `CritterDied`.
pub fn died(
    instance: &mut Instance,
    mob: EntityId,
    killer: Option<SessionId>,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = now;
    // Kept until its removal (`Entities::despawn`), so that care does not look at it again.
    let Some(care) = instance.sim.ents.critter_care.get(&mob) else {
        return Vec::new();
    };
    let (Some(cause), Some(by)) = (care.cause, care.by.or(killer)) else {
        return Vec::new();
    };
    let species = care.prefab.rsplit('/').next().unwrap_or_default();
    let species = species
        .strip_prefix("critter_")
        .unwrap_or(species)
        .to_owned();
    if let Some(cave) = instance.geode.as_mut() {
        cave.tell(by, CaveEvent::CritterDied { species, cause, by });
    }
    Vec::new()
}

/// The cave's care at `now` (module docs): a newborn critter's first look, then each cared
/// critter's heals, tiers and due lists.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_ref() else {
        return Vec::new();
    };
    let cared = &instance.sim.ents.critter_care;
    let fresh: Vec<EntityId> = (cave.spawners.critters())
        .map(|(id, _)| id)
        .filter(|id| !cared.contains_key(id) && instance.sim.ents.vitals.contains_key(id))
        .collect();
    let mut events = Vec::new();
    for id in fresh {
        events.extend(look(instance, id, now));
    }
    let ids: Vec<EntityId> = instance.sim.ents.critter_care.keys().copied().collect();
    for id in ids {
        let Some(mut care) = instance.sim.ents.critter_care.remove(&id) else {
            continue;
        };
        if instance.sim.ents.vitals.contains_key(&id) {
            follow(instance, (id, &mut care), now, &mut events);
            instance.sim.ents.critter_care.insert(id, care);
        }
    }
    events
}

/// The critter `id`'s first look (module docs): what care holds of its own effects.
fn look(instance: &mut Instance, id: EntityId, now: Instant) -> Vec<Outgoing> {
    let content = Arc::clone(instance.content());
    let Some(critter) = instance
        .geode()
        .and_then(|cave| cave.spawners.critter(id))
        .cloned()
    else {
        return Vec::new();
    };
    let mut care = CritterCare {
        prefab: critter.prefab.clone(),
        ..CritterCare::default()
    };
    let own = content.prefabs.get(&critter.prefab);
    let mut todo: Vec<String> =
        (own.and_then(|own| own.at_spawn.as_ref())).map_or_else(Vec::new, |at| at.effects.clone());
    todo.reverse();
    let mut events = Vec::new();
    let mut steps = 0;
    while let Some(path) = todo.pop() {
        steps += 1;
        if steps > 256 {
            break;
        }
        // G7a put on what the engine runs whole.
        if Readiness::of_chain(&path, &content.prefabs).chain_ready() {
            continue;
        }
        let Some(prefab) = content.prefabs.get(&path) else {
            continue;
        };
        if !meets(instance, id, prefab, now) {
            continue;
        }
        match prefab.effect.as_ref().map(|effect| &effect.detail) {
            Some(EffectDetail::Random(_)) => todo.extend(critter.drawn(&path).map(str::to_owned)),
            Some(EffectDetail::Apply(list)) if list.delay <= 0.0 && !list.to_owner => {
                todo.extend(list.effects.iter().rev().cloned());
            }
            Some(EffectDetail::Trigger(trigger)) if trigger.on_healed => care.heals.push(Heal {
                applies: trigger.applies.effect.clone(),
                share: trigger.health_share,
                below: true,
            }),
            Some(EffectDetail::FuelTiers(tiers)) if drops_from_table(&content.prefabs, &path) => {
                care.tiers.push(Tiers {
                    kind: tiers.kind,
                    levels: tiers.tiers.clone(),
                    cumulative: tiers.cumulative,
                    amount: instance.sim.fuel.amount(id, tiers.kind),
                });
            }
            Some(EffectDetail::FuelTiers(_)) => {
                events.extend(instance.apply_effect((id, id, None), &path, Via::Applier, now));
            }
            _ => debug!(effect = %path, "a critter's own effect care does not run"),
        }
    }
    instance.sim.ents.critter_care.insert(id, care);
    events
}

/// Whether the chain of `path` reaches a drop naming no item (a server table's).
fn drops_from_table(prefabs: &Prefabs, path: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut todo = vec![path.to_ascii_lowercase()];
    while let Some(path) = todo.pop() {
        if seen.len() > 256 || !seen.insert(path.clone()) {
            continue;
        }
        let Some(prefab) = prefabs.get(&path) else {
            continue;
        };
        let detail = prefab.effect.as_ref().map(|effect| &effect.detail);
        if matches!(detail, Some(EffectDetail::Drop(drop)) if drop.item.is_empty()) {
            return true;
        }
        let lower = |path: &str| path.to_ascii_lowercase();
        todo.extend(prefab.reaches().into_iter().map(lower));
        if let Some(tiers) = prefab.fuel_tiers() {
            let listed = tiers.tiers.iter().flat_map(|(_, list)| list);
            todo.extend(listed.map(|path| lower(path)));
        }
    }
    false
}

/// Whether the critter `id` meets `prefab`'s 0x1DE at `now`.
fn meets(instance: &Instance, id: EntityId, prefab: &Prefab, now: Instant) -> bool {
    (prefab.requirements.as_ref()).is_none_or(|needs| instance.sim.meets_all(id, needs, now))
}

/// One cared critter at `now` (module docs).
fn follow(
    instance: &mut Instance,
    (id, care): (EntityId, &mut CritterCare),
    now: Instant,
    events: &mut Vec<Outgoing>,
) {
    if let Some(session) = carer(instance, id) {
        care.by = Some(session);
    }
    let heard: Vec<String> = (care.heard.iter())
        .filter(|(at, _)| *at < now)
        .map(|(_, path)| path.clone())
        .collect();
    care.heard.retain(|(at, _)| *at >= now);
    for path in heard {
        care.cause.get_or_insert(CareCause::Tend);
        open(instance, (id, care), &[path], (now, now), 0, events);
    }
    if let Some(vitals) = instance.sim.ents.vitals.get(&id) {
        let (health, most) = (vitals.now(), vitals.max);
        for heal in &mut care.heals {
            let low = health < heal.share * most;
            if heal.below && !low {
                care.heard.push((now, heal.applies.clone()));
            }
            heal.below = low;
        }
    }
    let mut opened = Vec::new();
    for tiers in &mut care.tiers {
        let (old, new) = (tiers.amount, instance.sim.fuel.amount(id, tiers.kind));
        tiers.amount = new;
        let crossed = (tiers.levels.iter()).filter(|(level, _)| old < *level && *level <= new);
        let crossed: Vec<&Vec<String>> = crossed.map(|(_, list)| list).collect();
        if tiers.cumulative {
            opened.extend(crossed.into_iter().cloned());
        } else {
            opened.extend(crossed.last().map(|list| (*list).clone()));
        }
    }
    for list in opened {
        care.cause.get_or_insert(CareCause::Treasure);
        open(instance, (id, care), &list, (now, now), 0, events);
    }
    let due: Vec<String> = (care.later.iter())
        .filter(|(at, _)| *at <= now)
        .map(|(_, path)| path.clone())
        .collect();
    care.later.retain(|(at, _)| *at > now);
    for path in due {
        events.extend(instance.apply_effect((id, id, None), &path, Via::Applier, now));
    }
}

/// The player whose chain cast the critter `id`'s latest held effect.
fn carer(instance: &Instance, id: EntityId) -> Option<SessionId> {
    let sim = &instance.sim;
    let cast = sim.effects.on(id).filter(|effect| effect.caster != id);
    let by_player = cast.filter_map(|effect| {
        let (session, _) = sim.player_of(root_of(&sim.ents, effect.caster))?;
        Some((effect.start, session))
    });
    by_player
        .max_by_key(|(start, _)| *start)
        .map(|(_, session)| session)
}

/// Opens `paths` on the critter `id` at `now`, as of `due` (module docs).
fn open(
    instance: &mut Instance,
    (id, care): (EntityId, &mut CritterCare),
    paths: &[String],
    (now, due): (Instant, Instant),
    depth: u8,
    events: &mut Vec<Outgoing>,
) {
    if depth > 8 {
        return;
    }
    let content = Arc::clone(instance.content());
    for path in paths {
        let Some(prefab) = content.prefabs.get(path) else {
            continue;
        };
        if !meets(instance, id, prefab, now) {
            continue;
        }
        if Readiness::of_chain(path, &content.prefabs).chain_ready() {
            if due > now {
                care.later.push((due, path.clone()));
            } else {
                events.extend(instance.apply_effect((id, id, None), path, Via::Applier, now));
            }
            continue;
        }
        match prefab.effect.as_ref().map(|effect| &effect.detail) {
            Some(EffectDetail::Apply(list)) if !list.to_owner => {
                let delay = Duration::from_secs_f64(list.delay.max(0.0));
                if !delay.is_zero() {
                    care.delays.retain(|(_, end)| *end > now);
                    let running =
                        |(running, _): &(String, Instant)| running.eq_ignore_ascii_case(path);
                    if care.delays.iter().any(running) {
                        continue;
                    }
                    care.delays.push((path.clone(), due + delay));
                }
                let effects = list.effects.clone();
                open(
                    instance,
                    (id, care),
                    &effects,
                    (now, due + delay),
                    depth + 1,
                    events,
                );
            }
            Some(EffectDetail::Drop(drop)) if drop.item.is_empty() => {
                drop_table(instance, (id, care), prefab, due);
            }
            _ => debug!(effect = %path, "a critter's effect care does not run"),
        }
    }
}

/// The lootspawn `prefab`'s table rolled for the critter `id`, given at `due` (module docs).
fn drop_table(
    instance: &mut Instance,
    (id, care): (EntityId, &mut CritterCare),
    prefab: &Prefab,
    due: Instant,
) {
    let Some(at) = instance.sim.at(id, due) else {
        return;
    };
    let at = at.map(|v| v.floor() + 0.5);
    let seed = instance.geode().map_or(0, |cave| cave.seed);
    let charge = &super::GeodeData::builtin().gathering.charge.points;
    let points = (prefab.tags.iter())
        .filter_map(|tag| charge.iter().find(|(key, _)| key.eq_ignore_ascii_case(tag)))
        .map(|(_, points)| *points)
        .max();
    let mut told = Vec::new();
    for (table, wild) in prefab.tags.iter().filter_map(|tag| data().table(tag)) {
        let tier = wild.parse::<u8>().ok();
        let drops = tier
            .and_then(|tier| table.tiers.get(&tier))
            .unwrap_or(&table.drops);
        for drop in drops {
            let mut dice = Dice::of(seed, id, care.rolls);
            care.rolls += 1;
            if drop.chance < 1.0 && dice.unit() >= drop.chance {
                continue;
            }
            let Some(cubes) = dice.weighted(&drop.cubes) else {
                continue;
            };
            let item = drop.item.replace('*', &wild);
            for _ in 0..cubes {
                let request = DropRequest {
                    at,
                    item: item.clone(),
                    count: drop.count,
                    by: care.by,
                };
                super::gather::drop_untagged(instance, &request, due);
                match drop.event {
                    Some(Told::Cache) => told.push(CaveEvent::CacheSpawned),
                    Some(Told::Egg) => told.push(CaveEvent::EggFound {
                        prefab: item.clone(),
                    }),
                    None => {}
                }
            }
        }
    }
    let Some(by) = care.by else {
        return;
    };
    if let Some(points) = points.filter(|points| *points > 0) {
        super::timed_loot::reliquary_xp(instance, by, points, due);
    }
    if let Some(cave) = instance.geode.as_mut() {
        for event in told {
            cave.tell(by, event);
        }
    }
}

/// The rolls of one critter's drop (splitmix64 of the cave's seed, the critter and its count).
struct Dice(u64);

impl Dice {
    fn of(seed: u64, id: EntityId, roll: u64) -> Self {
        Self(seed ^ id.0.rotate_left(32) ^ roll.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        (crate::worldgen::mix(self.0) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A key of `weights` drawn by weight; `None` for no weight.
    fn weighted(&mut self, weights: &BTreeMap<u32, f64>) -> Option<u32> {
        let total: f64 = weights.values().map(|w| w.max(0.0)).sum();
        if total <= 0.0 {
            return None;
        }
        let mut roll = self.unit() * total;
        for (key, weight) in weights {
            roll -= weight.max(0.0);
            if roll < 0.0 {
                return Some(*key);
            }
        }
        weights.keys().next_back().copied()
    }
}

/// `session`'s omni pulse on the entity `target` at `now` (module docs): `None` when it is no
/// creature of its cave; nothing more for a dead one, one out of the tool's reach or a player
/// below 0 N-Charge. Only a critter takes care.
pub fn omni_hit(
    registry: &mut Registry,
    session: SessionId,
    target: EntityId,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let reach_pad = super::GeodeData::builtin().gathering.omni.reach_pad;
    let instance = registry.located_mut(session).ok()?;
    let critter = instance.geode()?.spawners.critter(target).is_some();
    if !critter && !instance.sim.ents.brain.contains_key(&target) {
        return None;
    }
    let omni = instance.content().omni?;
    let player = instance.sim.players.get(&session)?;
    let (entity, feet) = (player.entity, player.position);
    let alive = (instance.sim.ents.vitals.get(&target)).is_some_and(|vitals| vitals.now() > 0.0);
    let Some(at) = instance.sim.at(target, now).filter(|_| alive) else {
        return Some(Vec::new());
    };
    let reach = omni.max_range + reach_pad;
    let away = (at[0] - feet.x).powi(2) + (at[1] - feet.y).powi(2) + (at[2] - feet.z).powi(2);
    if away > reach * reach || super::ncharge::current(instance, session) < 0.0 {
        return Some(Vec::new());
    }
    let dealt = WorldEvent::NothingDealt {
        attacker: entity,
        target,
    };
    let mut events = vec![Outgoing::new(session, dealt)];
    if critter {
        let hit = &data().omni_hit;
        events.extend(instance.apply_effect((target, entity, None), hit, Via::Hit, now));
        if let Some(care) = instance.sim.ents.critter_care.get_mut(&target) {
            care.by = Some(session);
        }
    }
    let cost = f64::from(omni.use_cost).ceil();
    events.extend(super::ncharge::nc_change(instance, session, -cost, now));
    Some(events)
}

/// What the cave `world`'s players are told when `by`'s player throws `prefab` at `at` at `now`:
/// its spawn as that player's (a cure's aoe spawner, for G10b's throws and the tests).
pub fn spawn_in(
    registry: &mut Registry,
    world: WorldId,
    prefab: &str,
    at: [f32; 3],
    by: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(instance) = registry.instance_mut(world) else {
        return Vec::new();
    };
    let Some(caster) = instance.sim.players.get(&by).map(|player| player.entity) else {
        return Vec::new();
    };
    let (sim, blocks) = instance.sim_and_blocks();
    sim.spawn_at(&blocks, EntitySpawn::new(prefab, at, caster), now, 0)
}

/// The effect `prefab` on the creature `holder` of the cave `world` as `by`'s player's hit at
/// `now` (a module tool's, for G10a and the tests): what the players are told.
pub fn apply_in(
    registry: &mut Registry,
    world: WorldId,
    prefab: &str,
    (holder, by): (EntityId, SessionId),
    now: Instant,
) -> Vec<Outgoing> {
    let Some(instance) = registry.instance_mut(world) else {
        return Vec::new();
    };
    let Some(caster) = instance.sim.players.get(&by).map(|player| player.entity) else {
        return Vec::new();
    };
    instance.apply_effect((holder, caster, None), prefab, Via::Hit, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn care_yaml_names_its_tables_by_tag() {
        let care = data();
        assert!(care.omni_hit.ends_with("omni_tool_fuel_apply_delay"));
        let (tend, wild) = care.table("geodecritterloot_T1").unwrap();
        assert_eq!((tend.drops.len(), wild.as_str()), (2, "1"));
        let (egg, wild) = care.table("critter_froleek_egg_chance").unwrap();
        assert_eq!(
            egg.drops[0].item.replace('*', &wild),
            "item/egg/family/froleek"
        );
        let (batch, wild) = care.table("plentifulGeodeCritter_T3").unwrap();
        let tier = &batch.tiers[&wild.parse::<u8>().unwrap()];
        assert_eq!((tier[0].count, tier[0].cubes.clone()), (5, one_cube()));
        assert!(care.table("reliquaryxplegendary").is_none());
        assert!(care.tables.values().all(|table| !table.src.is_empty()));
    }
}
