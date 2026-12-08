//! A boss's modification (mob_tiers.yaml's `mods`; WIKI "Boss Modifications", one a boss).
//!
//! A birth tagged [`AFFIXES_TAG`] and not [`NO_AFFIX_TAG`] (FACT the clones' spawn tags it so)
//! takes one mod: its seed's named one ([`MobSeed::affix`]), else a draw by the mods' shares among
//! those any of whose parts the engine runs (ours: the draw is the server's, FACT component 0x140
//! "mob affixes" is server only), keyed by its home and kind, so the same at every waking (ours).
//! The mod's parts, FACT prefabs of `abilities/NPC/affixes`:
//! - its tags and numbers go in its seed ([`MobSeed::modded`]);
//! - its `held` effects go on it at its birth, told after its spawn, cast by itself
//!   (`Sim::affix_born`; OBSERVED world bosses born with an 0x102 affix effect);
//! - its `every` effects go on it each period while it chases a target (the period ours);
//! - its `slots` abilities fill its free slots past its prefab's ([`MobView::added`]; FACT the
//!   `addability_*` effects name them, their kind 0x26A unread), each used at its own cooldown
//!   (0x10E f3, 0x246 f4) while its target stands within its 0x11E shape about it, drawn with it
//!   (FACT the shapes; INFERRED the server's pick): told as a slot's use ([`WorldEvent::MobAttack`]),
//!   a self-cast's effects on itself untold and a pattern's spawns, as the engine runs a mob's
//!   (`crate::ability_entities`'s `uses`);
//! - its `struck` effects go on whoever's hit took its health, cast by it, at the next tick
//!   (OBSERVED `damage_shield` on the player attacker; INFERRED the trigger);
//! - an `every` teleport (0x14A, [`EffectDetail::Teleport`]) takes the mob to its target, or with
//!   its swap the target to the mob: the target stands as the effect's 0x0C f2 entity (ours: the
//!   mod is the server's alone), and the mover lands a body's width short of the other on the
//!   side it came from, at the other's height, else on the other where that box meets a block
//!   (FACT `FUN_1407a33e0`, `FUN_1407a2f30`). A player is told its `TeleportTo`, the others the
//!   mob's move. Only an `every` part names the target, so a teleport elsewhere does not run.
//!
//! A part the engine does not run whole ([`Readiness::chain_ready`]) is skipped where it would
//! run, logged.
//!
//! [`MobView::added`]: crate::MobView::added

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{EffectDetail, Prefab, Prefabs, Readiness};
use tracing::debug;

use super::MobSeed;
use crate::data::BossMod;
use crate::effects::Via;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::geom::Position;
use crate::instance::Sim;
use crate::motion::{Blocks, PLAYER_BOUNDS, body_box, overlaps};

/// The tag of an affixed birth (data/spawn_layers.yaml's `affixes`; OBSERVED by its length).
pub const AFFIXES_TAG: &str = "affixes";

/// The tag that keeps a birth unaffixed (FACT: the clones' 0x11A f18).
pub const NO_AFFIX_TAG: &str = "noaffix";

/// The most slots a mob holds (FACT: 0x16 f0's 16 in every roster prefab).
const MOST_SLOTS: usize = 16;

/// A mob's modification under way.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Affixed {
    /// Its row in mob_tiers.yaml's `mods`.
    pub(crate) row: usize,
    /// When each of the row's `every` effects is next due.
    every: Vec<Instant>,
    /// Its slots' abilities.
    slots: Vec<ModSlot>,
    /// Whether the row puts anything on whoever strikes it.
    pub(crate) struck: bool,
}

/// One of a mob's modification's slots: its ability's slot, its cooldown and reach, and when its
/// next use may begin.
#[derive(Debug, Clone, PartialEq)]
struct ModSlot {
    slot: u8,
    path: String,
    cooldown: Duration,
    reach: f32,
    next: Instant,
}

