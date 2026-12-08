//! When the animation a creature is asked to play reaches its text keys. A played animation's
//! state (0x2BA s1 f2, [`super::PlayAnimation`]) in the creature's animation set (0x52 f0) plays
//! its animation to its end, goes on by its `tr_onloop` ([`gsf::on_loop`]) and loops the last one
//! it reaches, a chain back to a state it played stopping there (ours). The creature's 0x122 keys
//! ([`super::TextKey`]) among their text events fire on the authority alone (FACT: the client's
//! 0x122 registration is `ret 0`). OBSERVED: the chloromancer bulb's `spin_begin`, 0.333 s with
//! no key, then its `spin_cycle`, 0.333 s with `hit_begin` at its start, against the golden's
//! aura 0.365 s after the bulb was full and its refreshes 0.32 to 0.37 s apart. A creature's root
//! motion moves it, its bones taken without it ([`Clip::drift`]).
//!
//! A player's client plays its own animations and trvd plays none, so a player's keys come from
//! what drives them (ours). A shooter's are [`ShotKeys`]: the shot events of its state's cycle in
//! turn, one per `SetProjectileOrigin` (OBSERVED: the Boomeranger's triple's third RPC, against
//! `shoot_left` closing `ranged_shoot_3`). A swing's are the swing's own events
//! ([`super::SwingPath::events`]). An animated use's are its state's ([`MoveKeys`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::Install;
use crate::granny::gsf::{self, Source};
use crate::granny::{Animation, GrannyFile, Skeleton};

use super::swing::{SwingPath, SwingSample, class_rig, paths};
use super::throw_points::REST_STATE;
use super::{
    AbilityUses, CLASS_DIR, EffectDetail, Fan, GRAPH_MODE, Multishot, Prefab, Prefabs, Readiness,
    SHOT_EVENT, TextKey, UseKind, class_look, prefab_key,
};

/// The state a moving creature's client asks its set for (FACT: the exe's one locomotion state
/// name, `move_forward`).
pub const MOVE_STATE: &str = "move_forward";

/// The state a creature's set plays standing, when it neither uses nor walks (FACT, the sets: a
/// use state's `tr_onloop` goes on to it, as the Weeping Prophet's `disco`), read for a creature
/// of its own as [`MOVE_STATE`] is ([`CreatureKeys::load`]).
pub const IDLE_STATE: &str = "idle";

/// The events of a played state that stop and free the brain's turning (FACT `FUN_14077ae10`).
pub const ROTATE: [&str; 2] = ["rotate_off", "rotate_on"];

/// The sets' pace events, `movespeed_0` and `movespeed_100`: the server's alone, as the client
/// has no handler for them (FACT), INFERRED a share in percent of its walking.
pub const MOVESPEED: &str = "movespeed_";

/// The events of a timed use's begin state that put on and take off its held effect, and its mods
/// with the first (FACT `FUN_14063bc70`, `FUN_14063bb00`; [`super::TimedUse::held`]).
pub const CHANNEL: [&str; 2] = ["hit_begin", "hit_end"];

/// The events of a leap's states at which it jumps (its begin's) and hits (its landing's) (FACT
/// `FUN_140766c30`: events 15 and 2; [`super::LeapUse`]).
pub const LEAP_EVENTS: [&str; 2] = ["leap", "hit"];

/// The event of a self-cast's state at which its use ends, with its f11 false (FACT
/// `FUN_1407426d0`, event 3; [`super::SelfCast::field_11`]).
pub const INTERRUPTIBLE: &str = "interruptible";

/// The events of a brain's throw's state at which it throws and, once it has, its use ends (FACT
/// `FUN_1407aa970`, `LAB_1407aa750`: events 8 and 3; [`super::BrainThrow`]).
pub const THROW_EVENTS: [&str; 2] = ["throw", INTERRUPTIBLE];

/// The events of a spawn pattern's state at which it spawns, the second where the first never
/// came (FACT `FUN_1407966b0`: events 0 and 3; [`super::SpawnPattern`]).
pub const PATTERN_EVENTS: [&str; 2] = ["hit_begin", INTERRUPTIBLE];

