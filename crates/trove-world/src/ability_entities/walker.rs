//! A walking minion's brain (0xDE f0 `meleeBasic`, a chicken's, or `minionMelee`, a phoenix's;
//! [`trove_content::tables::Behaviour::walks`]): a mob's mind ([`crate::mobs`]) on the minion
//! store, so that `Sim::hostile` never takes it for a mob, its motion told as a mob's (OBSERVED,
//! the new capture's chickens: their velocities, 0x58, 0x2E and state keys are the mobs').
//!
//! It is born where its spawn throws it, its 0x2E f1 the velocity, at its prefab's 0x02 f22, whole
//! for a −1 and told (OBSERVED 24 of 24), and falls under its 0x2E f3, steering as it falls, as the
//! authority's velocity each tick shows (OBSERVED: 2.4 up 0.16 s after 4 up, under −10); what threw
//! it ends where it lands. Its activation is a mob's, its walking slow on (OBSERVED 24 of 24), and it
//! acts from the tick after.
//!
//! Its mind is a mob's with the prefab's numbers: 0x0E's MovementSpeed its chase, that × the AI's
//! `walk_slow` its wander (OBSERVED 6.8 and 2.04 blocks/s); the swing every 0x56 f3 × stat 24; no
//! leash (none in the exe's state, FACT `FUN_14061de30`). It takes the nearest of `turret`'s foes
//! within 0x56 f6 + [`SEARCH_MARGIN`] (3D), and every 0xDE f2 seconds or when its target is lost
//! takes the nearest anew, keeping its target when none is near (FACT `FUN_14061de30`,
//! `FUN_14077a140`), but while a taunt's finder turns it to the taunt's holder, which it takes at
//! each tick (`crate::effects`; the Solarion's step SO7). It runs at a target past its hold, where
//! the distance² is reach² − [`HOLD_SHARE`] × (reach² − f0²), holds there, and backs away under
//! 0xDE f0 (FACT `FUN_140613750`, on the ground plane as a mob's, ours). What it takes passes
//! `Sim::valid_target` (the glitches step ML4).
//!
//! A `minionMelee`'s map has no `return` state, and what its give-up does then is UNKNOWN, so it
//! never gives up by time and stays where its target is lost, as a boss's mind does. With no
//! target, farther than its 0xDE f5 from its owner, a player, on the ground plane, it goes to it in
//! state 5, then stands within it in state 1 (FACT the state map, `FUN_14074eb30`; OBSERVED the
//! phoenix's 2.45 blocks for its 2.5) until its owner is past it by `allies.follow_margin` (ours,
//! as an ally's `start_after` over its `keep_near`), at the ally pace (`crate::allies`): its
//! owner's speed, told as its `MatchOwnerSpeed` set (OBSERVED), while its owner goes faster than
//! `speed_step`, else its walk; its wander within it and a catch-up are left out (ours). Its state
//! goes out on 0x25C (FACT `FUN_14074eb30`), the key on a change only, leaving out the official
//! 0.04 s flicker between 1 and 2 and between 1 and 5 (OBSERVED, unexplained).
//!
//! When its mind would swing it uses a sequence of its brain's: a draw by f2's weight among those
//! not cooling, as a boss's (ours, the exe's pick is not in the client, `FUN_1406126c0` calling a
//! slot empty there), each ability in turn from the end of the last, in its slot of
//! [`Prefab::brain_abilities`]; losing its target ends the sequence (ours, the exe is silent). A
//! use goes out as a mob's, without the 0x16 first-use touch (as a mob's and a turret's). It plays
//! its 0x6C's state: from the use to the animation's end its f19 slows it (OBSERVED: on at the use,
//! off 1.3 s on, the chicken's 1.33 s), and in each hit window, or at a single hit, its 0x6C's
//! shape, at the bone or else its feet, or off a bone at its own place and facing, takes what is
//! hostile with its 0x6C's hit, from the minion and with its stats, and wears the blocks in it as
//! an explosion's (FACT, as a player's 0x6C, `crate::combat`'s melee; OBSERVED 149 hits, 121 within
//! 0.4 s of a use, none past 1.0 s, the chicken's window 0.33 to 1 s). What it hit stays out until
//! a window opens or a use begins, so `hit`s of one use take a target once (FACT `FUN_14076f7f0`,
//! `FUN_14076e410`). A use of a 0xBA fires one bullet at each shot event, as a mob's, by a turret's
//! volley at its target (INFERRED, a creature's never seen), and a use of a 0x184 channels as a
//! mob's does (`uses`), its f14 mods left out (ours; the Dracolyte's step DR10). A sequence whose
//! first ability, a 0x6C, a 0x184 or a 0x10E, is behind an `AreaPhysics` 0x11E is drawn only while
//! that shape meets its target's body, on the use's bone placed as its hit at its swing's first
//! frame, and for a 0x10E, which swings nothing, at the hand's reach (`Sim::gate`; FACT
//! `FUN_140702120` runs the shape as a finder, INFERRED as the server's pick; testing only the
//! brain's target is ours; the Fae Trickster's step FT7, the glitches step GL11), and a sequence
//! holding a 0x6C whose state its set lacks never is (FACT `FUN_14076dda0` plays nothing for it,
//! which never hits); one behind a `Shoot` or `Throw` gate only while it finds its target
//! (`Sim::aim_gate`; glitches ML5); with none to draw it follows its target and tells nothing. A
//! 0x10E puts its f2 on itself at once, as a mob's (FACT `FUN_140742d50`), drawn too behind a
//! `finder` gate while its finder finds someone about it, as a mob's (the Shadow Hunter's step
//! SH4); that use is tried at each think while it holds a target, at any distance and without its
//! mind's ask, one not drawn again after [`RETRY_SHARE`] of its action time (FACT `FUN_1406126c0`,
//! `FUN_14077a410`), a drawn one after its action time, as its mind's swings (ours; the glitches
//! step GL12). The f23 of a 0x6C, or the f17 of a 0x184, holds that ability from its use, and at
//! its end its 0x112 tells `CooldownComplete` with two empty strings (OBSERVED 5 of 5 on
//! phoenixes). What its mind asks waits for the last use's end or a cooled ability while it has a
//! target (ours; OBSERVED, a phoenix's next use in the frame of that `CooldownComplete`). Left out:
//! the animation's `movespeed_` and `rotate_off` events, and the `redirectaggro` tag that wins a
//! pick at once (FACT `FUN_14077a140`), held only by player-side minions such as decoys, so it
//! matters only in PvP.
//!
//! The stat effects of its spawn's 0x11A f14 go on its sheet, unended, told in its birth's frame as
//! a mob's sheet's above its slows' keys, each effect under an id of its own; no 0x102 names them
//! (OBSERVED 21 of 21, whose keys start at 0: ours, the keys name the entries). One there, or
//! listed under a one-shot 0x5C there, goes on at its birth only if its own 0x1DE and its 0x5C's
//! hold, tested on the minion, or with f2 on its owner ([`Sim::meets_as`]; the Shadow Hunter's
//! step SH3). Its speed is its use's slow times its sheet's effects' factor, as a mob's (the Tomb
//! Raiser's step TR7).

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{EffectDetail, Prefab, Sequence, StatEffect};

