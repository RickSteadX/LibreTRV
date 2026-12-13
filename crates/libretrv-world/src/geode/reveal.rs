//! The Thumper's totems and their glow (G10b). The Thumper (reveal.yaml `thumper`, a module tool the
//! engine runs, G10a's tools.yaml) throws its projectile, which lands as the totem its 0x146
//! names. A cave runs the totem's effects at spawn itself (`EffectStore::held_births`): each
//! effect whose 0x1DE gate holds under its thrower's bound modules' tags (G8a's
//! [`super::loadout::tags`]; FACT the gates, gap-1-7 §7.1) is one of
//!
//! - a block finder (0x362, [`Finder`]): its ore cells (kind 27 by value) within its radius get an
//!   x-ray entity at the totem's birth (OBSERVED +0.29 s); its coins (kind 160, G5's coin state)
//!   within its radius, box distance (OBSERVED gap-1-7 §7.3), are revealed `reveal_ms` after it: an
//!   entry `(1, 1)` for every player in the instance without one (INFERRED from B2's two keys),
//!   all in one body change told to every player, and one glow entity per coin whose 0x316 entry
//!   is true for each player whose entry is `(1, 1)` and goes false at that player's take
//!   (OBSERVED C2 +3.74 s);
//! - a lifetime (0x220): the totem's removal is set by it, and its x-rays and glows go with it
//!   (OBSERVED all at +20.05-20.07 s from the totem's spawn). Entries stay (OBSERVED: none reverted).
//!
//! Its other effects (the mining auras, the radius swaps, the NPC tracker) are not run (leftover:
//! the engine's gate test reads no module tags). The throw itself is the engine's
//! ([`super::throws`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::binfab::{self, Object, Value};
use libretrv_content::tables::{Condition, Prefab, Requirements, UseKind, prefab_key};
use serde::Deserialize;

use crate::ability_entities::AbilityEntityView;
use crate::adventure::ORE_KIND;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;

/// The block finder component, 0x362 (FACT, the install's `vision_effect_blockfinder_*`).
pub(crate) const BLOCK_FINDER: u64 = 0x362;
/// The crystal coins' block kind (FACT: the coin finders' filter; OBSERVED gap-1-7 §7.5).
const COIN_KIND: u16 = 160;

/// reveal.yaml (module docs).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevealData {
    /// Where its values come from.
    pub src: String,
    /// The Thumper's path.
    pub thumper: String,
    /// When a totem's coins are revealed, after its birth.
    pub reveal_ms: u64,
    /// The cave's throws.
    pub throw: ThrowData,
}

/// The cave's throws' answer ([`super::throws`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThrowData {
    /// The path prefixes of the begins whose throws wait.
    pub paths: Vec<String>,
    /// How long a throw waits after its fire.
    pub answer_ms: u64,
}

pub(crate) fn data() -> &'static RevealData {
    &super::GeodeData::builtin().reveal
}

/// A block finder (0x362): the kinds its filter takes (s1's `blocktype`), the values of them
/// (its `metadata`, every value when empty), its sphere's radius, and the entity it puts at each
/// cell found (s3 f1) at its scale (s3 f3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Finder {
    /// The block kinds.
    pub kinds: Vec<u16>,
    /// Their values, empty for any.
    pub values: Vec<u32>,
    /// The radius.
    pub radius: f32,
    /// The entity at a cell found.
    pub entity: String,
    /// Its scale.
    pub scale: f32,
}

/// The finder a 0x362 component's bytes hold; `None` without a sphere or an entity.
pub(crate) fn read_finder(component: &[u8]) -> Option<Finder> {
    let doc = binfab::parse_sections(component);
    let filter = doc.sections.get(1)?;
    let mut finder = Finder::default();
    walk(filter, &mut finder);
    // The sphere, the shape's held object's second section (FACT: `{0: 1, 1: radius}`).
    let sphere = (filter.fields.iter())
        .filter(|field| field.number == 0)
        .filter_map(|field| field.value.as_object())
        .find(|shape| shape.get(0).and_then(Value::as_zigzag) == Some(1))?;
    finder.radius = sphere.get(1)?.as_f32()?;
    let shown = doc.sections.get(3)?;
    finder.entity = prefab_key(shown.str(1)?);
    finder.scale = shown.get(3).and_then(Value::as_f32).unwrap_or(1.0);
    Some(finder)
}

