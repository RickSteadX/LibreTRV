//! When the animation a creature is asked to play reaches its text keys. A played animation's
//! state (0x2BA s1 f2, [`super::PlayAnimation`]) in the creature's animation set (0x52 f0) plays
//! its animation to its end, goes on by its `tr_onloop` ([`gsf::on_loop`]) and loops the last one
//! it reaches, a chain back to a state it played stopping there (ours). The creature's 0x122 keys
//! ([`super::TextKey`]) among their text events fire on the authority alone (FACT: the client's
//! 0x122 registration is `ret 0`, target/agents/notes/chloro/map-exe.md section 6). OBSERVED: the
//! chloromancer bulb's `spin_begin`, 0.333 s with no key, then its `spin_cycle`, 0.333 s with
//! `hit_begin` at its start, against the golden's aura 0.365 s after the bulb was full and its
//! refreshes 0.32 to 0.37 s apart.

use std::collections::{BTreeMap, BTreeSet};

use crate::Install;
use crate::granny::gsf::{self, Source};
use crate::granny::{Animation, GrannyFile};

use super::{EffectDetail, GRAPH_MODE, Prefabs, TextKey, prefab_key};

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