/// How many animations one state's chain holds at most (ours; the install's longest holds two).
const MAX_CLIPS: usize = 8;

/// One animation of a state's chain.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clip {
    /// Its length in seconds.
    pub duration: f32,
    /// Its events that are keys of the creature's, and for a creature of its own
    /// ([`CreatureKeys::load`]) its turning and pace ([`ROTATE`], [`MOVESPEED`]), in time order:
    /// seconds from its start, the event.
    pub keys: Vec<(f32, String)>,
    /// For a creature of its own, the paths through it of the bones it follows (a swing's,
    /// [`CreatureKeys::load`]), taken without its [`Clip::drift`].
    pub bones: BTreeMap<String, Vec<SwingSample>>,
    /// For a creature of its own, how far its root bone moves over it on the ground (x, z), in
    /// model units: its root motion, which moves the creature (ours; among the Titans' sets only
    /// the Spike Walker's roll, `charge_cycle`, FACT the files). Zero below a thousandth.
    pub drift: [f32; 2],
}

/// A root's move over an animation below this many model units is none (ours, a tolerance).
const DRIFT_LEAST: f32 = 1e-3;

/// What a state plays (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyTimes {
    /// Its animations, each played to its end in turn, the last looping.
    pub clips: Vec<Clip>,
}

impl KeyTimes {
    /// Whether one of its animations holds a key or a path.
    #[must_use]
    pub fn keyed(&self) -> bool {
        (self.clips.iter()).any(|clip| !clip.keys.is_empty() || !clip.bones.is_empty())
    }

    /// The `n`th key it reaches: seconds from its start, and the key; `None` past the last of one
    /// whose loop holds no key or lasts no time.
    #[must_use]
    pub fn nth(&self, mut n: usize) -> Option<(f32, &str)> {
        let (cycle, once) = self.clips.split_last()?;
        let mut start = 0.0;
        for clip in once {
            if let Some((time, key)) = clip.keys.get(n) {
                return Some((start + time, key));
            }
            n -= clip.keys.len();
            start += clip.duration;
        }
        if cycle.keys.is_empty() || cycle.duration <= 0.0 {
            return None;
        }
        let loops = (n / cycle.keys.len()) as f32;
        let (time, key) = &cycle.keys[n % cycle.keys.len()];
        Some((start + loops * cycle.duration + time, key))
    }

    /// When its chain first reaches the key `event`, in seconds from its start.
    #[must_use]
    pub fn first(&self, event: &str) -> Option<f32> {
        let mut start = 0.0;
        for clip in &self.clips {
            if let Some((at, _)) = clip.keys.iter().find(|(_, key)| key == event) {
                return Some(start + at);
            }
            start += clip.duration;
        }
        None
    }

    /// Where `bone` stands `t` seconds into its chain, the last animation looping; `None` for a
    /// bone it holds no path of.
    #[must_use]
    pub fn pose(&self, bone: &str, t: f32) -> Option<SwingSample> {
        let (clip, t) = self.at(t)?;
        SwingPath::sample_at(clip.bones.get(bone)?, t)
    }

    /// How fast its root motion moves its creature `t` seconds into its chain, in model units a
    /// second on the ground (x, z) ([`Clip::drift`]); `None` where it moves none.
    #[must_use]
    pub fn drift(&self, t: f32) -> Option<[f32; 2]> {
        let (clip, _) = self.at(t)?;
        let moves = clip.drift != [0.0; 2] && clip.duration > 0.0;
        moves.then(|| clip.drift.map(|axis| axis / clip.duration))
    }

    /// The animation playing `t` seconds into its chain, the last looping, and how far into it.
    fn at(&self, mut t: f32) -> Option<(&Clip, f32)> {
        let (cycle, once) = self.clips.split_last()?;
        for clip in once {
            if t < clip.duration {
                return Some((clip, t));
            }
            t -= clip.duration;
        }
        Some((cycle, t % cycle.duration.max(f32::EPSILON)))
    }
}

