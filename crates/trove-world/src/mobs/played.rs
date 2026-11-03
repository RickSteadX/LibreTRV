//! What a mob plays (Shadow Titans step S1a): from a use's begin on the engine its 0x6C's state,
//! its first animation once, and while it walks its set's [`MOVE_STATE`], looping from the tick
//! it set off (ours), whose events are its walk's even when the client shows it running (FACT, the
//! set: `move_forward` picks walk or run by `Aggro` and hands on the walk's events). Both play at
//! once (FACT, the set mixes their events), at speed 1 (ours; the set's walk runs at 0.6 × an
//! UNKNOWN `Movement Rate`). After its think, what they reached fires: a 0x122 key applies its
//! effect to the mob, cast by it (FACT `FUN_1405f38c0`), when the engine runs its chain whole;
//! `rotate_off` and `rotate_on` set and clear [`super::ROTATE_OFF`] of its turn word, which holds
//! its yaw (FACT `FUN_14077ae10`); `movespeed_N` sets its walking to N % (INFERRED). The use's
//! state's end, or the next use's begin, frees both (ours). A `Bone` spawn it holds stands at the
//! bone in the use's state while that plays, else in its walk (FACT `FUN_1405fa2f0`: the playing
//! pose), times its 0x2E f4, facing the bone's heading (FACT `FUN_14086c100`); elsewhere at the
//! holder, as at a bone the skeleton lacks.
//!
//! Step S2a: a 0x164's use plays its begin state's chain, the last looping, until its end phase,
//! then its end state's first animation once from the next tick (FACT `FUN_14063b1b0`; the tick
//! ours). A `meleeBoss`'s today's move plays its state too, for its turning and pace alone, as its
//! client shows it (ours).
//!
//! Step S2b: a 0x164's use on the engine puts its mods on the mob at its begin state's
//! `hit_begin`, under its ability's id, and its held effect, cast by the mob; its `hit_end` takes
//! the effect off, and its end phase, or the next use's begin, both (FACT `FUN_14063b9f0`,
//! `FUN_14063bb00`, `FUN_14063bba0`; [`trove_content::tables::TimedUse::held`]). The effect is
//! put on once while held (ours).
//!
//! Step S3b: a 0x10E's use plays its state's first animation once, as a 0x6C's does.
//!
//! Step S4: while its use's state plays an animation of root motion
//! ([`trove_content::tables::Clip::drift`]), that moves the mob along its facing, times its 0x2E
//! f4, whatever its mods, and its walk does not play (ours; the Spike Walker's roll, the design's
//! 12.5 model units a second × 0.5). Its mind waits meanwhile, and a wall or a drop's edge stops
//! it (ours).

use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::debug;
use trove_content::tables::{
    BrainShape, CHANNEL, MOVE_STATE, MOVESPEED, Prefab, Prefabs, ROTATE, Readiness,
};

use super::sheet::MobModifier;
use super::{Act, Mind};
use crate::combat::{Anchor, rotate};
use crate::effects::Via;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;
use crate::motion::Blocks;

/// How many events one state fires at one tick at most (ours, as a minion's keys).
const MAX_EVENTS: usize = 8;

/// A state a mob plays (module docs): which, since when, and how many of its events fired.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Playing {
    state: String,
    started: Instant,
    fired: usize,
    /// How long its chain plays, in seconds; `None`, its first animation once.
    lasts: Option<f32>,
    /// The state that plays on from its end: a 0x164's end state.
    then: Option<String>,
    /// Whether its keys apply their effects: not in today's move.
    keyed: bool,
    /// A 0x164's slot on the engine, whose effect and mods its [`CHANNEL`] put on and take off.
    channel: Option<usize>,
}

impl Playing {
    fn new(state: &str, started: Instant) -> Self {
        let state = state.to_owned();
        Self {
            state,
            started,
            fired: 0,
            lasts: None,
            then: None,
            keyed: true,
            channel: None,
        }
    }

    /// What a use of `used` in `slot` plays from `now` (module docs).
    fn of_use(used: &Prefab, slot: usize, now: Instant, keyed: bool) -> Option<Self> {
        let playing = match (&used.timed, &used.swing) {
            (Some(timed), _) => Self {
                lasts: Some(timed.lasts() as f32),
                then: Some(timed.end.clone()).filter(|end| !end.is_empty()),
                channel: (keyed && timed.holds()).then_some(slot),
                ..Self::new(&timed.begin, now)
            },
            (None, Some(swing)) => Self::new(&swing.state, now),
            (None, None) => Self::new(&used.self_cast.as_ref()?.state, now),
        };
        Some(Self { keyed, ..playing })
    }
}

