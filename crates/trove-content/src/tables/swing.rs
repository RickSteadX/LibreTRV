//! The swings of the class abilities' melee components: per class ability whose melee component
//! names an animation state (field 7), the animations that state plays, their hit events, and,
//! for a shape on a bone ([`super::Prefab::melee`]), the bone's path through each in the attacker's
//! frame (docs/research/w13c-granny-swings.md), and its second bone's (field 20,
//! [`Swings::second`]). A shape on the attacker itself (no bone: the knight's smash, the bard's
//! swing) stands still at the feet; its swing gives only the timing.
//!
//! The chain, each link FACT or OBSERVED as the research file says: the class prefab names the
//! skeleton (field 4) and the animation set (field 5, a `.gsf`); the ability's melee component
//! 0x6C names in field 7 the state it asks the animation set for (`melee_swing`); that state's
//! animation files ([`granny::gsf::state_files`]) carry the bone tracks and the `hit_begin` /
//! `hit_end` / `hit` events the client's melee component acts on (`FUN_140766c30` maps them to
//! 0, 1 and 2; `FUN_14076f7f0`: 0 opens a window in which `FUN_14076f7b0` hits every update, 1
//! closes it, 2 hits once). The bone's model-space transform is evaluated under the animation at
//! 60 samples a second ([`granny::Skeleton::pose`]).
//!
//! The attacker frame is the model's own: y up, +z the facing, +x the attacker's left, the feet at
//! the origin (OBSERVED: `VFX_spawn` rests 1.5 ahead, the right hand at x −0.62; the exe applies
//! the entity's world matrix to the bone's model-space pose with no other conversion, FACT
//! `FUN_1405fa2f0`), one model unit one block (INFERRED: the knight's head rests 1.37 up, its
//! camera point 2.43). The client layers the ability state over movement and aim (the set's
//! `Movement/Ability`, `Upper AimAt IK` nodes); the path here is the ability animation alone on
//! the class skeleton, standing still.

use std::collections::{BTreeMap, BTreeSet};

use crate::binfab;
use crate::granny::{self, Animation, GrannyFile, Matrix, Skeleton};
use crate::{Error, Install};

use super::attacks::MELEE_COMPONENT;
use super::{
    AbilityUses, CLASS_DIR, MELEE_BONE_FIELD, MELEE_SECOND_BONE_FIELD, Prefabs, UseKind,
    class_look, prefab_key,
};

/// The melee component's field naming the animation state it plays (OBSERVED: `melee_swing` in
/// every class basic melee, `melee_special` in the lancer's `two_hit_combo`, `whirlwind` in the
/// candy barbarian's `swirlwind`).
pub const MELEE_STATE_FIELD: u64 = 7;

/// Samples a second along a path.
pub const SAMPLE_RATE: f32 = 60.0;

/// One sample of a bone's path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwingSample {
    /// Seconds from the animation's start.
    pub time: f32,
    /// The bone's place in the attacker frame, in blocks.
    pub position: [f32; 3],
    /// The bone's turn in the attacker frame, a unit quaternion (x, y, z, w).
    pub orientation: [f32; 4],
}

/// One animation of a melee ability, and its bone's path through it.
#[derive(Debug, Clone, PartialEq)]
pub struct SwingPath {
    /// The ability prefab, relative to `prefabs/`, without the extension, folded.
    pub ability: String,
    /// The animation state it asks for (field 7).
    pub state: String,
    /// The node under the state that plays this animation (the knight's `melee_swing` and
    /// `melee_swing_1`); the set's transitions, not read, pick among them.
    pub variant: String,
    /// The animation's file in the install.
    pub animation: String,
    /// The bone (field 15); empty for a shape on the attacker itself, whose path stands at the
    /// feet.
    pub bone: String,
    /// The animation's length in seconds, at speed 1.
    pub duration: f32,
    /// Whether the client plays it at the attack speed (`granny::gsf::scaled_variants`), else at
    /// speed 1.
    pub at_attack_speed: bool,
    /// The animation's text events, in time order: (seconds, text).
    pub events: Vec<(f32, String)>,
    /// The bone's path, from 0 to `duration`.
    pub samples: Vec<SwingSample>,
}

impl SwingPath {
    /// Its hit windows: each `hit_begin` with the first `hit_end` after it (the adventurer's
    /// third swing and the lancer's `melee_special` have two, OBSERVED); a `hit_begin` with no
    /// `hit_end` after it runs to the animation's end.
    #[must_use]
    pub fn hit_windows(&self) -> Vec<(f32, f32)> {
        let mut windows = Vec::new();
        let mut open: Option<f32> = None;
        for (t, e) in &self.events {
            match e.as_str() {
                "hit_begin" if open.is_none() => open = Some(*t),
                "hit_end" => {
                    if let Some(begin) = open.take() {
                        windows.push((begin, *t));
                    }
                }
                _ => {}
            }
        }
        if let Some(begin) = open {
            windows.push((begin, self.duration));
        }
        windows
    }

    /// The times of its single `hit` events.
    pub fn hits(&self) -> impl Iterator<Item = f32> + '_ {
        self.events
            .iter()
            .filter(|(_, e)| e == "hit")
            .map(|(t, _)| *t)
    }

    /// The time of its first `interruptible` event, where a mob's use ends (FACT `FUN_14076f890`).
    #[must_use]
    pub fn interruptible(&self) -> Option<f32> {
        self.event("interruptible")
    }

    /// The time of its first `text` event.
    #[must_use]
    pub fn event(&self, text: &str) -> Option<f32> {
        let mut events = self.events.iter();
        events.find(|(_, e)| e == text).map(|(t, _)| *t)
    }

    /// The bone's place and turn at `t` ([`SwingPath::sample_at`]).
    #[must_use]
    pub fn at(&self, t: f32) -> Option<SwingSample> {
        Self::sample_at(&self.samples, t)
    }

    /// The place and turn of the path `samples` at `t`, linear between samples (the turn
    /// normalised).
    #[must_use]
    pub fn sample_at(samples: &[SwingSample], t: f32) -> Option<SwingSample> {
        let first = samples.first()?;
        let i = samples.partition_point(|s| s.time <= t);
        if i == 0 {
            return Some(*first);
        }
        let a = samples[i - 1];
        let Some(b) = samples.get(i) else {
            return Some(a);
        };
        let span = b.time - a.time;
        let f = if span > 0.0 { (t - a.time) / span } else { 0.0 };
        let lerp = |x: f32, y: f32| x + (y - x) * f;
        let dot: f32 = a
            .orientation
            .iter()
            .zip(&b.orientation)
            .map(|(x, y)| x * y)
            .sum();
        let sign = if dot < 0.0 { -1.0 } else { 1.0 };
        let mut q: [f32; 4] =
            std::array::from_fn(|k| lerp(a.orientation[k], sign * b.orientation[k]));
        let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len > 0.0 {
            q = q.map(|v| v / len);
        }
        Some(SwingSample {
            time: t,
            position: std::array::from_fn(|k| lerp(a.position[k], b.position[k])),
            orientation: q,
        })
    }
}

