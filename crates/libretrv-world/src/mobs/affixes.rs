//! A boss's modifications (mob_tiers.yaml's `mods`; gap-1-9).
//!
//! A birth tagged [`AFFIXES_TAG`], with neither it nor its prefab tagged [`NO_AFFIX_TAG`] (FACT
//! the clones' spawn tags it so, and `npc/moray_mana_water`'s prefab: OBSERVED with the
//! `affixes` tag and no mod), draws distinct mods one at a time until their entries reach its
//! zone level's count ([`crate::spawner::SpawnLayers::affix_count`]; OBSERVED gap-1-9 §1, every
//! role alike), a tank's and a speedy's counting 2 ([`BossMod::counts`]), the last overshooting
//! by one at most, never two mods `apart`. Each is drawn by the mods' shares among those any of
//! whose parts the engine runs, keyed by its home and kind (ours: the draw is the server's, FACT
//! component 0x140 "mob affixes" is server only; the same at every waking). A seed's named mod
//! ([`MobSeed::affix`]) is its one. A birth with a mod is drawn the affixes' scale larger
//! (OBSERVED: every boss with one, none without). The mods' parts, FACT prefabs of
//! `abilities/NPC/affixes`:
//! - their tags and numbers go in its seed ([`MobSeed::modded`]);
//! - their entries ride in its spawn, one 0x102 f0 entry each ([`AffixEntry`]; OBSERVED 55 of 55
//!   form-A births, and none of 943 later 0x102 updates added or removed one);
//! - their `held` effects go on it before its spawn, untold, their mods in its spawn;
//! - their `every` effects go on it each period while it chases a target, cast by itself, the
//!   first a period after it took that target, each at the first tick past its time (OBSERVED
//!   gap-1-9 §5: one period plus a tick, then a period plus a tick apart);
//! - their `slots` abilities fill its free slots past its prefab's ([`MobView::added`]; FACT the
//!   `addability_*` effects name them, their kind 0x26A unread), each used at its own cooldown
//!   (0x10E f3, 0x246 f4) while its target stands within its 0x11E shape about it, drawn with it
//!   (FACT the shapes; INFERRED the server's pick): told as a slot's use ([`WorldEvent::MobAttack`]),
//!   a self-cast's effects on itself untold and a pattern's spawns, as the engine runs a mob's
//!   (`crate::ability_entities`'s `uses`);
//! - their `struck` effects go on at the next tick when their trigger fires (its chance, no sooner
//!   than its cooldown after the last; every time without one): on a hit it took, on its striker,
//!   cast by it (OBSERVED `damage_shield` on the player attacker); on a hit it dealt, on itself;
//! - a `struck` teleport (0x14A, [`EffectDetail::Teleport`]) takes the mob to its striker, or with
//!   its swap the striker to the mob: the striker stands as the effect's 0x0C f2 entity (ours: the
//!   mod is the server's alone), and the mover lands a body's width short of the other on the
//!   side it came from, at the other's height, else on the other where that box meets a block
//!   (FACT `FUN_1407a33e0`, `FUN_1407a2f30`). A player is told its `TeleportTo`, the others the
//!   mob's move.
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
use crate::combat::Dice;
use crate::data::{BossMod, ModEntry};
use crate::effects::{Application, Via};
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

/// One of an affixed birth's 0x102 f0 entries, which ride in its spawn (module docs): its effect
/// id, the map's key (OBSERVED: ids after the boss's, in draw order), its mod's entry, and when it
/// went on, its trigger component's s0 f5.
#[derive(Debug, Clone, PartialEq)]
pub struct AffixEntry {
    /// The entry's effect id.
    pub effect: EntityId,
    /// What it shows (mob_tiers.yaml's `entries`).
    pub entry: ModEntry,
    /// When it went on: its boss's birth.
    pub start: Instant,
}