/// What a mob plays (module docs): its use's state and its walk.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Played {
    using: Option<Playing>,
    walk: Option<Playing>,
    /// The slots whose effect and mods a new use's begin is to take off.
    closing: Vec<usize>,
}

/// What a 0x164's [`CHANNEL`] or end does to its effect and mods (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Channel {
    /// `hit_begin`: both on.
    Open,
    /// `hit_end`: the effect off.
    Drop,
    /// Its end phase: both off.
    Close,
}

/// The heading of the turn `[x, y, z, w]`: the yaw of its +x axis on the ground less a quarter
/// turn, so that an unturned bone heads ahead (FACT the exe's Euler heading, `FUN_1409068f0`),
/// and where +x stands upright its turn about the up axis (ours, for the exe's pole case).
fn heading([x, y, z, w]: [f32; 4]) -> f32 {
    let (across, ahead) = (2.0 * (w * y - x * z), 1.0 - 2.0 * (y * y + z * z));
    if across.hypot(ahead) < f32::EPSILON.sqrt() {
        2.0 * y.atan2(w)
    } else {
        across.atan2(ahead)
    }
}

impl Mind {
    /// Its use of `slot` begins at `now` on the engine and plays its state (module docs).
    pub(crate) fn begin_use(&mut self, slot: usize, now: Instant, prefabs: &Prefabs) {
        self.uses.begin(slot, now);
        self.play_use(slot, now, prefabs, true);
    }

    /// Its use of `slot` plays its state from `now`, its keys applying their effects when `keyed`
    /// (module docs).
    pub(crate) fn play_use(&mut self, slot: usize, now: Instant, prefabs: &Prefabs, keyed: bool) {
        self.ai.pace = 1.0;
        self.ai.hold_turn(false);
        let open = self.played.using.as_ref().and_then(|on| on.channel);
        self.played.closing.extend(open);
        let used = self.uses.ability(slot).and_then(|path| prefabs.get(path));
        self.played.using = used.and_then(|used| Playing::of_use(used, slot, now, keyed));
    }
}

impl Sim {
    /// What the live mobs' states reached by `now` fire, over `blocks` (module docs): what their
    /// keys' effects tell, then their spawns.
    pub(crate) fn play_mobs(&mut self, blocks: &Blocks, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let mut effects: Vec<(EntityId, &str)> = Vec::new();
        let mut channels: Vec<(EntityId, usize, Channel)> = Vec::new();
        let (brains, spawned) = (&mut self.ents.brain, &self.ents.spawned);
        for (&id, mind) in brains.iter_mut().filter(|(_, mind)| !mind.ai.dead()) {
            let Some(creature) = spawned.get(&id).map(|spawned| spawned.prefab.as_str()) else {
                continue;
            };
            let prefab = content.prefabs.get(creature);
            let (played, [vx, _, vz]) = (&mut mind.played, mind.ai.velocity());
            for slot in played.closing.drain(..) {
                channels.push((id, slot, Channel::Close));
            }
            if (vx == 0.0 && vz == 0.0) || mind.ai.driven() {
                played.walk = None;
            } else if played.walk.is_none() && content.keys.get(creature, MOVE_STATE).is_some() {
                played.walk = Some(Playing::new(MOVE_STATE, now));
            }
            for (playing, once) in [(&mut played.using, true), (&mut played.walk, false)] {
                let Some(on) = playing.as_mut() else {
                    continue;
                };
                let Some(times) = content.keys.get(creature, &on.state) else {
                    *playing = None;
                    continue;
                };
                let elapsed = now.saturating_duration_since(on.started).as_secs_f32();
                let first = times.clips.first().map_or(0.0, |clip| clip.duration);
                let end = on.lasts.unwrap_or(first);
                let due = |at: f32| at <= elapsed && (!once || at < end);
                let last = on.fired + MAX_EVENTS;
                while on.fired < last
                    && let Some((_, event)) = times.nth(on.fired).filter(|&(at, _)| due(at))
                {
                    on.fired += 1;
                    let pace = event.strip_prefix(MOVESPEED).map(str::parse::<f32>);
                    let opens = CHANNEL.iter().position(|channel| *channel == event);
                    if let (Some(slot), Some(opens)) = (on.channel, opens) {
                        let what = [Channel::Open, Channel::Drop][opens];
                        channels.push((id, slot, what));
                    } else if let Some(off) = ROTATE.iter().position(|rotate| *rotate == event) {
                        mind.ai.hold_turn(off == 0);
                    } else if let Some(pace) = pace {
                        mind.ai.pace = pace.map_or(1.0, |pace| pace / 100.0);
                    } else if on.keyed {
                        let entries = prefab.into_iter().flat_map(|prefab| &prefab.text_keys);
                        let keyed = entries.filter(|entry| entry.key.eq_ignore_ascii_case(event));
                        effects.extend(keyed.map(|entry| (id, entry.effect.as_str())));
                    }
                }
                if once && elapsed >= end {
                    channels.extend(on.channel.map(|slot| (id, slot, Channel::Close)));
                    let ended = on.started + Duration::try_from_secs_f32(end).unwrap_or_default();
                    if let Some(then) = on.then.take() {
                        *on = Playing {
                            keyed: on.keyed,
                            ..Playing::new(&then, ended)
                        };
                    } else {
                        *playing = None;
                        mind.ai.pace = 1.0;
                        mind.ai.hold_turn(false);
                    }
                }
            }
        }
        let mut events = self.drive_mobs(now);
        for (id, slot, what) in channels {
            events.extend(self.channel(blocks, (id, slot), what, now));
        }
        for (id, effect) in effects {
            if !Readiness::of_chain(effect, &content.prefabs).chain_ready() {
                debug!(effect, "a mob's key the engine does not run whole");
                continue;
            }
            let applied = self.apply((id, id, None), effect, Via::Hit, now);
            events.extend(applied.events);
            events.extend(self.run_spawns(blocks, applied.spawns, now));
        }
        events
    }