/// The swings of the install's class abilities, by ability path (as [`SwingPath::ability`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Swings {
    by_ability: BTreeMap<String, Vec<SwingPath>>,
    seconds: BTreeMap<String, Vec<SwingPath>>,
    cycles: BTreeMap<String, SwingCycle>,
    /// Abilities with a bone-attached melee shape whose swing could not be read, with why.
    pub skipped: Vec<(String, String)>,
    /// Abilities whose bone or second bone the class skeleton lacks: those paths stand at the
    /// attacker's feet (FACT, `FUN_14053b880` gives a bone it cannot find the place zero, the
    /// entity's own; its turn taken as none, INFERRED), as the candy barbarian's `swirlwind` on
    /// `AP_r_prop`.
    pub centered: Vec<String>,
}

/// Which of an ability's swings ([`Swings::get`], by index) the client plays (FACT, the
/// animation set's state machine, `granny::gsf::state_cycle`): entered anew, the state plays
/// `start`; each new request of it while a swing plays, or after one that does not leave the
/// state at its end, plays that swing's `next`; a swing whose `exit_on_end` is set leaves the
/// state when its animation ends, so the next request plays `start` again.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SwingCycle {
    /// The swing played when the state is entered anew.
    pub start: usize,
    /// Per swing, the one after it.
    pub next: Vec<usize>,
    /// Per swing, whether its animation's end leaves the state.
    pub exit_on_end: Vec<bool>,
}

impl SwingCycle {
    /// The swing a new request plays (module docs of `granny::gsf`): `start` when none played
    /// before, else after the swing `last`, begun `elapsed` seconds ago and lasting `duration`,
    /// its next while it plays or when it does not leave the state at its end, else `start`.
    #[must_use]
    pub fn after(&self, last: Option<usize>, elapsed: f32, duration: f32) -> usize {
        let Some(last) = last.filter(|&last| last < self.next.len()) else {
            return self.start;
        };
        let playing = elapsed < duration;
        if playing || !self.exit_on_end.get(last).copied().unwrap_or(true) {
            self.next[last]
        } else {
            self.start
        }
    }

    /// The cycle of `paths` (one per variant) under `cycle`; `None` when a variant it names is
    /// not among them, or one of them has no next.
    #[must_use]
    pub fn of(paths: &[SwingPath], cycle: &granny::gsf::StateCycle) -> Option<Self> {
        let index = |name: &str| paths.iter().position(|path| path.variant == name);
        Some(Self {
            start: index(&cycle.start)?,
            next: paths
                .iter()
                .map(|path| cycle.next.get(&path.variant).and_then(|next| index(next)))
                .collect::<Option<Vec<_>>>()?,
            exit_on_end: paths
                .iter()
                .map(|path| cycle.exit_on_end.contains(&path.variant))
                .collect(),
        })
    }
}

impl Swings {
    /// The table with `paths`, for tests and fixtures.
    #[must_use]
    pub fn from_paths(paths: impl IntoIterator<Item = SwingPath>) -> Self {
        let mut by_ability: BTreeMap<String, Vec<SwingPath>> = BTreeMap::new();
        for path in paths {
            by_ability
                .entry(path.ability.to_ascii_lowercase())
                .or_default()
                .push(path);
        }
        Self {
            by_ability,
            ..Self::default()
        }
    }

    /// The table with `paths` as their abilities' swings at the second bone ([`Swings::second`]),
    /// for tests and fixtures.
    #[must_use]
    pub fn with_seconds(mut self, paths: impl IntoIterator<Item = SwingPath>) -> Self {
        for path in paths {
            let ability = path.ability.to_ascii_lowercase();
            self.seconds.entry(ability).or_default().push(path);
        }
        self
    }

    /// The table with `cycle` as the swing cycle of `ability`, for tests and fixtures.
    #[must_use]
    pub fn with_cycle(mut self, ability: &str, cycle: SwingCycle) -> Self {
        self.cycles.insert(ability.to_ascii_lowercase(), cycle);
        self
    }

    /// The order in which the client plays the swings of the ability at `path` (named as for
    /// [`Swings::get`]); `None` for an ability of one swing, or whose state names no cycle.
    #[must_use]
    pub fn cycle(&self, path: &str) -> Option<&SwingCycle> {
        self.cycles.get(&path.to_ascii_lowercase())
    }