impl Affixed {
    /// The modification of row `row`, `mod_row`, born at `born` with its `added` slots, drawn
    /// `scale` times its prefab: each part due at once.
    pub(crate) fn new(
        (row, mod_row): (usize, &BossMod),
        added: &[(u8, String)],
        (prefabs, scale): (&Prefabs, f32),
        born: Instant,
    ) -> Self {
        let slots = added.iter().filter_map(|(slot, path)| {
            let ability = prefabs.get(path)?;
            let (cooldown, reach) = use_of(ability)?;
            Some(ModSlot {
                slot: *slot,
                path: path.clone(),
                cooldown: Duration::try_from_secs_f64(cooldown).unwrap_or_default(),
                reach: reach * scale,
                next: born,
            })
        });
        Self {
            row,
            every: vec![born; mod_row.every.len()],
            slots: slots.collect(),
            struck: !mod_row.struck.is_empty(),
        }
    }
}

impl Affixed {
    /// What of `row`, its row, is due at `now` with its target `near` away: its periodic effects
    /// and its slots' uses, each set due again a period or cooldown on.
    fn due<'a>(
        &mut self,
        row: &'a BossMod,
        near: f32,
        now: Instant,
    ) -> (Vec<&'a str>, Vec<(u8, String)>) {
        let mut casts = Vec::new();
        for (cast, next) in row.every.iter().zip(&mut self.every) {
            if *next <= now {
                *next = now + Duration::try_from_secs_f32(cast.seconds).unwrap_or_default();
                casts.push(cast.effect.as_str());
            }
        }
        let mut uses = Vec::new();
        for slot in self.slots.iter_mut() {
            if slot.next <= now && near <= slot.reach {
                slot.next = now + slot.cooldown;
                uses.push((slot.slot, slot.path.clone()));
            }
        }
        (casts, uses)
    }
}

/// An ability's cooldown and the reach of its 0x11E shape, for a self-cast or a spawn pattern the
/// engine runs ([`slot_runs`]).
fn use_of(ability: &Prefab) -> Option<(f64, f32)> {
    let reach = ability.brain_shape.as_ref()?.shape.extent();
    let cooldown = match (&ability.self_cast, &ability.pattern) {
        (Some(cast), _) => cast.cooldown,
        (None, Some(pattern)) => pattern.cooldown,
        (None, None) => return None,
    };
    Some((cooldown.max(0.0), reach))
}

/// Whether the engine runs the effect at `path` whole.
fn ready(path: &str, prefabs: &Prefabs) -> bool {
    Readiness::of_chain(path, prefabs).chain_ready()
}

/// The swap of the teleport at `path`, if it is one.
fn teleport(path: &str, prefabs: &Prefabs) -> Option<bool> {
    match prefabs.get(path)?.effect.as_ref()?.detail {
        EffectDetail::Teleport { swap } => Some(swap),
        _ => None,
    }
}

/// Where a teleport puts a mover of `bounds` at `from` beside the anchor of `held` at `to` over
/// `blocks` (module docs; FACT `FUN_1407a2f30`).
fn teleport_spot(
    (from, bounds): ([f32; 3], [f32; 3]),
    (to, held): ([f32; 3], [f32; 3]),
    blocks: &Blocks,
) -> [f32; 3] {
    let half = |[w, _, d]: [f32; 3]| w.max(d) / 2.0;
    let off = half(bounds) + half(held);
    let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
    let flat = dx.hypot(dz);
    let (ux, uz) = if flat >= 0.001 {
        (dx / flat, dz / flat)
    } else {
        (0.0, 0.0)
    };
    let spot = [to[0] - off * ux, to[1], to[2] - off * uz];
    if overlaps(body_box(spot, bounds), blocks) {
        to
    } else {
        spot
    }
}

/// Whether the engine runs the ability at `path` from a mod's slot: a self-cast whose effects it
/// runs whole, or a spawn pattern it places whose spawns it runs, with a shape that finds its
/// target.
fn slot_runs(path: &str, prefabs: &Prefabs) -> bool {
    let Some(ability) = prefabs.get(path) else {
        return false;
    };
    if use_of(ability).is_none() {
        return false;
    }
    let cast = ability.self_cast.as_deref();
    let cast = cast.is_some_and(|cast| cast.effects.iter().all(|effect| ready(effect, prefabs)));
    let pattern = ability.pattern.as_deref().is_some_and(|pattern| {
        pattern.runs_on_mob() && pattern.spawns.iter().all(|spawn| ready(spawn, prefabs))
    });
    cast || pattern
}

