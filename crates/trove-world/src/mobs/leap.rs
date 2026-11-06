//! A mob's leap (Shadow Titans step DN5): its brain's use of a dash 0x78 of movement type 2
//! ([`LeapUse`]; FACT `FUN_14075cd50`, `FUN_14075a930`, `FUN_14075d820`, `FUN_14075bfc0` but where
//! marked).
//!
//! - Its begin plays f13 until its jump and puts f4 on its MovementSpeed, labelled
//!   [`CHARGE_LABEL`]; its players are told `SetPositionTarget (target, start)` on its ability, the
//!   first its gate's finder finds (ours: the official server set its own copy's alone, but a
//!   client's copy faces only what it is told).
//! - At that state's `leap` event the slow goes, and it takes the first its gate's finder finds
//!   while its brain's target is a player in play (asm `0x14075ab83`), at its box centre, else
//!   where it stands. Within [`NO_JUMP`] of it, it plays f15 and its use ends with no hit (asm
//!   `0x14075b418`). Else it lobs from its feet at f20 under its gravity, the high arc where one
//!   passes the blocks, else along the bisector of its way and up (`FUN_140886900`,
//!   `FUN_1408865d0`), facing its target. With none, the point its last leap aimed at stands in
//!   for it in the 1-block test and the facing, and it rises at f21 (FACT, exe reads row 12); with
//!   none stored it faces as it did (ours: the exe's is (0, 0, 0)). Its players are told
//!   `SetLeapVelocity` on its ability, then its move.
//! - It flies as a thrown mob ([`Brain::leap`](super::Brain::leap)), playing f14, its mind
//!   waiting, so that f14's `rotate_on` turns nothing. Falling, once its box would meet a block
//!   within f23 (at least [`SWEEP_LEAST`]) seconds of its flight, it plays f15, whose `hit` hits
//!   each hostile in a sphere of f3 about its box centre once with f1, pushed from its feet, and
//!   ends its use; past [`LEAP_LONGEST`] from its jump it hits so at once.

use std::sync::Arc;
use std::time::Instant;

use trove_content::tables::{LEAP_EVENTS, LeapUse, MeleeShape, Modifier, Prefab};

use super::played::Playing;
use super::{Act, sheet, yaw_to};
use crate::ability_entities::{UNTURNED, finder, unit};
use crate::combat::Anchor;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;
use crate::motion::Blocks;
use crate::traps::lob;

/// The label of a leap's slow from its begin to its jump (FACT `FUN_14075cd50`).
pub(crate) const CHARGE_LABEL: &str = "charge";

/// A leap does not jump at a target this near, in blocks (FACT `FUN_14075a930`: `1.0 < d²`).
pub(crate) const NO_JUMP: f32 = 1.0;

/// The least seconds of flight a landing looks ahead (FACT `FUN_14075d820`).
const SWEEP_LEAST: f32 = 0.01;

/// A leap hits this many seconds after its jump if it has not landed (FACT `FUN_14075d820`).
pub(super) const LEAP_LONGEST: f32 = 5.0;

/// The lob rule of a leap: the high arc (FACT ctor `FUN_140759e10`: +0x12A8 = 2).
const HIGH_ARC: i64 = 2;

/// Where a leap's use stands, by the state it plays (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Leg {
    /// f13, until its `leap` event.
    Begin,
    /// f14, from its jump at the instant until it lands.
    Flight(Instant),
    /// f15, whose `hit` hits.
    Landing,
}

impl Leg {
    /// The event of its state it acts at: f13's `leap`, f15's `hit` (FACT event codes 15 and 2).
    pub(crate) fn cue(self) -> Option<&'static str> {
        match self {
            Self::Begin => Some(LEAP_EVENTS[0]),
            Self::Landing => Some(LEAP_EVENTS[1]),
            Self::Flight(_) => None,
        }
    }
}

impl Sim {
    /// The mob `id`'s leap of `ability`, its item `item`, at its begin at `now` (module docs): what
    /// its slow and its aim tell.
    pub(crate) fn leap_begins(
        &mut self,
        id: EntityId,
        (item, ability): (EntityId, &Prefab),
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(leap) = &ability.leap else {
            return Vec::new();
        };
        let slow = sheet::slow(leap.slow, CHARGE_LABEL, Modifier::DEFAULT_FLAGS);
        let mut events = self.casting(id, item, Some(&[slow]));
        let target = self.leap_target(id, ability, now);
        if let (Some(target), Some(start)) = (target, self.at(id, now)) {
            let aim = WorldEvent::MobLeapAim {
                mob: id,
                item,
                target,
                start,
            };
            events.extend(self.to_all(&aim));
        }
        events
    }