/// A mob's modifications under way.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Affixed {
    mods: Vec<Modded>,
    /// The target its periodic parts' clocks run from (module docs).
    chasing: Option<EntityId>,
    /// Whether a trigger of its hears the hits it takes, and the hits it deals.
    hears: [bool; 2],
}

/// One modification under way: its row in mob_tiers.yaml's `mods`, when each of the row's `every`
/// effects is next due, its slots, and when its trigger may next fire.
#[derive(Debug, Clone, PartialEq)]
struct Modded {
    row: usize,
    every: Vec<Instant>,
    slots: Vec<ModSlot>,
    ready: Instant,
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
    /// The modifications `drawn`, born at `born` with their `added` slots, drawn `scale` times
    /// their prefab.
    pub(crate) fn new(
        drawn: &[(usize, &BossMod)],
        added: &[(u8, String)],
        (prefabs, scale): (&Prefabs, f32),
        born: Instant,
    ) -> Self {
        let mods = drawn.iter().map(|&(row, mod_row)| {
            let own = added
                .iter()
                .filter(|(_, path)| mod_row.slots.contains(path));
            let slots = own.filter_map(|(slot, path)| {
                let (cooldown, reach) = use_of(prefabs.get(path)?)?;
                Some(ModSlot {
                    slot: *slot,
                    path: path.clone(),
                    cooldown: Duration::try_from_secs_f64(cooldown).unwrap_or_default(),
                    reach: reach * scale,
                    next: born,
                })
            });
            Modded {
                row,
                every: vec![born; mod_row.every.len()],
                slots: slots.collect(),
                ready: born,
            }
        });
        let hearing = |dealt: bool| {
            drawn.iter().any(|(_, row)| {
                let on = row.trigger.map_or(!dealt, |trigger| trigger.dealt == dealt);
                on && !row.struck.is_empty()
            })
        };
        Self {
            mods: mods.collect(),
            chasing: None,
            hears: [hearing(false), hearing(true)],
        }
    }

    /// Whether a trigger of its hears the hits it deals (`dealt`), else those it takes.
    pub(crate) fn hears(&self, dealt: bool) -> bool {
        self.hears[usize::from(dealt)]
    }

    /// Its rows in mob_tiers.yaml's `mods`, in draw order.
    pub(crate) fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.mods.iter().map(|modded| modded.row)
    }

    /// What of its rows among `mods` is due at `now` with `target`, its target, `near` away: their
    /// periodic effects and their slots' uses, each set due again a period or cooldown on; a
    /// target newly taken sets the periods going (module docs).
    fn due<'a>(
        &mut self,
        mods: &'a [BossMod],
        (target, near): (EntityId, f32),
        now: Instant,
    ) -> (Vec<&'a str>, Vec<(u8, String)>) {
        let taken = self.chasing != Some(target);
        self.chasing = Some(target);
        let mut casts = Vec::new();
        let mut uses = Vec::new();
        for modded in &mut self.mods {
            let Some(row) = mods.get(modded.row) else {
                continue;
            };
            for (cast, next) in row.every.iter().zip(&mut modded.every) {
                let period = Duration::try_from_secs_f32(cast.seconds).unwrap_or_default();
                if taken {
                    *next = now + period;
                } else if *next < now {
                    *next = now + period;
                    casts.push(cast.effect.as_str());
                }
            }
            for slot in modded.slots.iter_mut() {
                if slot.next <= now && near <= slot.reach {
                    slot.next = now + slot.cooldown;
                    uses.push((slot.slot, slot.path.clone()));
                }
            }
        }
        (casts, uses)
    }

    /// The rows among `mods` whose trigger fires at `now` on a hit dealt (`dealt`) or taken, each
    /// at its chance from `dice`, then cooling (module docs).
    fn fire(&mut self, mods: &[BossMod], dealt: bool, dice: &mut Dice, now: Instant) -> Vec<usize> {
        let mut fired = Vec::new();
        for modded in &mut self.mods {
            let Some(row) = mods.get(modded.row).filter(|row| !row.struck.is_empty()) else {
                continue;
            };
            let (on_dealt, cooldown, chance) =
                (row.trigger).map_or((false, 0.0, 1.0), |t| (t.dealt, t.cooldown, t.chance));
            if on_dealt != dealt || modded.ready > now || (chance < 1.0 && dice.unit() >= chance) {
                continue;
            }
            modded.ready = now + Duration::try_from_secs_f32(cooldown).unwrap_or_default();
            fired.push(modded.row);
        }
        fired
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

/// Whether the engine runs any of `row`'s parts: a `struck` teleport too, which the mod runs
/// itself (module docs).
fn runs(row: &BossMod, prefabs: &Prefabs) -> bool {
    let every = row.every.iter().map(|cast| cast.effect.as_str());
    let struck = row.struck.iter().map(String::as_str);
    let teleports = struck.clone().any(|path| teleport(path, prefabs).is_some());
    let effects = row.held.iter().map(String::as_str).chain(struck);
    !row.tags.is_empty()
        || !row.plain_numbers()
        || teleports
        || effects.chain(every).any(|path| ready(path, prefabs))
        || row.slots.iter().any(|path| slot_runs(path, prefabs))
}

/// Whether `tags` hold `tag`.
fn holds(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|held| held.eq_ignore_ascii_case(tag))
}