/// Whether the engine runs any of `row`'s parts: an `every` teleport too, which the mod runs
/// itself (module docs).
fn runs(row: &BossMod, prefabs: &Prefabs) -> bool {
    let every = row.every.iter().map(|cast| cast.effect.as_str());
    let teleports = every.clone().any(|path| teleport(path, prefabs).is_some());
    let effects = (row.held.iter().chain(&row.struck)).map(String::as_str);
    !row.tags.is_empty()
        || !row.plain_numbers()
        || teleports
        || effects.chain(every).any(|path| ready(path, prefabs))
        || row.slots.iter().any(|path| slot_runs(path, prefabs))
}

/// Whether a birth of `tags` is affixed.
#[must_use]
pub fn affixed(tags: &[String]) -> bool {
    let holds = |tag: &str| tags.iter().any(|held| held.eq_ignore_ascii_case(tag));
    holds(AFFIXES_TAG) && !holds(NO_AFFIX_TAG)
}

/// The mod a birth of `seed` takes among `mods` (module docs): its seed's named one, else for an
/// affixed birth the draw `key` makes; with its row.
#[must_use]
pub fn draw<'a>(
    mods: &'a [BossMod],
    prefabs: &Prefabs,
    seed: &MobSeed,
    key: u64,
) -> Option<(usize, &'a BossMod)> {
    if let Some(name) = &seed.affix {
        return mods.iter().enumerate().find(|(_, row)| row.name == *name);
    }
    if !affixed(&seed.tags) {
        return None;
    }
    let open: Vec<(usize, &BossMod)> = (mods.iter().enumerate())
        .filter(|(_, row)| runs(row, prefabs))
        .collect();
    let total: f64 = open.iter().map(|(_, row)| row.share).sum();
    let unit = (crate::worldgen::mix(key ^ 0x00b0_550d) >> 11) as f64 / (1u64 << 53) as f64;
    let mut left = unit * total;
    let found = open.iter().find(|(_, row)| {
        left -= row.share;
        left < 0.0
    });
    found.or(open.last()).copied()
}

/// The slots `row`'s abilities fill past a prefab's `held` slots of its `most` (a prefab's 0x16
/// count), each with its ability, those the engine runs.
#[must_use]
pub fn slots(row: &BossMod, prefabs: &Prefabs, (held, most): (usize, usize)) -> Vec<(u8, String)> {
    let most = most.min(MOST_SLOTS);
    let runs = row.slots.iter().filter(|path| {
        let runs = slot_runs(path, prefabs);
        if !runs {
            debug!(ability = %path, "a boss mod's slot the engine does not run");
        }
        runs
    });
    (held.max(1)..most)
        .zip(runs)
        .filter_map(|(slot, path)| Some((u8::try_from(slot).ok()?, path.clone())))
        .collect()
}

impl Sim {
    /// What the mob `id`'s mod's `held` effects do as they go on it after its spawn at `now`
    /// (module docs), over `blocks`.
    pub(crate) fn affix_born(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let row = self
            .ents
            .brain
            .get(&id)
            .and_then(|mind| mind.affix.as_ref());
        let Some(row) = row.and_then(|affixed| content.data.mob_tiers().mods().get(affixed.row))
        else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for path in &row.held {
            events.extend(self.affix_on(blocks, (id, id), path, now));
        }
        events
    }

    /// `path` put on `holder`, cast by `caster`, at `now`, with the spawns it asks for: an
    /// applier's on the mod's own holder, a hit's on another (INFERRED); none the engine does not
    /// run whole.
    fn affix_on(
        &mut self,
        blocks: &Blocks,
        (holder, caster): (EntityId, EntityId),
        path: &str,
        now: Instant,
    ) -> Vec<Outgoing> {
        if !ready(path, &self.content.prefabs) {
            debug!(effect = %path, "a boss mod's effect the engine does not run whole");
            return Vec::new();
        }
        let via = if holder == caster {
            Via::Applier
        } else {
            Via::Hit
        };
        let applied = self.apply((holder, caster, None), path, via, now);
        let mut events = applied.events;
        events.extend(self.run_spawns(blocks, applied.spawns, now));
        events
    }

