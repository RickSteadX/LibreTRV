//! What a mob plays: from a use's begin on the engine its 0x6C's state,
//! its first animation once, and while it walks its set's [`MOVE_STATE`], looping from the tick it
//! set off (ours), whose events are its walk's (FACT, the set: `move_forward` picks walk or run by
//! `Aggro` and hands on the walk's events). Both play at once (FACT, the set mixes their events).
//! After its think, what they reached fires; the use's state's end, or the next use's begin, frees
//! both (ours). The sources of the rules:
//! - A 0x122 key applies its effect to the mob, cast by it (FACT `FUN_1405f38c0`); `rotate_off` and
//!   `rotate_on` set and clear [`super::ROTATE_OFF`], which holds its yaw (FACT `FUN_14077ae10`);
//!   `movespeed_N` sets its walking to N % (INFERRED), told as a key's slow on its sheet (OBSERVED
//!   103-463 capture, every Titan's uses).
//! - A use a Titan's draw began fires none of the mob's keys at 0 s; a drawn sequence's next move
//!   and a summon's every use do (OBSERVED; INFERRED the rule, and the Dreadnought's exceptions are
//!   UNKNOWN, held by its `ability_keys` rows). The use's own cues fire at 0 s still (OBSERVED).
//! - A `Bone` spawn it holds stands at the bone in the use's state while that plays (FACT
//!   `FUN_1405fa2f0`: the playing pose), facing the bone's heading (FACT `FUN_14086c100`); its
//!   body's shapes, gates and bones stand in the pose of what it plays ([`Sim::pose`]; FACT
//!   `FUN_14053b880`, `FUN_1408c7cb0`). Standing, a Titan plays its set's [`IDLE_STATE`], its keys
//!   unfired (ours; its client may show its `idle_aggro`, and which the server posed is UNKNOWN).
//! - A 0x164's use plays its begin state's chain, then its end state's first animation once, an
//!   end its set lacks or that holds no key nothing (FACT `FUN_14063b1b0`), and puts its mods and
//!   held effect on the mob from its `hit_begin` to its `hit_end` (FACT `FUN_14063b9f0`,
//!   `FUN_14063bb00`, `FUN_14063bba0`; [`libretrv_content::tables::TimedUse::held`]).
//! - Walking (OBSERVED 103-463 capture, the Spike Walker): its walk's clock runs at
//!   shadow_tower.yaml's `walk_rates` × its chase speed (FACT the 0.6, its set's walk on its
//!   `Movement Rate`; INFERRED that the rate is the chase speed); while it only walks a `Bone`
//!   spawn stands at the bone's rest pose (INFERRED: the server poses no walk); root motion
//!   ([`libretrv_content::tables::Clip::drift`]) moves it one block a second for each model unit,
//!   and of a drive only its place is told (INFERRED: its client plays the root motion itself).
//! - An ability shadow_tower.yaml's `ability_keys` names plays its keys by its row ([`KeyRule`];
//!   OBSERVED 103-463 capture).
//! - A 0x72's use plays its state's chain to its `interruptible` after its `throw` (FACT
//!   `LAB_1407aa750`), and throws once, at its `throw`, from the posed throw bone on its f23 lob,
//!   else at a random heading and a rise of [`NO_TARGET_RISE`] (FACT `FUN_1407a9b70`,
//!   `FUN_1407aa350`, `FUN_1408865d0`); its f22 sets its projectile's life to the time its aim
//!   meets its target in, [`NO_TARGET_LIFE`] with none (FACT `FUN_140786320`; OBSERVED aw, 5 of
//!   5 air mines' lives told, one of them 10). Its f10 slows the mob from its begin to its throw,
//!   its state's end or the next use's begin, under the label `thrown` with the ability as its
//!   source (FACT `FUN_1407aab30`, `FUN_1407a9b70`, `FUN_1407aa770`; OBSERVED aw 26 of 26 and na
//!   16 of 16 bomb throws).

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    BRAIN_SEARCH, BrainShape, BrainThrow, CHANNEL, CLASS_DIR, IDLE_STATE, KeyTimes, MOVE_STATE,
    MOVESPEED, MeleeVolume, Prefab, Prefabs, ROTATE, Readiness, Shooter, SwingSample, THROW_BONE,
    THROW_EVENTS,
};
use tracing::debug;

use super::leap::Leg;
use super::sheet::{self, MobModifier};
use super::{Act, Mind};
use crate::abilities::{THROWN_FLAGS, THROWN_LABEL};
use crate::ability_entities::sweep::{Body, Core};
use crate::ability_entities::{EntitySpawn, NO_AGGRO, finder, pulled_back, root_of, unit};
use crate::combat::{Anchor, MeleeReach, Sweep, rotate, segment_segment};
use crate::effects::Via;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;
use crate::motion::{Blocks, PLAYER_BOUNDS};
use crate::tower::{KeyRule, TowerData};
use crate::traps::lob;
use crate::walks::{self, Query};

/// How many events one state fires at one tick at most (ours, as a minion's keys).
const MAX_EVENTS: usize = 8;

/// The range of a target-less mob's throw's rise against its level unit way (FACT
/// `FUN_1407aa350`'s draws: its heading in [0, 2π), its rise in [0.25, 1]).
const NO_TARGET_RISE: [f32; 2] = [0.25, 1.0];

/// The time a target-less mob's throw meets its target in, its projectile's life where its 0x72
/// f22 sets it (FACT `FUN_1407aa350`: 10.0).
const NO_TARGET_LIFE: f32 = 10.0;

/// The group and the mask of a `Shoot` gate's line test: it meets the bodies of the groups the
/// mask holds, but its mob's and its target's (FACT `FUN_140700920`'s call `FUN_140885b40(world,
/// muzzle, target, 0x40, 0x40F, self, target, 1)`).
const SIGHT_LINE: (i64, i64) = (0x40, 0x40F);

/// A brain's 0x56 f23 line test's group and mask (FACT `FUN_140779bb0`'s call `FUN_140885b40(..,
/// 0xC0, 0x40F, ..)`).
const TAKE_LINE: (i64, i64) = (0xC0, 0x40F);