/// The `blocktype` and `metadata` clauses under `object`, wherever they sit.
fn walk(object: &Object<'_>, finder: &mut Finder) {
    let lists = |number| {
        (object.fields.iter())
            .filter(move |field| field.number == number)
            .filter_map(|field| field.value.as_items())
            .flatten()
            .filter_map(Value::as_zigzag)
    };
    match object.str(0) {
        Some("blocktype") => finder
            .kinds
            .extend(lists(0).filter_map(|kind| u16::try_from(kind).ok())),
        Some("metadata") => finder
            .values
            .extend(lists(2).filter_map(|value| u32::try_from(value).ok())),
        _ => {}
    }
    for field in &object.fields {
        match &field.value {
            Value::Object(inner) => walk(inner, finder),
            value => {
                for item in value.as_items().unwrap_or_default() {
                    // A held object's sections, read as one.
                    if let Some(sections) = item.as_sections() {
                        let fields = sections.iter().flat_map(|s| s.fields.iter().cloned());
                        walk(
                            &Object {
                                fields: fields.collect(),
                            },
                            finder,
                        );
                    }
                }
            }
        }
    }
}

/// Whether `requirements` hold for an actor of `tags` (FACT the finders' gates: `setall`,
/// `setnone` and `tags` alone); any other condition fails.
fn holds(requirements: Option<&Requirements>, tags: &[String]) -> bool {
    fn meets(condition: &Condition, tags: &[String]) -> bool {
        match condition {
            Condition::Tags(asked) => asked.iter().all(|tag| tags.contains(tag)),
            Condition::SetAll(inner) => inner.iter().all(|c| meets(c, tags)),
            Condition::SetAny(inner) => inner.iter().any(|c| meets(c, tags)),
            Condition::SetNone(inner) => !inner.iter().any(|c| meets(c, tags)),
            _ => false,
        }
    }
    requirements.is_none_or(|gate| gate.conditions.iter().all(|c| meets(c, tags)))
}

/// A cave's totems' entities, and its throws waiting for their answer ([`super::throws`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totems {
    /// Each live totem's x-rays and glows, each where it stands, which go with it.
    pub shown: BTreeMap<EntityId, Vec<(EntityId, [f32; 3])>>,
    /// The throws.
    pub(crate) throws: super::throws::Waiting,
}

/// A live totem, its entity's store (`Entities::reveal_totem`), gone with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totem {
    /// When its coins are revealed; `None` once they are.
    pub reveal: Option<Instant>,
    /// When it and its entities go; `None` with no lifetime, when they go with it.
    pub ends: Option<Instant>,
    /// Its coin finders.
    pub finders: Vec<Finder>,
    /// Its glows.
    pub glows: Vec<Glow>,
}

/// A glow on a revealed coin.
#[derive(Debug, Clone, PartialEq)]
pub struct Glow {
    /// The glow.
    pub entity: EntityId,
    /// Its coin's cell.
    pub cell: [i32; 3],
    /// Its 0x316 entries: each player entity and whether the glow shows to it.
    pub sees: Vec<(EntityId, bool)>,
}

/// A totem's own wire item: a glow's 0x316 entry for `viewer`, `first` its insert (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum RevealEvent {
    /// The entry of `viewer` on `glow`.
    Sees {
        /// The glow.
        glow: EntityId,
        /// The player entity the entry is of.
        viewer: EntityId,
        /// Whether the glow shows to it.
        sees: bool,
        /// Whether the entry is new.
        first: bool,
    },
}

/// The totem the Thumper's projectile lands as (its 0x146), `None` without them.
pub(crate) fn totem_path(instance: &Instance) -> Option<String> {
    let content = instance.content();
    let thrower = match &content.abilities.get(&data().thumper)?.kind {
        UseKind::Thrower(thrower) => thrower,
        _ => return None,
    };
    let landing = content.prefabs.get(&thrower.bullet)?.spawner.as_ref()?;
    Some(content.prefabs.get(&landing.prefab)?.path.clone())
}

/// The totems' clock at `now` (module docs): the throws due, the totems born since, the reveals
/// due, the glows of the coins taken, and the totems' ends.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    if instance.geode.is_none() {
        return Vec::new();
    }
    let mut events = super::throws::tick(instance, now);
    if let Some(path) = totem_path(instance) {
        events.extend(born(instance, &path, now));
    }
    events.extend(reveal_due(instance, now));
    events.extend(follow_takes(instance));
    events.extend(ends(instance, now));
    events
}