    /// The live modded mobs' parts due at `now` over `blocks` (module docs): what their strikers
    /// took since the last tick, their periodic effects and their slots' uses.
    pub(crate) fn tick_affixes(&mut self, blocks: &Blocks, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let mods = content.data.mob_tiers().mods();
        let mut events = Vec::new();
        let mut struck = std::mem::take(&mut self.affix_struck);
        struck.sort_unstable();
        struck.dedup();
        for (mob, striker) in struck {
            let live = self.ents.brain.get(&mob).filter(|mind| !mind.ai.dead());
            let row = live.and_then(|mind| mods.get(mind.affix.as_ref()?.row));
            if let Some(row) = row.filter(|_| self.at(striker, now).is_some()) {
                for path in &row.struck {
                    events.extend(self.affix_on(blocks, (striker, mob), path, now));
                }
            }
        }
        let modded: Vec<EntityId> = (self.ents.brain.iter())
            .filter(|(_, mind)| mind.affix.is_some() && !mind.ai.dead())
            .map(|(&id, _)| id)
            .collect();
        for id in modded {
            let target = self.ents.brain.get(&id).and_then(|mind| mind.ai.target());
            let Some(target) = target else { continue };
            let (Some(at), Some(there)) = (self.at(id, now), self.at(target, now)) else {
                continue;
            };
            let near = crate::mobs::distance_3d(at, there);
            let Some(mind) = self.ents.brain.get_mut(&id) else {
                continue;
            };
            let Some((casts, uses)) = mind.affix.as_deref_mut().and_then(|affixed| {
                let row = mods.get(affixed.row)?;
                Some(affixed.due(row, near, now))
            }) else {
                continue;
            };
            let touches: Vec<_> = (uses.iter())
                .map(|(slot, _)| mind.first_use(*slot, &content.prefabs))
                .collect();
            for path in casts {
                match teleport(path, &content.prefabs) {
                    Some(swap) => {
                        events.extend(self.affix_teleport(blocks, (id, target), swap, now))
                    }
                    None => events.extend(self.affix_on(blocks, (id, id), path, now)),
                }
            }
            for ((slot, path), touch) in uses.into_iter().zip(touches) {
                let used = WorldEvent::MobAttack {
                    mob: id,
                    target,
                    slot,
                    touch,
                };
                events.extend(self.to_all(&used));
                events.extend(self.affix_use(blocks, id, &path, now));
            }
        }
        events
    }

    /// The mob `mob`'s teleport to its target `target`, or with `swap` its target's to it, at
    /// `now` over `blocks` (module docs).
    fn affix_teleport(
        &mut self,
        blocks: &Blocks,
        (mob, target): (EntityId, EntityId),
        swap: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (mover, anchor) = if swap { (target, mob) } else { (mob, target) };
        let bounds = |id| (self.ents.brain.get(&id)).map_or(PLAYER_BOUNDS, |mind| mind.ai.bounds());
        let (Some(from), Some(to)) = (self.at(mover, now), self.at(anchor, now)) else {
            return Vec::new();
        };
        let at = teleport_spot((from, bounds(mover)), (to, bounds(anchor)), blocks);
        if let Some(mind) = self.ents.brain.get_mut(&mover) {
            let moved = mind.ai.teleport(now, at).motion(mover);
            return moved.map(|event| self.to_all(&event)).unwrap_or_default();
        }
        let session = self.ents.session.get(&mover).copied();
        let Some(player) = session.and_then(|session| self.players.get_mut(&session)) else {
            return Vec::new();
        };
        let spawn = Position::new(at[0], at[1], at[2]);
        (player.position, player.velocity) = (spawn, [0.0; 3]);
        self.to_all(&WorldEvent::PlayerTaken {
            entity: mover,
            spawn,
        })
    }

    /// The mob `id`'s use of its mod's ability `path` at `now` over `blocks`, as the engine runs a
    /// mob's (module docs): a self-cast's effects on itself untold, then a pattern's spawns.
    fn affix_use(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        path: &str,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some(ability) = content.prefabs.get(path) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for effect in ability.self_cast.iter().flat_map(|cast| &cast.effects) {
            let applied = self.apply_untold(id, effect, now);
            events.extend(applied.events);
            events.extend(self.run_spawns(blocks, applied.spawns, now));
        }
        if let Some(pattern) = ability.pattern.as_deref().filter(|p| p.runs_on_mob()) {
            events.extend(self.pattern_spawns(blocks, id, pattern, now));
        }
        events
    }
}