/// What each creature prefab's states play that a 0x2BA asks for, by (creature ([`prefab_key`]),
/// state).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreatureKeys {
    by: BTreeMap<(String, String), KeyTimes>,
    /// For a creature of its own, where each bone it follows and each bone of its body stands in
    /// its skeleton's rest pose, by (creature, bone); a class prefab's by its path
    /// ([`CreatureKeys::load`]).
    rest: BTreeMap<(String, String), SwingSample>,
    /// The creatures of their own whose set holds no [`MOVE_STATE`] ([`CreatureKeys::walks`]).
    still: BTreeSet<String>,
    /// The states a use asks of a creature of its own whose set holds none, or whose play holds
    /// no key it reads, by (creature, state): they apply nothing ([`CreatureKeys::runs`]).
    absent: BTreeSet<(String, String)>,
}

impl CreatureKeys {
    /// What `creature`'s state `state` plays, if read.
    #[must_use]
    pub fn get(&self, creature: &str, state: &str) -> Option<&KeyTimes> {
        self.by.get(&(prefab_key(creature), state.to_owned()))
    }

    /// Where `creature`'s `bone` stands in its skeleton's rest pose, a creature of its own's or a
    /// class prefab's ([`CreatureKeys::load`]).
    #[must_use]
    pub fn rest(&self, creature: &str, bone: &str) -> Option<SwingSample> {
        self.rest
            .get(&(prefab_key(creature), bone.to_owned()))
            .copied()
    }

    /// The table with `creature`'s `bone` standing at `rest`, for tests.
    #[must_use]
    pub fn with_rest(mut self, creature: &str, bone: &str, rest: SwingSample) -> Self {
        self.rest
            .insert((prefab_key(creature), bone.to_owned()), rest);
        self
    }

    /// The table without what `creature` plays, rests or stands still, for tests.
    #[must_use]
    pub fn without(mut self, creature: &str) -> Self {
        let creature = prefab_key(creature);
        self.by.retain(|(of, _), _| *of != creature);
        self.rest.retain(|(of, _), _| *of != creature);
        self.absent.retain(|(of, _)| *of != creature);
        self.still.remove(&creature);
        self
    }

    /// Whether `creature` walks: not when it is one of its own whose set holds no [`MOVE_STATE`],
    /// as the Shadow Hydrakken's holds its idles alone (ours, from the set).
    #[must_use]
    pub fn walks(&self, creature: &str) -> bool {
        !self.still.contains(&prefab_key(creature))
    }