/// The totems born since the last tick (module docs): held from the engine, their finders and
/// lifetime chosen by their thrower's tags, their x-rays put.
fn born(instance: &mut Instance, path: &str, now: Instant) -> Vec<Outgoing> {
    // The clouds' list first, which they set only while it is empty (`super::clouds`).
    super::clouds::hold_births(instance);
    let held = &mut instance.sim.effects.held_births;
    if !held.iter().any(|held| held.eq_ignore_ascii_case(path)) {
        held.push(path.to_owned());
    }
    let ents = &instance.sim.ents;
    let mine =
        |id: &EntityId| (ents.spawned.get(id)).is_some_and(|s| s.prefab.eq_ignore_ascii_case(path));
    let (found, rest): (Vec<EntityId>, Vec<EntityId>) =
        (instance.sim.effects.born_held.iter()).partition(|id| mine(id));
    instance.sim.effects.born_held = rest;
    let content = Arc::clone(instance.content());
    let mut events = Vec::new();
    for totem in found {
        let owner = instance.sim.ents.owner.get(&totem).copied();
        let by = owner.and_then(|owner| {
            let mut players = instance.sim.players.iter();
            players.find(|(_, p)| p.entity == owner).map(|(s, _)| *s)
        });
        let (Some(by), Some(own)) = (by, content.prefabs.get(path)) else {
            continue;
        };
        let tags = super::loadout::tags(instance, by);
        let listed = own.at_spawn.iter().flat_map(|at| at.effects.iter());
        let passing: Vec<&Prefab> = listed
            .filter_map(|effect| content.prefabs.get(effect))
            .filter(|effect| holds(effect.requirements.as_ref(), &tags))
            .collect();
        let finders: Vec<Finder> = (passing.iter())
            .filter_map(|effect| {
                content
                    .tools
                    .finders
                    .get(&prefab_key(&effect.path))
                    .cloned()
            })
            .collect();
        let lifetime = passing.iter().find_map(|effect| effect.sets_removal);
        let lasts = lifetime.and_then(|s| Duration::try_from_secs_f64(s).ok());
        let ends = lasts.map(|lasts| now + lasts);
        if let Some(ends) = ends {
            instance.sim.ents.removal.insert(totem, ends);
        }
        let (coins, ores): (Vec<Finder>, Vec<Finder>) = finders
            .into_iter()
            .partition(|f| f.kinds.contains(&COIN_KIND));
        let mut xrays = Vec::new();
        if let Some(at) = instance.sim.at(totem, now) {
            for finder in ores.iter().filter(|f| f.kinds.contains(&ORE_KIND)) {
                for cell in ore_cells(instance, at, finder) {
                    let centre = cell.map(|v| v as f32 + 0.5);
                    let (id, shown) = entity(instance, finder, centre, owner, now);
                    xrays.push((id, centre));
                    events.extend(shown);
                }
            }
        }
        let reveal = now + Duration::from_millis(data().reveal_ms);
        let record = Totem {
            reveal: Some(reveal),
            ends,
            finders: coins,
            glows: Vec::new(),
        };
        instance.sim.ents.reveal_totem.insert(totem, record);
        if let Some(cave) = instance.geode.as_mut() {
            cave.totems.shown.insert(totem, xrays);
        }
    }
    events
}

/// The ore cells within `finder`'s radius of `at` whose value it finds.
fn ore_cells(instance: &Instance, at: [f32; 3], finder: &Finder) -> Vec<[i32; 3]> {
    let reach = finder.radius.ceil() as i32 + 1;
    let base = at.map(|v| v.floor() as i32);
    let mut found = Vec::new();
    for dx in -reach..=reach {
        for dy in -reach..=reach {
            for dz in -reach..=reach {
                let cell = [base[0] + dx, base[1] + dy, base[2] + dz];
                if box_distance(at, cell) > finder.radius {
                    continue;
                }
                let pos = BlockPos::new(cell[0], cell[1], cell[2]);
                let Some(found_cell) = instance.cell_at(pos, false) else {
                    continue;
                };
                let value = crate::block_kinds::variant(found_cell.data);
                let valued = finder.values.is_empty() || finder.values.contains(&value);
                if finder.kinds.contains(&found_cell.kind) && valued {
                    found.push(cell);
                }
            }
        }
    }
    found
}

