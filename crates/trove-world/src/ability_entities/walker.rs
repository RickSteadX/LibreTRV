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
//! `FUN_14077a140`). It runs at a target past its hold, where the distance² is reach² −
//! [`HOLD_SHARE`] × (reach² − f0²), holds there, and backs away under 0xDE f0 (FACT `FUN_140613750`,
//! on the ground plane as a mob's, ours).
//!
//! A `minionMelee`'s map has no `return` state, and what its give-up does then is UNKNOWN, so it
//! never gives up by time and stays where its target is lost, as a boss's mind does; it stays on the
//! ground and does not follow its owner (ours, FACT its follow's numbers are all 0). Its state goes
//! out on 0x25C (FACT `FUN_14074eb30`), the key on a change only, leaving out the official 0.04 s
//! flicker between 1 and 2 (OBSERVED, unexplained).
//!
//! When its mind would swing it uses a sequence of its brain's: a draw by f2's weight among those
//! not cooling, as a boss's (ours, the exe's pick is not in the client, `FUN_1406126c0` calling a
//! slot empty there), each ability in turn from the end of the last, in its slot of
//! [`Prefab::brain_abilities`]; losing its target ends the sequence (ours, the exe is silent).
//! A use goes out as a mob's, without the 0x16 first-use touch (as a mob's and a turret's). It plays
//! its 0x6C's state: from the use to the animation's end its f19 slows it (OBSERVED: on at the use,
//! off 1.3 s on, the chicken's 1.33 s), and in each hit window, or at a single hit, its 0x6C's shape,
//! at the bone or else its feet, or off a bone at its own place and facing, takes what is hostile
//! with its 0x6C's hit, from the minion and with its stats, and wears the blocks in it as an
//! explosion's (FACT, as a player's 0x6C, `crate::combat`'s melee; OBSERVED 149 hits, 121 within
//! 0.4 s of a use, none past 1.0 s, the chicken's window 0.33 to 1 s). What it hit stays out until a
//! window opens or a use begins, so `hit`s of one use take a target once (FACT `FUN_14076f7f0`,
//! `FUN_14076e410`). A use of a 0xBA fires one bullet at each shot event, as a mob's, by a turret's
//! volley at its target (INFERRED, a creature's never seen). The f23 of a 0x6C holds that ability
//! from its use, and at its end its 0x112 tells `CooldownComplete` with two empty strings (OBSERVED
//! 5 of 5 on phoenixes). What its mind asks waits for the last use's end or a cooled ability while it
//! has a target (ours; OBSERVED, a phoenix's next use in the frame of that `CooldownComplete`). Left
//! out: the animation's `movespeed_` and `rotate_off` events, and the `redirectaggro` tag that wins
//! a pick at once (FACT `FUN_14077a140`), held only by player-side minions such as decoys, so it
//! matters only in PvP.
//!
//! The stat effects of its spawn's 0x11A f14 go on its sheet, unended, told in its birth's frame as a
//! mob's sheet's above its slows' keys, each effect under an id of its own; no 0x102 names them
//! (OBSERVED 21 of 21, whose keys start at 0: ours, the keys name the entries).

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{DamageParameters, EffectDetail, Prefab, StatEffect, SwingPath};

use super::turret::ACTION_TIME_MOD;
use super::{EntitySpawn, Target, distance, root_of};
use crate::attack::{self, AttackReach};
use crate::combat::{Anchor, Dice, MOB_HEIGHT, MeleeReach, Sweep, TARGET_RADIUS};
use crate::content::WorldContent;
use crate::data::{Ai, Data};
use crate::effects::mods_source;
use crate::events::{EntityId, EntityIds, Outgoing, WorldEvent};
use crate::instance::Sim;
use crate::mobs::sheet::{FIRST_EFFECT_KEY, MOVEMENT_SPEED, MobModifier};
use crate::mobs::{Act, Brain, MOB_BOUNDS, MOB_GRAVITY, MobSeed, settle};
use crate::motion::{Blocks, Terrain, body_box, overlaps};
use crate::stats::{STAT_COUNT, Source, StatSheet};
use crate::{BlockPos, Position};

/// How much beyond its 0x56 f6 a melee brain looks for a target, in blocks (FACT `FUN_14061de30`).
const SEARCH_MARGIN: f32 = 10.0;