use super::EntitySpawn;
use super::turret::ACTION_TIME_MOD;
use super::uses::Uses;
use crate::combat::Dice;
use crate::content::WorldContent;
use crate::cooldowns::COOLDOWN_COMPONENT;
use crate::data::{Ai, Data};
use crate::effects::mods_source;
use crate::events::{EntityId, EntityIds, Outgoing, WorldEvent};
use crate::instance::Sim;
use crate::mobs::sheet::{FIRST_EFFECT_KEY, MOVEMENT_SPEED, MobModifier, MobSheet};
use crate::mobs::{Act, Brain, Leader, MOB_BOUNDS, MOB_GRAVITY, MobSeed, settle};
use crate::motion::{Blocks, body_box, overlaps};
use crate::stats::{STAT_COUNT, Source, StatSheet};

/// How much beyond its 0x56 f6 a melee brain looks for a target, in blocks (FACT `FUN_14061de30`).
pub(crate) const SEARCH_MARGIN: f32 = 10.0;

/// The share of the gap between reach² and near² inside reach where a melee brain holds (FACT
/// `FUN_140613750`).
pub(crate) const HOLD_SHARE: f32 = 0.3;

/// The share of a walker's action time after which a refused `finder`-gated use is tried again
/// (FACT `FUN_14077a410`).
pub(crate) const RETRY_SHARE: f32 = 0.25;

