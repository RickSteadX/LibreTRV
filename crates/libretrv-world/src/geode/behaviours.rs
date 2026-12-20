//! Runs the critters' species behaviours: their brains and what their own prefabs do.

use std::time::Instant;

use libretrv_content::Install;
use libretrv_content::binfab;
use libretrv_content::tables::{
    Applies, DamageInfo, EffectDetail, Filter, PLACEMENT_COMPONENT, PlaceableItems, Prefab,
    Prefabs, PutBlock, Readiness,
};

use crate::ability_entities::finder;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::{Hit, Instance, Sim};
use crate::mobs::{Critter, Escape, Idle, WANDER_RADIUS, WANDER_TURNS, WANDER_WALKS};

/// The tag every critter's prefab holds (the nine critters and
/// `behavior_howlug_baby`, and no other creature).
pub const CRITTER_TAG: &str = "noMilkGeodeCritter";

/// The finder class that is no filter and no sort in a cave.
pub const NULL_CLASS: &str = "null";

/// A `skittish` brain's idlewander: {radius 0.002, walks 0, turns 1}.
const SKITTISH_IDLE: [f32; 3] = [0.002, 0.0, 1.0];

/// A `wanderer` brain's idlewander radius where its 0xDE f2 is left out; its {radius, walks,
/// turns} are its 0xDE {f2, f1, f0} (captured: the jelotl's full58 params {8.0, 0.25,
/// 0.0}, its prefab's f2 an f32 8.0).
const WANDERER_RADIUS: f32 = 8.0;

/// The walking pace a brain holds where its 0x56 leaves f12 out (the schema's default).
const IDLE_PACE: f32 = 0.3;

/// What a critter's hit on a player that deals nothing tells it (`grazed`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CritterEvent {
    /// `critter`'s chain touched `victim`, pushing it by `push`.
    Grazed {
        /// The player.
        victim: EntityId,
        /// The critter whose chain it was.
        critter: EntityId,
        /// The push, `None` for none.
        push: Option<[f32; 3]>,
    },
}

/// Whether `prefab` is a critter's.
#[must_use]
pub fn is_critter(prefab: &Prefab) -> bool {
    prefab
        .tags
        .iter()
        .any(|tag| tag.eq_ignore_ascii_case(CRITTER_TAG))
}

/// The brain of a critter of `prefab`.
#[must_use]
pub fn critter_of(prefab: &Prefab) -> Critter {
    let pace = prefab.idle_pace.unwrap_or(IDLE_PACE);
    let idle = |[radius, walks, turns]: [f32; 3]| Idle {
        radius,
        walks,
        turns,
        pace,
    };
    match prefab.behaviour.as_ref() {
        Some(brain) if brain.is("skittish") => {
            let escape = Escape {
                radius: prefab.search.unwrap_or(0.0),
                run: prefab.run_pace.unwrap_or(pace),
            };
            Critter::new(idle(SKITTISH_IDLE), Some(escape))
        }
        Some(brain) if brain.is("wanderer") => {
            let radius = brain.wide.unwrap_or(WANDERER_RADIUS);
            Critter::new(idle([radius, brain.reach, brain.near]), None)
        }
        _ => Critter::new(idle([WANDER_RADIUS, WANDER_WALKS, WANDER_TURNS]), None),
    }
}

/// Whether the chain from `path` runs in a cave: the engine's whole, or but for its finders'
/// [`NULL_CLASS`].
#[must_use]
pub fn runs(path: &str, prefabs: &Prefabs) -> bool {
    let mut ready = Readiness::of_chain(path, prefabs);
    ready
        .unknown_classes
        .retain(|class| !class.eq_ignore_ascii_case(NULL_CLASS));
    ready.chain_ready()
}

/// Whether a finder's filter class `name` passes every candidate in `sim`'s world: the
/// [`NULL_CLASS`] in a cave's.
pub(crate) fn passes_all(sim: &Sim, name: &str) -> bool {
    sim.world_type == super::WORLD_TYPE && name.eq_ignore_ascii_case(NULL_CLASS)
}

/// The targets of a 0x108 fire of `holder` in a cave whose applied effect has a finder of the
/// [`NULL_CLASS`]. They are that finder's, about the holder, with the holder kept. `None` for
/// any other fire, which finds as the engine's.
pub(crate) fn null_found(
    sim: &mut Sim,
    holder: EntityId,
    applies: &Applies,
    now: Instant,
) -> Option<Vec<EntityId>> {
    if sim.world_type != super::WORLD_TYPE {
        return None;
    }
    let content = std::sync::Arc::clone(&sim.content);
    let finder = content.prefabs.get(&applies.effect)?.finder.as_deref()?;
    let null = matches!(&finder.filter, Filter::Class { name, .. } if name.eq_ignore_ascii_case(NULL_CLASS));
    let leaves = finder::Leaves::Holder { kept: true };
    null.then(|| finder::find_leaving(sim, holder, finder, leaves, now))
}