    /// The effects of `creature`'s keys that its `state` fires, as read.
    pub fn fired<'a>(&self, creature: &'a Prefab, state: &str) -> impl Iterator<Item = &'a str> {
        let times = self.get(&creature.path, state);
        let keys = move || {
            times
                .into_iter()
                .flat_map(|t| &t.clips)
                .flat_map(|c| &c.keys)
        };
        let fired =
            move |entry: &&TextKey| keys().any(|(_, key)| entry.key.eq_ignore_ascii_case(key));
        (creature.text_keys.iter())
            .filter(fired)
            .map(|entry| entry.effect.as_str())
    }

    /// Whether `creature`'s `state` was read and the engine runs whole what each of its keys
    /// applies ([`Readiness::of_chain`]): a timed use's work.
    ///
    /// A state its set does not hold, or whose play holds no key, applies nothing and runs: a use
    /// asking for it goes on by its own clock (FACT `FUN_14063b1b0`: a 0x164's end starts its
    /// cooldown and ends it whether `FUN_1405fab00` found the state or not; the shadow knight's
    /// `spin_end` holds only `hit_end` and `interruptible`).
    #[must_use]
    pub fn runs(&self, creature: &Prefab, state: &str, prefabs: &Prefabs) -> bool {
        let key = (prefab_key(&creature.path), state.to_owned());
        self.absent.contains(&key)
            || (self.get(&creature.path, state).is_some()
                && (self.fired(creature, state))
                    .all(|effect| Readiness::of_chain(effect, prefabs).chain_ready()))
    }

    /// The table with `creature`'s set holding no `state`, for tests.
    #[must_use]
    pub fn with_absent(mut self, creature: &str, state: &str) -> Self {
        self.absent.insert((prefab_key(creature), state.to_owned()));
        self
    }

    /// Reads, for each prefab of `prefabs` with text keys or among the `creatures` and with an
    /// animation set ([`super::Prefab::rig`]), what each state it plays does when an animation of
    /// it holds one of the keys, with the bones it follows ([`super::BodyPart`]); each class prefab
    /// of `uses` too, on its rig. A set or an animation that cannot be read leaves its creature's
    /// state out.
    #[must_use]
    pub fn load(
        install: &Install,
        prefabs: &Prefabs,
        uses: &AbilityUses,
        creatures: &[&str],
    ) -> Self {
        let states: BTreeSet<&str> = prefabs
            .iter()
            .filter_map(|prefab| match &prefab.effect.as_ref()?.detail {
                EffectDetail::Animation(play) if play.mode == GRAPH_MODE => {
                    Some(play.state.as_str())
                }
                _ => None,
            })
            .collect();
        let (mut by, mut rest, mut still) = (BTreeMap::new(), BTreeMap::new(), BTreeSet::new());
        let mut absent = BTreeSet::new();
        let of_own = |prefab: &Prefab| creatures.iter().any(|path| prefab_key(path) == prefab.path);
        let keyed = |prefab: &&Prefab| !prefab.text_keys.is_empty() || of_own(prefab);
        for creature in prefabs.iter().filter(keyed) {
            let set = creature
                .rig
                .as_ref()
                .map(|rig| format!("models/{}", rig.set));
            let data = set.and_then(|set| install.read(&set).ok());
            let Some(file) = data.and_then(|data| GrannyFile::parse(&data).ok()) else {
                continue;
            };
            let Ok(sources) = gsf::sources(&file) else {
                continue;
            };
            let own = of_own(creature);
            if own && gsf::state_files(&sources, MOVE_STATE).is_empty() {
                still.insert(creature.path.clone());
            }
            let used = creature.brain_abilities().into_iter().filter(|_| own);
            let used: Vec<&Prefab> = used.filter_map(|ability| prefabs.get(ability)).collect();
            let uses: BTreeSet<&str> = used.iter().copied().flat_map(Prefab::use_states).collect();
            let timed = used.iter().filter_map(|used| used.timed.as_deref());
            let channels: BTreeSet<&str> = (timed.filter(|timed| timed.holds()))
                .map(|timed| timed.begin.as_str())
                .collect();
            let casts: BTreeSet<&str> = (used.iter())
                .filter_map(|used| Some(used.self_cast.as_deref()?.state.as_str()))
                .collect();
            let leaps: BTreeSet<&str> = (used.iter().filter_map(|used| used.leap.as_deref()))
                .flat_map(|leap| [leap.states[0].as_str(), leap.states[2].as_str()])
                .collect();
            let throws: BTreeSet<&str> = (used.iter())
                .filter_map(|used| Some(used.thrower.as_deref()?.state.as_str()))
                .collect();
            let patterns: BTreeSet<&str> = (used.iter())
                .filter_map(|used| Some(used.pattern.as_deref()?.state.as_str()))
                .collect();
            // Its own's skeleton, the bones it follows and their rest pose.
            let skeleton = (creature.rig.as_ref().filter(|_| own))
                .and_then(|rig| install.read(&format!("models/{}", rig.skeleton)).ok())
                .and_then(|data| Skeleton::read(&GrannyFile::parse(&data).ok()?).ok());
            let bones = (skeleton.as_ref()).map_or_else(BTreeMap::new, |skeleton| {
                followed(creature, prefabs, skeleton)
            });
            if let Some(skeleton) = &skeleton {
                let pose = skeleton.pose(None, 0.0);
                for (&bone, &at) in &bones {
                    let Some(m) = pose.get(at) else { continue };
                    let sample = SwingSample {
                        time: 0.0,
                        position: m.translation(),
                        orientation: m.rotation(),
                    };
                    rest.insert((creature.path.clone(), bone.to_owned()), sample);
                }
            }
            let own = skeleton.as_ref().map(|skeleton| (skeleton, &bones));
            let standing = own.iter().flat_map(|_| [MOVE_STATE, IDLE_STATE]);
            for state in states.union(&uses).copied().chain(standing) {
                if own.is_some()
                    && uses.contains(state)
                    && gsf::state_files(&sources, state).is_empty()
                {
                    absent.insert((creature.path.clone(), state.to_owned()));
                    continue;
                }
                let control: &[&str] = match (channels.contains(state), casts.contains(state)) {
                    (true, _) => &CHANNEL,
                    (false, true) => &[INTERRUPTIBLE],
                    (false, false) if leaps.contains(state) => &LEAP_EVENTS,
                    (false, false) if throws.contains(state) => &THROW_EVENTS,
                    (false, false) if patterns.contains(state) => &PATTERN_EVENTS,
                    (false, false) => &[],
                };
                // Only a creature of its own reads its control events.
                let control = if own.is_some() { control } else { &[] };
                let keys = (creature.text_keys.as_slice(), control);
                let key = (creature.path.clone(), state.to_owned());
                match played(install, &file, &sources, state, keys, own) {
                    Some(times) if times.keyed() => _ = by.insert(key, times),
                    Some(_) if own.is_some() && uses.contains(state) => _ = absent.insert(key),
                    _ => {}
                }
            }
        }
        for stem in uses.classes() {
            // The bones its chains' `Bone` spawns stand at; a class with none reads no rig.
            let worn = uses.class_worn(stem);
            let chains = (uses.class_abilities(stem).filter_map(|path| uses.get(path)))
                .flat_map(super::AbilityUse::reaches);
            let reach = prefabs.reach(chains.chain(worn)).prefabs.into_iter();
            let bones: BTreeSet<&str> = (reach.filter_map(|found| found.effect.as_ref()))
                .filter_map(|effect| match &effect.detail {
                    EffectDetail::Spawn(spawn) => spawn.bone.as_deref(),
                    _ => None,
                })
                .collect();
            if bones.is_empty() {
                continue;
            }
            let class = prefab_key(&format!("{CLASS_DIR}/{stem}"));
            let look = install.read(&format!("{CLASS_DIR}/{stem}.binfab")).ok();
            let look = look.and_then(|data| class_look(&data));
            let rig =
                look.and_then(|look| class_rig(install, &look.skeleton, &look.animation_set).ok());
            let Some(rig) = rig else { continue };
            let Some(pose) = rig.first_pose(install, REST_STATE) else {
                continue;
            };
            for bone in bones {
                let Some(m) = rig.skeleton.bone(bone).and_then(|at| pose.get(at)) else {
                    continue;
                };
                let sample = SwingSample {
                    time: 0.0,
                    position: m.translation(),
                    orientation: m.rotation(),
                };
                rest.insert((class.clone(), bone.to_owned()), sample);
            }
        }
        Self {
            by,
            rest,
            still,
            absent,
        }
    }
}

