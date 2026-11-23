//! The Enchanted Forge's auras (gear upgrade design section 6.1). Change Aura moves a piece to the
//! aura after its own in the rotation of its slot type, the weapons' or the hats' of
//! data/forge.yaml, among those its player owns, and to none after the last. A piece wears an aura as its 0x100 field 10, the
//! aura's collectable, and field 9, its particles, set together (OBSERVED, 133 pieces); a weapon
//! the particle file of its kind, else of the fallback kind. The order is ours (the data file says
//! why); an entry stays only while the install holds its collectable and
//! its particle file (FACT, checked at load), so a misnamed row never reaches a client.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use tracing::warn;
use trove_content::Install;
use trove_content::tables::{ItemDef, slot_type};

use crate::inventory::GearData;

/// data/forge.yaml's `auras` (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuraLists {
    /// By item type (0x62 field 10), the kind a weapon's particle files name.
    pub weapon_kinds: BTreeMap<i64, String>,
    /// The kind whose file a weapon wears where its own kind has none.
    pub fallback_kind: String,
    /// What a piece wears as no aura, its file worn as `particles/<file>.pkfx`.
    pub none: AuraEntry,
    /// The weapons' rotation, each worn as `particles/weapon_aura_<kind>_<file>.pkfx`.
    pub weapon: Vec<AuraEntry>,
    /// The hats' rotation, each worn as `particles/<file>.pkfx`.
    pub hat: Vec<AuraEntry>,
}

/// An aura of a list: its name, its collectable's `collections/aura/aura_<name>`, and the particle
/// file it names.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum AuraEntry {
    /// A name that names its file too.
    Name(String),
    /// A name and its file.
    Named {
        /// The name.
        name: String,
        /// The file.
        file: String,
    },
}

impl AuraEntry {
    fn name(&self) -> &str {
        match self {
            Self::Name(name) | Self::Named { name, .. } => name,
        }
    }

    fn file(&self) -> &str {
        match self {
            Self::Name(file) | Self::Named { file, .. } => file,
        }
    }

    fn collectable(&self) -> String {
        format!("collections/aura/aura_{}", self.name())
    }
}

/// An aura as a piece wears it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aura {
    /// 0x100 field 10: its collectable.
    pub collectable: String,
    /// 0x100 field 9: its particles.
    pub particles: String,
}

/// A weapon's aura: its collectable, its particles by item type where the install holds its kind's
/// file, and its fallback kind's.
#[derive(Debug, Clone)]
struct WeaponAura {
    collectable: String,
    kinds: BTreeMap<i64, String>,
    fallback: String,
}

impl WeaponAura {
    /// The aura as a weapon of `item_type` wears it.
    fn on(&self, item_type: i64) -> Aura {
        let particles = self.kinds.get(&item_type).unwrap_or(&self.fallback);
        Aura {
            collectable: self.collectable.clone(),
            particles: particles.clone(),
        }
    }
}

/// The rotations as the install holds them (module docs); empty unless read or given.
#[derive(Debug, Clone, Default)]
pub struct AuraBook {
    none: Aura,
    weapon: Vec<WeaponAura>,
    hat: Vec<Aura>,
}

