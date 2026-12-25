//! The skeletons, animation sets and animations under an install's `models/`, each unpacked once
//! while the install is open: the tables ask for the same few hundred files thousands of times,
//! because creatures share rigs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::gsf::AnimationSet;
use super::{Animation, GrannyError, GrannyFile, Skeleton};
use crate::Install;

/// What a file holds, or why it could not be read.
type Read<T> = Result<Arc<T>, String>;

/// The files of one kind read so far, by name.
#[derive(Debug)]
struct Shelf<T>(Mutex<HashMap<String, Arc<OnceLock<Read<T>>>>>);

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Shelf<T> {
    /// The file `name`, read by `read` on the first ask. Threads that ask for it meanwhile wait
    /// for that read; the shelf itself is not held.
    fn get(&self, name: &str, read: impl FnOnce() -> Result<T, String>) -> Read<T> {
        let slot = {
            let mut slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match slots.get(name) {
                Some(slot) => Arc::clone(slot),
                None => Arc::clone(slots.entry(name.to_owned()).or_default()),
            }
        };
        slot.get_or_init(|| read().map(Arc::new)).clone()
    }
}

/// What [`Install::skeleton`], [`Install::animation_set`] and [`Install::animation`] read so far.
#[derive(Debug, Default)]
pub(crate) struct Library {
    skeletons: Shelf<Skeleton>,
    sets: Shelf<AnimationSet>,
    animations: Shelf<Animation>,
}

impl Install {
    fn granny(&self, path: &str) -> Result<GrannyFile, String> {
        let data = self.read(path).map_err(|e| e.to_string())?;
        GrannyFile::parse(&data).map_err(|e| e.to_string())
    }

    /// The skeleton of the file `name` under `models/`.
    pub fn skeleton(&self, name: &str) -> Result<Arc<Skeleton>, String> {
        self.models().skeletons.get(name, || {
            let file = self.granny(&format!("models/{name}"))?;
            Skeleton::read(&file).map_err(|e| e.to_string())
        })
    }

    /// The animation set of the file `name` under `models/`.
    pub fn animation_set(&self, name: &str) -> Result<Arc<AnimationSet>, String> {
        self.models().sets.get(name, || {
            let file = self.granny(&format!("models/{name}"))?;
            AnimationSet::read(file).map_err(|e| e.to_string())
        })
    }

    /// The animation of the file at the install path `path`, as a set's sources name it.
    pub fn animation(&self, path: &str) -> Result<Arc<Animation>, String> {
        self.models().animations.get(path, || {
            Animation::read(&self.granny(path)?).map_err(|e: GrannyError| e.to_string())
        })
    }
}
