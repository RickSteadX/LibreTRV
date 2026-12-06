//! When a creature's shooter fires: the [`SHOT_EVENT`] text events of the animation its shooter's
//! state (0xBA s1 f5) plays in the creature's animation set (0x52 f0), and where the shooter's bone
//! (f24) is at each, in the creature's model frame (as in `super::swing`: y up, +z the facing, +x
//! its left, one model unit one block before its scale). The authority runs a creature's shooter
//! on its own animation, one shot per shot event (FACT `FUN_14078df20`, `FUN_140819d60`,
//! docs/research/abilities-icemage.md section 4.1). OBSERVED: the firefly's one event at 0.5 s
//! against its bullets 0.525 s after its use, and the chloromancer gatling's eleven from 0.567 s to
//! 2.067 s against its volleys from 0.57 s to 2.07 s.

use std::collections::BTreeMap;

use crate::Install;
use crate::granny::{self, Animation, GrannyFile};

use super::swing::class_rig;
use super::{Prefabs, prefab_key};

/// The text of a shot event (OBSERVED, the `char:root_JNT|Shoot` track of the firefly's and the
/// gatling's shooting animations).
pub const SHOT_EVENT: &str = "shoot";

/// The texts of the shot events of an 0xBA's other barrels, its f22 and f23 bones (FACT
/// `FUN_14078df20`), which the table does not read.
pub const SIDE_SHOT_EVENTS: [&str; 2] = ["shoot_left", "shoot_right"];

/// One shot event of a creature's shooting animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotEvent {
    /// Seconds from the use.
    pub time: f32,
    /// The shooter's bone then, in the model's frame; the model's origin when its skeleton lacks
    /// the bone.
    pub origin: [f32; 3],
}

/// One creature's shooting animation for one of its abilities.
#[derive(Debug, Clone, PartialEq)]
pub struct ShotTimes {
    /// The animation's length in seconds: the use lasts that long.
    pub duration: f32,
    /// Its first [`super::INTERRUPTIBLE`] event, where a mob's use ends (FACT `FUN_14078dfb0`).
    pub interruptible: Option<f32>,
    /// Its shot events, in time order.
    pub shots: Vec<ShotEvent>,
    /// Whether it holds one of [`SIDE_SHOT_EVENTS`] too.
    pub sides: bool,
}

impl ShotTimes {
    /// Whether the table holds every shot it fires: one or more, and none of another barrel.
    #[must_use]
    pub fn whole(&self) -> bool {
        !self.shots.is_empty() && !self.sides
    }
}

/// The [`ShotTimes`] of each creature prefab's brain abilities that shoot, by (creature, ability)
/// ([`prefab_key`] of each).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreatureShots {
    by: BTreeMap<(String, String), ShotTimes>,
}

impl CreatureShots {
    /// The shooting animation of `creature`'s ability `ability`, if read.
    #[must_use]
    pub fn get(&self, creature: &str, ability: &str) -> Option<&ShotTimes> {
        self.by.get(&(prefab_key(creature), prefab_key(ability)))
    }

    /// Reads, for each prefab of `prefabs` with a skeleton and an animation set ([`super::Prefab::rig`])
    /// and each ability of its brain's sequences that is a shooter in `prefabs`, the first
    /// animation of the shooter's state. A creature whose rig cannot be read, or an ability whose
    /// state the set lacks or whose animation cannot be read, is left out.
    #[must_use]
    pub fn load(install: &Install, prefabs: &Prefabs) -> Self {
        let mut by = BTreeMap::new();
        for creature in prefabs.iter() {
            let Some(super::PrefabRig { skeleton, set, .. }) = creature.rig.as_deref() else {
                continue;
            };
            let shooters: Vec<_> = creature
                .sequences
                .iter()
                .flat_map(|sequence| &sequence.abilities)
                .filter_map(|ability| Some((ability, prefabs.get(ability)?.shooter.as_deref()?)))
                .collect();
            if shooters.is_empty() {
                continue;
            }
            let Ok(rig) = class_rig(install, skeleton, set) else {
                continue;
            };
            for (ability, shooter) in shooters {
                let files = granny::gsf::state_files(&rig.sources, &shooter.state);
                let Some((_, file)) = files.first() else {
                    continue;
                };
                let Ok(data) = install.read(file) else {
                    continue;
                };
                let Some(animation) = GrannyFile::parse(&data)
                    .ok()
                    .and_then(|file| Animation::read(&file).ok())
                else {
                    continue;
                };
                let bone = rig.skeleton.bone(&shooter.bone);
                let shots = animation
                    .events
                    .iter()
                    .filter(|event| event.text == SHOT_EVENT)
                    .map(|event| ShotEvent {
                        time: event.time,
                        origin: bone.map_or([0.0; 3], |bone| {
                            rig.skeleton.pose(Some(&animation), event.time)[bone].translation()
                        }),
                    })
                    .collect();
                let ends = animation
                    .events
                    .iter()
                    .find(|e| e.text == super::INTERRUPTIBLE);
                let sides = (animation.events.iter())
                    .any(|event| SIDE_SHOT_EVENTS.contains(&event.text.as_str()));
                let times = ShotTimes {
                    duration: animation.duration,
                    interruptible: ends.map(|event| event.time),
                    shots,
                    sides,
                };
                by.insert((creature.path.clone(), prefab_key(ability)), times);
            }
        }
        Self { by }
    }
}

impl FromIterator<((String, String), ShotTimes)> for CreatureShots {
    /// The table of these, by (creature, ability), each [`prefab_key`]ed.
    fn from_iter<I: IntoIterator<Item = ((String, String), ShotTimes)>>(times: I) -> Self {
        Self {
            by: times
                .into_iter()
                .map(|((creature, ability), times)| {
                    ((prefab_key(&creature), prefab_key(&ability)), times)
                })
                .collect(),
        }
    }
}
