//! The whole `protocol/` tree: profiles and schema sets, with build lookups.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::LoadError;
use crate::load;
use crate::model::{Profile, SchemaSet};

/// Every profile and schema set under a `protocol/` directory, validated together.
#[derive(Debug, Clone)]
pub struct Catalog {
    root: PathBuf,
    profiles: BTreeMap<String, Profile>,
    sets: BTreeMap<String, SchemaSet>,
}

impl Catalog {
    /// Loads `<dir>/schemas/*/` and `<dir>/profiles/*.yaml` and validates them, reporting every problem found
    /// (duplicate ids or names, dangling references, field-number collisions, unknown inner types, profiles
    /// naming unknown schema sets, ...) with the file and key path it is in. `<dir>/seeds` is ignored.
    pub fn load(dir: impl AsRef<Path>) -> Result<Self, LoadError> {
        let root = dir.as_ref().to_path_buf();
        let (profiles, sets) = load::load_catalog(&root)?;
        Ok(Self {
            root,
            profiles,
            sets,
        })
    }

    /// The directory the catalog was loaded from.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Profiles, sorted by build id.
    pub fn profiles(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.values()
    }

    /// Schema sets, sorted by name.
    pub fn schema_sets(&self) -> impl Iterator<Item = &SchemaSet> {
        self.sets.values()
    }

    /// The profile of build `build` (e.g. `STABLE-103-455-A-339046`).
    pub fn profile(&self, build: &str) -> Option<&Profile> {
        self.profiles.get(build)
    }

    /// The profile whose `executables` list a file with this SHA-256 digest (hex, any case).
    pub fn profile_by_exe_sha256(&self, digest: &str) -> Option<&Profile> {
        let digest = digest.trim().to_ascii_lowercase();
        self.profiles
            .values()
            .find(|p| p.executables.values().any(|d| *d == digest))
    }

    /// The profile whose `manifest_version` equals `version` (the first line of `manifest.txt` without its
    /// `version ` prefix).
    pub fn profile_by_manifest_version(&self, version: &str) -> Option<&Profile> {
        let version = version.trim();
        self.profiles
            .values()
            .find(|p| p.manifest_version == version)
    }

    /// Every profile whose version-check string equals `value`, compared without case (the server logs the
    /// string a client sends and must not reject it over case). Several builds may share one string.
    pub fn profiles_by_version_check(&self, value: &str) -> Vec<&Profile> {
        let value = value.trim();
        self.profiles
            .values()
            .filter(|p| p.version_check.value.eq_ignore_ascii_case(value))
            .collect()
    }

    /// The single profile whose version-check string equals `value` (without case); `None` when there is no
    /// match or more than one (use [`Catalog::profiles_by_version_check`] to see them).
    pub fn profile_by_version_check(&self, value: &str) -> Option<&Profile> {
        match self.profiles_by_version_check(value).as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    }

    /// The schema set named `name`.
    pub fn schema_set(&self, name: &str) -> Option<&SchemaSet> {
        self.sets.get(name)
    }

    /// The schema set a profile speaks. Always `Some` for a profile of this catalog.
    pub fn schema_for(&self, profile: &Profile) -> Option<&SchemaSet> {
        self.sets.get(&profile.schema_set)
    }

    /// The profile of `build` and its schema set.
    pub fn resolve(&self, build: &str) -> Option<(&Profile, &SchemaSet)> {
        let profile = self.profile(build)?;
        Some((profile, self.schema_for(profile)?))
    }
}

impl SchemaSet {
    /// Loads and validates one schema set directory on its own (for tools that compare sets).
    pub fn load(dir: impl AsRef<Path>) -> Result<Self, LoadError> {
        load::load_set(dir.as_ref())
    }
}

impl Profile {
    /// Loads and validates one profile file on its own; whether its schema set exists is only checked by
    /// [`Catalog::load`].
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        load::load_profile(path.as_ref())
    }
}