/// How long a brain keeps its walk's answer (FACT `FUN_140779bb0` stamps its tried set now + 0.2;
/// `FUN_14077b3f0` erases each entry once past, and the found entry of its target with it).
const TAKEN_FOR: Duration = Duration::from_millis(200);

/// A brain's walk waited for the next tick ([`crate::walks::Budget`]): it makes no offer, and
/// looks again then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Waited;

/// A state a mob plays: which, since when, and how many of its events fired.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Playing {
    state: String,
    started: Instant,
    /// How fast it plays: its walk's shadow_tower.yaml `walk_rates` × its chase speed, else 1.
    rate: f32,
    fired: usize,
    /// How long its chain plays, in seconds; `None`, its first animation once.
    lasts: Option<f32>,
    /// The state that plays on from its end: a 0x164's end state.
    then: Option<String>,
    /// Whether its keys apply their effects (`play_use`'s `keyed`).
    keyed: bool,
    /// Whether a draw began its use: its keys at 0 s do not fire.
    drawn: bool,
    /// Its ability's own rule for its keys, shadow_tower.yaml's `ability_keys`.
    rule: Option<&'static KeyRule>,
    /// A 0x164's slot on the engine, whose effect and mods its [`CHANNEL`] put on and take off.
    channel: Option<usize>,
    /// A leap's slot on the engine, and its leg (`super::leap`).
    leap: Option<(usize, Leg)>,
    /// A throw's slot, whose [`THROW_EVENTS`] `throw` throws ([`Sim::mob_throw`]).
    throw: Option<usize>,
    /// Whether its throw threw.
    thrown: bool,
}

impl Playing {
    pub(super) fn new(state: &str, started: Instant) -> Self {
        Self {
            state: state.to_owned(),
            started,
            rate: 1.0,
            fired: 0,
            lasts: None,
            then: None,
            keyed: true,
            drawn: false,
            rule: None,
            channel: None,
            leap: None,
            throw: None,
            thrown: false,
        }
    }

    /// Its throw's slot while it has not thrown.
    fn unthrown(&self) -> Option<usize> {
        self.throw.filter(|_| !self.thrown)
    }

    /// How far into its chain it is at `now`, in seconds of its animations.
    fn elapsed(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.started).as_secs_f32() * self.rate
    }

    /// Whether its ability's rule skips `key`.
    fn skips(&self, key: &str) -> bool {
        self.rule.is_some_and(|rule| rule.skips(key))
    }

    /// Whether its keys at `at` s fire: not at 0 s of a use a draw began, but by its ability's
    /// rule.
    fn fires_at(&self, at: f32) -> bool {
        !self.drawn || at != 0.0 || self.rule.is_some_and(|rule| rule.fire_at_0)
    }

    /// A leap's state of `slot` playing its `leg` from `now`.
    pub(super) fn leg(state: &str, slot: usize, leg: Leg, now: Instant) -> Self {
        Self {
            lasts: (leg != Leg::Landing).then_some(f32::INFINITY),
            leap: Some((slot, leg)),
            ..Self::new(state, now)
        }
    }

    /// What a use of `used` in `slot` plays from `now`, `drawn` or not.
    fn of_use(
        used: &Prefab,
        slot: usize,
        now: Instant,
        (keyed, drawn): (bool, bool),
    ) -> Option<Self> {
        let playing = match (&used.timed, &used.swing) {
            (Some(timed), _) => Self {
                lasts: Some(timed.lasts() as f32),
                then: Some(timed.end.clone()).filter(|end| !end.is_empty()),
                channel: (keyed && timed.holds()).then_some(slot),
                ..Self::new(&timed.begin, now)
            },
            (None, Some(swing)) => Self::new(&swing.state, now),
            (None, None) => match (&used.channel, &used.self_cast, &used.shooter, &used.leap) {
                (Some(channel), ..) => Self::new(&channel.state, now),
                (None, Some(cast), ..) => Self::new(&cast.state, now),
                (None, None, None, Some(leap)) if keyed => {
                    Self::leg(&leap.states[0], slot, Leg::Begin, now)
                }
                (None, None, None, None) => Self {
                    throw: Some(slot),
                    ..Self::new(&used.thrower.as_deref()?.state, now)
                },
                (None, None, shooter, _) => Self::new(&shooter.as_ref()?.state, now),
            },
        };
        Some(Self {
            keyed,
            drawn,
            rule: TowerData::builtin().ability_keys.get(&used.path),
            ..playing
        })
    }
}

/// What a mob plays: its use's state, its walk, else its idle.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Played {
    pub(super) using: Option<Playing>,
    walk: Option<Playing>,
    idle: Option<Playing>,
    /// The slots whose effect and mods a new use's begin is to take off.
    closing: Vec<usize>,
    /// The slot of the throw whose slow is on it, until it throws (module docs).
    throwing: Option<usize>,
}

/// What a 0x164's [`CHANNEL`] or end does to its effect and mods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Channel {
    /// `hit_begin`: both on.
    Open,
    /// `hit_end`: the effect off.
    Drop,
    /// Its end phase: both off.
    Close,
}

/// Where `pose`, a bone's in the frame of a body at `at` facing `yaw` drawn at `scale`, stands,
/// with its heading and its turn.
fn frame(at: [f32; 3], yaw: f32, scale: f32, pose: SwingSample) -> ([f32; 3], f32, [f32; 4]) {
    let offset = pose.position.map(|axis| axis * scale);
    let [dx, dy, dz] = crate::ability_entities::cells::turned(offset, yaw);
    let [x, y, z] = at;
    let turn = pose.orientation;
    ([x + dx, y + dy, z + dz], yaw + heading(turn), turn)
}

