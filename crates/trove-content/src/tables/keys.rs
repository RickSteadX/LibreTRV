//! When the animation a creature is asked to play reaches its text keys. A played animation's
//! state (0x2BA s1 f2, [`super::PlayAnimation`]) in the creature's animation set (0x52 f0) plays
//! its animation to its end, goes on by its `tr_onloop` ([`gsf::on_loop`]) and loops the last one
//! it reaches, a chain back to a state it played stopping there (ours). The creature's 0x122 keys
//! ([`super::TextKey`]) among their text events fire on the authority alone (FACT: the client's
//! 0x122 registration is `ret 0`, target/agents/notes/chloro/map-exe.md section 6). OBSERVED: the
//! chloromancer bulb's `spin_begin`, 0.333 s with no key, then its `spin_cycle`, 0.333 s with
//! `hit_begin` at its start, against the golden's aura 0.365 s after the bulb was full and its
//! refreshes 0.32 to 0.37 s apart.
//!
//! A player's client plays its own animations and troved plays none, so a player's keys come from
//! what drives them (ours). A shooter's are [`ShotKeys`]: the shot events of its state's cycle in
//! turn, one per `SetProjectileOrigin` (OBSERVED: the Boomeranger's triple's third RPC, against
//! `shoot_left` closing `ranged_shoot_3`). A swing's are the swing's own events
//! ([`super::SwingPath::events`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::Install;
use crate::granny::gsf::{self, Source};
use crate::granny::{Animation, GrannyFile};

use super::{
    AbilityUses, EffectDetail, Fan, GRAPH_MODE, Prefabs, SHOT_EVENT, TextKey, UseKind, class_look,
    prefab_key,
};

/// How many animations one state's chain holds at most (ours; the install's longest holds two).
const MAX_CLIPS: usize = 8;

/// One animation of a state's chain.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Its length in seconds.
    pub duration: f32,
    /// Its events that are keys of the creature's, in time order: seconds from its start, the key.
    pub keys: Vec<(f32, String)>,
}

/// What a state plays (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyTimes {
    /// Its animations, each played to its end in turn, the last looping.
    pub clips: Vec<Clip>,
}

impl KeyTimes {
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
        #[allow(clippy::cast_precision_loss)]
        let loops = (n / cycle.keys.len()) as f32;
        let (time, key) = &cycle.keys[n % cycle.keys.len()];
        Some((start + loops * cycle.duration + time, key))
    }
}

/// What each creature prefab's states play that a 0x2BA asks for, by (creature ([`prefab_key`]),
/// state).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreatureKeys {
    by: BTreeMap<(String, String), KeyTimes>,
}

impl CreatureKeys {
    /// What `creature`'s state `state` plays, if read.
    #[must_use]
    pub fn get(&self, creature: &str, state: &str) -> Option<&KeyTimes> {
        self.by.get(&(prefab_key(creature), state.to_owned()))
    }

    /// Reads, for each prefab of `prefabs` with text keys and an animation set
    /// ([`super::Prefab::rig`]) and each state a 0x2BA of `prefabs` asks its graph for
    /// ([`GRAPH_MODE`]), what the state plays when an animation of it holds one of the keys. A set
    /// or an animation that cannot be read leaves its creature's state out.
    #[must_use]
    pub fn load(install: &Install, prefabs: &Prefabs) -> Self {
        let states: BTreeSet<&str> = prefabs
            .iter()
            .filter_map(|prefab| match &prefab.effect.as_ref()?.detail {
                EffectDetail::Animation(play) if play.mode == GRAPH_MODE => {
                    Some(play.state.as_str())
                }
                _ => None,
            })
            .collect();
        let mut by = BTreeMap::new();
        for creature in prefabs.iter().filter(|prefab| !prefab.text_keys.is_empty()) {
            let set = creature
                .rig
                .as_ref()
                .map(|(_, set)| format!("models/{set}"));
            let data = set.and_then(|set| install.read(&set).ok());
            let Some(file) = data.and_then(|data| GrannyFile::parse(&data).ok()) else {
                continue;
            };
            let Ok(sources) = gsf::sources(&file) else {
                continue;
            };
            for &state in &states {
                if let Some(times) = played(install, &file, &sources, state, &creature.text_keys) {
                    by.insert((creature.path.clone(), state.to_owned()), times);
                }
            }
        }
        Self { by }
    }
}

impl FromIterator<((String, String), KeyTimes)> for CreatureKeys {
    fn from_iter<I: IntoIterator<Item = ((String, String), KeyTimes)>>(times: I) -> Self {
        Self {
            by: times
                .into_iter()
                .map(|((creature, state), times)| ((prefab_key(&creature), state), times))
                .collect(),
        }
    }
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
                let (UseKind::Shooter(shooter) | UseKind::Fan(Fan { shooter, .. })) =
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

/// What `state` of the set `file` plays (module docs), its events among `keys` kept; `None` when
/// the set lacks it, an animation of it cannot be read, or none holds a key.
fn played(
    install: &Install,
    file: &GrannyFile,
    sources: &[Source],
    state: &str,
    keys: &[TextKey],
) -> Option<KeyTimes> {
    let mut clips = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut next = Some(state.to_owned());
    while let Some(name) = next.take().filter(|name| !names.contains(name)) {
        if names.len() == MAX_CLIPS {
            return None;
        }
        let (_, path) = gsf::state_files(sources, &name).into_iter().next()?;
        let data = install.read(&path).ok()?;
        let animation = Animation::read(&GrannyFile::parse(&data).ok()?).ok()?;
        let duration = Some(animation.duration).filter(|d| d.is_finite() && *d >= 0.0)?;
        let keyed = animation.events.iter().filter(|event| {
            keys.iter()
                .any(|key| key.key.eq_ignore_ascii_case(&event.text))
        });
        clips.push(Clip {
            duration,
            keys: keyed
                .map(|event| (event.time, event.text.clone()))
                .collect(),
        });
        next = gsf::on_loop(file, &name).ok().flatten();
        names.push(name);
    }
    let keyed = clips.iter().any(|clip| !clip.keys.is_empty());
    keyed.then_some(KeyTimes { clips })
}
