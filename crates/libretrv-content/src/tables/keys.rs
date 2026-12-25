//! Timing of the text keys in the animations a creature is asked to play.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use crate::Install;
use crate::granny::gsf::{self, AnimationSet, Source};
use crate::granny::{Animation, Skeleton};
use crate::share::share_out;

use super::swing::{SwingPath, SwingSample, class_rig, paths};
use super::throw_points::REST_STATE;
use super::{
    AbilityUses, CLASS_DIR, EffectDetail, Fan, GRAPH_MODE, Multishot, Prefab, Prefabs, Readiness,
    SHOT_EVENT, TextKey, UseKind, class_look, prefab_key,
};

/// The state the client asks a moving creature's set for (`move_forward`, the only locomotion
/// state name in the exe).
pub const MOVE_STATE: &str = "move_forward";

/// The state a creature's set plays while standing, when it is neither using an ability nor
/// walking.
pub const IDLE_STATE: &str = "idle";

/// The events of a played state that stop and free the brain's turning (`FUN_14077ae10`).
pub const ROTATE: [&str; 2] = ["rotate_off", "rotate_on"];

/// The pace events in the sets, `movespeed_0` and `movespeed_100`. Only the server handles them,
/// since the client has no handler. We infer the number is a percentage of the walking speed.
pub const MOVESPEED: &str = "movespeed_";

/// The events in a timed use's begin state that apply and remove its held effect; the first one
/// also applies its mods (`FUN_14063bc70`, `FUN_14063bb00`; [`super::TimedUse::held`]).
pub const CHANNEL: [&str; 2] = ["hit_begin", "hit_end"];

/// The events in a leap's states at which it jumps (in the begin state) and hits (in the landing
/// state) (`FUN_140766c30`: events 15 and 2; [`super::LeapUse`]).
pub const LEAP_EVENTS: [&str; 2] = ["leap", "hit"];

/// The event in a self-cast's state at which the use ends, when its f11 is false
/// (`FUN_1407426d0`, event 3; [`super::SelfCast::field_11`]).
pub const INTERRUPTIBLE: &str = "interruptible";

/// The events in a brain throw's state at which it throws and, after the throw, at which the use
/// ends (`FUN_1407aa970`, `LAB_1407aa750`: events 8 and 3; [`super::BrainThrow`]).
pub const THROW_EVENTS: [&str; 2] = ["throw", INTERRUPTIBLE];

/// The events in a spawn pattern's state at which it spawns. The second is used when the first
/// never came (`FUN_1407966b0`: events 0 and 3; [`super::SpawnPattern`]).
pub const PATTERN_EVENTS: [&str; 2] = ["hit_begin", INTERRUPTIBLE];

/// How many animations one state's chain holds at most (the install's longest holds two).
const MAX_CLIPS: usize = 8;

/// One animation of a state's chain.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clip {
    /// The animation's length in seconds.
    pub duration: f32,
    /// The animation's events that are keys of the creature, plus, for a standalone creature
    /// ([`CreatureKeys::load`]), its turning and pace events ([`ROTATE`], [`MOVESPEED`]). Each is
    /// the time in seconds from the animation's start and the event, in time order.
    pub keys: Vec<(f32, String)>,
    /// For a standalone creature, the paths of the bones it follows through this animation (as
    /// for a swing, [`CreatureKeys::load`]), without the [`Clip::drift`]. Creatures of one rig
    /// share theirs.
    pub bones: BTreeMap<String, Arc<[SwingSample]>>,
    /// For a standalone creature, how far its root bone moves over the animation on the ground
    /// (x, z), in model units.
    pub drift: [f32; 2],
}

/// Root motion over an animation below this many model units counts as none (a tolerance).
const DRIFT_LEAST: f32 = 1e-3;

/// What a state plays.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyTimes {
    /// The state's animations, each played to its end in turn, with the last one looping.
    pub clips: Vec<Clip>,
}

impl KeyTimes {
    /// Returns whether one of the animations has a key or a path.
    #[must_use]
    pub fn keyed(&self) -> bool {
        (self.clips.iter()).any(|clip| !clip.keys.is_empty() || !clip.bones.is_empty())
    }

    /// Returns the `n`th key the state reaches, as seconds from its start and the key. Returns
    /// `None` past the last key when the loop has no key or no duration.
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

    /// Returns when the chain first reaches the key `event`, in seconds from its start.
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