impl FromIterator<((String, String), KeyTimes)> for CreatureKeys {
    fn from_iter<I: IntoIterator<Item = ((String, String), KeyTimes)>>(times: I) -> Self {
        Self {
            by: times
                .into_iter()
                .map(|((creature, state), times)| ((prefab_key(&creature), state), times))
                .collect(),
            rest: BTreeMap::new(),
            still: BTreeSet::new(),
            absent: BTreeSet::new(),
        }
    }
}

/// The bones of `skeleton` that `creature`, a creature of its own, follows, by name, with their
/// index: where its chain's spawns, pulses, hits, brain shapes and throws stand, and its body's.
fn followed<'a>(
    creature: &'a Prefab,
    prefabs: &'a Prefabs,
    skeleton: &Skeleton,
) -> BTreeMap<&'a str, usize> {
    let bone_of = |prefab: &'a Prefab| {
        let held = prefab
            .timed
            .as_ref()
            .and_then(|timed| timed.held.as_deref());
        match &held.unwrap_or(prefab).effect.as_ref()?.detail {
            EffectDetail::Spawn(spawn) => spawn.bone.as_deref(),
            EffectDetail::Pulse(pulse) => Some(pulse.bone.as_str()),
            EffectDetail::ShapedHit(shaped) => shaped.finder.bone.as_deref(),
            _ => None,
        }
    };
    let gate = |prefab: &'a Prefab| prefab.brain_shape.as_ref()?.bone.as_deref();
    let throws = |prefab: &'a Prefab| {
        (prefab.throws.is_some() || prefab.thrower.is_some()).then_some(super::THROW_BONE)
    };
    let reach = prefabs.reach_mob([creature.path.as_str()]).prefabs;
    let body = (creature.rigid_body.iter()).flat_map(|rigid| &rigid.parts);
    (reach.into_iter())
        .flat_map(|prefab| [bone_of(prefab), gate(prefab), throws(prefab)])
        .flatten()
        .chain(body.map(|part| part.bone.as_str()))
        .filter_map(|bone| Some((bone, skeleton.bone(bone)?)))
        .collect()
}