    /// The mob `id`'s leap of its `slot` at `now` over `blocks`, at its `leg` (module docs): at its
    /// begin's `leap` its jump, in its flight its landing, at its landing's `hit` its hit; what
    /// they tell.
    pub(super) fn leap_on(
        &mut self,
        blocks: &Blocks,
        (id, slot): (EntityId, usize),
        leg: Leg,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let used = (self.ents.brain.get(&id)).and_then(|mind| mind.uses.item(slot));
        let used = used.and_then(|(item, path)| Some((item, content.prefabs.get(path)?)));
        let Some((item, ability, leap)) = used.and_then(|(i, a)| Some((i, a, a.leap.as_ref()?)))
        else {
            return Vec::new();
        };
        let Some(mind) = self.ents.brain.get_mut(&id) else {
            return Vec::new();
        };
        let flown = |jumped: Instant| now.saturating_duration_since(jumped).as_secs_f32();
        match leg {
            Leg::Begin => self.jump(blocks, (id, slot), (item, ability, leap), now),
            Leg::Flight(jumped) if flown(jumped) >= LEAP_LONGEST => {
                mind.played.using = None;
                self.slam(blocks, id, leap, now)
            }
            Leg::Flight(_) => {
                let landing = Playing::leg(&leap.states[2], slot, Leg::Landing, now);
                let sweep = leap.sweep.max(SWEEP_LEAST);
                if mind.ai.lands_within(now, sweep, blocks) {
                    mind.played.using = Some(landing);
                }
                Vec::new()
            }
            Leg::Landing => self.slam(blocks, id, leap, now),
        }
    }

    /// Where the mob `id`'s leap of `ability` goes at `now` (module docs).
    fn leap_target(&mut self, id: EntityId, ability: &Prefab, now: Instant) -> Option<[f32; 3]> {
        let target = self.ents.brain.get(&id)?.ai.target()?;
        self.player_of(target).filter(|(_, p)| p.in_play())?;
        let found = *finder::find(self, id, ability.gate_finder.as_ref()?, now).first()?;
        self.box_centre(found, now).or_else(|| self.at(found, now))
    }

    /// The jump of the mob `id`'s leap of `slot`, its item, ability and 0x78, at `now` (module
    /// docs).
    fn jump(
        &mut self,
        blocks: &Blocks,
        (id, slot): (EntityId, usize),
        (item, ability, leap): (EntityId, &Prefab, &LeapUse),
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = self.casting(id, item, None);
        let to = self.leap_target(id, ability, now);
        let Some(mind) = self.ents.brain.get_mut(&id) else {
            return events;
        };
        let (from, gravity) = (mind.ai.position(now), mind.ai.gravity());
        // With no target, the point its last leap aimed at (module docs).
        let mark = to.or(mind.ai.leap_mark);
        mind.ai.leap_mark = mark;
        let way = |to: [f32; 3]| [0, 1, 2].map(|k| to[k] - from[k]);
        let near = |to| way(to).iter().map(|k| k * k).sum::<f32>() <= NO_JUMP * NO_JUMP;
        if mark.is_some_and(near) {
            mind.played.using = Some(Playing::new(&leap.states[2], now));
            mind.ai.end_leap(now);
            return events;
        }
        let (velocity, yaw) = match to {
            Some(to) => {
                let lobs = lob::lobs(from, to, [0.0; 3], leap.speed, gravity);
                let high = lob::pick(blocks, from, &lobs, (leap.speed, gravity), HIGH_ARC);
                let way = way(to);
                let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
                let bisector = unit([way[0], way[1] + length, way[2]]).unwrap_or([0.0, 1.0, 0.0]);
                let along = high.map_or(bisector, |(_, _, along)| along);
                (along.map(|k| k * leap.speed), yaw_to(from, to))
            }
            None => {
                let yaw = mark.map_or(mind.ai.yaw(), |mark| yaw_to(from, mark));
                ([0.0, leap.rise, 0.0], yaw)
            }
        };
        let Act::Move { position, look, .. } = mind.ai.leap(now, velocity, yaw) else {
            return events;
        };
        mind.played.using = Some(Playing::leg(&leap.states[1], slot, Leg::Flight(now), now));
        let leapt = WorldEvent::MobLeapt {
            mob: id,
            item,
            velocity,
        };
        let moved = WorldEvent::MobMoved {
            mob: id,
            position,
            yaw,
            look,
            velocity,
        };
        events.extend(self.to_all(&leapt));
        events.extend(self.to_all(&moved));
        events
    }

    /// The mob `id`'s leap's hit of `leap` at `now` over `blocks`, which ends its use (module
    /// docs).
    fn slam(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        leap: &LeapUse,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (Some(feet), Some(centre)) = (self.at(id, now), self.box_centre(id, now)) else {
            return Vec::new();
        };
        let anchor = Anchor {
            at: [0.0, centre[1] - feet[1], 0.0],
            turn: UNTURNED,
        };
        let sphere = MeleeShape::Sphere {
            radius: leap.radius,
        };
        let targets = finder::hostile_in(self, id, Some(anchor), sphere, now);
        let events = self.hit_targets(blocks, (id, id, None), (&targets, &leap.hit), now, 0);
        if let Some(mind) = self.ents.brain.get_mut(&id) {
            mind.ai.end_leap(now);
        }
        events
    }
}