    /// What the live mobs' use states' root motion moves them at from `now` (module docs): their
    /// moves, told to every player.
    fn drive_mobs(&mut self, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let drives: Vec<(EntityId, Option<[f32; 2]>)> = (self.ents.brain.iter())
            .filter(|(_, mind)| !mind.ai.dead())
            .filter_map(|(&id, mind)| {
                let drift = mind.played.using.as_ref().and_then(|on| {
                    let creature = &self.ents.spawned.get(&id)?.prefab;
                    let elapsed = now.saturating_duration_since(on.started).as_secs_f32();
                    content.keys.get(creature, &on.state)?.drift(elapsed)
                });
                (drift.is_some() || mind.ai.driven()).then_some((id, drift))
            })
            .collect();
        let mut events = Vec::new();
        for (id, drift) in drives {
            let scale = self.scale_of(id);
            let Some(mind) = self.ents.brain.get_mut(&id) else {
                continue;
            };
            let yaw = mind.ai.yaw();
            let velocity = drift.map(|[x, z]| {
                crate::ability_entities::cells::turned([x * scale, 0.0, z * scale], yaw)
            });
            let mut acts = Vec::new();
            mind.ai.drive(now, velocity, &mut acts);
            for act in acts {
                if let Act::Move {
                    position,
                    yaw,
                    look,
                    velocity,
                } = act
                {
                    let moved = WorldEvent::MobMoved {
                        mob: id,
                        position,
                        yaw,
                        look,
                        velocity,
                    };
                    events.extend(self.to_all(&moved));
                }
            }
        }
        events
    }

    /// What the 0x164 in `slot` of the mob `id` does at `now` to its effect and mods (module docs):
    /// what the players are told of them.
    fn channel(
        &mut self,
        blocks: &Blocks,
        (id, slot): (EntityId, usize),
        what: Channel,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let mind = self.ents.brain.get(&id);
        let used = mind.and_then(|mind| mind.uses.item(slot));
        let timed = |path| content.prefabs.get(path)?.timed.as_ref();
        let Some((item, timed)) = used.and_then(|(item, path)| Some((item, timed(path)?))) else {
            return Vec::new();
        };
        let held = timed.held.as_ref().map(|held| held.path.as_str());
        let holding: Vec<EntityId> = (self.effects.on(id))
            .filter(|effect| held == Some(effect.prefab.as_str()))
            .map(|effect| effect.id)
            .collect();
        let mut events = Vec::new();
        if what == Channel::Open {
            if let Some(held) = held.filter(|_| holding.is_empty()) {
                let applied = self.apply((id, id, None), held, Via::Applier, now);
                events.extend(applied.events);
                events.extend(self.run_spawns(blocks, applied.spawns, now));
            }
        } else {
            events.extend(self.end_effects(holding, true));
        }
        // The ability's id's eight bytes as they are, as a shot's slow's.
        let source = item.0 as i64;
        let mods = (timed.mods.iter()).map(|modifier| MobModifier {
            modifier: modifier.clone(),
            source,
        });
        let Some(mind) = self.ents.brain.get(&id) else {
            return events;
        };
        let mods = match what {
            Channel::Open if mind.sheet.effect_keys(item).is_empty() => mods.collect(),
            Channel::Close => Vec::new(),
            Channel::Open | Channel::Drop => return events,
        };
        if let Some(change) = self.set_mob_mods(id, item, mods)
            && !change.is_empty()
        {
            events.extend(self.to_all(&WorldEvent::MobSheetChanged { mob: id, change }));
        }
        events
    }