    /// The swings of the ability at `path` (relative to `prefabs/`, ASCII case ignored), one per
    /// variant of its state, in variant name order.
    #[must_use]
    pub fn get(&self, path: &str) -> &[SwingPath] {
        self.by_ability
            .get(&path.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    /// The swings of the ability at `path` at its melee component's second bone (field 20), one
    /// per variant as [`Swings::get`]: the exe places the shape there again at each hit moment,
    /// the two passes taking a target once (FACT `FUN_14076ebe0`, `FUN_14076e360`; a creature's
    /// [`super::BrainSwing::second`]). Empty without one.
    #[must_use]
    pub fn second(&self, path: &str) -> &[SwingPath] {
        self.seconds
            .get(&path.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    /// Every ability with a swing.
    pub fn abilities(&self) -> impl Iterator<Item = (&str, &[SwingPath])> {
        self.by_ability
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    /// Reads, for every class prefab, the abilities of its bar whose melee shape hangs on a bone,
    /// and their swings (module docs). An ability whose state, animation or bone cannot be found
    /// or read is listed in [`Swings::skipped`].
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut classes = Vec::new();
        for (_, data) in install.scan(install.entries("prefabs/class/*.binfab")?) {
            let Some(look) = class_look(&data?) else {
                continue;
            };
            let abilities = look.abilities.values().flatten().cloned().collect();
            classes.push((look, abilities));
        }
        Ok(Self::default().read(install, classes))
    }

    /// This table with the swings too of `abilities` as the class `stem` plays them, abilities
    /// its class prefab does not name (what a swap puts on its bar: the knight's horse shot, step
    /// KN9); a class the install lacks reads nothing.
    #[must_use]
    pub fn with_more<'a>(
        self,
        install: &Install,
        stem: &str,
        abilities: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let data = install.read(&format!("prefabs/class/{stem}.binfab"));
        let Some(look) = data.ok().as_deref().and_then(class_look) else {
            return self;
        };
        let abilities = abilities.into_iter().map(str::to_owned).collect();
        self.read(install, vec![(look, abilities)])
    }

    /// This table with the swings of each class's abilities on its rig, those not read already.
    fn read(self, install: &Install, classes: Vec<(super::ClassLook, Vec<String>)>) -> Self {
        let mut table = self;
        for (look, abilities) in classes {
            let mut abilities: Vec<String> =
                abilities.iter().map(|a| a.to_ascii_lowercase()).collect();
            abilities.sort();
            abilities.dedup();
            let mut class: Option<Result<Rig, String>> = None;
            for ability in abilities {
                if table.by_ability.contains_key(&ability) {
                    continue;
                }
                let Ok(prefab) = install.read(&format!("prefabs/{ability}.binfab")) else {
                    continue;
                };
                let Some((bone, state, second)) = melee_bones_and_state(&prefab) else {
                    continue;
                };
                let rig = class
                    .get_or_insert_with(|| class_rig(install, &look.skeleton, &look.animation_set));
                let (skeleton, sources, set) = match rig {
                    Ok(rig) => (&rig.skeleton, &rig.sources, &rig.set),
                    Err(why) => {
                        table.skipped.push((ability, why.clone()));
                        continue;
                    }
                };
                let files = granny::gsf::state_files(sources, &state);
                if files.is_empty() {
                    table
                        .skipped
                        .push((ability, format!("no animation for state {state:?}")));
                    continue;
                }
                let scaled = granny::gsf::scaled_variants(set, &state).unwrap_or_default();
                for (variant, file) in files {
                    let at_attack_speed = scaled.contains(&variant);
                    match swing(install, skeleton, &file, &bone) {
                        Ok((animation, samples, centered)) => {
                            let second = second.as_deref().and_then(|bone| {
                                match swing(install, skeleton, &file, bone) {
                                    Ok(read) => Some((bone, read)),
                                    Err(why) => {
                                        let why = format!("{file}: second bone {bone}: {why}");
                                        table.skipped.push((ability.clone(), why));
                                        None
                                    }
                                }
                            });
                            let lacks = centered || matches!(second, Some((_, (.., true))));
                            if lacks && !table.centered.contains(&ability) {
                                table.centered.push(ability.clone());
                            }
                            table
                                .by_ability
                                .entry(ability.clone())
                                .or_default()
                                .push(SwingPath {
                                    ability: ability.clone(),
                                    state: state.clone(),
                                    variant,
                                    animation: file,
                                    bone: bone.clone(),
                                    duration: animation.duration,
                                    at_attack_speed,
                                    events: animation
                                        .events
                                        .into_iter()
                                        .map(|e| (e.time, e.text))
                                        .collect(),
                                    samples,
                                });
                            let first = table.by_ability.get(&ability).and_then(|p| p.last());
                            if let (Some((bone, (_, samples, _))), Some(first)) = (second, first) {
                                let bone = bone.to_owned();
                                let second = SwingPath {
                                    bone,
                                    samples,
                                    ..first.clone()
                                };
                                table
                                    .seconds
                                    .entry(ability.clone())
                                    .or_default()
                                    .push(second);
                            }
                        }
                        Err(why) => table
                            .skipped
                            .push((ability.clone(), format!("{file}: {why}"))),
                    }
                }
                let cycle = granny::gsf::state_cycle(set, &state).ok().flatten();
                if let (Some(paths), Some(cycle)) = (table.by_ability.get(&ability), cycle)
                    && let Some(cycle) = SwingCycle::of(paths, &cycle)
                {
                    table.cycles.insert(ability.clone(), cycle);
                }
            }
        }
        table
    }
}

/// The swing of each walking creature's brain ability, by (creature, ability) ([`super::prefab_key`]
/// of each): the first animation of the ability's state in the creature's set, and its bone's path
/// (module docs), the feet's where its skeleton lacks the bone, as a chicken's `AP_damage` (FACT, the
/// install), and its second bone's ([`super::BrainSwing::second`]); a channel's
/// ([`super::ChannelUse`]) as a swing, its state's and its bone's (Shadow Titans step PG1). A
/// swing whose state the set lacks is kept as absent: its 0x6C plays nothing and never hits (FACT
/// `FUN_14076dda0`; the glitches step GL11).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreatureSwings {
    by: BTreeMap<(String, String), SwingPath>,
    seconds: BTreeMap<(String, String), SwingPath>,
    absent: BTreeSet<(String, String)>,
}

impl CreatureSwings {
    /// The swing of `creature`'s ability `ability`, if read.
    #[must_use]
    pub fn get(&self, creature: &str, ability: &str) -> Option<&SwingPath> {
        self.by.get(&(prefab_key(creature), prefab_key(ability)))
    }

    /// The same swing at its second bone, if it has one and was read.
    #[must_use]
    pub fn second(&self, creature: &str, ability: &str) -> Option<&SwingPath> {
        (self.seconds).get(&(prefab_key(creature), prefab_key(ability)))
    }

    /// Whether `creature`'s set lacks the state of its swing `ability` (type docs).
    #[must_use]
    pub fn absent(&self, creature: &str, ability: &str) -> bool {
        (self.absent).contains(&(prefab_key(creature), prefab_key(ability)))
    }

    /// The table with `creature`'s swing `ability` absent, for tests and fixtures.
    #[must_use]
    pub fn with_absent(mut self, creature: &str, ability: &str) -> Self {
        (self.absent).insert((prefab_key(creature), prefab_key(ability)));
        self
    }

    /// Reads the swings of the walkers an engine-ready ability of `abilities` reaches in `prefabs`
    /// and of the `creatures` of `prefabs`, each rig's parse being slow (2 s for the install's
    /// walkers); a creature whose rig or animation cannot be read is left out.
    #[must_use]
    pub fn load(
        install: &Install,
        abilities: &AbilityUses,
        prefabs: &Prefabs,
        creatures: &[&str],
    ) -> Self {
        let (mut by, mut seconds, mut absent) = (BTreeMap::new(), BTreeMap::new(), BTreeSet::new());
        let ready = abilities.iter().filter(|a| abilities.engine_ready(&a.path));
        let walkers: BTreeMap<&str, &super::Prefab> = ready
            .flat_map(|ability| prefabs.reach(ability.reaches()).prefabs)
            .filter(|creature| {
                let walks = creature.behaviour.as_ref();
                walks.is_some_and(super::Behaviour::walks)
            })
            .chain(creatures.iter().filter_map(|path| prefabs.get(path)))
            .map(|creature| (creature.path.as_str(), creature))
            .collect();
        for creature in walkers.into_values() {
            let Some((skeleton, set)) = &creature.rig else {
                continue;
            };
            // Each use's state, its shape's bone and second bone: a swing's, else a channel's.
            let swings: Vec<_> = creature
                .sequences
                .iter()
                .flat_map(|sequence| &sequence.abilities)
                .filter_map(|ability| {
                    let used = prefabs.get(ability)?;
                    let swing = (used.swing.as_ref()).map(|swing| {
                        let second = swing.second.as_deref();
                        (&swing.state, used.melee.as_ref(), second, true)
                    });
                    let channel = (used.channel.as_ref())
                        .map(|channel| (&channel.state, channel.volume.as_ref(), None, false));
                    Some((ability, swing.or(channel)?))
                })
                .collect();
            if swings.is_empty() {
                continue;
            }
            let Ok(rig) = class_rig(install, skeleton, set) else {
                continue;
            };
            for (ability, (state, volume, second, swung)) in swings {
                let key = (creature.path.clone(), prefab_key(ability));
                if swung && granny::gsf::state_files(&rig.sources, state).is_empty() {
                    absent.insert(key);
                    continue;
                }
                let bone = volume.and_then(|volume| volume.bone.clone());
                let Ok(path) = first_swing(install, &rig, ability, state, bone.unwrap_or_default())
                else {
                    continue;
                };
                let second = second.and_then(|bone| {
                    let (_, samples, _) =
                        swing(install, &rig.skeleton, &path.animation, bone).ok()?;
                    let bone = bone.to_owned();
                    Some(SwingPath {
                        bone,
                        samples,
                        ..path.clone()
                    })
                });
                seconds.extend(second.map(|second| (key.clone(), second)));
                by.insert(key, path);
            }
        }
        Self {
            by,
            seconds,
            absent,
        }
    }
}

impl FromIterator<((String, String), SwingPath)> for CreatureSwings {
    /// The table of these, by (creature, ability), each [`prefab_key`]ed.
    fn from_iter<I: IntoIterator<Item = ((String, String), SwingPath)>>(swings: I) -> Self {
        Self {
            by: swings
                .into_iter()
                .map(|((creature, ability), path)| {
                    ((prefab_key(&creature), prefab_key(&ability)), path)
                })
                .collect(),
            ..Self::default()
        }
    }
}

/// The held channels ([`super::ChannelUse`]) of the class bars, posed as swings by (ability,
/// animation set) (the Dracolyte's step DR1): each engine-ready channel a class's bar holds, on the
/// class's own rig and on each rig a polymorph puts its holder in ([`super::Prefab::polymorph`])
/// that a self-cast of the same bar reaches (Avatar of Flame's dragon), its state's first animation
/// and its bone's path as [`CreatureSwings`] reads a creature's. Each class keeps its own: the class
/// prefab `dracolyte_ultimate` names the Dracolyte's items on its own rig (FACT, the install), and
/// the buffed flame's bone `VFX_flame` is on that rig alone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClassChannels {
    by: BTreeMap<(String, String), SwingPath>,
    sets: BTreeMap<String, String>,
    /// The rigs whose channel could not be read, with why.
    pub skipped: Vec<(ChannelRig, String)>,
}

/// One rig a class channel is posed on ([`ClassChannels::rigs`]), each path folded.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChannelRig {
    /// The channel item ([`prefab_key`]).
    pub ability: String,
    /// The skeleton, under `models/`.
    pub skeleton: String,
    /// The animation set, under `models/`.
    pub set: String,
}