/// The shot events each class's shooters play, by use path ([`prefab_key`]; module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShotKeys {
    by: BTreeMap<String, Vec<String>>,
}

impl ShotKeys {
    /// The key shot number `shot` of a hold of `path` plays, the cycle's turn by turn.
    #[must_use]
    pub fn key(&self, path: &str, shot: u32) -> Option<&str> {
        let keys = self.by.get(&prefab_key(path))?;
        let turn = usize::try_from(shot).ok()? % keys.len().max(1);
        keys.get(turn).map(String::as_str)
    }

    /// Reads, for each class prefab's shooters and fans among `uses`, the shot events of the
    /// shooter's state in its class's animation set. A class or a state that cannot be read leaves
    /// its uses out.
    #[must_use]
    pub fn load(install: &Install, uses: &AbilityUses) -> Self {
        let Ok(classes) = install.entries("prefabs/class/*.binfab") else {
            return Self::default();
        };
        let mut by = BTreeMap::new();
        for (_, data) in install.scan(classes) {
            let Some(look) = data.ok().as_deref().and_then(class_look) else {
                continue;
            };
            let set = install.read(&format!("models/{}", look.animation_set));
            let Some(file) = set.ok().and_then(|data| GrannyFile::parse(&data).ok()) else {
                continue;
            };
            let Ok(sources) = gsf::sources(&file) else {
                continue;
            };
            for ability in look.abilities.values().flatten() {
                let (UseKind::Shooter(shooter)
                | UseKind::Fan(Fan { shooter, .. })
                | UseKind::Multishot(Multishot { shooter, .. })) =
                    &uses.get(ability).map_or(&UseKind::None, |use_| &use_.kind)
                else {
                    continue;
                };
                if let Some(keys) = shot_events(install, &file, &sources, &shooter.state) {
                    by.insert(prefab_key(ability), keys);
                }
            }
        }
        Self { by }
    }
}

impl FromIterator<(String, Vec<String>)> for ShotKeys {
    fn from_iter<I: IntoIterator<Item = (String, Vec<String>)>>(keys: I) -> Self {
        Self {
            by: keys
                .into_iter()
                .map(|(path, keys)| (prefab_key(&path), keys))
                .collect(),
        }
    }
}

/// What the state of each class's animated uses plays ([`super::Animated`]), by use path
/// ([`prefab_key`]): the text keys a 0x278 names, and [`INTERRUPTIBLE`], at which its client's use
/// ends (FACT `FUN_140672e20`, event 3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MoveKeys {
    by: BTreeMap<String, KeyTimes>,
}