    /// Where the mob `id` holds `bone` at `now`, and the bone's heading (module docs); `None` for
    /// an `id` that is no mob, or plays no state with the bone's path.
    pub(crate) fn posed(&self, id: EntityId, bone: &str, now: Instant) -> Option<([f32; 3], f32)> {
        let mind = self.ents.brain.get(&id)?;
        let creature = &self.ents.spawned.get(&id)?.prefab;
        let playing = mind.played.using.as_ref().or(mind.played.walk.as_ref())?;
        let times = self.content.keys.get(creature, &playing.state)?;
        let elapsed = now.saturating_duration_since(playing.started).as_secs_f32();
        let pose = times.pose(bone, elapsed)?;
        let (yaw, scale) = (mind.ai.yaw(), self.scale_of(id));
        let offset = pose.position.map(|axis| axis * scale);
        let [dx, dy, dz] = crate::ability_entities::cells::turned(offset, yaw);
        let [x, y, z] = mind.ai.position(now);
        Some(([x + dx, y + dy, z + dz], yaw + heading(pose.orientation)))
    }

    /// Where each sequence's gate of the `meleeBoss` `id` stands at `now`, in its frame (FACT the
    /// finder base's slots 11 to 13, `FUN_1406c6fb0`, `FUN_1406c7050`, `FUN_1406c70e0`): at its
    /// bone posed in the state it plays, its use's else its walk, or standing in its skeleton's
    /// rest pose (ours, until its idle is sampled), times its 0x2E f4, its offset in the bone's
    /// frame, turned with the bone; `None` for a gate of no bone, or of one its skeleton lacks
    /// (ours), which stands at its feet.
    pub(crate) fn gate_anchors(&self, id: EntityId, now: Instant) -> Vec<Option<Anchor>> {
        let (Some(mind), Some(spawned)) = (self.ents.brain.get(&id), self.ents.spawned.get(&id))
        else {
            return Vec::new();
        };
        let Some(plan) = mind.ai.plan() else {
            return Vec::new();
        };
        let keys = &self.content.keys;
        let playing = mind.played.using.as_ref().or(mind.played.walk.as_ref());
        let pose = |bone: &str| {
            let played = playing.and_then(|on| {
                let elapsed = now.saturating_duration_since(on.started).as_secs_f32();
                keys.get(&spawned.prefab, &on.state)?.pose(bone, elapsed)
            });
            played.or_else(|| keys.rest(&spawned.prefab, bone))
        };
        let scale = self.scale_of(id);
        let anchor = |gate: &BrainShape| {
            let pose = pose(gate.bone.as_deref()?)?;
            let offset = rotate(pose.orientation, gate.offset);
            Some(Anchor {
                at: [0, 1, 2].map(|k| pose.position[k] * scale + offset[k]),
                turn: pose.orientation,
            })
        };
        let gates = plan.sequences.iter().map(|sequence| sequence.gate.as_ref());
        gates.map(|gate| gate.and_then(anchor)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::heading;

    /// A turn of `angle` about the axis `axis` (a unit vector), as (x, y, z, w).
    fn about([x, y, z]: [f32; 3], angle: f32) -> [f32; 4] {
        let (sin, cos) = (angle / 2.0).sin_cos();
        [x * sin, y * sin, z * sin, cos]
    }

    /// `a` then `b`: the turn `b × a`.
    fn then(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
        [
            bw * ax + bx * aw + by * az - bz * ay,
            bw * ay - bx * az + by * aw + bz * ax,
            bw * az + bx * ay - by * ax + bz * aw,
            bw * aw - bx * ax - by * ay - bz * az,
        ]
    }

    #[test]
    fn a_bones_heading_is_its_x_axis_yaw_whatever_its_pitch() {
        let yawed = about([0.0, 1.0, 0.0], 0.5);
        assert!((heading(yawed) - 0.5).abs() < 1e-5);
        // Pitched over about its own +x, a bone heads as it did; by its +z it would head back.
        let pitched = then(about([1.0, 0.0, 0.0], 2.0), yawed);
        assert!((heading(pitched) - 0.5).abs() < 1e-5);
        // Its +x upright: its turn about the up axis.
        let upright = then(about([0.0, 0.0, 1.0], std::f32::consts::FRAC_PI_2), yawed);
        assert!(heading(upright).is_finite());
        assert!(heading([0.0, 0.0, 0.0, 1.0]).abs() < 1e-6);
    }
}