impl AuraBook {
    /// The book of `lists`, where `holds` tells whether the install holds what a piece would name,
    /// a `collections/...` collectable or a `particles/...` file: each entry kept when it holds its
    /// collectable and its particles (a weapon's of the fallback kind), and a name listed again
    /// dropped, as it would end the rotation's walk to none; a warning names each left out.
    #[must_use]
    pub fn from_lists(lists: &AuraLists, holds: impl Fn(&str) -> bool) -> Self {
        let particles = |file: &str| format!("particles/{file}.pkfx");
        let weapon_file = |kind: &str, entry: &AuraEntry| {
            particles(&format!("weapon_aura_{kind}_{}", entry.file()))
        };
        let kept = |entry: &AuraEntry, particles: &str| {
            let collectable = entry.collectable();
            let kept = holds(&collectable) && holds(particles);
            if !kept {
                warn!(
                    aura = entry.name(),
                    collectable, particles, "an aura the install lacks a file of, left out"
                );
            }
            kept
        };
        let once = |list: &[AuraEntry]| -> Vec<AuraEntry> {
            let mut seen = BTreeSet::new();
            let first = |entry: &&AuraEntry| {
                let first = seen.insert(entry.name().to_owned());
                if !first {
                    warn!(aura = entry.name(), "an aura listed again, left out");
                }
                first
            };
            list.iter().filter(first).cloned().collect()
        };
        let weapon = once(&lists.weapon)
            .iter()
            .filter_map(|entry| {
                let fallback = weapon_file(&lists.fallback_kind, entry);
                let kinds = lists.weapon_kinds.iter();
                kept(entry, &fallback).then(|| WeaponAura {
                    collectable: entry.collectable(),
                    kinds: kinds
                        .map(|(item_type, kind)| (*item_type, weapon_file(kind, entry)))
                        .filter(|(_, file)| holds(file))
                        .collect(),
                    fallback,
                })
            })
            .collect();
        let aura = |entry: &AuraEntry| Aura {
            collectable: entry.collectable(),
            particles: particles(entry.file()),
        };
        let hat = once(&lists.hat)
            .iter()
            .filter_map(|entry| {
                let aura = aura(entry);
                kept(entry, &aura.particles).then_some(aura)
            })
            .collect();
        Self {
            none: aura(&lists.none),
            weapon,
            hat,
        }
    }

    /// The book of data/forge.yaml in `install` ([`AuraBook::from_lists`]): a collectable held
    /// when its prefab is, a particle file when the install holds a file of its name anywhere (the
    /// pieces name `particles/<file>`, which the install keeps under `particles/VFX/Particles`).
    #[must_use]
    pub fn load(install: &Install) -> Self {
        let holds = |path: &str| match path.strip_prefix("particles/") {
            Some(file) => install.entries_named(file).next().is_some(),
            None => install.entry(&format!("prefabs/{path}.binfab")).is_some(),
        };
        Self::from_lists(&super::ForgeData::builtin().auras, holds)
    }

    /// How many auras each rotation holds: the weapons' and the hats'.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        (self.weapon.len(), self.hat.len())
    }

    /// The aura after the one `piece` of `def` wears (its 0x100 field 10; none when it has none of
    /// its rotation) among those of the rotation of its slot type its player owns (`owns`, by the
    /// aura's collectable), and none after the last (module docs); `None` for a piece neither a
    /// weapon nor a hat, one whose rotation is empty, and one that wears none with no aura owned
    /// after it.
    #[must_use]
    pub fn next(
        &self,
        def: &ItemDef,
        piece: &GearData,
        owns: &dyn Fn(&str) -> bool,
    ) -> Option<Aura> {
        let worn = |collectable: &String| piece.aura.as_ref() == Some(collectable);
        let after = |at: Option<usize>| at.map_or(0, |at| at + 1);
        let next = match def.equip.as_ref()?.slot_type {
            slot_type::WEAPON if !self.weapon.is_empty() => {
                let at = self.weapon.iter().position(|aura| worn(&aura.collectable));
                let mut next = self.weapon.iter().skip(after(at));
                let next = next.find(|aura| owns(&aura.collectable));
                next.map(|aura| aura.on(def.item_type))
            }
            slot_type::HAT if !self.hat.is_empty() => {
                let at = self.hat.iter().position(|aura| worn(&aura.collectable));
                let mut next = self.hat.iter().skip(after(at));
                next.find(|aura| owns(&aura.collectable)).cloned()
            }
            _ => return None,
        };
        let bare = piece
            .aura
            .as_ref()
            .is_none_or(|aura| *aura == self.none.collectable);
        match next {
            Some(next) => Some(next),
            None if bare => None,
            None => Some(self.none.clone()),
        }
    }
}