    /// Returns the pose of `bone` at `t` seconds into the chain, with the last animation looping.
    /// Returns `None` for a bone without a path.
    #[must_use]
    pub fn pose(&self, bone: &str, t: f32) -> Option<SwingSample> {
        let (clip, t) = self.at(t)?;
        SwingPath::sample_at(clip.bones.get(bone)?, t)
    }

    /// Returns how fast the root motion moves the creature at `t` seconds into the chain, in
    /// model units per second on the ground (x, z) ([`Clip::drift`]); `None` where there is no
    /// motion.
    #[must_use]
    pub fn drift(&self, t: f32) -> Option<[f32; 2]> {
        let (clip, _) = self.at(t)?;
        let moves = clip.drift != [0.0; 2] && clip.duration > 0.0;
        moves.then(|| clip.drift.map(|axis| axis / clip.duration))
    }

    /// Returns the animation playing at `t` seconds into the chain (with the last one looping)
    /// and how far into it.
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

/// What each state that a 0x2BA asks for plays, per creature prefab, keyed by (creature
/// ([`prefab_key`]), state).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreatureKeys {
    by: BTreeMap<(String, String), KeyTimes>,
    /// For a standalone creature, the rest-pose position of each bone it follows and each bone
    /// of its body, by (creature, bone). A class prefab's bones are keyed by the prefab's path
    /// ([`CreatureKeys::load`]).
    rest: BTreeMap<(String, String), SwingSample>,
    /// The standalone creatures whose set has no [`MOVE_STATE`] ([`CreatureKeys::walks`]).
    still: BTreeSet<String>,
    /// The states a use asks a standalone creature for that its set does not have, or whose play
    /// has no key we read, by (creature, state). They apply nothing ([`CreatureKeys::runs`]).
    absent: BTreeSet<(String, String)>,
}

impl CreatureKeys {
    /// Returns what `creature` plays for `state`, if it was read.
    #[must_use]
    pub fn get(&self, creature: &str, state: &str) -> Option<&KeyTimes> {
        self.by.get(&(prefab_key(creature), state.to_owned()))
    }

    /// Returns the rest-pose position of `bone` in the skeleton of `creature`, which is a
    /// standalone creature or a class prefab ([`CreatureKeys::load`]).
    #[must_use]
    pub fn rest(&self, creature: &str, bone: &str) -> Option<SwingSample> {
        self.rest
            .get(&(prefab_key(creature), bone.to_owned()))
            .copied()
    }

    /// Sets the rest pose of `creature`'s `bone` to `rest`, for tests.
    #[must_use]
    pub fn with_rest(mut self, creature: &str, bone: &str, rest: SwingSample) -> Self {
        self.rest
            .insert((prefab_key(creature), bone.to_owned()), rest);
        self
    }

    /// Removes everything `creature` plays, its rest poses and its standing state, for tests.
    #[must_use]
    pub fn without(mut self, creature: &str) -> Self {
        let creature = prefab_key(creature);
        self.by.retain(|(of, _), _| *of != creature);
        self.rest.retain(|(of, _), _| *of != creature);
        self.absent.retain(|(of, _)| *of != creature);
        self.still.remove(&creature);
        self
    }

    /// Returns whether `creature` walks. A standalone creature whose set has no [`MOVE_STATE`]
    /// does not; the Shadow Hydrakken's set, for example, has only idles.
    #[must_use]
    pub fn walks(&self, creature: &str) -> bool {
        !self.still.contains(&prefab_key(creature))
    }

    /// Returns the effects of `creature`'s keys that its `state` fires, as read.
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

    /// Returns whether `creature`'s `state` was read and the engine fully runs what each of its
    /// keys applies ([`Readiness::of_chain`]), as a timed use needs.
    #[must_use]
    pub fn runs(&self, creature: &Prefab, state: &str, prefabs: &Prefabs) -> bool {
        let key = (prefab_key(&creature.path), state.to_owned());
        self.absent.contains(&key)
            || (self.get(&creature.path, state).is_some()
                && (self.fired(creature, state))
                    .all(|effect| Readiness::of_chain(effect, prefabs).chain_ready()))
    }

    /// Marks `state` as missing from `creature`'s set, for tests.
    #[must_use]
    pub fn with_absent(mut self, creature: &str, state: &str) -> Self {
        self.absent.insert((prefab_key(creature), state.to_owned()));
        self
    }