/// The stat effect of `path`, in `content`.
fn stat_effect<'a>(content: &'a WorldContent, path: &str) -> Option<&'a StatEffect> {
    let effect = content.prefabs.get(path)?.effect.as_ref()?;
    match &effect.detail {
        EffectDetail::Stats(stats) => Some(stats),
        _ => None,
    }
}

/// `sheet` under the stat effects `mods` (module docs).
pub(super) fn under_mods(
    sheet: [f32; STAT_COUNT],
    content: &WorldContent,
    mods: &[String],
) -> [f32; STAT_COUNT] {
    if mods.is_empty() {
        return sheet;
    }
    let held = mods.iter().filter_map(|path| stat_effect(content, path));
    let mut stats = StatSheet::new(sheet);
    stats.set(
        Source::Effect(0),
        held.flat_map(|stats| stats.modifiers.iter().cloned())
            .collect(),
    );
    stats.values()
}

/// The entries the stat effects `mods` of the minion `id` take on its 0x0E f1 (module docs).
pub(super) fn mods_told(
    id: EntityId,
    content: &WorldContent,
    mods: &[String],
    ids: &mut EntityIds,
) -> Vec<(u64, MobModifier)> {
    let mut entries = Vec::new();
    for stats in mods.iter().filter_map(|path| stat_effect(content, path)) {
        let source = mods_source(stats, id, ids.next());
        for modifier in &stats.modifiers {
            let entry = MobModifier {
                modifier: modifier.clone(),
                // The id's eight bytes as they are.
                source: source.0 as i64,
            };
            entries.push((FIRST_EFFECT_KEY + entries.len() as u64, entry));
        }
    }
    entries
}

/// Where a walker of `prefab` thrown at `at` starts: `at`, or out of the blocks when it is in them.
pub(super) fn thrown_from(blocks: &Blocks, prefab: &Prefab, at: [f32; 3], ai: &Ai) -> [f32; 3] {
    let bounds = prefab.bounds.unwrap_or(MOB_BOUNDS);
    if overlaps(body_box(at, bounds), blocks) {
        settle(at, bounds, ai, blocks)
    } else {
        at
    }
}

/// A walker's mind (module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Walker {
    brain: Brain,
    /// How far it looks for a target.
    search: f32,
    /// Its time between picks.
    period: Duration,
    /// When it next picks anew.
    picks: Instant,
    /// Its use's slow while on.
    slow: Option<f32>,
    /// Its slots' abilities and its use under way.
    pub(super) uses: Uses,
    /// Whether its mind would swing, and it has not yet.
    asked: bool,
    /// When it next tries its `finder`-gated uses (module docs).
    retry: Instant,
    /// The slots its sequence uses still.
    next: VecDeque<usize>,
    /// Until when each slot's ability cools.
    cooling: BTreeMap<usize, Instant>,
}

impl Walker {
    /// The mind of `id` of `prefab`, thrown at `now` as `spawn` says over the ground `stands`, its
    /// home, with the 0x0E `sheet` its birth sends and the AI of `data` to start from (module docs).
    pub(super) fn born(
        id: EntityId,
        prefab: &Prefab,
        spawn: &EntitySpawn,
        stands: [f32; 3],
        sheet: &[f32; STAT_COUNT],
        now: Instant,
        data: &Data,
    ) -> Self {
        let behaviour = prefab.behaviour.as_ref();
        let (reach, near, period) = behaviour.map_or((0.0, 0.0, 0.0), |behaviour| {
            (behaviour.reach, behaviour.near, behaviour.give_up)
        });
        let speed = sheet[MOVEMENT_SPEED];
        let search = prefab.search.unwrap_or(0.0) + SEARCH_MARGIN;
        let hold = (reach * reach - HOLD_SHARE * (reach * reach - near * near)).sqrt();
        let action = prefab.action_time.unwrap_or(0.0) * sheet[ACTION_TIME_MOD];
        let returns = !behaviour.is_some_and(|behaviour| behaviour.is("minionMelee"));
        let ai = Ai {
            speed,
            ..data.tuning().ai
        };
        let ai = Ai {
            wake: Duration::ZERO,
            walk_speed: ai.chase_speed() * ai.walk_slow,
            leash_radius: f32::INFINITY,
            close_in: hold,
            attack_period: Duration::try_from_secs_f32(action).unwrap_or_default(),
            give_up: if returns { ai.give_up } else { Duration::MAX },
            ..ai
        };
        let seed = MobSeed {
            ai,
            reach,
            near,
            search,
            // As a boss's, no `return` state (module docs).
            boss: !returns,
            ..MobSeed::new("", data, 1.0).with_body(
                prefab.bounds.unwrap_or(MOB_BOUNDS),
                prefab.gravity.unwrap_or(MOB_GRAVITY),
            )
        };
        let period = Duration::try_from_secs_f64(period).unwrap_or_default();
        Self {
            brain: Brain::new(id, stands, spawn.yaw.unwrap_or(0.0), &seed, now)
                .thrown(spawn.position, spawn.velocity),
            search,
            period,
            picks: now + period,
            slow: None,
            uses: Uses::default(),
            asked: false,
            retry: now,
            next: VecDeque::new(),
            cooling: BTreeMap::new(),
        }
    }