/// The heading of the turn `[x, y, z, w]`: the yaw of its +x axis on the ground less a quarter
/// turn, so that an unturned bone heads ahead (FACT the exe's Euler heading, `FUN_1409068f0`),
/// and where +x stands upright its turn about the up axis (ours, for the exe's pole case).
pub(crate) fn heading([x, y, z, w]: [f32; 4]) -> f32 {
    let (across, ahead) = (2.0 * (w * y - x * z), 1.0 - 2.0 * (y * y + z * z));
    if across.hypot(ahead) < f32::EPSILON.sqrt() {
        2.0 * y.atan2(w)
    } else {
        across.atan2(ahead)
    }
}

impl Mind {
    /// Its use of `slot` begins at `now` on the engine and plays its state.
    pub(crate) fn begin_use(&mut self, slot: usize, now: Instant, prefabs: &Prefabs) {
        self.uses.begin(slot, now);
        self.play_use(slot, now, prefabs, true);
    }

    /// Its use of `slot` plays its state from `now`, its keys applying their effects when `keyed`.
    pub(crate) fn play_use(&mut self, slot: usize, now: Instant, prefabs: &Prefabs, keyed: bool) {
        self.ai.pace = 1.0;
        self.ai.hold_turn(false);
        let open = self.played.using.as_ref().and_then(|on| on.channel);
        self.played.closing.extend(open);
        let used = self.uses.ability(slot).and_then(|path| prefabs.get(path));
        let how = (keyed, self.ai.drawn_use());
        self.played.using = used.and_then(|used| Playing::of_use(used, slot, now, how));
    }
}