/// Whether a birth of `tags` is affixed.
#[must_use]
pub fn affixed(tags: &[String]) -> bool {
    holds(tags, AFFIXES_TAG) && !holds(tags, NO_AFFIX_TAG)
}

/// The mods a birth of `seed` takes among `mods`, with their rows, in draw order (module docs):
/// its seed's named one, else for an affixed birth the draws `key` makes until their entries
/// reach `count`.
#[must_use]
pub fn draw<'a>(
    mods: &'a [BossMod],
    prefabs: &Prefabs,
    seed: &MobSeed,
    count: usize,
    key: u64,
) -> Vec<(usize, &'a BossMod)> {
    if let Some(name) = &seed.affix {
        let named = mods.iter().enumerate().find(|(_, row)| row.name == *name);
        return named.into_iter().collect();
    }
    let own = seed
        .prefab
        .as_ref()
        .map_or(&[][..], |prefab| &prefab.tags[..]);
    if !affixed(&seed.tags) || holds(own, NO_AFFIX_TAG) {
        return Vec::new();
    }
    let mut open: Vec<(usize, &BossMod)> = (mods.iter().enumerate())
        .filter(|(_, row)| row.share > 0.0 && runs(row, prefabs))
        .collect();
    let (mut drawn, mut entries) = (Vec::new(), 0);
    let apart = |a: &BossMod, b: &BossMod| a.apart.contains(&b.name) || b.apart.contains(&a.name);
    for turn in 0u64.. {
        if entries >= count || open.is_empty() {
            break;
        }
        let total: f64 = open.iter().map(|(_, row)| row.share).sum();
        let mixed = crate::worldgen::mix(key ^ 0x00b0_550d ^ turn.wrapping_mul(0x9e37_79b9));
        let mut left = (mixed >> 11) as f64 / (1u64 << 53) as f64 * total;
        let at = open.iter().position(|(_, row)| {
            left -= row.share;
            left < 0.0
        });
        let (index, row) = open.remove(at.unwrap_or(open.len() - 1));
        open.retain(|(_, other)| !apart(row, other));
        entries += row.counts();
        drawn.push((index, row));
    }
    drawn
}