/// The share of the gap between reach² and near² inside reach where a melee brain holds (FACT
/// `FUN_140613750`).
const HOLD_SHARE: f32 = 0.3;

/// What tells a cooled ability's `CooldownComplete` (FACT `FUN_14065c810`, note 1.1).
const COOLDOWN_COMPONENT: u64 = 0x112;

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

/// A walker's use under way (module docs).
#[derive(Clone, Debug, PartialEq)]
struct Swing {
    /// The slot of its ability.
    slot: usize,
    began: Instant,
    /// How far into it its last tick was, in seconds.
    reached: f32,
    /// What it hit, since its last window opened.
    struck: Vec<EntityId>,
    /// The blocks it wore, as long.
    worn: Vec<BlockPos>,
    /// How many of its shot events fired.
    fired: usize,
}

/// The first moment of `path` in (`from`, `to`] seconds where it may hit: in a hit window, or at a
/// single hit.
fn hit_time(path: &SwingPath, from: f32, to: f32) -> Option<f32> {
    let window = path
        .hit_windows()
        .into_iter()
        .find(|&(begin, end)| begin <= to && from <= end);
    window
        .map(|(begin, end)| to.clamp(begin, end))
        .or_else(|| path.hits().find(|&hit| from < hit && hit <= to))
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
    /// How many entries its spawn's f14 holds on its 0x0E f1.
    mods: usize,
    /// Its slots' abilities: each one's id and prefab.
    items: Vec<(EntityId, String)>,
    /// Whether its mind would swing, and it has not yet.
    asked: bool,
    /// The slots its sequence uses still.
    next: VecDeque<usize>,
    /// Until when each slot's ability cools.
    cooling: BTreeMap<usize, Instant>,
    /// Its use under way.
    swing: Option<Swing>,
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
            aggro_radius: search,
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
            mods: 0,
            items: Vec::new(),
            asked: false,
            next: VecDeque::new(),
            cooling: BTreeMap::new(),
            swing: None,
        }
    }

    /// The walker with `mods` entries from its spawn's f14 and its slots' `items`.
    pub(super) fn with(self, mods: usize, items: &[(EntityId, String)]) -> Self {
        Self {
            mods,
            items: items.to_vec(),
            ..self
        }
    }

    /// The slot of `ability`.
    fn slot_of(&self, ability: &str) -> Option<usize> {
        self.items
            .iter()
            .position(|(_, path)| path.eq_ignore_ascii_case(ability))
    }

    /// The slots of the sequence of `creature` it uses at `now` (module docs): `dice` are asked only
    /// between two.
    fn draw(&self, creature: &Prefab, now: Instant, dice: &mut Dice) -> VecDeque<usize> {
        let cools = |ability: &String| {
            let until = self.slot_of(ability).and_then(|at| self.cooling.get(&at));
            until.is_some_and(|until| now < *until)
        };
        let open: Vec<_> = creature
            .sequences
            .iter()
            .filter(|sequence| sequence.weight > 0 && !sequence.abilities.iter().any(cools))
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
        drawn
            .or(open.last())
            .map(|sequence| {
                let slots = sequence.abilities.iter();
                slots.filter_map(|ability| self.slot_of(ability)).collect()
            })
            .unwrap_or_default()
    }

    /// Its pick at `now` among `foes`, nearest first (module docs): nothing while idle, where its
    /// mind takes the nearest within its search.
    fn pick(&mut self, now: Instant, foes: &[(EntityId, [f32; 3])], acts: &mut Vec<Act>) {
        let Some(held) = self.brain.target() else {
            return;
        };
        let lost = !foes.iter().any(|&(foe, _)| foe == held);
        if !lost && now < self.picks {
            return;
        }
        self.picks = now + self.period;
        let here = self.brain.position(now);
        let nearest = foes
            .iter()
            .find(|&&(_, at)| distance(here, at) <= self.search);
        if let Some(&(foe, _)) = nearest.filter(|&&(foe, _)| foe != held) {
            self.brain.retarget(now, foe, acts);
        }
    }
}