impl ClassChannels {
    /// The channel `ability` posed on the animation set `set`, if read.
    #[must_use]
    pub fn get(&self, ability: &str, set: &str) -> Option<&SwingPath> {
        let key = (prefab_key(ability), set.to_ascii_lowercase());
        self.by.get(&key)
    }

    /// The animation set of the class of file stem `stem`, folded.
    #[must_use]
    pub fn class_set(&self, stem: &str) -> Option<&str> {
        self.sets.get(stem).map(String::as_str)
    }

    /// This table with `set` the animation set of the class of file stem `stem`, for tests and
    /// fixtures.
    #[must_use]
    pub fn with_set(mut self, stem: &str, set: &str) -> Self {
        self.sets.insert(stem.to_owned(), set.to_ascii_lowercase());
        self
    }

    /// Every rig each class channel is posed on (type docs), in order, and each class's animation
    /// set by file stem.
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn rigs(
        install: &Install,
        abilities: &AbilityUses,
        prefabs: &Prefabs,
    ) -> Result<(Vec<ChannelRig>, BTreeMap<String, String>), Error> {
        let (mut rigs, mut sets) = (BTreeSet::new(), BTreeMap::new());
        let classes = install.entries_in_dir(CLASS_DIR);
        let classes = classes.filter(|entry| entry.extension() == Some("binfab"));
        for (entry, data) in install.scan(classes) {
            let Some(look) = class_look(&data?) else {
                continue;
            };
            let stem = entry.name().strip_suffix(".binfab").unwrap_or(entry.name());
            sets.insert(stem.to_owned(), look.animation_set.to_ascii_lowercase());
            let bar: Vec<_> = (abilities.class_abilities(stem))
                .filter_map(|path| abilities.get(path))
                .collect();
            let channels: Vec<&str> = (bar.iter())
                .filter(|a| {
                    matches!(a.kind, UseKind::Channel(_)) && abilities.engine_ready(&a.path)
                })
                .map(|a| a.path.as_str())
                .collect();
            let casts = bar
                .iter()
                .filter(|a| matches!(a.kind, UseKind::SelfCast(_)));
            let forms = casts.flat_map(|cast| prefabs.reach(cast.reaches()).prefabs);
            let forms = forms.filter_map(|form| form.polymorph().filter(|form| !form.unread));
            let forms = forms.map(|form| (form.skeleton.clone(), form.animations.clone()));
            for (skeleton, set) in std::iter::once((look.skeleton, look.animation_set)).chain(forms)
            {
                rigs.extend(channels.iter().map(|ability| ChannelRig {
                    ability: (*ability).to_owned(),
                    skeleton: skeleton.to_ascii_lowercase(),
                    set: set.to_ascii_lowercase(),
                }));
            }
        }
        Ok((rigs.into_iter().collect(), sets))
    }