    /// The walker with its slots' `items`.
    pub(super) fn with(self, items: &[(EntityId, String)]) -> Self {
        Self {
            uses: Uses::of(items),
            ..self
        }
    }

    /// Its speed from now on under its use's `slow` and its `sheet`'s factor: the count of its
    /// 0x0E map, the sheet's with its slows (module docs).
    pub(crate) fn pace(&mut self, slow: Option<f32>, sheet: &MobSheet) -> usize {
        self.slow = slow;
        let factor = slow.unwrap_or(1.0) * sheet.movement_factor();
        self.brain.set_speed_factor(factor);
        let walking = self.brain.target().is_none();
        sheet.len() + usize::from(walking) + usize::from(slow.is_some())
    }

    /// Its time between swings from now on (`crate::fuel`'s upgrades).
    pub(crate) fn act_every(&mut self, period: Duration) {
        self.brain.set_attack_period(period);
    }

    /// Its use's slow while on.
    pub(crate) fn slow(&self) -> Option<f32> {
        self.slow
    }

    /// Its brain, which moves it as a mob's.
    pub(crate) fn brain(&self) -> &Brain {
        &self.brain
    }

    /// The slot of `ability`.
    fn slot_of(&self, ability: &str) -> Option<usize> {
        self.uses
            .items
            .iter()
            .position(|(_, path)| path.eq_ignore_ascii_case(ability))
    }

    /// The sequence of `creature` it uses at `now` among those that `opens` (module docs):
    /// `dice` are asked only between two.
    fn draw<'p>(
        &self,
        creature: &'p Prefab,
        (now, opens): (Instant, &[bool]),
        dice: &mut Dice,
    ) -> Option<&'p Sequence> {
        let cools = |ability: &String| {
            let until = self.slot_of(ability).and_then(|at| self.cooling.get(&at));
            until.is_some_and(|until| now < *until)
        };
        let open: Vec<_> = creature
            .sequences
            .iter()
            .zip(opens)
            .filter(|&(sequence, &opens)| opens && sequence.weight > 0)
            .map(|(sequence, _)| sequence)
            .filter(|sequence| !sequence.abilities.iter().any(cools))
            .collect();
        let mut roll = match open.as_slice() {
            [_, _, ..] => dice.unit() * open.iter().map(|s| s.weight).sum::<u32>() as f32,
            _ => 0.0,
        };
        let drawn = open.iter().find(|sequence| {
            let weight = sequence.weight as f32;
            let lands = roll < weight;
            roll -= weight;
            lands
        });
        drawn.or(open.last()).copied()
    }

    /// The slots of `sequence`'s abilities, by their order.
    fn slots(&self, sequence: &Sequence) -> VecDeque<usize> {
        let slots = sequence.abilities.iter();
        slots.filter_map(|ability| self.slot_of(ability)).collect()
    }

    /// Whether it looks for a target among `foes` at `now`: its search when its retarget is due
    /// or its target lost, else as its mind looks while idle ([`Brain::picks`]).
    fn picks(&self, now: Instant, foes: &[(EntityId, [f32; 3])]) -> Option<f32> {
        let held = self.brain.target().filter(|_| !self.brain.taunted());
        let due = held.is_some_and(|held| now >= self.picks || !foes.iter().any(|f| f.0 == held));
        due.then_some(self.search).or_else(|| self.brain.picks(now))
    }

    /// Its pick at `now` among `foes` (module docs): nothing while idle, where its mind takes
    /// the target it is offered, or taunted, where it takes its taunter.
    fn pick(&mut self, now: Instant, foes: &[(EntityId, [f32; 3])], acts: &mut Vec<Act>) {
        let Some(held) = self.brain.target().filter(|_| !self.brain.taunted()) else {
            return;
        };
        let lost = !foes.iter().any(|&(foe, _)| foe == held);
        // A walk that waited made no offer: it looks again at the next tick.
        if (!lost && now < self.picks) || !self.brain.looked(now) {
            return;
        }
        self.picks = now + self.period;
        if let Some(foe) = self.brain.aggro(now).filter(|&foe| foe != held) {
            self.brain.retarget(now, foe, acts);
        }
    }
}