/// The blocks of an anchor kind ([`ANCHOR_TYPES`](libretrv_content::tables::ANCHOR_TYPES)) that a
/// converter run in a cave puts, the qubrik's `anti_gravity_up` (kind 174). Each comes with its
/// cell's body, its 0x64 material's f2 (every 174 put carries it). The block catalog leaves anchor
/// kinds to the objects, so without these the converter would put nothing.
pub fn converted_blocks(
    install: &Install,
    prefabs: &Prefabs,
    items: &PlaceableItems,
) -> Vec<(String, Vec<u8>)> {
    let world = super::WORLD_TYPE;
    let puts = prefabs.iter().filter_map(|prefab| {
        let Some(EffectDetail::Convert(converter)) = prefab.effect.as_ref().map(|e| &e.detail)
        else {
            return None;
        };
        let PutBlock::Placeable(path) = &converter.put else {
            return None;
        };
        let cave = (converter.allowed.is_empty() || converter.allowed.contains(&world))
            && !converter.refused.contains(&world);
        let anchor = items
            .get(path)
            .is_some_and(|item| item.material.is_anchor());
        (cave && anchor).then_some(path.as_str())
    });
    let paths: std::collections::BTreeSet<&str> = puts.collect();
    let body = |path: &str| {
        let data = install
            .read_entry(install.entry(&format!("prefabs/{path}.binfab"))?)
            .ok()?;
        let entity = binfab::parse_entity(&data).ok()?;
        let doc = binfab::parse_sections(entity.component(PLACEMENT_COMPONENT)?);
        let material = (doc.sections.iter()).find_map(|section| section.get(0)?.as_object())?;
        let mut body = Vec::new();
        binfab::encode_object(material.get(2)?.as_object()?, &mut body);
        Some((path.to_owned(), body))
    };
    paths.into_iter().filter_map(body).collect()
}

/// The cave's part of the tick: each critter born since the last gets its brain.
pub fn tick(instance: &mut Instance, _now: Instant) -> Vec<Outgoing> {
    let sim = &mut instance.sim;
    let content = std::sync::Arc::clone(&sim.content);
    let new: Vec<(EntityId, Critter)> = (sim.ents.brain.iter())
        .filter(|(_, mind)| !mind.ai.is_critter())
        .filter_map(|(&id, _)| {
            let prefab = content.prefabs.get(&sim.ents.spawned.get(&id)?.prefab)?;
            is_critter(prefab).then(|| (id, critter_of(prefab)))
        })
        .collect();
    for (id, critter) in new {
        if let Some(mind) = sim.ents.brain.get_mut(&id) {
            mind.ai.make_critter(critter);
        }
    }
    Vec::new()
}

/// A critter's hit `hit` on the player `target` at `feet` that dealt nothing: what
/// that player is told, nothing for any other hit.
pub(crate) fn grazed(sim: &Sim, hit: &Hit<'_>, target: EntityId, feet: [f32; 3]) -> Vec<Outgoing> {
    let dealer = &hit.dealer;
    let critter = (sim.ents.brain.get(&dealer.root)).is_some_and(|mind| mind.ai.is_critter());
    let Some(&session) = sim.ents.session.get(&target).filter(|_| critter) else {
        return Vec::new();
    };
    let away = (dealer.along).or_else(|| {
        let from = dealer.at?;
        Some(std::array::from_fn(|k| feet[k] - from[k]))
    });
    let velocity = sim.players.get(&session).map_or([0.0; 3], |p| p.velocity);
    let push = away
        .zip(sim.combat_stats(target))
        .and_then(|(away, stats)| {
            let most = f64::from(stats.stat(crate::stats::MAX_HEALTH));
            knock(
                &hit.damage,
                most,
                stats.stat(crate::combat::STABILITY),
                away,
                velocity,
            )
        });
    let grazed = CritterEvent::Grazed {
        victim: target,
        critter: dealer.root,
        push,
    };
    vec![Outgoing::new(session, WorldEvent::Critter(grazed))]
}

/// The push of a hit of `info` that took nothing (`crate::combat::knockback` at 0).
fn knock(
    info: &DamageInfo,
    most: f64,
    stability: f32,
    away: [f32; 3],
    velocity: [f32; 3],
) -> Option<[f32; 3]> {
    crate::combat::knockback(info, 0.0, most, stability, away, velocity)
}