impl Sim {
    /// The walker `id`'s brain at `now` over `blocks` (module docs): what it tells; nothing for one
    /// not yet active, dead or of another class.
    pub(super) fn walker(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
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
        let content = Arc::clone(&self.content);
        let spawned = self.ents.spawned.get(&id).map_or("", |s| s.prefab.as_str());
        let creature = content.prefabs.get(spawned);
        let Some(minion) = self.ents.minion.get_mut(&id) else {
            return Vec::new();
        };
        let brain = minion.behaviour.class.clone();
        let Some(walker) = &mut minion.walker else {
            return Vec::new();
        };
        let mut acts = Vec::new();
        walker.pick(now, &foes, &mut acts);
        acts.extend(walker.brain.think(now, &foes, blocks));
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
                cooled.extend(walker.items.get(slot).map(|(_, path)| path.clone()));
            }
            !over
        });
        if walker.asked && walker.swing.is_none() && walker.next.is_empty() {
            walker.next = creature.map_or_else(VecDeque::new, |creature| {
                walker.draw(creature, now, &mut self.dice)
            });
            walker.asked = walker.next.is_empty();
        }
        let slot = walker.swing.is_none().then(|| walker.next.pop_front());
        let used = slot.flatten().and_then(|slot| {
            let (item, path) = walker.items.get(slot)?;
            Some((slot, *item, path.as_str(), content.prefabs.get(path)))
        });
        let mut slow = None;
        if let Some((slot, _, path, ability)) = used {
            let lasts = content.swings.get(spawned, path).is_some()
                || content.shots.get(spawned, path).is_some();
            if lasts {
                walker.swing = Some(Swing {
                    slot,
                    began: now,
                    reached: 0.0,
                    struck: Vec::new(),
                    worn: Vec::new(),
                    fired: 0,
                });
                slow = ability.and_then(|ability| ability.swing.as_ref()?.slow);
            }
            let cooldown = ability
                .and_then(|ability| ability.swing.as_ref())
                .map(|s| s.cooldown);
            let cooldown = cooldown.and_then(|secs| Duration::try_from_secs_f64(secs).ok());
            if let Some(cooldown) = cooldown.filter(|cooldown| !cooldown.is_zero()) {
                walker.cooling.insert(slot, now + cooldown);
            }
        }
        let used = used.map(|(slot, item, ..)| (slot, item));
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
        let told = self.told_of(id);
        let mut events: Vec<Outgoing> = acts
            .into_iter()
            .filter_map(|act| told_act(id, &brain, act))
            .flat_map(|event| self.to_told(&told, &event))
            .collect();
        for path in cooled {
            let event = WorldEvent::MinionCooled { minion: id, path };
            events.extend(self.to_told(&told, &event));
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
    fn swing_slow(&mut self, id: EntityId, item: EntityId, slow: Option<f32>) -> Vec<Outgoing> {
        let Some(minion) = self.ents.minion.get_mut(&id) else {
            return Vec::new();
        };
        let Some(walker) = &mut minion.walker else {
            return Vec::new();
        };
        walker.brain.set_speed_factor(slow.unwrap_or(1.0));
        let walking = walker.brain.target().is_none();
        let event = WorldEvent::MobCast {
            mob: id,
            ability: item,
            slow,
            walking,
            size: walker.mods + usize::from(walking) + usize::from(slow.is_some()),
        };
        self.to_told(&self.told_of(id), &event)
    }

    /// The walker `id`'s use under way at `now` over `blocks` (module docs): what its hits and its
    /// shots tell, then at its end its slow's.
    fn swing_on(&mut self, blocks: &Blocks, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let walker = self.ents.minion.get(&id).and_then(|m| m.walker.as_ref());
        let Some(walker) = walker else {
            return Vec::new();
        };
        let Some(swing) = walker.swing.clone() else {
            return Vec::new();
        };
        let Some((item, ability)) = walker.items.get(swing.slot) else {
            return Vec::new();
        };
        let (item, ability) = (*item, content.prefabs.get(ability));
        let elapsed = now.saturating_duration_since(swing.began).as_secs_f32();
        let spawned = self.ents.spawned.get(&id);
        let creature = spawned.map_or(String::new(), |spawned| spawned.prefab.clone());
        let path = ability.and_then(|ability| content.swings.get(&creature, &ability.path));
        let shots = ability.and_then(|ability| content.shots.get(&creature, &ability.path));
        let (mut struck, mut worn, mut fired) = (swing.struck, swing.worn, swing.fired);
        let mut events = Vec::new();
        if let (Some(ability), Some(path), Some(moment)) = (
            ability,
            path,
            path.and_then(|path| hit_time(path, swing.reached, elapsed)),
        ) && let Some((_, _, hit)) = ability.hits.first()
        {
            let opened = |&(begin, _): &(f32, f32)| swing.reached < begin && begin <= elapsed;
            if path.hit_windows().iter().any(opened) {
                struck.clear();
                worn.clear();
            }
            let reach = self.swing_reach(id, ability, path, moment);
            let targets = reach
                .as_ref()
                .map_or_else(Vec::new, |reach| self.swung_at(id, reach, &struck, now));
            struck.extend(targets.iter().map(|target| target.entity));
            events = self.hit_targets(blocks, (id, id, None), (&targets, hit), now, 0);
            if let Some(reach) = &reach {
                events.extend(self.swung_blocks(blocks, id, reach, hit, &mut worn, now));
            }
        } else if let Some((times, shooter)) = shots.zip(ability.and_then(|a| a.shooter.as_ref())) {
            let due = times.shots.iter().skip(fired);
            for shot in due.take_while(|shot| shot.time <= elapsed) {
                events.extend(self.volley(blocks, id, (shooter, shot.origin, fired), 1, now));
                fired += 1;
            }
        }
        let lasts = path
            .map(|path| path.duration)
            .or(shots.map(|shots| shots.duration));
        let ends = !lasts.is_some_and(|duration| elapsed < duration);
        let walker = self
            .ents
            .minion
            .get_mut(&id)
            .and_then(|m| m.walker.as_mut());
        let Some(walker) = walker else {
            return events;
        };
        walker.swing = (!ends).then_some(Swing {
            reached: elapsed,
            struck,
            worn,
            fired,
            ..swing
        });
        let slows = ability.and_then(|ability| ability.swing.as_ref()?.slow);
        if ends && slows.is_some() {
            events.extend(self.swing_slow(id, item, None));
        }
        events
    }

    /// What `moment` seconds into `path` of `ability` the walker `id` reaches (module docs).
    fn swing_reach(
        &self,
        id: EntityId,
        ability: &Prefab,
        path: &SwingPath,
        moment: f32,
    ) -> Option<MeleeReach> {
        let (volume, pose) = (ability.melee.as_ref()?, path.at(moment)?);
        let scale = self.scale_of(id);
        let anchor = Anchor {
            at: pose.position.map(|axis| axis * scale),
            turn: pose.orientation,
        };
        Some(MeleeReach::of(volume).with_sweep(Sweep::new([anchor]).map(Arc::new)))
    }

    /// The blocks of `reach` not yet `worn` that the walker `id`'s `hit` wears (module docs).
    fn swung_blocks(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        reach: &MeleeReach,
        hit: &DamageParameters,
        worn: &mut Vec<BlockPos>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let attack = hit.hit.block_attack().filter(|attack| attack.damage > 0);
        let (Some(attack), Some(place)) = (attack, self.ents.place.get(&id)) else {
            return Vec::new();
        };
        let [x, y, z] = place.at;
        let melee = AttackReach::Melee {
            yaw: place.yaw,
            reach: reach.clone(),
        };
        let solid = |pos: BlockPos| blocks.solid([pos.x, pos.y, pos.z]);
        let cells = attack::cells(&melee, Position::new(x, y, z), solid, |_| false);
        let root = root_of(&self.ents, id);
        let mut events = Vec::new();
        for pos in cells {
            if !worn.contains(&pos) {
                worn.push(pos);
                events.extend(self.wear_cell(blocks, root, pos, attack, now));
            }
        }
        events
    }

    /// The hostile targets in `reach` of the walker `id`, but those `struck` (module docs).
    fn swung_at(
        &self,
        id: EntityId,
        reach: &MeleeReach,
        struck: &[EntityId],
        now: Instant,
    ) -> Vec<Target> {
        let Some(place) = self.ents.place.get(&id) else {
            return Vec::new();
        };
        self.targets(id, now)
            .into_iter()
            .filter(|target| {
                target.hostile
                    && !struck.contains(&target.entity)
                    && reach.reaches(place.at, place.yaw, target.feet, TARGET_RADIUS, MOB_HEIGHT)
            })
            .collect()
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
        Act::State(state) => WorldEvent::WalkerState {
            minion: id,
            brain: brain.to_owned(),
            state,
        },
        Act::Swing { .. }
        | Act::Hit { .. }
        | Act::Home
        | Act::Pace { .. }
        | Act::Cast { .. }
        | Act::Shoot { .. } => {
            return None;
        }
    })
}