    /// Reads the class channels' paths on their rigs ([`ClassChannels::rigs`]); a rig or an
    /// animation that cannot be read is listed in [`ClassChannels::skipped`].
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn load(
        install: &Install,
        abilities: &AbilityUses,
        prefabs: &Prefabs,
    ) -> Result<Self, Error> {
        let (rigs, sets) = Self::rigs(install, abilities, prefabs)?;
        let mut table = Self {
            sets,
            ..Self::default()
        };
        let mut read: BTreeMap<(String, String), Result<Rig, String>> = BTreeMap::new();
        for rig in rigs {
            let Some(UseKind::Channel(channel)) = abilities.get(&rig.ability).map(|a| &a.kind)
            else {
                continue;
            };
            let key = (rig.skeleton.clone(), rig.set.clone());
            let posed = read
                .entry(key)
                .or_insert_with(|| class_rig(install, &rig.skeleton, &rig.set));
            let bone = (channel.volume.as_ref()).and_then(|volume| volume.bone.clone());
            let path = posed.as_ref().map_err(Clone::clone).and_then(|posed| {
                first_swing(
                    install,
                    posed,
                    &rig.ability,
                    &channel.state,
                    bone.unwrap_or_default(),
                )
            });
            match path {
                Ok(path) => {
                    table
                        .by
                        .insert((rig.ability.clone(), rig.set.clone()), path);
                }
                Err(why) => table.skipped.push((rig, why)),
            }
        }
        Ok(table)
    }
}

impl FromIterator<((String, String), SwingPath)> for ClassChannels {
    /// The table of these, by (ability, animation set), each folded, for tests and fixtures.
    fn from_iter<I: IntoIterator<Item = ((String, String), SwingPath)>>(paths: I) -> Self {
        let by = paths
            .into_iter()
            .map(|((ability, set), path)| ((prefab_key(&ability), set.to_ascii_lowercase()), path));
        Self {
            by: by.collect(),
            ..Self::default()
        }
    }
}

/// The first animation of `state` on `rig` and `bone`'s path through it, as `ability`'s swing at
/// speed 1 ([`CreatureSwings`], [`ClassChannels`]).
fn first_swing(
    install: &Install,
    rig: &Rig,
    ability: &str,
    state: &str,
    bone: String,
) -> Result<SwingPath, String> {
    let files = granny::gsf::state_files(&rig.sources, state);
    let (variant, file) =
        (files.into_iter().next()).ok_or_else(|| format!("no animation for state {state:?}"))?;
    let (animation, samples, _) = swing(install, &rig.skeleton, &file, &bone)?;
    Ok(SwingPath {
        ability: prefab_key(ability),
        state: state.to_owned(),
        variant,
        animation: file,
        bone,
        duration: animation.duration,
        at_attack_speed: false,
        events: (animation.events.into_iter())
            .map(|event| (event.time, event.text))
            .collect(),
        samples,
    })
}

/// The bone (field 15, empty for none), the state (field 7) and the second bone (field 20, when
/// set) of a prefab's melee component, when it names a state.
fn melee_bones_and_state(prefab: &[u8]) -> Option<(String, String, Option<String>)> {
    let entity = binfab::parse_entity(prefab).ok()?;
    let doc = binfab::parse_sections(entity.component(MELEE_COMPONENT)?);
    let section = doc.sections.get(1).or(doc.sections.first())?;
    let bone = section.str(MELEE_BONE_FIELD).unwrap_or_default();
    let state = section.str(MELEE_STATE_FIELD).filter(|s| !s.is_empty())?;
    let second = section
        .str(MELEE_SECOND_BONE_FIELD)
        .filter(|b| !b.is_empty());
    Some((bone.to_owned(), state.to_owned(), second.map(str::to_owned)))
}

/// A class's skeleton and animation set.
pub(super) struct Rig {
    pub(super) skeleton: Skeleton,
    pub(super) sources: Vec<granny::gsf::Source>,
    set: GrannyFile,
}

impl Rig {
    /// Its skeleton's pose at the first frame of `state`'s first variant; `None` when the set has
    /// no such state or its file cannot be read.
    pub(super) fn first_pose(&self, install: &Install, state: &str) -> Option<Vec<Matrix>> {
        let files = granny::gsf::state_files(&self.sources, state);
        let data = install.read(&files.first()?.1).ok()?;
        let animation = Animation::read(&GrannyFile::parse(&data).ok()?).ok()?;
        Some(self.skeleton.pose(Some(&animation), 0.0))
    }
}

pub(super) fn class_rig(install: &Install, skeleton: &str, set: &str) -> Result<Rig, String> {
    let read = |name: &str| -> Result<GrannyFile, String> {
        let data = install
            .read(&format!("models/{name}"))
            .map_err(|e| e.to_string())?;
        GrannyFile::parse(&data).map_err(|e| format!("{name}: {e}"))
    };
    let skeleton = Skeleton::read(&read(skeleton)?).map_err(|e| format!("{skeleton}: {e}"))?;
    let file = read(set)?;
    let sources = granny::gsf::sources(&file).map_err(|e| format!("{set}: {e}"))?;
    Ok(Rig {
        skeleton,
        sources,
        set: file,
    })
}