impl MoveKeys {
    /// What the state of the animated use `path` plays, if read.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&KeyTimes> {
        self.by.get(&prefab_key(path))
    }

    /// The keys a begin of `path`, an animated use playing `state`, fires, by seconds from its
    /// begin: its state's text keys, each animation of its chain once, in order; else, none read,
    /// its state's own name at once (ours: a 0x278 names its state's name, and keys fire only
    /// from animation events, FACT `FUN_1405f3800`).
    #[must_use]
    pub fn plan(&self, path: &str, state: &str) -> Vec<(f32, String)> {
        let mut plan = Vec::new();
        let mut start = 0.0;
        for clip in self.get(path).into_iter().flat_map(|times| &times.clips) {
            let keys = clip.keys.iter().filter(|(_, key)| key != INTERRUPTIBLE);
            plan.extend(keys.map(|(at, key)| (start + at, key.clone())));
            start += clip.duration;
        }
        if plan.is_empty() {
            plan.push((0.0, state.to_owned()));
        }
        plan
    }

    /// Reads, for each class prefab and each of its class abilities that is an animated use
    /// ([`AbilityUses::class_abilities`], a fuel picker's tiers among them), what its state plays
    /// in the class's animation set, with the keys `prefabs`' 0x278s name. A class or a state that
    /// cannot be read leaves its uses out.
    #[must_use]
    pub fn load(install: &Install, prefabs: &Prefabs, uses: &AbilityUses) -> Self {
        let keys: Vec<TextKey> = (prefabs.iter())
            .filter_map(|prefab| match &prefab.effect.as_ref()?.detail {
                EffectDetail::Keys(keys) => Some(keys.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect();
        let mut by = BTreeMap::new();
        for class in uses.classes() {
            let data = install.read(&format!("prefabs/class/{class}.binfab"));
            let Some(look) = data.ok().as_deref().and_then(class_look) else {
                continue;
            };
            let set = install.read(&format!("models/{}", look.animation_set));
            let Some(file) = set.ok().and_then(|data| GrannyFile::parse(&data).ok()) else {
                continue;
            };
            let Ok(sources) = gsf::sources(&file) else {
                continue;
            };
            for path in uses.class_abilities(class) {
                let kind = uses.get(path).map(|use_| &use_.kind);
                let Some(UseKind::Animated(animated)) = kind else {
                    continue;
                };
                let control = (keys.as_slice(), &[INTERRUPTIBLE][..]);
                let times = played(install, &file, &sources, &animated.state, control, None);
                if let Some(times) = times.filter(KeyTimes::keyed) {
                    by.insert(prefab_key(path), times);
                }
            }
        }
        Self { by }
    }
}

impl FromIterator<(String, KeyTimes)> for MoveKeys {
    fn from_iter<I: IntoIterator<Item = (String, KeyTimes)>>(times: I) -> Self {
        Self {
            by: times
                .into_iter()
                .map(|(path, times)| (prefab_key(&path), times))
                .collect(),
        }
    }
}

/// The shot events of `state` of the set `file`, its cycle's variants in turn from its start
/// ([`gsf::state_cycle`]); `None` when an animation cannot be read or none holds one.
fn shot_events(
    install: &Install,
    file: &GrannyFile,
    sources: &[Source],
    state: &str,
) -> Option<Vec<String>> {
    let files = gsf::state_files(sources, state);
    let mut turn = Vec::new();
    match gsf::state_cycle(file, state).ok().flatten() {
        Some(cycle) => {
            let mut at = Some(cycle.start.clone());
            while let Some(variant) = at.take().filter(|variant| !turn.contains(variant)) {
                at = cycle.next.get(&variant).cloned();
                turn.push(variant);
            }
        }
        None => turn.extend(files.first().map(|(variant, _)| variant.clone())),
    }
    let mut keys = Vec::new();
    for variant in &turn {
        let (_, path) = files.iter().find(|(name, _)| name == variant)?;
        let data = install.read(path).ok()?;
        let animation = Animation::read(&GrannyFile::parse(&data).ok()?).ok()?;
        keys.extend(
            animation
                .events
                .into_iter()
                .map(|event| event.text)
                .filter(|text| is_shot_event(text)),
        );
    }
    (!keys.is_empty()).then_some(keys)
}

/// Whether `text` is a shot event, [`SHOT_EVENT`] or a side's (`shoot_left`).
fn is_shot_event(text: &str) -> bool {
    text.strip_prefix(SHOT_EVENT)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
}

/// The animation files `state` of the set `file` plays in turn: a state machine that hands on no
/// events of its own from its start, its variants' ([`gsf::entered`]); else each state's that
/// hands on its events ([`gsf::event_source`]), else its first, on by its `tr_onloop`, stopping
/// at one it played or one that plays no file (the shadow knight's `spin_end` goes on to an `idle`
/// its set plays by no source); `None` when the set lacks `state`, or past [`MAX_CLIPS`].
fn chain(file: &GrannyFile, sources: &[Source], state: &str) -> Option<Vec<String>> {
    let heard = |name: &str| gsf::event_source(file, name).ok().flatten();
    let entered = (heard(state).is_none()).then(|| gsf::entered(file, state).ok());
    let entered = entered.flatten().unwrap_or_default();
    if !entered.is_empty() {
        let files = gsf::state_files(sources, state);
        let variant = |name: &str| files.iter().find(|(variant, _)| variant == name);
        return entered
            .iter()
            .map(|name| Some(variant(name)?.1.clone()))
            .collect();
    }
    let (mut paths, mut names): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let mut next = Some(state.to_owned());
    let new = |names: &[String], name: &str| !names.iter().any(|n| n.eq_ignore_ascii_case(name));
    while let Some(name) = next.take().filter(|name| new(&names, name)) {
        if names.len() == MAX_CLIPS {
            return None;
        }
        let files = gsf::state_files(sources, &name);
        let source = heard(&name);
        let named = |s: &Source| s.path.last() == source.as_ref();
        let picked =
            (files.iter()).find(|(_, path)| sources.iter().any(|s| s.file == *path && named(s)));
        match picked.or(files.first()) {
            Some((_, path)) => paths.push(path.clone()),
            None if names.is_empty() => return None,
            None => break,
        }
        next = gsf::on_loop(file, &name).ok().flatten();
        names.push(name);
    }
    Some(paths)
}

/// What `state` of the set `file` plays (module docs), its animations as [`chain`] gives them,
/// with their events among `keys` and `control` ([`CHANNEL`], [`INTERRUPTIBLE`], [`LEAP_EVENTS`])
/// kept and, for a creature of its own (`own`: its skeleton and the bones to follow), its turning
/// and pace, and those bones' paths; `None` when the set lacks it or an animation of it cannot be
/// read ([`KeyTimes::keyed`] tells whether one holds a key or a path).
fn played(
    install: &Install,
    file: &GrannyFile,
    sources: &[Source],
    state: &str,
    (keys, control): (&[TextKey], &[&str]),
    own: Option<(&Skeleton, &BTreeMap<&str, usize>)>,
) -> Option<KeyTimes> {
    let mut clips = Vec::new();
    for path in chain(file, sources, state)? {
        let data = install.read(&path).ok()?;
        let animation = Animation::read(&GrannyFile::parse(&data).ok()?).ok()?;
        let duration = Some(animation.duration).filter(|d| d.is_finite() && *d >= 0.0)?;
        let control = |text: &str| {
            let turns = ROTATE.contains(&text) || text.starts_with(MOVESPEED);
            control.contains(&text) || (own.is_some() && turns)
        };
        let keyed = animation.events.iter().filter(|event| {
            control(&event.text)
                || keys
                    .iter()
                    .any(|key| key.key.eq_ignore_ascii_case(&event.text))
        });
        let drift = own.map_or([0.0; 2], |(skeleton, _)| root_drift(skeleton, &animation));
        let bones = own.map(|(skeleton, bones)| {
            let at: Vec<usize> = bones.values().copied().collect();
            let mut paths = paths(skeleton, &animation, &at);
            for step in paths.iter_mut().flatten() {
                let share = step.time / duration.max(f32::EPSILON);
                step.position[0] -= drift[0] * share;
                step.position[2] -= drift[1] * share;
            }
            let names = bones.keys().map(|&bone| bone.to_owned());
            names.zip(paths).collect()
        });
        clips.push(Clip {
            duration,
            keys: keyed
                .map(|event| (event.time, event.text.clone()))
                .collect(),
            bones: bones.unwrap_or_default(),
            drift,
        });
    }
    Some(KeyTimes { clips })
}

/// How far `animation` moves `skeleton`'s root, its first bone of no parent, on the ground (x, z)
/// from its start to its end ([`Clip::drift`]).
fn root_drift(skeleton: &Skeleton, animation: &Animation) -> [f32; 2] {
    let Some(root) = skeleton.bones.iter().position(|bone| bone.parent.is_none()) else {
        return [0.0; 2];
    };
    let at = |t: f32| Some(skeleton.pose(Some(animation), t).get(root)?.translation());
    let (Some(from), Some(to)) = (at(0.0), at(animation.duration)) else {
        return [0.0; 2];
    };
    let drift = [to[0] - from[0], to[2] - from[2]];
    if drift[0].hypot(drift[1]) < DRIFT_LEAST {
        [0.0; 2]
    } else {
        drift
    }
}