/// The distance from `at` to the nearest point of the cell `cell`.
pub(crate) fn box_distance(at: [f32; 3], cell: [i32; 3]) -> f32 {
    let off = [0, 1, 2].map(|i| {
        let low = cell[i] as f32;
        (low - at[i]).max(at[i] - (low + 1.0)).max(0.0)
    });
    (off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt()
}

/// A finder's entity at `at`, `owner`'s, told to every player: its id and its spawn.
fn entity(
    instance: &mut Instance,
    finder: &Finder,
    at: [f32; 3],
    owner: Option<EntityId>,
    now: Instant,
) -> (EntityId, Vec<Outgoing>) {
    let entity = instance.sim.ids.next();
    let caster = owner.unwrap_or(entity);
    let view = AbilityEntityView {
        entity,
        prefab: finder.entity.clone(),
        position: at,
        yaw: None,
        turn: [0.0; 3],
        whole: None,
        caster,
        team: instance.sim.ents.team(caster),
        parent: None,
        flies: false,
        velocity: None,
        start: now,
        scale: Some(finder.scale),
        mask: None,
        life: None,
        trap: false,
        gravity: None,
        stats: None,
        health: None,
        effects: Vec::new(),
        fishing: None,
    };
    (
        entity,
        instance.to_all(&WorldEvent::AbilityEntitySpawned(view)),
    )
}

/// The reveals due at `now` (module docs).
fn reveal_due(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let totems = instance.sim.ents.reveal_totem.iter();
    let due = totems.filter(|(_, t)| t.reveal.is_some_and(|at| at <= now));
    let due: Vec<EntityId> = due.map(|(id, _)| *id).collect();
    let mut events = Vec::new();
    for totem in due {
        let Some(record) = instance.sim.ents.reveal_totem.get_mut(&totem) else {
            continue;
        };
        record.reveal = None;
        let finders = record.finders.clone();
        let Some(at) = instance.sim.at(totem, now) else {
            continue;
        };
        let owner = instance.sim.ents.owner.get(&totem).copied();
        // Each coin once, by the widest finder that reaches it.
        let mut cells: BTreeMap<[i32; 3], &Finder> = BTreeMap::new();
        for finder in &finders {
            for cell in super::coins::near(instance, at, finder.radius) {
                cells.entry(cell).or_insert(finder);
            }
        }
        let listed: Vec<[i32; 3]> = cells.keys().copied().collect();
        let (shown, told) = super::coins::reveal_all(instance, &listed);
        events.extend(told);
        let mut glows = Vec::new();
        let mut put = Vec::new();
        for (cell, seen) in shown {
            if !seen.iter().any(|(_, sees)| *sees) {
                continue;
            }
            let centre = cell.map(|v| v as f32 + 0.5);
            let (glow, spawn) = entity(instance, cells[&cell], centre, owner, now);
            events.extend(spawn);
            for &(viewer, sees) in &seen {
                let entry = RevealEvent::Sees {
                    glow,
                    viewer,
                    sees,
                    first: true,
                };
                events.extend(instance.to_all(&WorldEvent::Reveal(entry)));
            }
            put.push((glow, centre));
            glows.push(Glow {
                entity: glow,
                cell,
                sees: seen,
            });
        }
        if let Some(record) = instance.sim.ents.reveal_totem.get_mut(&totem) {
            record.glows = glows;
        }
        if let Some(cave) = instance.geode.as_mut() {
            cave.totems.shown.entry(totem).or_default().extend(put);
        }
    }
    events
}

/// Each glow whose coin a player it shows to took since: its entry false, told to every player.
fn follow_takes(instance: &mut Instance) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_ref() else {
        return Vec::new();
    };
    let mut changed = Vec::new();
    for totem in instance.sim.ents.reveal_totem.values_mut() {
        for glow in &mut totem.glows {
            for (viewer, sees) in &mut glow.sees {
                if *sees && cave.coins.entry(glow.cell, *viewer) == Some((false, false)) {
                    *sees = false;
                    changed.push((glow.entity, *viewer));
                }
            }
        }
    }
    let mut events = Vec::new();
    for (glow, viewer) in changed {
        let entry = RevealEvent::Sees {
            glow,
            viewer,
            sees: false,
            first: false,
        };
        events.extend(instance.to_all(&WorldEvent::Reveal(entry)));
    }
    events
}

/// The totems at their end or gone: their x-rays and glows taken away, told to every player.
fn ends(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_mut() else {
        return Vec::new();
    };
    let totems = &instance.sim.ents.reveal_totem;
    let over = |totem: &EntityId| {
        let record = totems.get(totem);
        record.is_none_or(|record| record.ends.is_some_and(|ends| ends <= now))
    };
    let gone: Vec<EntityId> = cave.totems.shown.keys().copied().filter(over).collect();
    let mut events = Vec::new();
    for totem in gone {
        let shown = cave.totems.shown.remove(&totem).unwrap_or_default();
        for (entity, position) in shown {
            let gone = WorldEvent::AbilityEntityGone { entity, position };
            events.extend(instance.sim.to_all(&gone));
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finders_gate_holds_by_the_tags_alone() {
        let tags =
            |list: &[&str]| -> Vec<String> { list.iter().map(|t| (*t).to_owned()).collect() };
        let gate = |on: &str, off: &str| Requirements {
            conditions: vec![Condition::SetAll(vec![
                Condition::Tags(tags(&[on])),
                Condition::SetNone(vec![Condition::Tags(tags(&[off]))]),
            ])],
            of_controller: true,
        };
        let radius1 = gate("vision_upgrade_01", "vision_upgrade_09");
        assert!(holds(Some(&radius1), &tags(&["vision_upgrade_01"])));
        assert!(!holds(
            Some(&radius1),
            &tags(&["vision_upgrade_01", "vision_upgrade_09"])
        ));
        assert!(!holds(Some(&radius1), &[]));
        assert!(holds(None, &[]));
        assert!((box_distance([0.5, 0.5, 0.5], [3, 0, 0]) - 2.5).abs() < 1e-6);
    }
}