/// The slots the `drawn` mods' abilities fill past a prefab's `held` slots of its `most` (a
/// prefab's 0x16 count), each with its ability, those the engine runs, in draw order.
#[must_use]
pub fn slots(
    drawn: &[(usize, &BossMod)],
    prefabs: &Prefabs,
    (held, most): (usize, usize),
) -> Vec<(u8, String)> {
    let most = most.min(MOST_SLOTS);
    let runs = drawn.iter().flat_map(|(_, row)| &row.slots).filter(|path| {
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
    /// The mob `id`'s mods' `held` effects put on it at `now` before its spawn is told, cast by
    /// itself, untold (module docs): what else they did, its own sheet's changes left to its
    /// spawn ([`Sim::own_born`]).
    pub(crate) fn affix_held(&mut self, id: EntityId, now: Instant) -> Application {
        let content = Arc::clone(&self.content);
        let mods = content.data.mob_tiers().mods();
        let affixed = self
            .ents
            .brain
            .get(&id)
            .and_then(|mind| mind.affix.as_deref());
        let rows: Vec<usize> = affixed
            .map(|affixed| affixed.rows().collect())
            .unwrap_or_default();
        let held = rows.iter().filter_map(|&row| mods.get(row));
        let mut out = Application::default();
        for path in held.flat_map(|row| &row.held) {
            if !ready(path, &content.prefabs) {
                debug!(effect = %path, "a boss mod's effect the engine does not run whole");
                continue;
            }
            let applied = self.apply_untold(id, path, now);
            let own = |out: &Outgoing| matches!(out.event, WorldEvent::MobSheetChanged { mob, .. } if mob == id);
            out.events
                .extend(applied.events.into_iter().filter(|out| !own(out)));
            out.spawns.extend(applied.spawns);
        }
        out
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

    /// The live modded mobs' parts due at `now` over `blocks` (module docs): what their triggers
    /// fired on since the last tick, their periodic effects and their slots' uses.
    pub(crate) fn tick_affixes(&mut self, blocks: &Blocks, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let mods = content.data.mob_tiers().mods();
        let mut events = Vec::new();
        let mut heard = std::mem::take(&mut self.affix_struck);
        heard.sort_unstable();
        heard.dedup();
        for (mob, other, dealt) in heard {
            if self.at(other, now).is_none() {
                continue;
            }
            let dice = &mut self.dice;
            let live = self.ents.brain.get_mut(&mob).filter(|mind| !mind.ai.dead());
            let affixed = live.and_then(|mind| mind.affix.as_deref_mut());
            let fired = affixed.map(|affixed| affixed.fire(mods, dealt, dice, now));
            for path in fired
                .into_iter()
                .flatten()
                .flat_map(|row| &mods[row].struck)
            {
                events.extend(match teleport(path, &content.prefabs) {
                    Some(swap) => self.affix_teleport(blocks, (mob, other), swap, now),
                    None if dealt => self.affix_on(blocks, (mob, mob), path, now),
                    None => self.affix_on(blocks, (other, mob), path, now),
                });
            }
        }
        let modded: Vec<EntityId> = (self.ents.brain.iter())
            .filter(|(_, mind)| mind.affix.is_some() && !mind.ai.dead())
            .map(|(&id, _)| id)
            .collect();
        for id in modded {
            let target = self.ents.brain.get(&id).and_then(|mind| mind.ai.target());
            let near = target.and_then(|target| {
                let (at, there) = (self.at(id, now)?, self.at(target, now)?);
                Some((target, crate::mobs::distance_3d(at, there)))
            });
            let Some(mind) = self.ents.brain.get_mut(&id) else {
                continue;
            };
            let Some(affixed) = mind.affix.as_deref_mut() else {
                continue;
            };
            let Some((target, near)) = near else {
                affixed.chasing = None;
                continue;
            };
            let (casts, uses) = affixed.due(mods, (target, near), now);
            let touches: Vec<_> = (uses.iter())
                .map(|(slot, _)| mind.first_use(*slot, &content.prefabs))
                .collect();
            for path in casts {
                events.extend(self.affix_on(blocks, (id, id), path, now));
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

    /// The mob `mob`'s teleport to `other`, or with `swap` `other`'s to it, at `now` over
    /// `blocks` (module docs).
    fn affix_teleport(
        &mut self,
        blocks: &Blocks,
        (mob, other): (EntityId, EntityId),
        swap: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (mover, anchor) = if swap { (other, mob) } else { (mob, other) };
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