impl Sim {
    /// The brain of `id`: a mob's, else a walking minion's.
    pub(crate) fn any_brain(&self, id: EntityId) -> Option<&Brain> {
        if let Some(mind) = self.ents.brain.get(&id) {
            return Some(&mind.ai);
        }
        Some(&self.ents.minion.get(&id)?.walker.as_ref()?.brain)
    }

    /// [`Sim::any_brain`], to change.
    pub(crate) fn any_brain_mut(&mut self, id: EntityId) -> Option<&mut Brain> {
        if let Some(mind) = self.ents.brain.get_mut(&id) {
            return Some(&mut mind.ai);
        }
        Some(&mut self.ents.minion.get_mut(&id)?.walker.as_mut()?.brain)
    }

    /// The stat effects of `mods` that the minion `id` of `owner` takes at its birth at `now`
    /// (module docs): those whose own 0x1DE holds, a one-shot 0x5C's list in its place.
    pub(super) fn folded_mods(
        &self,
        mods: &[String],
        (id, owner): (EntityId, EntityId),
        now: Instant,
    ) -> Vec<String> {
        let held = |path: &String| {
            let prefab = self.content.prefabs.get(path)?;
            let holds = (prefab.requirements.as_ref())
                .is_none_or(|needs| self.meets_as((id, Some(owner)), needs, now));
            holds.then_some(prefab)
        };
        let mut folded = Vec::new();
        for prefab in mods.iter().filter_map(held) {
            match prefab.effect.as_ref().map(|effect| &effect.detail) {
                Some(EffectDetail::Stats(_)) => folded.push(prefab.path.clone()),
                Some(EffectDetail::Apply(list)) => {
                    let listed = list.effects.iter().filter_map(held);
                    folded.extend(listed.map(|stats| stats.path.clone()));
                }
                _ => {}
            }
        }
        folded
    }