/// The animation of `file` and the path of `bone` through it; whether the skeleton lacks the
/// bone, whose path then stands at the feet ([`Swings::centered`]).
fn swing(
    install: &Install,
    skeleton: &Skeleton,
    file: &str,
    bone: &str,
) -> Result<(Animation, Vec<SwingSample>, bool), String> {
    let data = install.read(file).map_err(|e| e.to_string())?;
    let animation = Animation::read(&GrannyFile::parse(&data).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if bone.is_empty() {
        let samples = centered(&animation);
        return Ok((animation, samples, false));
    }
    Ok(match skeleton.bone(bone) {
        Some(index) => {
            let samples = sample(skeleton, &animation, index);
            (animation, samples, false)
        }
        None => {
            let samples = centered(&animation);
            (animation, samples, true)
        }
    })
}

/// A path standing at the attacker's feet, unturned, through `animation` (a bone the skeleton
/// lacks, [`Swings::centered`]).
fn centered(animation: &Animation) -> Vec<SwingSample> {
    [0.0, animation.duration]
        .into_iter()
        .map(|time| SwingSample {
            time,
            position: [0.0; 3],
            orientation: [0.0, 0.0, 0.0, 1.0],
        })
        .collect()
}

/// The path of bone `index` under `animation` (module docs).
#[must_use]
pub fn sample(skeleton: &Skeleton, animation: &Animation, index: usize) -> Vec<SwingSample> {
    paths(skeleton, animation, &[index])
        .pop()
        .unwrap_or_default()
}

/// The paths of the bones `indices` under `animation`, in their order (module docs). Each step
/// poses once, for all of them, only them and their ancestors.
#[must_use]
pub fn paths(
    skeleton: &Skeleton,
    animation: &Animation,
    indices: &[usize],
) -> Vec<Vec<SwingSample>> {
    let (skeleton, indices) = chains(skeleton, indices);
    // Ours: at most 1,024 samples (17 s at 60 a second).
    let steps = (animation.duration * SAMPLE_RATE).ceil().clamp(1.0, 1023.0) as usize;
    let mut paths = vec![Vec::with_capacity(steps + 1); indices.len()];
    for k in 0..=steps {
        let time = animation.duration * k as f32 / steps as f32;
        let pose = skeleton.pose(Some(animation), time);
        for (path, &index) in paths.iter_mut().zip(&indices) {
            let Some(m) = pose.get(index) else { continue };
            path.push(SwingSample {
                time,
                position: m.translation(),
                orientation: m.rotation(),
            });
        }
    }
    paths
}

/// The skeleton of `skeleton`'s bones `indices` and their ancestors, in its order, and where each
/// of `indices` lands in it (an index past its bones staying past them).
fn chains(skeleton: &Skeleton, indices: &[usize]) -> (Skeleton, Vec<usize>) {
    let mut kept = vec![false; skeleton.bones.len()];
    for &index in indices {
        let mut bone = Some(index).filter(|&i| i < kept.len());
        while let Some(i) = bone.filter(|&i| !kept[i]) {
            kept[i] = true;
            bone = skeleton.bones[i].parent;
        }
    }
    let mut moved = vec![usize::MAX; kept.len()];
    let mut bones = Vec::new();
    for (i, bone) in skeleton.bones.iter().enumerate().filter(|&(i, _)| kept[i]) {
        moved[i] = bones.len();
        let parent = bone.parent.map(|p| moved[p]);
        bones.push(granny::Bone {
            parent,
            ..bone.clone()
        });
    }
    let indices = (indices.iter())
        .map(|&i| moved.get(i).copied().unwrap_or(usize::MAX))
        .collect();
    let name = skeleton.name.clone();
    (Skeleton { name, bones }, indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::granny::{Bone, Curve, Transform, TransformTrack};

    fn rest(position: [f32; 3]) -> Transform {
        Transform {
            flags: 1,
            position,
            orientation: [0.0, 0.0, 0.0, 1.0],
            scale_shear: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        }
    }

    #[test]
    fn a_swing_turns_the_hand_about_the_shoulder() {
        // A shoulder 1.5 up, a hand 1 along its +z; the shoulder turns 90° about y over 1 s.
        let skeleton = Skeleton {
            name: "test".into(),
            bones: vec![
                Bone {
                    name: "root".into(),
                    parent: None,
                    rest: rest([0.0; 3]),
                },
                Bone {
                    name: "shoulder".into(),
                    parent: Some(0),
                    rest: rest([0.0, 1.5, 0.0]),
                },
                Bone {
                    name: "hand".into(),
                    parent: Some(1),
                    rest: rest([0.0, 0.0, 1.0]),
                },
            ],
        };
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let animation = Animation {
            name: "swing".into(),
            duration: 1.0,
            tracks: vec![TransformTrack {
                name: "shoulder".into(),
                orientation: Curve::Spline {
                    degree: 1,
                    knots: vec![0.0, 1.0],
                    controls: vec![0.0, 0.0, 0.0, 1.0, 0.0, s, 0.0, s],
                },
                position: Curve::Constant(vec![0.0, 1.5, 0.0]),
                scale_shear: Curve::Identity,
            }],
            events: vec![],
        };
        let samples = sample(&skeleton, &animation, 2);
        assert_eq!(samples.len(), 61);
        let first = samples[0];
        assert!((first.position[2] - 1.0).abs() < 1e-5 && (first.position[1] - 1.5).abs() < 1e-5);
        // 90° about y takes +z to +x.
        let last = samples[60];
        assert!((last.position[0] - 1.0).abs() < 1e-4 && last.position[2].abs() < 1e-4);
        assert!((last.orientation[1] - s).abs() < 1e-4);
        let path = SwingPath {
            ability: "a".into(),
            state: "melee_swing".into(),
            variant: "melee_swing".into(),
            animation: "f".into(),
            bone: "hand".into(),
            duration: 1.0,
            at_attack_speed: true,
            events: vec![
                (0.2, "hit_begin".into()),
                (0.3, "hit_end".into()),
                (0.5, "hit".into()),
            ],
            samples,
        };
        assert_eq!(path.hit_windows(), [(0.2, 0.3)]);
        assert_eq!(path.hits().collect::<Vec<_>>(), [0.5]);
        let mid = path.at(0.5).unwrap();
        let r = mid.position[0].hypot(mid.position[2]);
        assert!((r - 1.0).abs() < 1e-3);
        let table = Swings::from_paths([path]);
        assert_eq!(table.get("A").len(), 1);
        assert!(table.get("b").is_empty());
    }

    #[test]
    fn a_swing_cycle_goes_on_while_a_swing_plays_and_starts_again_after() {
        let path = |variant: &str| SwingPath {
            ability: "a".into(),
            state: "melee_swing".into(),
            variant: variant.into(),
            animation: "f".into(),
            bone: "hand".into(),
            duration: 0.8,
            at_attack_speed: true,
            events: vec![],
            samples: vec![],
        };
        let paths = [
            path("melee_swing_1"),
            path("melee_swing_2"),
            path("melee_swing_3"),
        ];
        // The adventurer's: entered at its third node in the container, which is `_1`.
        let state = granny::gsf::StateCycle {
            start: "melee_swing_1".into(),
            next: [
                ("melee_swing_1", "melee_swing_2"),
                ("melee_swing_2", "melee_swing_3"),
                ("melee_swing_3", "melee_swing_1"),
            ]
            .into_iter()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect(),
            exit_on_end: ["melee_swing_1", "melee_swing_3"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        };
        let cycle = SwingCycle::of(&paths, &state).unwrap();
        assert_eq!(cycle.start, 0);
        assert_eq!(cycle.next, [1, 2, 0]);
        assert_eq!(cycle.exit_on_end, [true, false, true]);
        assert_eq!(cycle.after(None, 0.0, 0.0), 0);
        assert_eq!(cycle.after(Some(0), 0.4, 0.8), 1, "while it plays");
        assert_eq!(cycle.after(Some(0), 0.9, 0.8), 0, "after it left the state");
        assert_eq!(cycle.after(Some(1), 5.0, 0.8), 2, "one that loops on");
        assert_eq!(cycle.after(Some(2), 0.1, 0.8), 0);
        assert_eq!(cycle.after(Some(9), 0.1, 0.8), 0, "out of range");
        // A variant the paths lack: no cycle.
        let mut odd = state.clone();
        odd.start = "melee_swing_9".into();
        assert!(SwingCycle::of(&paths, &odd).is_none());
        odd = state;
        odd.next.remove("melee_swing_2");
        assert!(SwingCycle::of(&paths, &odd).is_none());
    }

    /// Install-gated (`TROVE_INSTALL`), the Candy Barbarian's step CB4: the abilities whose melee
    /// names a second bone (field 20) are printed and pinned: Swirlwind and its prestige spin, both
    /// the candy barbarian's (listed since its step CB5), so no other listed class's swings
    /// change. Printed too: whether its skeleton holds that bone, and how far from the feet each
    /// pass's anchors and far end reach in its window.
    #[test]
    fn the_class_swings_second_bones_are_printed() {
        let Some(root) = std::env::var_os("TROVE_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        // A class ability's class: the folder past `abilities/` and a prestige's `mods_01/`; the
        // creatures' (`NPC/`, `delve/`) are read as [`CreatureSwings`].
        let classes: BTreeSet<String> = (install.entries("prefabs/class/*.binfab").unwrap())
            .filter_map(|entry| {
                entry
                    .path()
                    .strip_prefix("prefabs/class/")?
                    .split('.')
                    .next()
            })
            .map(str::to_ascii_lowercase)
            .collect();
        let class_of = |path: &str| {
            let path = path
                .strip_prefix("prefabs/abilities/")?
                .replacen("mods_01/", "", 1);
            Some(path.split('/').next()?.to_ascii_lowercase())
        };
        let entries = install.entries("prefabs/abilities/**/*.binfab").unwrap();
        let named: Vec<(String, String)> = (install.scan(entries))
            .filter_map(|(entry, data)| {
                let (.., second) = melee_bones_and_state(&data.ok()?)?;
                Some((entry.path().to_owned(), second?))
            })
            .collect();
        eprintln!("second bones: {named:?}");
        let spin = "abilities/mods_01/candybarbarian/spin_to_win_swirlwind";
        let of_classes: Vec<&str> = (named.iter())
            .filter(|(path, _)| class_of(path).is_some_and(|class| classes.contains(&class)))
            .map(|(path, _)| path.as_str())
            .collect();
        let pinned =
            ["abilities/candybarbarian/swirlwind", spin].map(|a| format!("prefabs/{a}.binfab"));
        assert_eq!(of_classes, pinned);
        let look = install.read("prefabs/class/candybarbarian.binfab").unwrap();
        let look = super::super::class_look(&look).unwrap();
        let rig = class_rig(&install, &look.skeleton, &look.animation_set).unwrap();
        let swings = Swings::load(&install).unwrap();
        let more = Swings::default().with_more(&install, "candybarbarian", [spin]);
        for (ability, table) in [
            ("abilities/candybarbarian/swirlwind", &swings),
            (spin, &more),
        ] {
            let (first, second) = (table.get(ability), table.second(ability));
            assert_eq!((first.len(), second.len()), (1, 1), "{ability}");
            let prefab = install.read(&format!("prefabs/{ability}.binfab")).unwrap();
            let prefab = super::super::Prefab::read(ability, &prefab).unwrap();
            let length = match prefab.melee.unwrap().shape {
                super::super::MeleeShape::Lengthwise { radius, length } => length + radius,
                other => other.extent(),
            };
            let bone = &second[0].bone;
            let holds = rig.skeleton.bone(bone).is_some();
            eprintln!("{ability}: {} holds {bone}: {holds}", look.skeleton);
            assert!(holds, "OBSERVED on 103-457");
            for pass in [&first[0], &second[0]] {
                // The window's moments as a sweep takes them: its ends and the samples between.
                let windows = pass.hit_windows();
                let ends = windows.iter().flat_map(|&(b, e)| [pass.at(b), pass.at(e)]);
                let inside = (pass.samples.iter().copied())
                    .filter(|s| windows.iter().any(|&(b, e)| (b..=e).contains(&s.time)));
                let (mut anchor, mut tip) = (0.0f32, 0.0f32);
                for s in ends.flatten().chain(inside) {
                    // The shape's axis, its local z, flat on the ground.
                    let [x, y, z, w] = s.orientation;
                    let axis = [2.0 * (x * z + y * w), 1.0 - 2.0 * (x * x + y * y)];
                    let far = [0, 1].map(|k| s.position[2 * k] + length * axis[k]);
                    anchor = anchor.max(s.position[0].hypot(s.position[2]));
                    tip = tip.max(far[0].hypot(far[1]));
                }
                eprintln!(
                    "    {} windows {windows:?}: anchors reach {anchor:.2}, the far end {tip:.2}",
                    pass.bone
                );
            }
        }
        assert!(more.skipped.is_empty(), "{:?}", more.skipped);
    }

    #[test]
    fn the_installs_swings_when_one_is_named() {
        let Some(root) = std::env::var_os("TROVE_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let swings = Swings::load(&install).unwrap();
        // The knight swings left, then right, and again (FACT, `biped_medium.gsf`); the candy
        // barbarian's whirlwind names a bone its skeleton lacks and stands at its feet.
        let knight = swings.cycle("abilities/knight/basic_melee").unwrap();
        assert_eq!(
            (knight.start, knight.next.as_slice()),
            (0, [1, 0].as_slice())
        );
        assert_eq!(knight.exit_on_end, [true, true]);
        let ninja = swings
            .cycle("abilities/neonninja/basic_attack_normal")
            .unwrap();
        assert_eq!(ninja.next, [1, 2, 3, 0]);
        assert!(swings.cycle("abilities/spirittank/basic_melee").is_none());
        assert_eq!(swings.centered, ["abilities/candybarbarian/swirlwind"]);
        // A shape on the attacker itself is timed by its swing too: the knight's smash hits once,
        // 0.8 s into its slam (FACT, `biped_medium@...melee_slam`).
        let smash = swings.get("abilities/knight/smash");
        assert_eq!(smash.len(), 1);
        assert!(smash[0].bone.is_empty());
        assert_eq!(smash[0].hits().count(), 1);
        assert!(smash[0].hits().all(|at| (at - 0.8).abs() < 1e-3));
        // The class gem's horse shot, which a swap puts on the knight's bar, hits once 0.17 s into
        // `charge_instant` at speed 1, read when its class is listed (FACT, its animation's `hit`
        // event; the knight's step KN9, D17).
        assert!(swings.get("abilities/knight/horse_shot").is_empty());
        let more = Swings::default().with_more(&install, "knight", ["abilities/knight/horse_shot"]);
        let horse = more.get("abilities/knight/horse_shot");
        assert_eq!(
            (horse.len(), horse[0].state.as_str()),
            (1, "charge_instant")
        );
        let hits: Vec<f32> = horse[0].hits().collect();
        assert!(
            matches!(hits[..], [at] if (at - 1.0 / 6.0).abs() < 1e-3),
            "{hits:?}"
        );
        assert!(!horse[0].at_attack_speed && more.skipped.is_empty());
        // The swings play at the attack speed, the slam at speed 1 (FACT, its graph has no
        // `Time shift`).
        assert!(!smash[0].at_attack_speed);
        assert!(
            swings
                .get("abilities/knight/basic_melee")
                .iter()
                .all(|path| path.at_attack_speed)
        );
        let scaled: Vec<(&str, &str, bool)> = swings
            .abilities()
            .flat_map(|(ability, paths)| {
                paths
                    .iter()
                    .map(move |path| (ability, path.variant.as_str(), path.at_attack_speed))
            })
            .collect();
        eprintln!("at the attack speed: {scaled:?}");
        // Where a melee's slow comes off after its end: each variant's next-swing point at speed
        // 1, its `interruptible`, else its end (troved's `VariantSwing::of`; the gaps step G2).
        let points = |ability: &str| -> Vec<String> {
            let point = |p: &SwingPath| p.interruptible().unwrap_or(p.duration);
            let paths = swings.get(ability).iter();
            paths.map(|p| format!("{:.3}", point(p))).collect()
        };
        for (ability, _) in swings.abilities() {
            eprintln!("{ability} next-swing points {:?}", points(ability));
        }
        assert_eq!(points("abilities/spirittank/basic_melee"), ["0.800"]);
        let punches = points("abilities/crimefighter/basic_attack_melee");
        assert_eq!(punches, ["0.467", "0.500", "0.900"]);
        assert_eq!(points("abilities/knight/smash"), ["0.933"]);
        assert_eq!(
            points("abilities/candybarbarian/basic_melee"),
            ["0.633", "0.633"]
        );
        assert_eq!(points("abilities/candybarbarian/swirlwind"), ["0.633"]);
        assert!(!swings.get("abilities/bard/basic_attack_01").is_empty());
        assert!(swings.skipped.is_empty(), "{:?}", swings.skipped);
        for (ability, paths) in swings.abilities() {
            for p in paths {
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for s in &p.samples {
                    for k in 0..3 {
                        lo[k] = lo[k].min(s.position[k]);
                        hi[k] = hi[k].max(s.position[k]);
                    }
                }
                let windows = p.hit_windows();
                let in_window =
                    |s: &&SwingSample| windows.iter().any(|&(b, e)| s.time >= b && s.time <= e);
                let reach = p
                    .samples
                    .iter()
                    .filter(in_window)
                    .map(|s| s.position[0].hypot(s.position[2]))
                    .fold(0.0f32, f32::max);
                // The bone's +z (a capsule's axis) and how far the shape's far end reaches over
                // the window: its distance along the ground, its angle off the facing (+ to the
                // attacker's left) and its height.
                let prefab = install.read(&format!("prefabs/{ability}.binfab")).unwrap();
                let prefab = super::super::Prefab::read(ability, &prefab).unwrap();
                let shape = prefab.melee.unwrap().shape;
                let length = match shape {
                    super::super::MeleeShape::Lengthwise { radius, length } => length + radius,
                    other => other.extent(),
                };
                let tips: Vec<[f32; 3]> = p
                    .samples
                    .iter()
                    .filter(in_window)
                    .map(|s| {
                        let [x, y, z, w] = s.orientation;
                        let axis = [
                            2.0 * (x * z + y * w),
                            2.0 * (y * z - x * w),
                            1.0 - 2.0 * (x * x + y * y),
                        ];
                        std::array::from_fn(|k| s.position[k] + length * axis[k])
                    })
                    .collect();
                let tip_reach = tips.iter().map(|t| t[0].hypot(t[2])).fold(0.0f32, f32::max);
                let tip_angles: Vec<i32> = tips
                    .iter()
                    .map(|t| t[0].atan2(t[2]).to_degrees().round() as i32)
                    .collect();
                let tip_y: Vec<i32> = tips.iter().map(|t| (t[1] * 100.0).round() as i32).collect();
                println!(
                    "{ability} {} {} bone {} {:.3}s windows {windows:?} hits {:?} samples {} \
                     x {:.2}..{:.2} y {:.2}..{:.2} z {:.2}..{:.2} reach-in-window {reach:.2}",
                    p.variant,
                    p.animation,
                    p.bone,
                    p.duration,
                    p.hits().collect::<Vec<_>>(),
                    p.samples.len(),
                    lo[0],
                    hi[0],
                    lo[1],
                    hi[1],
                    lo[2],
                    hi[2],
                );
                println!(
                    "    {shape:?}: far end in the window reaches {tip_reach:.2}, angles {tip_angles:?} deg, heights {tip_y:?} cm; events {:?}",
                    p.events
                );
                assert!(!p.samples.is_empty());
                assert!(
                    p.samples
                        .iter()
                        .all(|s| s.position.iter().all(|v| v.is_finite()))
                );
            }
        }
        for (ability, why) in &swings.skipped {
            println!("skipped {ability}: {why}");
        }
        // OBSERVED, 103-457: the knight's basic melee plays two swings of the right-hand prop.
        let knight = swings.get("abilities/knight/basic_melee");
        assert_eq!(knight.len(), 2);
        assert!(
            knight
                .iter()
                .all(|p| p.bone == "AP_r_prop" && p.hit_windows().len() == 1)
        );
    }
}