impl Sim {
    /// What the live mobs' states reached by `now` fire, over `blocks`: what their
    /// keys' effects tell, then their spawns.
    pub(crate) fn play_mobs(&mut self, blocks: &Blocks, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let mut effects: Vec<(EntityId, &str)> = Vec::new();
        let mut channels: Vec<(EntityId, usize, Channel)> = Vec::new();
        let mut leaps: Vec<((EntityId, usize), Leg)> = Vec::new();
        let mut throws: Vec<(EntityId, usize)> = Vec::new();
        // The throws' slows that come off, the mob and its ability's id, and go on, with its f10.
        let mut unslowed: Vec<(EntityId, EntityId)> = Vec::new();
        let mut slowed: Vec<(EntityId, EntityId, f32)> = Vec::new();
        let mut told: Vec<WorldEvent> = Vec::new();
        let (brains, spawned) = (&mut self.ents.brain, &self.ents.spawned);
        for (&id, mind) in brains.iter_mut().filter(|(_, mind)| !mind.ai.dead()) {
            let Some(creature) = spawned.get(&id).map(|spawned| spawned.prefab.as_str()) else {
                continue;
            };
            let prefab = content.prefabs.get(creature);
            // It walks by its own course: a crowd's push alone leaves it standing, as its
            // clients are told (ours).
            let (played, [vx, _, vz]) = (&mut mind.played, mind.ai.own());
            for slot in played.closing.drain(..) {
                channels.push((id, slot, Channel::Close));
            }
            if (vx == 0.0 && vz == 0.0) || mind.ai.driven() {
                played.walk = None;
            } else if played.walk.is_none() && content.keys.get(creature, MOVE_STATE).is_some() {
                let walks = TowerData::builtin().walk_rates.get(creature);
                played.walk = Some(Playing {
                    rate: walks.map_or(1.0, |rate| rate * mind.ai.chase_speed()),
                    ..Playing::new(MOVE_STATE, now)
                });
            }
            for (playing, once) in [(&mut played.using, true), (&mut played.walk, false)] {
                let Some(on) = playing.as_mut() else {
                    continue;
                };
                let Some(times) = content.keys.get(creature, &on.state) else {
                    // A state its set lacks, or keyless, applies nothing
                    // (`CreatureKeys::runs`): its use is over.
                    *playing = None;
                    if once {
                        mind.ai.pace = 1.0;
                        mind.ai.hold_turn(false);
                    }
                    continue;
                };
                let elapsed = on.elapsed(now);
                let first = times.clips.first().map_or(0.0, |clip| clip.duration);
                let throw_end = on.throw.and_then(|_| {
                    let [throw, end] = THROW_EVENTS.map(|event| times.first(event));
                    Some(throw?.max(end?))
                });
                let end = on.lasts.or(throw_end).unwrap_or(first);
                let due = |at: f32| at <= elapsed && (!once || at < end);
                let last = on.fired + MAX_EVENTS;
                while on.fired < last
                    && let Some((at, event)) = times.nth(on.fired).filter(|&(at, _)| due(at))
                {
                    on.fired += 1;
                    if on.skips(event) {
                        // Its ability's rule skips it.
                        continue;
                    }
                    let pace = event.strip_prefix(MOVESPEED).map(str::parse::<f32>);
                    let opens = CHANNEL.iter().position(|channel| *channel == event);
                    if let (Some(slot), Some(opens)) = (on.channel, opens) {
                        let what = [Channel::Open, Channel::Drop][opens];
                        channels.push((id, slot, what));
                    } else if let Some((slot, leg)) =
                        on.leap.filter(|&(_, leg)| leg.cue() == Some(event))
                    {
                        leaps.push(((id, slot), leg));
                    } else if let Some(slot) = on.unthrown().filter(|_| event == THROW_EVENTS[0]) {
                        on.thrown = true;
                        throws.extend(on.keyed.then_some((id, slot)));
                    } else if !on.fires_at(at) {
                        // A drawn use's keys at 0 s do not fire.
                    } else if let Some(off) = ROTATE.iter().position(|rotate| *rotate == event) {
                        mind.ai.hold_turn(off == 0);
                    } else if let Some(pace) = pace {
                        mind.ai.pace = pace.map_or(1.0, |pace| pace / 100.0);
                        let slowed = (mind.ai.pace != 1.0).then_some(mind.ai.pace);
                        if let Some(change) = slowed.and_then(|f| mind.sheet.key_slow(Some(f), id))
                        {
                            told.push(WorldEvent::MobSheetChanged { mob: id, change });
                        }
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
                            rule: on.rule,
                            ..Playing::new(&then, ended)
                        };
                    } else {
                        *playing = None;
                        mind.ai.pace = 1.0;
                        mind.ai.hold_turn(false);
                    }
                }
            }
            // Its throw's slow from its begin to its throw, end or the next use's begin.
            let unthrown =
                (played.using.as_ref()).and_then(|on| on.unthrown().filter(|_| on.keyed));
            if played.throwing != unthrown {
                let item = |slot| mind.uses.item(slot);
                let off = played.throwing.and_then(item);
                unslowed.extend(off.map(|(item, _)| (id, item)));
                let on = unthrown.and_then(item).and_then(|(item, path)| {
                    let thrower = content.prefabs.get(path)?.thrower.as_deref()?;
                    Some((id, item, thrower.thrower.slow))
                });
                slowed.extend(on);
                played.throwing = unthrown;
            }
            // Its pace whole again, by a key, its use's end or the next use's begin: its key's
            // slow goes; and its turn word as it now stands.
            if mind.ai.pace == 1.0
                && let Some(change) = mind.sheet.key_slow(None, id)
            {
                told.push(WorldEvent::MobSheetChanged { mob: id, change });
            }
            if let Some(flags) = mind.ai.flags_to_tell() {
                told.push(WorldEvent::MobAiFlags { mob: id, flags });
            }
            let leap = played.using.as_ref().and_then(|on| on.leap);
            if let Some((slot, leg @ Leg::Flight(_))) = leap {
                leaps.push(((id, slot), leg));
            }
            if played.using.is_some() || played.walk.is_some() {
                played.idle = None;
            } else if played.idle.is_none() && content.keys.get(creature, IDLE_STATE).is_some() {
                played.idle = Some(Playing::new(IDLE_STATE, now));
            }
        }
        let mut events: Vec<Outgoing> = told.iter().flat_map(|event| self.to_all(event)).collect();
        events.extend(self.drive_mobs(now));
        for (used, leg) in leaps {
            events.extend(self.leap_on(blocks, used, leg, now));
        }
        for (id, slot, what) in channels {
            events.extend(self.channel(blocks, (id, slot), what, now));
        }
        for (id, item) in unslowed {
            events.extend(self.casting(id, item, None));
        }
        for (id, item, factor) in slowed {
            let slow = sheet::slow(factor, THROWN_LABEL, THROWN_FLAGS);
            events.extend(self.casting(id, item, Some(&[slow])));
        }
        for thrown in throws {
            events.extend(self.mob_throw(blocks, thrown, now));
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

    /// What the live mobs' use states' root motion moves them at from `now`: where a
    /// drive ended, told to every player.
    fn drive_mobs(&mut self, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let drives: Vec<(EntityId, Option<[f32; 2]>)> = (self.ents.brain.iter())
            .filter(|(_, mind)| !mind.ai.dead())
            .filter_map(|(&id, mind)| {
                let drift = mind.played.using.as_ref().and_then(|on| {
                    let creature = &self.ents.spawned.get(&id)?.prefab;
                    content
                        .keys
                        .get(creature, &on.state)?
                        .drift(on.elapsed(now))
                });
                (drift.is_some() || mind.ai.driven()).then_some((id, drift))
            })
            .collect();
        let mut events = Vec::new();
        for (id, drift) in drives {
            let Some(mind) = self.ents.brain.get_mut(&id) else {
                continue;
            };
            let yaw = mind.ai.yaw();
            let velocity =
                drift.map(|[x, z]| crate::ability_entities::cells::turned([x, 0.0, z], yaw));
            if let Some(Act::Placed { position }) = mind.ai.drive(now, velocity) {
                events.extend(self.to_all(&WorldEvent::MobPlaced { mob: id, position }));
            }
        }
        events
    }

    /// What the 0x164 in `slot` of the mob `id` does at `now` to its effect and mods:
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
        let timed = |path| content.prefabs.get(path)?.timed.as_deref();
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

    /// Where the mob `id` holds `bone` at `now` in its frame, in model units, and its turn: in what
    /// it plays; `None` for an `id` that is no mob, or plays no state with the bone's
    /// path.
    pub(crate) fn pose(&self, id: EntityId, bone: &str, now: Instant) -> Option<SwingSample> {
        let (times, elapsed) = self.playing(id, now)?;
        times.pose(bone, elapsed)
    }

    /// What the mob `id` plays at `now`, its use's state, else its walk, else its
    /// idle, and how far into it.
    pub(crate) fn playing(&self, id: EntityId, now: Instant) -> Option<(&KeyTimes, f32)> {
        let played = &self.ents.brain.get(&id)?.played;
        let creature = &self.ents.spawned.get(&id)?.prefab;
        let playing = (played.using.as_ref()).or(played.walk.as_ref());
        let on = playing.or(played.idle.as_ref())?;
        Some((self.content.keys.get(creature, &on.state)?, on.elapsed(now)))
    }

    /// Where the mob `id` holds `bone` at `now` for a `Bone` spawn there, as [`Sim::posed`], but at
    /// its skeleton's rest pose while it only walks; a player's at its
    /// class skeleton's rest pose.
    pub(crate) fn spawn_posed(
        &self,
        id: EntityId,
        bone: &str,
        now: Instant,
    ) -> Option<([f32; 3], f32, [f32; 4])> {
        if let Some((_, player)) = self.player_of(id) {
            let class = self.content.classes.get(player.class)?;
            let rest = (self.content.keys).rest(&format!("{CLASS_DIR}/{}", class.key), bone)?;
            let (at, yaw) = (player.position.to_array(), player.rotation.yaw);
            return Some(frame(at, yaw, self.scale_of(id), rest));
        }
        let mind = self.ents.brain.get(&id)?;
        if mind.played.using.is_some() || mind.played.walk.is_none() {
            return self.posed(id, bone, now);
        }
        let creature = &self.ents.spawned.get(&id)?.prefab;
        let rest = self.content.keys.rest(creature, bone)?;
        Some(self.framed((id, mind), rest, now))
    }

    /// Where the mob `id` holds `bone` at `now`, the bone's heading and its turn in the mob's frame;
    /// `None` for an `id` that is no mob, or plays no state with the bone's path.
    pub(crate) fn posed(
        &self,
        id: EntityId,
        bone: &str,
        now: Instant,
    ) -> Option<([f32; 3], f32, [f32; 4])> {
        let mind = self.ents.brain.get(&id)?;
        let pose = self.pose(id, bone, now)?;
        Some(self.framed((id, mind), pose, now))
    }

    /// Where `pose`, a bone's in the frame of the mob `id`, stands at `now`, with its heading and
    /// its turn.
    fn framed(
        &self,
        (id, mind): (EntityId, &Mind),
        pose: SwingSample,
        now: Instant,
    ) -> ([f32; 3], f32, [f32; 4]) {
        let (at, yaw) = (mind.ai.position(now), mind.ai.yaw());
        frame(at, yaw, self.scale_of(id), pose)
    }

    /// Whether the 0x11E gate of `ability` of the creature `id`, a mob or a walker, finds its
    /// brain's target, else its minion's, at `now` (FACT `FUN_140702120`): its shape meets the
    /// target's body ([`crate::ability_entities::Target::reached`]) at its bone ([`Sim::anchor`]),
    /// else as [`Sim::aim_gate`] over `blocks`.
    pub(crate) fn gate(&self, blocks: &Blocks, id: EntityId, ability: &str, now: Instant) -> bool {
        let Some(used) = self.content.prefabs.get(ability) else {
            return true;
        };
        let Some(gate) = used.brain_shape.as_ref() else {
            return self.aim_gate(blocks, id, used, now);
        };
        let (Some(target), Some(at)) = (self.foe_of(id), self.at(id, now)) else {
            return false;
        };
        let Some(feet) = self.at(target, now) else {
            return false;
        };
        let creature = self.ents.spawned.get(&id).map_or("", |s| s.prefab.as_str());
        let path = self.content.swings.get(creature, ability);
        let hand = (used.melee.as_ref()).or_else(|| used.channel.as_deref()?.volume.as_ref());
        let on_hand = gate.bone.is_some() && hand.is_some_and(|hand| hand.bone == gate.bone);
        let anchor = match (path, gate.bone.as_deref()) {
            (Some(path), Some(_)) if on_hand => path.at(0.0).map(|pose| {
                let (offset, scale) = (rotate(pose.orientation, gate.offset), self.scale_of(id));
                Anchor {
                    at: [0, 1, 2].map(|k| pose.position[k] * scale + offset[k]),
                    turn: pose.orientation,
                }
            }),
            (Some(_), Some(bone)) => self.anchor(id, bone, gate.offset, now),
            _ => None,
        };
        let reach = match anchor.and_then(|anchor| Sweep::new([anchor])) {
            Some(sweep) => MeleeReach {
                shape: gate.shape,
                on_bone: true,
                sweep: Some(Arc::new(sweep)),
            },
            None => {
                let (shape, bone) = (gate.shape, gate.bone.clone());
                self.swing_reach(id, &MeleeVolume { shape, bone }, [path, None], 0.0)
            }
        };
        let target = self.target(target, feet, root_of(&self.ents, id), now);
        target.reached(&reach, at, self.yaw(id))
    }

    /// Whether the 0x11E gate of `used`, of no shape, of the creature `id` finds at `now` over
    /// `blocks`: a `finder` gate's finder someone about it ([`finder::finds`]), a `Shoot` gate its
    /// target ([`Sim::sights`]), a `Throw` gate's lob its target ([`Sim::throws`]), by its
    /// spawner's `ThrowTarget`, or where it names none by `used`'s own 0x72 (FACT
    /// `FUN_140702450`); a gate of another class, or none, passes.
    pub(crate) fn aim_gate(
        &self,
        blocks: &Blocks,
        id: EntityId,
        used: &Prefab,
        now: Instant,
    ) -> bool {
        if let Some(gate) = used.gate_finder.as_deref() {
            return finder::finds(self, id, gate, now);
        }
        let shoots = (used.brain_use.as_deref()).is_some_and(|c| c.eq_ignore_ascii_case("Shoot"));
        if let Some(shooter) = used.shooter.as_deref().filter(|_| shoots) {
            return self.sights(blocks, id, (&used.path, shooter), now);
        }
        let own = (used.thrower.as_deref()).filter(|_| used.throws.as_deref() == Some(""));
        if let Some(own) = own {
            let ways = (own.thrower.speed, own.thrower.gravity, own.lead);
            return self.throws(blocks, id, ways, own.arc, now);
        }
        let thrown = (used.throws.as_deref()).and_then(|path| self.content.prefabs.get(path));
        match thrown.and_then(Prefab::thrown).filter(|throw| throw.runs()) {
            Some(throw) => {
                let ways = (throw.speed, throw.gravity, 1.0);
                self.throws(blocks, id, ways, throw.arc, now)
            }
            None => true,
        }
    }

    /// The live target of the creature `id`: its brain's, else its minion's.
    pub(crate) fn foe_of(&self, id: EntityId) -> Option<EntityId> {
        let brain = self.ents.brain.get(&id).and_then(|mind| mind.ai.target());
        let target = brain.or_else(|| self.ents.minion.get(&id)?.target);
        target.filter(|&target| !self.ents.dead(target))
    }

    /// Where `bone` of the creature `id` stands at `now`: a mob's posed in what it plays
    /// ([`Sim::posed`]), a minion's at its skeleton's rest pose (ours); `None` for one it lacks.
    fn muzzle(&self, id: EntityId, bone: &str, now: Instant) -> Option<[f32; 3]> {
        if self.ents.brain.contains_key(&id) {
            return self.posed(id, bone, now).map(|(at, ..)| at);
        }
        let rest = (self.content.keys).rest(&self.ents.spawned.get(&id)?.prefab, bone)?;
        Some(frame(self.at(id, now)?, self.yaw(id)?, self.scale_of(id), rest).0)
    }

    /// The first of `candidates`, in turn, that `brain` may take at `now` ([`Sim::valid_target`];
    /// FACT `FUN_14077a140`), `None` for none.
    pub(crate) fn first_valid(
        &mut self,
        blocks: &Blocks,
        brain: EntityId,
        candidates: Vec<EntityId>,
        now: Instant,
    ) -> Result<Option<EntityId>, Waited> {
        for target in candidates {
            if self.valid_target(blocks, brain, target, now)? {
                return Ok(Some(target));
            }
        }
        Ok(None)
    }

    /// Whether the brain of `id` may take `target` at `now` over `blocks` (FACT `FUN_140779bb0`):
    /// one alive and without `noaggro`; with its prefab's 0x56 f22, one it
    /// can walk to by [`Query::VALIDITY`] from its own cell to the target's [`walks::dropped`], an
    /// answer it keeps [`TAKEN_FOR`]; else with f23, one whose box centre is within its f6 of its
    /// own with a clear line of [`TAKE_LINE`]; else any. One of no place is not.
    pub(crate) fn valid_target(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        target: EntityId,
        now: Instant,
    ) -> Result<bool, Waited> {
        if self.ents.dead(target) || self.holds_tag(target, NO_AGGRO) {
            return Ok(false);
        }
        let prefab = self.prefab_of(id);
        if !prefab.is_some_and(|prefab| prefab.walks_to) {
            let line = prefab.filter(|prefab| prefab.sees_to).map(|prefab| {
                let range = prefab.search.unwrap_or(BRAIN_SEARCH);
                let from = self.aim_centre(id, now);
                from.is_some_and(|from| {
                    self.sees(blocks, (id, from), target, range, TAKE_LINE, now)
                })
            });
            return Ok(line.unwrap_or(true));
        }
        if let Some(&(_, valid)) = self.taken.get(&(id, target)) {
            return Ok(valid);
        }
        let (Some(from), Some(to)) = (self.at(id, now), self.at(target, now)) else {
            return Ok(false);
        };
        let mut cells = blocks.class_reader();
        let to = walks::dropped(&mut cells, walks::cell(to));
        let walked = (self.walks).walk(id, &mut cells, walks::cell(from), to, Query::VALIDITY);
        let valid = walked.ok_or(Waited)?.path.is_some();
        self.taken.insert((id, target), (now + TAKEN_FOR, valid));
        Ok(valid)
    }

    /// The chase walk over `blocks` of the brain `id` at `from` to its target at `at` (FACT
    /// `FUN_140704b20`): by [`Query::chase`] from its cell to the target's
    /// [`walks::dropped`], of drop 1 when that is not the target's own (ours: the exe walks a
    /// found one again of drop 5); none walked, and its cells empty, where they are one.
    pub(crate) fn chase_walk(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        from: [f32; 3],
        at: [f32; 3],
    ) -> Result<Option<Vec<[i32; 3]>>, Waited> {
        let (mut cells, from, own) = (blocks.class_reader(), walks::cell(from), walks::cell(at));
        let to = walks::dropped(&mut cells, own);
        if from == to {
            return Ok(Some(Vec::new()));
        }
        let query = Query::chase(to == own);
        let walked = self.walks.walk(id, &mut cells, from, to, query);
        Ok(walked.ok_or(Waited)?.path)
    }

    /// Asks the chase walk of each brain of `ids` whose path is due at `now`
    /// ([`crate::mobs::Brain::route_due`]), a mob's or a walker's, and gives it its path, its walk
    /// home on its way back ([`crate::mobs::Brain::home_due`]), and its back-off's next spot
    /// ([`crate::mobs::Brain::flee_due`]); one whose walk waits keeps its last.
    pub(crate) fn route(&mut self, blocks: &Blocks, ids: &[EntityId], now: Instant) {
        for &id in ids {
            let Some(brain) = self.any_brain(id) else {
                continue;
            };
            let from = brain.position(now);
            if let Some(ask) = brain.flee_due() {
                let mut cells = blocks.class_reader();
                let spot = walks::flee_spot(&mut cells, ask.from, ask.away, ask.radius, ask.first);
                if let Some(brain) = self.any_brain_mut(id) {
                    brain.fled(now, spot);
                }
                continue;
            }
            if let Some(home) = brain.home_due(now) {
                let mut cells = blocks.class_reader();
                let (from, to) = (walks::cell(from), walks::cell(home));
                let walked = if from == to {
                    Some(Some(Vec::new()))
                } else {
                    let query = Query::chase(true);
                    (self.walks.walk(id, &mut cells, from, to, query)).map(|walked| walked.path)
                };
                if let Some(cells) = walked
                    && let Some(brain) = self.any_brain_mut(id)
                {
                    brain.route_home(now, cells);
                }
                continue;
            }
            let at = brain.chased(now).and_then(|target| self.at(target, now));
            let Some(at) = at.filter(|&at| brain.route_due(now, at)) else {
                continue;
            };
            if let Ok(cells) = self.chase_walk(blocks, id, from, at)
                && let Some(brain) = self.any_brain_mut(id)
            {
                brain.route(now, at, cells);
            }
        }
    }

    /// Whether a `Shoot` gate of `shooter` of the ability `path` of the creature `id` finds its
    /// target at `now` over `blocks` (FACT `FUN_140700920`): the target's box centre within its
    /// f0 × f1 of its muzzle, its f24 bone ([`Sim::muzzle`]), else a minion's where its first shot
    /// event leaves, as its volley's (ours), else its middle, with no block bullets meet between
    /// and no body of [`SIGHT_LINE`]'s groups but theirs.
    pub(crate) fn sights(
        &self,
        blocks: &Blocks,
        id: EntityId,
        (path, shooter): (&str, &Shooter),
        now: Instant,
    ) -> bool {
        let bone = Some(shooter.bone.as_str()).filter(|bone| !bone.is_empty());
        let shot = || {
            let creature =
                (self.ents.spawned.get(&id)).filter(|_| self.ents.minion.contains_key(&id));
            let creature = &creature?.prefab;
            let origin = self
                .content
                .shots
                .get(creature, path)?
                .shots
                .first()?
                .origin;
            let pose = SwingSample {
                time: 0.0,
                position: origin,
                orientation: [0.0, 0.0, 0.0, 1.0],
            };
            let yaw = self.yaw(id).unwrap_or(0.0);
            Some(frame(self.at(id, now)?, yaw, self.scale_of(id), pose).0)
        };
        let from = (bone.and_then(|bone| self.muzzle(id, bone, now)))
            .or_else(shot)
            .or_else(|| self.aim_centre(id, now));
        let range = shooter.speed * shooter.life;
        (self.foe_of(id).zip(from)).is_some_and(|(target, from)| {
            self.sees(blocks, (id, from), target, range, SIGHT_LINE, now)
        })
    }

    /// Whether `target`'s box centre is within `range` of `from`, where `id` looks from, at `now`
    /// over `blocks`, with no block bullets meet between and no body of `line`'s group and mask
    /// but theirs.
    fn sees(
        &self,
        blocks: &Blocks,
        (id, from): (EntityId, [f32; 3]),
        target: EntityId,
        range: f32,
        (group, mask): (i64, i64),
        now: Instant,
    ) -> bool {
        let Some(to) = self.aim_centre(target, now) else {
            return false;
        };
        let away = ((0..3).map(|k| (to[k] - from[k]).powi(2)))
            .sum::<f32>()
            .sqrt();
        if away > range || crate::ability_entities::sweep::first_block(from, to, blocks).is_some() {
            return false;
        }
        let between = |core: Core| segment_segment(from, to, core.from, core.to) <= core.radius;
        let others = self.targets(id, now).into_iter();
        let others = others.filter(|other| other.entity != target);
        let mut met =
            others.filter(|other| other.body.as_ref().is_some_and(|b| b.meets(mask, group)));
        !met.any(|other| other.cores().any(between))
    }

    /// Whether a `Throw` gate of the creature `id` finds its target at `now` over `blocks` (FACT
    /// `FUN_140702450`, `FUN_140886900`): a lob at `speed` under `gravity` that its rule `arc`
    /// takes ([`lob::finds`]) from its throw bone ([`Sim::muzzle`]), else its feet, to the
    /// target's box centre led by `lead` times its velocity passes the blocks.
    pub(crate) fn throws(
        &self,
        blocks: &Blocks,
        id: EntityId,
        (speed, gravity, lead): (f32, f32, f32),
        arc: i64,
        now: Instant,
    ) -> bool {
        let aimed = self.foe_of(id).and_then(|target| self.aim_at(target, now));
        let (Some((aim, moving)), Some(here)) = (aimed, self.at(id, now)) else {
            return false;
        };
        let from = self.muzzle(id, THROW_BONE, now).unwrap_or(here);
        let lobs = lob::lobs(from, aim, moving.map(|axis| axis * lead), speed, gravity);
        lob::finds(blocks, from, &lobs, (speed, gravity), arc)
    }

    /// What the 0x72 in `slot` of the mob `id` throws at `now` over `blocks`, its state's `throw`
    /// on the engine: what its projectile's birth tells.
    pub(crate) fn mob_throw(
        &mut self,
        blocks: &Blocks,
        (id, slot): (EntityId, usize),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some(mind) = self.ents.brain.get(&id) else {
            return Vec::new();
        };
        let used = mind
            .uses
            .ability(slot)
            .and_then(|path| content.prefabs.get(path));
        let Some(thrown) = used.and_then(|used| used.thrower.as_deref()) else {
            return Vec::new();
        };
        let (here, yaw, target) = (mind.ai.position(now), mind.ai.yaw(), mind.ai.target());
        let from = self.posed(id, THROW_BONE, now).map_or(here, |(at, ..)| at);
        self.brain_throw(blocks, (id, thrown), (here, from, yaw), target, now)
    }

    /// What the mob `id`'s thrown move of `slot` off the engine fires at `now` over `blocks`, at
    /// its delay ([`super::Act::Fire`]; ours, where its creature does not play its use): its
    /// shooter's bullet from its posed bone, else its box centre, led at its target, else its
    /// thrower's throw; each lands and hits where it meets, as on the engine.
    pub(crate) fn fallback_fire(
        &mut self,
        blocks: &Blocks,
        (id, slot): (EntityId, usize),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some(mind) = self.ents.brain.get(&id) else {
            return Vec::new();
        };
        let used = mind
            .uses
            .ability(slot)
            .and_then(|path| content.prefabs.get(path));
        let Some(used) = used else {
            return Vec::new();
        };
        let (here, yaw, target) = (mind.ai.position(now), mind.ai.yaw(), mind.ai.target());
        let centre = mind.ai.centre(now);
        if let Some(shooter) = used.shooter.as_deref() {
            let from = self.muzzle(id, &shooter.bone, now).unwrap_or(centre);
            return self.volley_from(blocks, id, (shooter, from, 0), 1, now);
        }
        let Some(thrown) = used.thrower.as_deref() else {
            return Vec::new();
        };
        let from = self.posed(id, THROW_BONE, now).map_or(here, |(at, ..)| at);
        self.brain_throw(blocks, (id, thrown), (here, from, yaw), target, now)
    }

    /// The throw of `thrown` by `id`, a mob or a turret, at `target` at `now` over `blocks`
    /// (one path for both, FACT `FUN_1407aa6b0`): from `from`,
    /// its throw bone, pulled out of a wall towards `here`, its feet, facing `yaw`.
    pub(crate) fn brain_throw(
        &mut self,
        blocks: &Blocks,
        (id, thrown): (EntityId, &BrainThrow),
        (here, from, yaw): ([f32; 3], [f32; 3], f32),
        target: Option<EntityId>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let throw = &thrown.thrower;
        let target = target.filter(|&target| !self.ents.dead(target));
        let aimed =
            target.and_then(|target| Some((self.aim_at(target, now)?, self.at(target, now)?)));
        let ways = (throw.speed, throw.gravity);
        // Its way and the time it meets its target in (FACT `FUN_1407aa350`).
        let (way, meets) = if let Some(((aim, moving), feet)) = aimed {
            let led = moving.map(|axis| axis * thrown.lead);
            let lobs = lob::lobs(from, aim, led, throw.speed, throw.gravity);
            let picked = match thrown.arc {
                0 => lob::cycled(blocks, from, &lobs, ways, self.dice.unit()),
                arc => lob::pick(blocks, from, &lobs, ways, arc),
            };
            // None clear: along the line from its feet to the target's (FACT).
            let line = [0, 1, 2].map(|k| feet[k] - here[k]);
            let along = line.iter().map(|axis| axis * axis).sum::<f32>().sqrt() / throw.speed;
            picked.map_or((unit(line), along), |(t, _, way)| (Some(way), t))
        } else {
            let heading = std::f32::consts::TAU * self.dice.unit();
            let [low, high] = NO_TARGET_RISE;
            let rise = low + (high - low) * self.dice.unit();
            (unit([heading.sin(), rise, heading.cos()]), NO_TARGET_LIFE)
        };
        let Some(way) = way else {
            return Vec::new();
        };
        // Out of a block between its axis, at the bone's height, and the bone (FACT).
        let origin = pulled_back(blocks, [here[0], from[1], here[2]], from);
        let spawn = EntitySpawn {
            yaw: Some(yaw),
            velocity: way.map(|axis| axis * throw.speed),
            gravity: Some(throw.gravity),
            mask: throw.mask(),
            life: Some(meets).filter(|life| throw.field_22 && life.is_finite()),
            shot: true,
            ..EntitySpawn::new(&throw.bullet, origin, id)
        };
        self.spawn_at(blocks, spawn, now, 0)
    }

    /// Where a throw at `id` aims at `now`, its box centre, and how it moves, [`Sim::velocity_of`]
    /// (FACT `FUN_14086cc20`: led by its velocity × 1.0).
    pub(crate) fn aim_at(&self, id: EntityId, now: Instant) -> Option<([f32; 3], [f32; 3])> {
        Some((self.box_centre(id, now)?, self.velocity_of(id)))
    }

    /// How `id` moves, which a non-player's throw or shot leads by (FACT `FUN_140886900`,
    /// `FUN_14078d860`: any target's own velocity): a player's, a mob's or a walker's, else none.
    pub(crate) fn velocity_of(&self, id: EntityId) -> [f32; 3] {
        if let Some((_, player)) = self.player_of(id) {
            return player.velocity;
        }
        if let Some(mind) = self.ents.brain.get(&id) {
            return mind.ai.velocity();
        }
        let walker = self.ents.minion.get(&id).and_then(|m| m.walker.as_ref());
        walker.map_or([0.0; 3], |walker| walker.brain().velocity())
    }

    /// The middle of the box of `id`, a player, a mob or a walker, at `now` (FACT `FUN_14078d860`:
    /// the box's (min + max) / 2): a player's of [`PLAYER_BOUNDS`] at its size.
    pub(crate) fn box_centre(&self, id: EntityId, now: Instant) -> Option<[f32; 3]> {
        if let Some(mind) = self.ents.brain.get(&id) {
            return Some(mind.ai.centre(now));
        }
        if let Some(walker) = self.ents.minion.get(&id).and_then(|m| m.walker.as_ref()) {
            return Some(walker.brain().centre(now));
        }
        let [x, y, z] = self.player_of(id)?.1.position.to_array();
        Some([x, y + PLAYER_BOUNDS[1] * self.size_factor(id) / 2.0, z])
    }

    /// Where each sequence's gate of the `meleeBoss` `id` stands at `now`, in its frame (FACT the
    /// finder base's slots 11 to 13, `FUN_1406c6fb0`, `FUN_1406c7050`, `FUN_1406c70e0`): at its
    /// bone posed in the state it plays, its use's else its walk else its idle, or standing in its
    /// skeleton's rest pose (ours, where none poses it), times its 0x2E f4, its offset in the bone's
    /// frame, turned with the bone; `None` for a gate of no bone, or of one its skeleton lacks
    /// (ours), which stands at its feet.
    pub(crate) fn gate_anchors(&self, id: EntityId, now: Instant) -> Vec<Option<Anchor>> {
        let Some(plan) = self.ents.brain.get(&id).and_then(|mind| mind.ai.plan()) else {
            return Vec::new();
        };
        let anchor = |gate: &BrainShape| self.anchor(id, gate.bone.as_deref()?, gate.offset, now);
        let gates = plan.sequences.iter().map(|sequence| sequence.gate.as_ref());
        gates.map(|gate| gate.and_then(anchor)).collect()
    }

    /// The middle of `id` at `now`: of its box ([`Sim::box_centre`]), else of its prefab's 0x2A
    /// box over its feet, as a brain's, else of its body over its feet, else its feet (FACT
    /// `FUN_14078d860`: any entity's box).
    pub(crate) fn aim_centre(&self, id: EntityId, now: Instant) -> Option<[f32; 3]> {
        self.box_centre(id, now).or_else(|| {
            let [x, y, z] = self.at(id, now)?;
            let rise = (self.prefab_of(id).and_then(|prefab| prefab.bounds)).map_or_else(
                || self.ents.body.get(&id).map_or(0.0, Body::centre),
                |bounds| bounds[1] / 2.0,
            );
            Some([x, y + rise, z])
        })
    }

    /// Where a shape at `bone` of the mob `id`, `offset` in the bone's frame, stands at `now` in
    /// its frame, as its gates do ([`Sim::gate_anchors`]); `None` for a bone it neither poses nor
    /// rests.
    pub(crate) fn anchor(
        &self,
        id: EntityId,
        bone: &str,
        offset: [f32; 3],
        now: Instant,
    ) -> Option<Anchor> {
        let creature = &self.ents.spawned.get(&id)?.prefab;
        let rest = || self.content.keys.rest(creature, bone);
        let pose = self.pose(id, bone, now).or_else(rest)?;
        let (offset, scale) = (rotate(pose.orientation, offset), self.scale_of(id));
        Some(Anchor {
            at: [0, 1, 2].map(|k| pose.position[k] * scale + offset[k]),
            turn: pose.orientation,
        })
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