    /// The walker `id`'s brain at `now` over `blocks`, its `taunts` at this tick
    /// ([`Sim::walker_taunts`]; module docs): what it tells; nothing for one not yet active, dead
    /// or of another class.
    pub(super) fn walker(
        &mut self,
        blocks: &Blocks,
        (id, taunts): (EntityId, &BTreeMap<EntityId, Vec<EntityId>>),
        now: Instant,
    ) -> Vec<Outgoing> {
        let acts = self
            .ents
            .minion
            .get(&id)
            .is_some_and(|minion| minion.active && minion.walker.is_some());
        if !acts || self.ents.dead(id) {
            return Vec::new();
        }
        let foes: Vec<(EntityId, [f32; 3])> = self
            .foes(id, now, f32::INFINITY)
            .into_iter()
            .filter_map(|foe| Some((foe, self.at(foe, now)?)))
            .collect();
        let taunter = (taunts.get(&id).into_iter().flatten())
            .find(|&&holder| foes.iter().any(|&(foe, _)| foe == holder))
            .copied();
        // The first valid of those within its search, nearest first, when it looks (module docs).
        let walker = self.ents.minion.get(&id).and_then(|m| m.walker.as_ref());
        let looks = walker.and_then(|walker| {
            let radius = walker.picks(now, &foes)?;
            Some(walker.brain.candidates(now, radius, &foes))
        });
        let pick = looks.and_then(|looks| self.first_valid(blocks, id, looks, now).ok());
        if let Some(pick) = pick
            && let Some(brain) = self.any_brain_mut(id)
        {
            brain.offer(now, pick);
        }
        self.route(blocks, &[id], now);
        let content = Arc::clone(&self.content);
        let spawned = self.ents.spawned.get(&id).map_or("", |s| s.prefab.as_str());
        let creature = content.prefabs.get(spawned);
        // A self-cast behind a `finder` gate, tried without its mind's ask (module docs).
        let seeks = |sequence: &Sequence| {
            let first = sequence.abilities.first();
            let used = first.and_then(|first| content.prefabs.get(first));
            used.is_some_and(|used| used.gate_finder.is_some() && used.self_cast.is_some())
        };
        let seeking = creature.is_some_and(|c| c.sequences.iter().any(seeks));
        let owner = self.ents.owner.get(&id).and_then(|owner| {
            let player = self.players.get(self.ents.session.get(owner)?)?;
            let going = player.velocity[0].hypot(player.velocity[2]);
            Some((player.position.to_array(), going))
        });
        let Some(minion) = self.ents.minion.get_mut(&id) else {
            return Vec::new();
        };
        let brain = minion.behaviour.class.clone();
        let (follows, within) = (minion.behaviour.is("minionMelee"), minion.behaviour.follow);
        let held = minion.sheet.matched();
        let Some(walker) = &mut minion.walker else {
            return Vec::new();
        };
        let (step, walk) = (
            content.data.tuning().allies.speed_step,
            walker.brain.chase_speed() * content.data.tuning().ai.walk_slow,
        );
        // The ally pace: its owner's speed while it goes, kept within a step, else a walk.
        let matched = owner.filter(|&(_, going)| going > step).map(|(_, going)| {
            held.filter(|old| (old - going).abs() <= step)
                .unwrap_or(going)
        });
        let leader = owner.filter(|_| follows).map(|(at, _)| Leader {
            at,
            within,
            starts: within + content.data.tuning().allies.follow_margin,
            speed: matched.unwrap_or(walk),
        });
        walker.brain.lead(leader);
        walker.brain.taunt(taunter);
        let mut acts = Vec::new();
        walker.pick(now, &foes, &mut acts);
        acts.extend(walker.brain.think(now, &foes, blocks));
        let matched = matched.filter(|_| walker.brain.following());
        let rematch = (matched != held)
            .then(|| minion.sheet.match_speed(matched, id))
            .flatten()
            .map(|mut change| {
                change.size = walker.pace(walker.slow(), &minion.sheet);
                change
            });
        walker.asked |= acts.iter().any(|act| matches!(act, Act::Swing { .. }));
        walker.asked &= walker.brain.target().is_some();
        if walker.brain.target().is_none() {
            walker.next.clear();
        }
        acts.retain(|act| !matches!(act, Act::Swing { .. }));
        let tells =
            creature.is_some_and(|creature| creature.components.contains(&COOLDOWN_COMPONENT));
        let mut cooled = Vec::new();
        walker.cooling.retain(|&slot, until| {
            let over = *until <= now;
            if over && tells {
                cooled.extend(walker.uses.items.get(slot).map(|(_, path)| path.clone()));
            }
            !over
        });
        let tries = seeking && walker.brain.target().is_some() && now >= walker.retry;
        let asked = walker.asked;
        let draws = (asked || tries) && !walker.uses.busy() && walker.next.is_empty();
        let (at, yaw, target) = (
            walker.brain.position(now),
            walker.brain.yaw(),
            walker.brain.target(),
        );
        minion.target = target;
        if let Some(place) = self.ents.place.get_mut(&id) {
            place.at = at;
            place.yaw = Some(yaw);
        }
        // Each sequence asked or tried whose first ability's gate finds the target and whose every
        // ability's state the creature plays (module docs).
        let opens: Vec<bool> = if draws {
            let sequences = creature.iter().flat_map(|c| &c.sequences);
            sequences
                .map(|sequence| {
                    let absent = |ability: &String| content.swings.absent(spawned, ability);
                    let first = sequence.abilities.first();
                    (if seeks(sequence) { tries } else { asked })
                        && !sequence.abilities.iter().any(absent)
                        && first.is_none_or(|first| self.gate(blocks, id, first, now))
                })
                .collect()
        } else {
            Vec::new()
        };
        let told = self.told_of(id);
        let mut events: Vec<Outgoing> = acts
            .into_iter()
            .filter_map(|act| told_act(id, &brain, act))
            .flat_map(|event| self.to_told(&told, &event))
            .collect();
        if let Some(change) = rematch {
            let event = WorldEvent::MobSheetChanged { mob: id, change };
            events.extend(self.to_told(&told, &event));
        }
        for path in cooled {
            let event = WorldEvent::MinionCooled { minion: id, path };
            events.extend(self.to_told(&told, &event));
        }
        let walker = self.ents.minion.get_mut(&id);
        let Some(walker) = walker.and_then(|minion| minion.walker.as_deref_mut()) else {
            return events;
        };
        if draws {
            let drawn =
                creature.and_then(|creature| walker.draw(creature, (now, &opens), &mut self.dice));
            walker.next = drawn.map_or_else(VecDeque::new, |sequence| walker.slots(sequence));
            walker.asked = asked && walker.next.is_empty();
            if tries {
                let sought = drawn.is_some_and(seeks) && !walker.next.is_empty();
                let period = walker.brain.attack_period();
                walker.retry = now
                    + if sought {
                        period
                    } else {
                        period.mul_f32(RETRY_SHARE)
                    };
            }
        }
        let slot = (!walker.uses.busy()).then(|| walker.next.pop_front());
        let using = slot.flatten().and_then(|slot| {
            let (item, path) = walker.uses.items.get(slot)?;
            Some((slot, *item, path.as_str(), content.prefabs.get(path)))
        });
        let used = using.map(|(slot, item, ..)| (slot, item));
        let mut slow = None;
        if let Some((slot, _, path, ability)) = using {
            let lasts = content.swings.get(spawned, path).is_some()
                || content.shots.get(spawned, path).is_some()
                || ability.is_some_and(|ability| ability.self_cast.is_some());
            if lasts {
                walker.uses.begin(slot, now);
                slow = ability.and_then(|ability| ability.swing.as_ref()?.slow);
            }
            let cooldown = ability.and_then(|ability| {
                let channel = ability.channel.as_ref().map(|channel| channel.cooldown);
                let cast = ability.self_cast.as_ref().map(|cast| cast.cooldown);
                ability
                    .swing
                    .as_ref()
                    .map(|swing| swing.cooldown)
                    .or(channel)
                    .or(cast)
            });
            let cooldown = cooldown.and_then(|secs| Duration::try_from_secs_f64(secs).ok());
            if let Some(cooldown) = cooldown.filter(|cooldown| !cooldown.is_zero()) {
                walker.cooling.insert(slot, now + cooldown);
            }
        }
        if let Some((slot, item)) = used {
            let slot = u8::try_from(slot).unwrap_or(0);
            let event = WorldEvent::MinionUsed { minion: id, slot };
            events.extend(self.to_told(&told, &event));
            if slow.is_some() {
                events.extend(self.swing_slow(id, item, slow));
            }
        }
        events.extend(self.swing_on(blocks, id, now));
        events
    }