    /// Reads what each state does when one of its animations has one of the keys, together with
    /// the bones the creature follows ([`super::BodyPart`]).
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
        let own: BTreeSet<String> = creatures.iter().map(|path| prefab_key(path)).collect();
        let own = |prefab: &Prefab| own.contains(&prefab.path);
        let keyed: Vec<&Prefab> = (prefabs.iter())
            .filter(|prefab| !prefab.text_keys.is_empty() || own(prefab))
            .collect();
        let paths = Followed::default();
        let read = share_out(&keyed, |creature| {
            let paths = own(creature).then_some(&paths);
            Self::of(install, prefabs, &states, creature, paths)
        });
        let mut table = Self::default();
        for one in read.into_iter().flatten() {
            table.by.extend(one.by);
            table.rest.extend(one.rest);
            table.still.extend(one.still);
            table.absent.extend(one.absent);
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
                table.rest.insert((class.clone(), bone.to_owned()), sample);
            }
        }
        table
    }

    /// What `creature` plays for each of `states` and, for a standalone one (`own`), for those its
    /// abilities ask it for and its standing ones; `None` when its set cannot be read.
    fn of(
        install: &Install,
        prefabs: &Prefabs,
        states: &BTreeSet<&str>,
        creature: &Prefab,
        own: Option<&Followed>,
    ) -> Option<Self> {
        let (paths, own) = (own, own.is_some());
        let rig = creature.rig.as_ref()?;
        let set = install.animation_set(&rig.set).ok()?;
        let mut read = Self::default();
        if own && set.files(MOVE_STATE).is_empty() {
            read.still.insert(creature.path.clone());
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
        let skeleton = own.then(|| install.skeleton(&rig.skeleton).ok()).flatten();
        let bones = (skeleton.as_deref()).map_or_else(BTreeMap::new, |skeleton| {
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
                read.rest
                    .insert((creature.path.clone(), bone.to_owned()), sample);
            }
        }
        let own = (skeleton.as_deref())
            .zip(paths)
            .map(|(skeleton, read)| Own {
                rig: &rig.skeleton,
                skeleton,
                bones: &bones,
                read,
            });
        let standing = own.iter().flat_map(|_| [MOVE_STATE, IDLE_STATE]);
        for state in states.union(&uses).copied().chain(standing) {
            if own.is_some() && uses.contains(state) && set.files(state).is_empty() {
                read.absent
                    .insert((creature.path.clone(), state.to_owned()));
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
            match played(install, &set, state, keys, own) {
                Some(times) if times.keyed() => _ = read.by.insert(key, times),
                Some(_) if own.is_some() && uses.contains(state) => _ = read.absent.insert(key),
                _ => {}
            }
        }
        Some(read)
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

/// Returns the bones of `skeleton` that the standalone creature `creature` follows, by name with
/// their index: the bones at which its chain's spawns, pulses, hits, brain shapes and throws are
/// placed, and the bones of its body.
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

/// The shot events each class's shooters play, by use path ([`prefab_key`]).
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
            let Ok(set) = install.animation_set(&look.animation_set) else {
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
                if let Some(keys) = shot_events(install, &set, &shooter.state) {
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
/// ends (`FUN_140672e20`, event 3).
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
    /// begin. They are its state's text keys, each animation of its chain once, in order. Else,
    /// none read, it fires its state's own name at once. A 0x278 names its state's name, and keys
    /// fire only from animation events (`FUN_1405f3800`).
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
    /// in the class's animation set, with the keys `prefabs`' 0x278s name.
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
            let Ok(set) = install.animation_set(&look.animation_set) else {
                continue;
            };
            for path in uses.class_abilities(class) {
                let kind = uses.get(path).map(|use_| &use_.kind);
                let Some(UseKind::Animated(animated)) = kind else {
                    continue;
                };
                let control = (keys.as_slice(), &[INTERRUPTIBLE][..]);
                let times = played(install, &set, &animated.state, control, None);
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

/// The shot events of `state` of `set`, its cycle's variants in turn from its start
/// ([`gsf::state_cycle`]); `None` when an animation cannot be read or none holds one.
fn shot_events(install: &Install, set: &AnimationSet, state: &str) -> Option<Vec<String>> {
    let files = set.files(state);
    let mut turn = Vec::new();
    match gsf::state_cycle(set, state).ok().flatten() {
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
        let animation = install.animation(path).ok()?;
        let texts = animation.events.iter().map(|event| &event.text);
        keys.extend(texts.filter(|text| is_shot_event(text)).cloned());
    }
    (!keys.is_empty()).then_some(keys)
}

/// Whether `text` is a shot event, [`SHOT_EVENT`] or a side's (`shoot_left`).
fn is_shot_event(text: &str) -> bool {
    text.strip_prefix(SHOT_EVENT)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
}

/// The animation files `state` of `set` plays in turn. For a state machine that hands on
/// no events of its own from its start, they are its variants' ([`gsf::entered`]). Else they are
/// each state's that hands on its events ([`gsf::event_source`]), else its first, on by its
/// `tr_onloop`. It stops at one it played or one that plays no file. The shadow knight's
/// `spin_end` goes on to an `idle` its set plays by no source. `None` when the set lacks `state`,
/// or past [`MAX_CLIPS`].
fn chain(set: &AnimationSet, state: &str) -> Option<Vec<String>> {
    let heard = |name: &str| gsf::event_source(set, name).ok().flatten();
    let entered = (heard(state).is_none()).then(|| gsf::entered(set, state).ok());
    let entered = entered.flatten().unwrap_or_default();
    if !entered.is_empty() {
        let files = set.files(state);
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
        let files = set.files(&name);
        let source = heard(&name);
        let named = |s: &Source| s.path.last() == source.as_ref();
        let picked = (files.iter())
            .find(|(_, path)| set.sources.iter().any(|s| s.file == *path && named(s)));
        match picked.or(files.first()) {
            Some((_, path)) => paths.push(path.clone()),
            None if names.is_empty() => return None,
            None => break,
        }
        next = gsf::on_loop(set, &name).ok().flatten();
        names.push(name);
    }
    Some(paths)
}

/// What `state` of `set` plays, its animations as [`chain`] gives them. Their events
/// among `keys` and `control` ([`CHANNEL`], [`INTERRUPTIBLE`], [`LEAP_EVENTS`]) are kept. For a
/// creature of its own (`own`), it also keeps its turning
/// and pace, and those bones' paths. `None` when the set lacks it or an animation of it cannot be
/// read. [`KeyTimes::keyed`] tells whether one holds a key or a path.
fn played(
    install: &Install,
    set: &AnimationSet,
    state: &str,
    (keys, control): (&[TextKey], &[&str]),
    own: Option<Own<'_>>,
) -> Option<KeyTimes> {
    let mut clips = Vec::new();
    for path in chain(set, state)? {
        let animation = install.animation(&path).ok()?;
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
        let drift = own.map_or([0.0; 2], |own| root_drift(own.skeleton, &animation));
        let bones = own.map(|own| own.paths(&path, &animation, drift));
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

/// The bone paths read so far, by skeleton, animation and bone. Creatures share rigs: the install's
/// follow each path five times over.
type Followed = Mutex<HashMap<[String; 3], Arc<[SwingSample]>>>;

/// A standalone creature as its states are read: its skeleton, by name too, and the bones to follow.
#[derive(Clone, Copy)]
struct Own<'a> {
    rig: &'a str,
    skeleton: &'a Skeleton,
    bones: &'a BTreeMap<&'a str, usize>,
    read: &'a Followed,
}

impl Own<'_> {
    /// The paths of its bones through `animation`, the install's `file`, less the root's `drift`.
    fn paths(
        &self,
        file: &str,
        animation: &Animation,
        drift: [f32; 2],
    ) -> BTreeMap<String, Arc<[SwingSample]>> {
        let key = |bone: &str| [self.rig, file, bone].map(str::to_owned);
        let read = || self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut held, mut new) = (BTreeMap::new(), Vec::new());
        for (&bone, &at) in self.bones {
            match read().get(&key(bone)) {
                Some(path) => _ = held.insert(bone.to_owned(), Arc::clone(path)),
                None => new.push((bone, at)),
            }
        }
        if new.is_empty() {
            return held;
        }
        let at: Vec<usize> = new.iter().map(|&(_, at)| at).collect();
        for ((bone, _), mut path) in new.into_iter().zip(paths(self.skeleton, animation, &at)) {
            for step in &mut path {
                let share = step.time / animation.duration.max(f32::EPSILON);
                step.position[0] -= drift[0] * share;
                step.position[2] -= drift[1] * share;
            }
            let path = Arc::clone(read().entry(key(bone)).or_insert_with(|| path.into()));
            held.insert(bone.to_owned(), path);
        }
        held
    }
}

/// How far `animation` moves `skeleton`'s root, its first bone of no parent, on the ground (x, z)
/// from its start to its end ([`Clip::drift`]).
fn root_drift(skeleton: &Skeleton, animation: &Animation) -> [f32; 2] {
    let Some(root) = skeleton.bones.iter().position(|bone| bone.parent.is_none()) else {
        return [0.0; 2];
    };
    let motion = skeleton.motion(Some(animation), &[root]);
    let mut pose = Vec::new();
    let mut at = |t: f32| {
        motion.pose(t, &mut pose);
        Some(pose.first()?.translation())
    };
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