    /// The walker `id`'s use of `item` slows it by `slow`, or no longer (module docs): told as a mob's
    /// shot's.
    pub(super) fn swing_slow(
        &mut self,
        id: EntityId,
        item: EntityId,
        slow: Option<f32>,
    ) -> Vec<Outgoing> {
        let Some(minion) = self.ents.minion.get_mut(&id) else {
            return Vec::new();
        };
        let Some(walker) = &mut minion.walker else {
            return Vec::new();
        };
        let size = walker.pace(slow, &minion.sheet);
        let walking = walker.brain.target().is_none();
        let event = WorldEvent::MobCast {
            mob: id,
            ability: item,
            slow,
            walking,
            size,
        };
        self.to_told(&self.told_of(id), &event)
    }
}

/// What the players are told of `act` of the walker `id` of the class `brain`.
fn told_act(id: EntityId, brain: &str, act: Act) -> Option<WorldEvent> {
    Some(match act {
        Act::Move {
            position,
            yaw,
            look,
            velocity,
        } => WorldEvent::MobMoved {
            mob: id,
            position,
            yaw,
            look,
            velocity,
        },
        Act::Turn { yaw } => WorldEvent::MobTurned { mob: id, yaw },
        Act::Velocity { velocity } => WorldEvent::MobVelocity { mob: id, velocity },
        Act::Push { velocity } => WorldEvent::MobPushed { mob: id, velocity },
        Act::Position {
            position,
            velocity,
            yaw,
        } => WorldEvent::MobPosition {
            mob: id,
            position,
            velocity,
            yaw,
        },
        Act::Placed { position } => WorldEvent::MobPlaced { mob: id, position },
        Act::State(state) => WorldEvent::WalkerState {
            minion: id,
            brain: brain.to_owned(),
            state,
        },
        Act::Swing { .. }
        | Act::Use { .. }
        | Act::Hit { .. }
        | Act::Home
        | Act::Pace { .. }
        | Act::Cast { .. }
        | Act::Shoot { .. }
        | Act::Cooled { .. } => {
            return None;
        }
    })
}
