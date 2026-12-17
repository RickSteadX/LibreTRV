//! The binary's startup path and `trvd check-config`.
//!
//! 1. Fingerprint the install (`manifest.txt` version and the sha256 of `Trove_x64.exe`,
//!    libretrv-content).
//! 2. Load the protocol profiles and schema sets (libretrv-schema) and select the profile of the
//!    manifest version; trvd refuses to start when that profile lists another exe digest. A
//!    build without a profile (a client patch) gets the newest profile, with the version check
//!    derived from its manifest version, and a warning that says how to add a profile
//!    (protocol/README.md, "Migrating after a client patch").
//! 3. Read the framing key and IV from the install at the profile's offsets, both digests
//!    checked (libretrv_codec::load_framing_keys). If the bytes moved, find them in the install by
//!    their digests (libretrv_codec::find_framing_keys). Only if that fails too, try the `*.yaml`
//!    key files in `protocol.secrets_dir` and keep the first whose digests match the profile.
//! 4. Read the block palette and the class table the worlds need, from the install unless
//!    `world.content` names the placeholder ([`crate::world::tables`]).
//! 5. Read the hub entry `world.entry_content` names ([`CapturedEntryContent`]) into trvd's model
//!    of it with the players trvd builds ([`load_hub_entry`], [`HubEntry`]); the placeholder
//!    content builds no player, so the binary does not start ([`Prepared::world_entry`]).
//! 6. Read the prefabs of the mobs `!spawn` brings into being ([`load_mobs`], [`MobCatalog`]) and
//!    the install's environment blueprints ([`load_decorations`]).
//! 7. Read the store file `world.store` names, over data/store.yaml's rows ([`load_store`]).
//! 8. Read the captured map columns `world.map_columns` names, if any ([`CapturedColumns`]):
//!    streaming sends them past the entry's columns instead of the flat one, where they have one.
//! 9. Read the geode hub's entry and columns `world.geode_hub` names, if any, its entry with the
//!    hub entry's players ([`load_geode_hub`]); without it, name the quests whose givers or
//!    targets stand only there (`crate::reach`).
//! 10. Read the delve data and the dungeon archive's delve rooms (`world.dungeon_archive`), with
//!     the shapes a capture cut (`world.delve_rooms`) adds, else carve trvd's own
//!     ([`load_delves`]).
//!
//! Nothing here prints or logs key bytes, ticket data or account identifiers; the entry content,
//! which comes from a private capture, is described by counts only.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use libretrv_codec::FoundOffsets;
use libretrv_content::dungeon::{
    Kit, KitError, KitLimits, load_archive, load_kits, load_lairs, load_lone, load_piece_cells,
    load_poi, load_rooted,
};
use libretrv_content::tables::{FloorSets, RecipeBook};
use libretrv_content::{BuildFingerprint, Install};
use libretrv_frame::FramingKeys;
use libretrv_schema::{Catalog, Confidence, Profile, SchemaSet, derive_version_check};
use libretrv_world::WorldContent;
use libretrv_world::adventure::Decorations;
use libretrv_world::adventure::shrines::ShrinePads;
use libretrv_world::cornerstone_file::{CornerstoneFile, LotBuild};
use libretrv_world::data::{Data, KitData};
use libretrv_world::dungeons::{FilePieces, KitDraw, Kits, own_lairs};
use libretrv_world::new_start::NewStart;
use libretrv_world::tower::{Tower, TowerData};
use tracing::{debug, info, warn};

use crate::config::{Config, ContentSource, HubPlazaKind};
use crate::protocol;
use crate::world::classes::CLASS_NUMBERS;
use crate::world::columns::{
    CapturedColumns, CapturedColumnsError, ColumnsSummary, HubModel, HubPlaza, MapBeyond,
};
use crate::world::content::{
    BaseStats, BaseStatsError, CapturedEntryContent, CapturedError, HubEntry, HubEntryError,
    MobCatalog, PlayerBuilder, StoreData,
};
use crate::world::tables;

/// The executable whose digest selects the profile.
const EXE: &str = "Trove_x64.exe";

/// Where the framing key and IV came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    /// Read from the install at the profile's offsets.
    Install,
    /// Found in the install by the profile's digests, at these offsets: the profile's are stale.
    InstallSearch(FoundOffsets),
    /// Read from this key file in `protocol.secrets_dir`.
    SecretsFile(PathBuf),
}

/// Everything the binary loads before the server starts.
pub struct Prepared {
    /// The install's build identity.
    pub fingerprint: BuildFingerprint,
    /// The matching protocol profile.
    pub profile: Profile,
    /// The framing key and IV (digests checked against the profile).
    pub keys: FramingKeys,
    /// Where they came from.
    pub key_source: KeySource,
    /// The block palette and the class table of the worlds.
    pub content: Arc<WorldContent>,
    /// The hub entry `world.entry_content` names, as the file holds it.
    pub entry_content: Arc<CapturedEntryContent>,
    /// The hub entry as trvd serves it, with the players it builds ([`load_hub_entry`]);
    /// `None` on the placeholder content, which builds none, so that the binary does not start
    /// ([`Prepared::world_entry`]).
    pub hub_entry: Option<Arc<HubEntry>>,
    /// The mobs `!spawn` brings into being, born from the install's prefabs ([`load_mobs`]);
    /// `None` on the placeholder content.
    pub mobs: Option<Arc<MobCatalog>>,
    /// The decorations the adventure worlds' ground grows, the install's blueprints
    /// ([`load_decorations`]); `None` on the placeholder content.
    pub decorations: Option<Arc<Decorations>>,
    /// The dungeon kits the adventure worlds place ([`load_dungeons`]): `world.dungeons`'s and
    /// `world.dungeon_archive`'s, or trvd's own lairs, and `world.lairs`'s; `None` on the
    /// placeholder content.
    pub dungeons: Option<Kits>,
    /// The Sky Realm's arrival island, `world.dungeon_archive`'s ([`load_sky_arrival`]); `None`
    /// without it, and the Sky Realm stands on a stand-in.
    pub sky_arrival: Option<Arc<Kit>>,
    /// The hub's plaza blueprint, `world.dungeon_archive`'s ([`load_hub_plaza`]); `None` without
    /// it, and the hub's plaza is the captured one.
    pub hub_plaza: Option<HubPlaza>,
    /// The blueprint stamped where a Sky Realm lair's or a gem world Large's quest ends,
    /// `world.dungeon_archive`'s ([`load_sky_marker`]); `None` without it.
    pub sky_marker: Option<Arc<libretrv_content::blueprint::Blueprint>>,
    /// The spawn pads of the adventure worlds' starting zones, `world.dungeon_archive`'s
    /// ([`load_spawn_shrines`]); `None` without it, and no shrine stands.
    pub spawn_shrines: Option<Arc<ShrinePads>>,
    /// The delves' room templates, `world.delve_rooms`'s archive ([`load_delves`]); `None`
    /// without it, and the delves stand on trvd's own rooms.
    pub delve_rooms: Option<Arc<libretrv_world::delves::ground::templates::Rooms>>,
    /// The caves' kits, `world.dungeon_archive`'s with `world.geode_caves` on
    /// ([`load_cave_kits`]); `None` otherwise, and a cave stands on its ground's own.
    pub cave_kits: Option<Arc<libretrv_world::geode::ground::CaveKits>>,
    /// The Shadow Tower of `world.dungeons`'s kits ([`load_tower`]); `None` without them.
    pub tower: Option<Arc<Tower>>,
    /// The store's rows with the file's over them, when `world.store` names one.
    pub store: Option<Arc<StoreData>>,
    /// The captured map columns past the entry's, when `world.map_columns` names a file.
    pub map_columns: Option<Arc<CapturedColumns>>,
    /// The geode hub, when `world.geode_hub` names its capture ([`load_geode_hub`]); `None` on
    /// the placeholder content, which builds no player.
    pub geode_hub: Option<crate::GeodeHub>,
    /// Who may log in and how, with the keys of libre mode (`auth`).
    pub auth: crate::identity::AuthSettings,
}

impl Prepared {
    /// What players get when they enter a world: the hub entry with the players trvd builds.
    ///
    /// # Errors
    ///
    /// [`StartupError::Placeholder`] on the placeholder content, which builds no player: trvd
    /// does not play on it.
    pub fn world_entry(&self) -> Result<Arc<HubEntry>, StartupError> {
        self.hub_entry.clone().ok_or(StartupError::Placeholder)
    }
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("fingerprint", &self.fingerprint)
            .field("profile", &self.profile.build)
            .field("keys", &self.keys)
            .field("key_source", &self.key_source)
            .field("classes", &self.content.classes.len())
            .field("blocks", &self.content.blocks.len())
            .field("entry_content", &self.entry_content)
            .field("hub_entry", &self.hub_entry)
            .field("mobs", &self.mobs)
            .field("map_columns", &self.map_columns)
            .field("geode_hub", &self.geode_hub)
            .finish()
    }
}

/// Why startup cannot continue. Messages never contain key bytes.
#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    /// The install could not be fingerprinted.
    #[error("install.path {}: {source}", path.display())]
    Install {
        /// The configured install path.
        path: PathBuf,
        /// What failed.
        #[source]
        source: libretrv_content::Error,
    },
    /// The protocol files could not be loaded.
    #[error("protocol files: {0}")]
    Protocol(String),
    /// There is no protocol profile at all.
    #[error("no protocol profile in {}", profiles_dir.display())]
    NoProfile {
        /// Where profiles were looked for.
        profiles_dir: PathBuf,
    },
    /// The profile for the manifest version lists another exe digest.
    #[error(
        "protocol profile {build} expects Trove_x64.exe sha256 {expected}, but the install's is \
         {found}: the exe differs from the build the profile describes (a hotfix without a new \
         manifest version, or a modified file); add or fix the profile (protocol/README.md)"
    )]
    ExeMismatch {
        /// The profile's build.
        build: String,
        /// The digest the profile lists.
        expected: String,
        /// The install's digest.
        found: String,
    },
    /// The profile speaks a schema set this build has no code for.
    #[error(
        "protocol profile {build} speaks schema set {set}, but this trvd is written against {}; \
         it needs regenerated message types (a line in crates/libretrv-codec/build.rs and \
         src/generated/mod.rs) and a review of trvd's protocol module",
        protocol::SCHEMA_SET
    )]
    SchemaSet {
        /// The profile's build.
        build: String,
        /// Its schema set.
        set: String,
    },
    /// The block palette and the class table could not be read.
    #[error(
        "world.content {content}: {error}; for a test install without archives, set world.content \
         to placeholder"
    )]
    Content {
        /// Where they were read from.
        content: ContentSource,
        /// Why it failed.
        error: String,
    },
    /// The hub entry file could not be read.
    #[error(
        "world.entry_content: {0}; write it again with trvcap world-entry --without-own-entity"
    )]
    EntryContent(#[source] CapturedError),
    /// The hub entry file does not make a hub entry with the player builder: a
    /// `trv-world-entry/1` file, which carries its owner's whole profile, or an own line
    /// trvd cannot build into ([`HubEntryError`]).
    #[error("world.entry_content: {0}")]
    HubEntry(#[source] HubEntryError),
    /// The placeholder content has no class or skin files to build players from, so trvd does
    /// not start on it ([`Prepared::world_entry`]); `check-config` reports it.
    #[error(
        "world.content placeholder: the player builder needs the install's class and skin files, \
         which the placeholder does not have, so trvd does not start; set world.content to \
         install"
    )]
    Placeholder,
    /// The player builder could not load its game data from the install.
    #[error("the player builder: {0}")]
    PlayerBuilder(String),
    /// The base stats file could not be used.
    #[error("world.base_stats: {0}; write it again with trvcap base-stats, or remove the key")]
    BaseStats(#[source] BaseStatsError),
    /// The starter cornerstone file could not be used.
    #[error(
        "world.starter_cornerstone: {0}; write it again with trvcap cornerstone, or remove the key"
    )]
    StarterCornerstone(String),
    /// The install's environment blueprints could not be read for the adventure worlds.
    #[error("the adventure worlds' decorations: {0}")]
    Decorations(String),
    /// The dungeon kits `world.dungeons` names could not be read.
    #[error("world.dungeons: {0}")]
    Dungeons(String),
    /// The folder `world.lairs` names could not be listed.
    #[error("world.lairs: {0}")]
    Lairs(String),
    /// The folder `world.dungeon_archive` names is missing, is no archive's or could not be
    /// listed.
    #[error("world.dungeon_archive: {0}")]
    DungeonArchive(String),
    /// The store file could not be used.
    #[error("world.store: {0}")]
    Store(String),
    /// The captured map-column file could not be used.
    #[error("world.map_columns: {0}; write it again with trvcap map-columns, or remove the key")]
    MapColumns(#[source] CapturedColumnsError),
    /// The geode hub's entry or map-column file could not be used.
    #[error("world.geode_hub: {0}")]
    GeodeHub(String),
    /// The delve data (data/delves/) or the folder `world.delve_rooms` names could not be used.
    #[error("delves: {0}")]
    Delves(String),
    /// The keys of `auth.mode: libre` could not be read.
    #[error("auth: {0}")]
    Auth(String),
    /// Neither the install nor the secrets directory gave key material matching the profile.
    #[error(
        "no framing key and IV match profile {build}: from the install: {install}; from \
         protocol.secrets_dir: {secrets}"
    )]
    Keys {
        /// The profile's build.
        build: String,
        /// Why the install's bytes were not used.
        install: String,
        /// Why no secrets file was used.
        secrets: String,
    },
}

/// Fingerprints the configured install.
///
/// # Errors
///
/// [`StartupError::Install`].
pub fn fingerprint(config: &Config) -> Result<BuildFingerprint, StartupError> {
    BuildFingerprint::from_install(&config.install.path).map_err(|source| StartupError::Install {
        path: config.install.path.clone(),
        source,
    })
}

/// Loads every profile, through [`Catalog::load`] when the two directories are the `profiles`
/// and `schemas` siblings of one `protocol` directory (full cross-file validation), otherwise
/// file by file.
fn load_profiles(config: &Config) -> Result<(Vec<Profile>, Option<Catalog>), StartupError> {
    let profiles_dir = &config.protocol.profiles_dir;
    let schemas_dir = &config.protocol.schemas_dir;
    let parent = profiles_dir.parent();
    let siblings = parent.is_some()
        && parent == schemas_dir.parent()
        && profiles_dir
            .file_name()
            .is_some_and(|name| name == "profiles")
        && schemas_dir
            .file_name()
            .is_some_and(|name| name == "schemas");
    if siblings && let Some(root) = parent {
        let catalog =
            Catalog::load(root).map_err(|error| StartupError::Protocol(error.to_string()))?;
        let profiles = catalog.profiles().cloned().collect();
        return Ok((profiles, Some(catalog)));
    }
    let entries = std::fs::read_dir(profiles_dir)
        .map_err(|error| StartupError::Protocol(format!("{}: {error}", profiles_dir.display())))?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext == "yaml" || ext == "yml")
        })
        .collect();
    paths.sort();
    let mut profiles = Vec::with_capacity(paths.len());
    for path in paths {
        profiles
            .push(Profile::load(&path).map_err(|error| StartupError::Protocol(error.to_string()))?);
    }
    Ok((profiles, None))
}

/// Selects the profile of the install's manifest version, which must list the install's exe
/// digest, else the newest profile, and checks that its schema set loads and is this build's.
///
/// # Errors
///
/// [`StartupError::Protocol`], [`StartupError::NoProfile`], [`StartupError::ExeMismatch`] or
/// [`StartupError::SchemaSet`].
pub fn select_profile(
    config: &Config,
    fingerprint: &BuildFingerprint,
) -> Result<Profile, StartupError> {
    let (profiles, catalog) = load_profiles(config)?;
    let digest = fingerprint.exe_sha256.to_string();
    let profile = match profiles
        .iter()
        .find(|profile| profile.manifest_version == fingerprint.manifest_version)
    {
        Some(profile) => {
            match profile.executables.get(EXE) {
                Some(expected) if expected.eq_ignore_ascii_case(&digest) => {}
                expected => {
                    return Err(StartupError::ExeMismatch {
                        build: profile.build.clone(),
                        expected: expected.map_or_else(
                            || format!("(none: the profile lists no {EXE})"),
                            Clone::clone,
                        ),
                        found: digest,
                    });
                }
            }
            profile.clone()
        }
        None => {
            let newest = profiles
                .iter()
                .max_by_key(|profile| build_numbers(&profile.manifest_version))
                .ok_or_else(|| StartupError::NoProfile {
                    profiles_dir: config.protocol.profiles_dir.clone(),
                })?;
            let mut profile = newest.clone();
            if let Some(value) = derive_version_check(&fingerprint.manifest_version) {
                profile.version_check.value = value;
                profile.version_check.status = Confidence::Inferred;
            }
            warn!(
                build = %fingerprint.manifest_version,
                profile = %profile.build,
                version_check = %profile.version_check.value,
                "no protocol profile for this build (a client patch?); using the newest profile \
                 with the version check derived from the manifest version; add a profile as \
                 protocol/README.md (\"Migrating after a client patch\") describes"
            );
            profile
        }
    };
    if profile.schema_set != protocol::SCHEMA_SET {
        return Err(StartupError::SchemaSet {
            build: profile.build,
            set: profile.schema_set,
        });
    }
    if catalog.is_none() {
        SchemaSet::load(config.protocol.schemas_dir.join(&profile.schema_set))
            .map_err(|error| StartupError::Protocol(error.to_string()))?;
    }
    Ok(profile)
}

/// The numbers of a manifest version, in order (`STABLE-103-457-A-339204` gives 103, 457,
/// 339204), for picking the newest profile.
fn build_numbers(manifest_version: &str) -> Vec<u64> {
    manifest_version
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// Reads the framing key and IV: from the install at the profile's offsets, else from the
/// first key file in `protocol.secrets_dir` whose digests match the profile.
///
/// # Errors
///
/// [`StartupError::Keys`] naming why each source failed.
pub fn load_keys(
    config: &Config,
    profile: &Profile,
) -> Result<(FramingKeys, KeySource), StartupError> {
    let at_offsets = match libretrv_codec::load_framing_keys(profile, &config.install.path) {
        Ok(material) => {
            return Ok((
                FramingKeys::new(material.key, material.iv),
                KeySource::Install,
            ));
        }
        Err(error) => error.to_string(),
    };
    let install_error = match libretrv_codec::find_framing_keys(profile, &config.install.path) {
        Ok((material, at)) => {
            warn!(
                profile = %profile.build,
                key_offset = format_args!("0x{:X}", at.key),
                iv_offset = format_args!("0x{:X}", at.iv),
                "the framing key and IV are not at the profile's offsets; found them by their \
                 digests elsewhere in the install (update the profile's offsets)"
            );
            return Ok((
                FramingKeys::new(material.key, material.iv),
                KeySource::InstallSearch(at),
            ));
        }
        Err(error) => format!("{at_offsets}; searched by digest: {error}"),
    };
    warn!(
        error = %install_error,
        "the framing key and IV could not be read from the install; trying protocol.secrets_dir"
    );
    let dir = &config.protocol.secrets_dir;
    let secrets_error = match std::fs::read_dir(dir) {
        Err(error) => format!("{}: {error}", dir.display()),
        Ok(entries) => {
            let mut paths: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|ext| ext == "yaml" || ext == "yml")
                })
                .collect();
            paths.sort();
            let mut problems = Vec::new();
            for path in paths {
                match libretrv_codec::load_framing_keys_from_secrets(&path) {
                    Ok(material) => match material.verify(&profile.framing) {
                        Ok(()) => {
                            info!(file = %path.display(), "framing key and IV read from the secrets directory");
                            return Ok((
                                FramingKeys::new(material.key, material.iv),
                                KeySource::SecretsFile(path),
                            ));
                        }
                        Err(error) => problems.push(format!("{}: {error}", path.display())),
                    },
                    Err(error) => problems.push(error.to_string()),
                }
            }
            if problems.is_empty() {
                format!("{}: no *.yaml key file", dir.display())
            } else {
                problems.join("; ")
            }
        }
    };
    Err(StartupError::Keys {
        build: profile.build.clone(),
        install: install_error,
        secrets: secrets_error,
    })
}

/// The install of `install.path`, opened by the first step of startup that reads it and shared by
/// the later ones; dropped with it, so that startup holds one index at a time and none after.
pub struct SharedInstall<'a> {
    path: &'a Path,
    opened: OnceCell<Result<Install, String>>,
}

impl<'a> SharedInstall<'a> {
    /// The install `config` names, not opened yet.
    #[must_use]
    pub fn new(config: &'a Config) -> Self {
        Self {
            path: &config.install.path,
            opened: OnceCell::new(),
        }
    }

    /// The install, opened on the first call, or why it could not be.
    ///
    /// # Errors
    ///
    /// The open's error, as text.
    pub fn get(&self) -> Result<&Install, &str> {
        let opened = self
            .opened
            .get_or_init(|| Install::open(self.path).map_err(|error| error.to_string()));
        opened.as_ref().map_err(String::as_str)
    }
}

/// Step 4: the world content `world.content` names.
///
/// # Errors
///
/// [`StartupError::Content`].
pub(crate) fn load_world_content(
    config: &Config,
    install: &SharedInstall<'_>,
) -> Result<Arc<WorldContent>, StartupError> {
    let content = config.world.content;
    let failed = |error: String| StartupError::Content { content, error };
    match content {
        ContentSource::Placeholder => Ok(tables::placeholder()),
        ContentSource::Install => {
            let install = install.get().map_err(|error| failed(error.to_owned()))?;
            tables::of_install(install).map_err(|error| failed(error.to_string()))
        }
    }
}

/// Step 5: the hub entry `world.entry_content` names, as the file holds it.
///
/// # Errors
///
/// [`StartupError::EntryContent`].
pub(crate) fn load_entry_content(
    config: &Config,
) -> Result<Arc<CapturedEntryContent>, StartupError> {
    CapturedEntryContent::load(&config.world.entry_content)
        .map(Arc::new)
        .map_err(StartupError::EntryContent)
}

/// Where the players' base stats come from, for the log and the check: the file of
/// `world.base_stats` or trvd's own. Never the values, which a file holds from a private capture.
fn base_stats_source(config: &Config) -> String {
    config.world.base_stats.as_ref().map_or_else(
        || "trvd's own".to_owned(),
        |path| format!("from {}", path.display()),
    )
}

/// Step 5: the hub entry of the file `shared` as trvd serves it ([`HubEntry`]), with the
/// players trvd builds from the install's class and skin files and the world `content`.
///
/// # Errors
///
/// [`StartupError::HubEntry`] for a `trv-world-entry/1` file; then
/// [`StartupError::Placeholder`] on the placeholder content, before the install is read;
/// [`StartupError::BaseStats`] when the file of `world.base_stats` cannot be used;
/// [`StartupError::PlayerBuilder`] when the install lacks a class or skin file;
/// [`StartupError::HubEntry`] when the file's own line is one trvd cannot build into.
pub fn load_hub_entry(
    config: &Config,
    shared: &CapturedEntryContent,
    content: &WorldContent,
    install: &SharedInstall<'_>,
) -> Result<Arc<HubEntry>, StartupError> {
    if !shared.is_shared() {
        return Err(StartupError::HubEntry(HubEntryError::NotShared));
    }
    if config.world.content == ContentSource::Placeholder {
        return Err(StartupError::Placeholder);
    }
    let stem = &config.world.starter_class;
    let starter = CLASS_NUMBERS
        .iter()
        .find(|(_, known)| known == stem)
        .map(|(number, _)| *number)
        .ok_or_else(|| {
            StartupError::PlayerBuilder(format!(
                "world.starter_class {stem:?} is not a class file stem"
            ))
        })?;
    let unreadable = |error: &dyn std::fmt::Display| {
        StartupError::PlayerBuilder(format!(
            "install.path {}: {error}",
            config.install.path.display()
        ))
    };
    let install = install.get().map_err(|error| unreadable(&error))?;
    let base = match &config.world.base_stats {
        Some(path) => BaseStats::load(path).map_err(StartupError::BaseStats)?,
        None => BaseStats::of(Data::builtin()),
    };
    let players = PlayerBuilder::load(install, base).map_err(|error| unreadable(&error))?;
    let players = (players.with_world(content)).with_swapped_swings(install, &content.abilities);
    let entry = HubEntry::new(shared, Arc::new(players), Some(starter));
    let entry = entry.map_err(StartupError::HubEntry)?;
    let entry = if config.world.new_account_start {
        let mut start = NewStart::builtin().clone();
        start.tutorial = config.world.tutorial;
        start.cornerstone = (config.world.starter_cornerstone.as_deref())
            .map(|path| starter_cornerstone(path, content))
            .transpose()?;
        entry.with_new_start(start, &content.items)
    } else {
        entry
    };
    let (entry, cleared) = entry.without_stale_flags();
    debug!(
        cleared,
        "the hub entry's spawns without the capture's visibility flags"
    );
    Ok(Arc::new(entry))
}

/// The largest cornerstone file [`starter_cornerstone`] reads: the starter hut's is about 30 KB.
const MAX_CORNERSTONE_FILE: u64 = 4 << 20;

/// The build of the cornerstone file at `path` (`world.starter_cornerstone`), in `content`'s
/// terms, as `trvctl cornerstone import` makes it.
///
/// # Errors
///
/// [`StartupError::StarterCornerstone`] when the file cannot be read, is larger than 4 MiB, is no
/// cornerstone file or its build does not fit the install.
fn starter_cornerstone(path: &Path, content: &WorldContent) -> Result<LotBuild, StartupError> {
    let failed =
        |why: String| StartupError::StarterCornerstone(format!("{}: {why}", path.display()));
    let size = std::fs::metadata(path)
        .map_err(|error| failed(error.to_string()))?
        .len();
    if size > MAX_CORNERSTONE_FILE {
        return Err(failed(format!(
            "{size} bytes, above the 4 MiB a cornerstone file holds"
        )));
    }
    let text = std::fs::read_to_string(path).map_err(|error| failed(error.to_string()))?;
    let file = CornerstoneFile::read(&text).map_err(|error| failed(error.to_string()))?;
    let build = file
        .build(content)
        .map_err(|error| failed(error.to_string()))?;
    info!(
        cells = build.voxels.len(),
        fixtures = build.fixtures.len(),
        stand_ins = build.stand_ins,
        "a new account's starter cornerstone (world.starter_cornerstone)"
    );
    Ok(build)
}

/// Step 6: the mobs an admin's `!spawn` brings into being, born from the prefabs of `content`
/// ([`MobCatalog::of`]); `None` on the placeholder content, whose stand-in prefabs no birth can
/// be built over.
#[must_use]
pub fn load_mobs(config: &Config, content: &WorldContent) -> Option<Arc<MobCatalog>> {
    (config.world.content != ContentSource::Placeholder)
        .then(|| Arc::new(MobCatalog::of(&content.prefabs, &content.data)))
}

/// Step 6: the decorations the adventure worlds' ground grows, read from the install's
/// environment blueprints, and the props of `world.props`; `None` on the placeholder content,
/// which has none.
///
/// # Errors
///
/// [`StartupError::Decorations`] when the install cannot be opened or a blueprint does not read.
pub fn load_decorations(
    config: &Config,
    install: &SharedInstall<'_>,
) -> Result<Option<Arc<Decorations>>, StartupError> {
    if config.world.content == ContentSource::Placeholder {
        return Ok(None);
    }
    let unreadable = |error: &dyn std::fmt::Display| {
        StartupError::Decorations(format!(
            "install.path {}: {error}",
            config.install.path.display()
        ))
    };
    let install = install.get().map_err(|error| unreadable(&error))?;
    let mut decorations = Decorations::load(install).map_err(|error| unreadable(&error))?;
    if let Some(folder) = &config.world.props {
        let (props, failed) = Decorations::load_props(folder).map_err(|error| {
            StartupError::Decorations(format!("world.props {}: {error}", folder.display()))
        })?;
        for (name, why) in &failed {
            warn!(prop = name, why, "a prop of world.props did not read");
        }
        info!(
            props = props.len(),
            unreadable = failed.len(),
            "the adventure worlds place the props of world.props"
        );
        decorations = decorations.with_props(props);
    }
    Ok(Some(Arc::new(decorations)))
}

/// Step 6 too: the dungeon kits the adventure worlds place: those of the folder `world.dungeons`
/// names, of the archive `world.dungeon_archive` names or trvd's own lairs, and of `world.lairs`;
/// `None` on the placeholder content.
///
/// # Errors
///
/// [`StartupError::Dungeons`], [`StartupError::DungeonArchive`] or [`StartupError::Lairs`] when a
/// folder is missing or cannot be listed; [`StartupError::Decorations`] when the install cannot
/// be opened.
pub fn load_dungeons(
    config: &Config,
    install: &SharedInstall<'_>,
) -> Result<Option<Kits>, StartupError> {
    if config.world.content == ContentSource::Placeholder {
        return Ok(None);
    }
    let live = &config.world.live_events;
    info!(live_events = ?live, "the adventure worlds draw an event's dungeons only while it is live");
    // One cache of piece cells for every source (tuning.yaml's `caches.piece_cells`).
    let pieces = Arc::new(FilePieces::new(KitLimits::DEFAULT));
    let mut kits = kits_of_dungeons(config, live, install, &pieces)?;
    if let Some(root) = &config.world.dungeon_archive {
        let (archive, unreadable, refused) = kits_of_archive(root, live, &pieces)?;
        let names: HashSet<String> = archive.list().iter().map(|kit| kit.name.clone()).collect();
        // Counted once joined, where a kit an earlier source holds shows as a copy.
        kits = kits.join(archive);
        let (drawn, out) = draw_counts(kits.draws().filter(|(kit, _)| names.contains(&kit.name)));
        info!(
            kits = names.len(),
            unreadable,
            refused_names = refused,
            in_a_draw = %drawn,
            out_of_the_draw = %out,
            "the adventure worlds hold the kits of world.dungeon_archive"
        );
        kits = kits.join(outposts_of_archive(root, &pieces));
    }
    let Some(folder) = &config.world.lairs else {
        return Ok(Some(kits));
    };
    let limits = KitLimits::DEFAULT;
    let (lairs, failed) = load_lairs(folder, &limits)
        .map_err(|error| StartupError::Lairs(format!("{}: {error}", folder.display())))?;
    for (path, error) in &failed {
        warn!(file = %path.display(), %error, "a lair of world.lairs did not read");
    }
    let mut lairs = Kits::lairs(lairs, Arc::clone(&pieces) as _, live);
    let mut links = Vec::new();
    if config.world.dungeon_archive.is_some() {
        (lairs, links) = lairs.linked(&kits, live);
        // The worlds read what they place again; the rest is not kept.
        pieces.forget();
    }
    for link in &links {
        match &link.kit {
            Some((kit, share)) => info!(
                lair = ?link.lair,
                kit = ?kit,
                share = %format!("{share:.2}"),
                "a lair of world.lairs was cut from this kit, and is drawn as one of its variations"
            ),
            None if link.gave_up => warn!(
                lair = ?link.lair,
                "a lair of world.lairs was not matched: a piece of it did not read, or it passed \
                 data/kits.yaml's cut_lairs.box_cells or cut_lairs.work, so it links to no kit"
            ),
            None => info!(lair = ?link.lair, "a lair of world.lairs holds no kit's piece"),
        }
    }
    let linked = links.iter().filter(|link| link.kit.is_some()).count();
    let (drawn, out) = draw_counts(lairs.draws());
    info!(
        lairs = lairs.list().len(),
        unreadable = failed.len(),
        linked,
        unlinked = links.len() - linked,
        in_a_draw = %drawn,
        out_of_the_draw = %out,
        "the adventure worlds place the lairs of world.lairs too"
    );
    Ok(Some(kits.join(lairs)))
}

/// Step 6 too: the Sky Realm's arrival island, the blueprint
/// [`libretrv_world::adventure::sky::ARRIVAL_BLUEPRINT`] of the archive `world.dungeon_archive`
/// names, read in place as a one-piece kit; `None`, with a warning, without the archive or when
/// the blueprint does not read: the Sky Realm then stands on a stand-in island with no station.
pub fn load_sky_arrival(config: &Config) -> Option<Arc<Kit>> {
    use libretrv_world::adventure::sky::ARRIVAL_BLUEPRINT;
    if config.world.content == ContentSource::Placeholder {
        return None;
    }
    let Some(root) = &config.world.dungeon_archive else {
        warn!(
            "world.dungeon_archive names no archive: the Sky Realm's arrival is a stand-in island \
             with no station"
        );
        return None;
    };
    let path = root.join(format!("{ARRIVAL_BLUEPRINT}.blueprint"));
    match load_lone(&path, &KitLimits::DEFAULT) {
        Ok(kit) => {
            info!("the Sky Realm's arrival island is world.dungeon_archive's");
            Some(Arc::new(kit))
        }
        Err(error) => {
            warn!(
                blueprint = ARRIVAL_BLUEPRINT,
                %error,
                "world.dungeon_archive's Sky Realm arrival does not read: the Sky Realm's arrival \
                 is a stand-in island with no station"
            );
            None
        }
    }
}

/// Step 6 too: the hub's plaza blueprint, [`libretrv_world::hub_plaza::HUB_PLAZA_BLUEPRINT`] of
/// the archive `world.dungeon_archive` names, read in place as a one-piece kit rooted at its
/// origin ([`load_poi`]); `None`, with a log line, for `world.hub_plaza: captured`, without the
/// archive or generated ground (`world.map_beyond: captured`), and, with a warning, when the
/// blueprint does not read: the hub's plaza is then the captured one.
pub fn load_hub_plaza(config: &Config, install: &SharedInstall<'_>) -> Option<HubPlaza> {
    use libretrv_world::hub_plaza::HUB_PLAZA_BLUEPRINT;
    if config.world.content == ContentSource::Placeholder {
        return None;
    }
    let captured = "the hub's plaza is the captured one";
    if config.world.hub_plaza == HubPlazaKind::Captured {
        info!("world.hub_plaza is captured: {captured}");
        return None;
    }
    if !config.world.beyond().is_generated() {
        info!(
            "world.map_beyond is captured: {captured} (the plaza blueprint needs generated ground)"
        );
        return None;
    }
    let Some(root) = &config.world.dungeon_archive else {
        info!(
            blueprint = HUB_PLAZA_BLUEPRINT,
            "world.dungeon_archive names no archive: {captured}"
        );
        return None;
    };
    let path = root.join(format!("{HUB_PLAZA_BLUEPRINT}.blueprint"));
    let read = load_poi(&path, &KitLimits::DEFAULT).and_then(|kit| {
        let markers = match kit.pieces.first() {
            Some(piece) => load_piece_cells(&piece.shape, &KitLimits::DEFAULT)?.objects,
            None => Vec::new(),
        };
        Ok((kit, markers))
    });
    let (kit, markers) = match read {
        Ok(read) => read,
        Err(error) => {
            warn!(
                blueprint = HUB_PLAZA_BLUEPRINT,
                %error,
                "world.dungeon_archive's hub plaza does not read: {captured}"
            );
            return None;
        }
    };
    // Its markers' prefabs the install holds: the others name no prefab the client knows.
    let known: HashSet<String> = match install.get() {
        Ok(install) => (markers.iter())
            .map(|marker| marker.prefab.to_ascii_lowercase())
            .filter(|path| install.entry(&format!("prefabs/{path}.binfab")).is_some())
            .collect(),
        Err(_) => HashSet::new(),
    };
    info!(
        blueprint = HUB_PLAZA_BLUEPRINT,
        markers = markers.len(),
        known = known.len(),
        "the hub's plaza is world.dungeon_archive's blueprint"
    );
    Some(HubPlaza {
        kit: Arc::new(kit),
        known: Arc::new(known),
    })
}

/// Step 6 too: the spawn pads data/kits.yaml's `spawn_shrines` names, read in place from the
/// archive `world.dungeon_archive` names as one-piece kits
/// ([`libretrv_world::adventure::shrines`]); `None` without the archive or when none reads, and
/// then the adventure worlds' starting zones hold no shrine; a pad that does not read is warned of
/// and its zones hold none.
pub fn load_spawn_shrines(config: &Config) -> Option<Arc<ShrinePads>> {
    if config.world.content == ContentSource::Placeholder {
        return None;
    }
    let Some(root) = &config.world.dungeon_archive else {
        warn!(
            "world.dungeon_archive names no archive: the adventure worlds' starting zones hold no \
             spawn shrine"
        );
        return None;
    };
    let data = &KitData::builtin().spawn_shrines;
    let (pads, failed) = ShrinePads::load(root, data, &KitLimits::DEFAULT);
    for (pad, error) in &failed {
        warn!(pad, %error, "a spawn pad of world.dungeon_archive does not read: its starting zones hold no shrine");
    }
    if pads.is_empty() {
        return None;
    }
    info!(
        pads = pads.len(),
        unreadable = failed.len(),
        "the adventure worlds' starting zones hold world.dungeon_archive's spawn shrines"
    );
    Some(Arc::new(pads))
}

/// Step 6 too: the blueprint [`libretrv_world::adventure::sky::QUEST_MARKER_BLUEPRINT`] of the
/// archive `world.dungeon_archive` names, read in place, which a Sky Realm lair's quest end stamps
/// over it and a gem world Large's on its quest box (its file's `end_mark`); `None` without the
/// archive (then neither world has those dungeons either), and, with a warning, when it does not
/// read.
pub fn load_sky_marker(config: &Config) -> Option<Arc<libretrv_content::blueprint::Blueprint>> {
    use libretrv_world::adventure::sky::QUEST_MARKER_BLUEPRINT;
    if config.world.content == ContentSource::Placeholder {
        return None;
    }
    let root = config.world.dungeon_archive.as_ref()?;
    let path = root.join(format!("{QUEST_MARKER_BLUEPRINT}.blueprint"));
    let read = std::fs::metadata(&path)
        .map_err(|error| error.to_string())
        .and_then(|meta| {
            if meta.len() > KitLimits::DEFAULT.max_blueprint_bytes {
                return Err(format!("{} bytes", meta.len()));
            }
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            libretrv_content::blueprint::decode(&bytes).map_err(|error| error.to_string())
        });
    match read {
        Ok(blueprint) => Some(Arc::new(blueprint)),
        Err(error) => {
            warn!(
                blueprint = QUEST_MARKER_BLUEPRINT,
                %error,
                "world.dungeon_archive's quest marker does not read: a Sky Realm lair's and a gem \
                 world Large's ends mark nothing"
            );
            None
        }
    }
}

/// Step 6 too: the Shadow Tower (`libretrv_world::tower`) of `kits`, the kits of `world.dungeons`,
/// its lobby and Pinnacles read from that folder too; `None`, with a warning, when any of it does
/// not read.
pub fn load_tower(
    config: &Config,
    kits: Option<&Kits>,
    recipes: &RecipeBook,
    install: &SharedInstall<'_>,
) -> Option<Arc<Tower>> {
    let (folder, kits) = (config.world.dungeons.as_ref()?, kits?);
    let sets = (install.get().map_err(str::to_owned))
        .and_then(|install| FloorSets::load(install).map_err(|error| error.to_string()));
    let read = |rooted: &libretrv_world::tower::Rooted| {
        let limits = KitLimits::DEFAULT;
        load_rooted(&folder.join(&rooted.kit), &rooted.root, &limits).map_err(|e| e.to_string())
    };
    let tower = sets.and_then(|sets| {
        let data = TowerData::builtin().clone().with_recipes(recipes);
        Tower::new(data, &sets, kits, read).map_err(|error| error.to_string())
    });
    match tower {
        Ok(tower) => {
            info!(lobby = ?tower.lobby(), "the Shadow Tower's lobby stands on world.dungeons' kit");
            Some(Arc::new(tower))
        }
        Err(error) => {
            warn!(%error, "no Shadow Tower: the atlas's lobby is refused");
            None
        }
    }
}

/// The kits of `world.dungeons`, `live` the events on; trvd's own lairs without it and
/// `world.dungeon_archive`.
fn kits_of_dungeons(
    config: &Config,
    live: &[String],
    install: &SharedInstall<'_>,
    pieces: &Arc<FilePieces>,
) -> Result<Kits, StartupError> {
    if let Some(folder) = &config.world.dungeons {
        let limits = KitLimits::DEFAULT;
        let (kits, failed) = load_kits(folder, &limits)
            .map_err(|error| StartupError::Dungeons(format!("{}: {error}", folder.display())))?;
        let skipped: usize = kits.iter().map(|kit| kit.skipped.len()).sum();
        let refused = refused_names(&failed);
        let kits = Kits::new(kits, Arc::clone(pieces) as _, live);
        let (drawn, out) = draw_counts(kits.draws());
        info!(
            kits = kits.list().len(),
            unreadable = failed.len() - refused,
            refused_names = refused,
            pieces_skipped = skipped,
            in_a_draw = %drawn,
            out_of_the_draw = %out,
            "the adventure worlds place the dungeon kits of world.dungeons"
        );
        return Ok(kits);
    }
    if config.world.dungeon_archive.is_some() {
        return Ok(Kits::none());
    }
    let install = install.get().map_err(|error| {
        StartupError::Decorations(format!(
            "install.path {}: {error}",
            config.install.path.display()
        ))
    })?;
    let kits = own_lairs(install);
    info!(
        kits = kits.list().len(),
        "the adventure worlds hold trvd's own lairs (world.dungeons names no folder)"
    );
    Ok(kits)
}

/// The kits of the dungeon archive at `root`, `live` the events on, with how many did not read and
/// how many names were refused.
fn kits_of_archive(
    root: &Path,
    live: &[String],
    pieces: &Arc<FilePieces>,
) -> Result<(Kits, usize, usize), StartupError> {
    let refused = |why: String| StartupError::DungeonArchive(format!("{}: {why}", root.display()));
    if !root.is_dir() {
        return Err(refused("no such folder".to_owned()));
    }
    let kinds = &KitData::builtin().kinds;
    let listed =
        |kind: &String| std::fs::symlink_metadata(root.join(kind)).is_ok_and(|m| m.is_dir());
    if !kinds.iter().any(listed) {
        let why = format!(
            "holds no {} folder: name the archive's v2.06/blueprints/poi",
            kinds.join(" or ")
        );
        return Err(refused(why));
    }
    let limits = KitLimits::DEFAULT;
    let (kits, failed) =
        load_archive(root, kinds, &limits).map_err(|error| refused(error.to_string()))?;
    for (path, error) in &failed {
        debug!(folder = ?path, error = ?error, "a kit of world.dungeon_archive did not read");
    }
    let refused = refused_names(&failed);
    let kits = Kits::archive(kits, Arc::clone(pieces) as _, live);
    Ok((kits, failed.len() - refused, refused))
}

/// The outposts biomes.yaml's `dungeons.outposts` names, lone blueprints read in place from the
/// archive at `root` (`libretrv_world::adventure::dungeons`); one that does not read is warned of
/// and its biome stands none.
fn outposts_of_archive(root: &Path, pieces: &Arc<FilePieces>) -> Kits {
    let mut kits = Vec::new();
    for (biome, outpost) in Data::builtin().outposts() {
        let path = root.join(format!("{}.blueprint", outpost.kit));
        match load_lone(&path, &KitLimits::DEFAULT) {
            Ok(kit) => kits.push((outpost.kit.clone(), kit, biome)),
            Err(error) => {
                warn!(kit = outpost.kit, %error, "an outpost of world.dungeon_archive does not read: its biome stands none");
            }
        }
    }
    info!(
        outposts = kits.len(),
        "the adventure worlds stand world.dungeon_archive's outposts"
    );
    Kits::outposts(kits, Arc::clone(pieces) as _)
}

/// How many of a source's kits that did not read were refused for their names.
fn refused_names(failed: &[(PathBuf, KitError)]) -> usize {
    failed
        .iter()
        .filter(|(_, error)| matches!(error, KitError::Name(_)))
        .count()
}

/// A source's kits for its log line: in a draw, by biome, and out of the draw, by why.
fn draw_counts<'a>(draws: impl Iterator<Item = (&'a Arc<Kit>, &'a KitDraw)>) -> (String, String) {
    let (mut drawn, mut out) = (BTreeMap::<String, usize>::new(), BTreeMap::new());
    for (_, draw) in draws {
        match draw.out {
            None => {
                for biome in &draw.biomes {
                    *drawn.entry(biome.name().to_owned()).or_default() += 1;
                }
            }
            Some(why) => *out.entry(format!("{why:?}")).or_default() += 1,
        }
    }
    let list = |counts: BTreeMap<String, usize>| {
        let counts: Vec<String> = counts.iter().map(|(key, n)| format!("{key} {n}")).collect();
        counts.join(", ")
    };
    (list(drawn), list(out))
}

/// The names of the mobs `mobs` can bring into being, for a log line: `none` when it has none.
fn mob_names(mobs: &MobCatalog) -> String {
    let names: Vec<&str> = mobs.spawnable().map(|mob| mob.name.as_str()).collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

/// Step 7: data/store.yaml's rows with those of the file `world.store` names over them, if it
/// names one ([`StoreData::with_file`]).
///
/// # Errors
///
/// [`StartupError::Store`].
pub fn load_store(config: &Config) -> Result<Option<Arc<StoreData>>, StartupError> {
    let Some(path) = &config.world.store else {
        return Ok(None);
    };
    let refused =
        |error: &dyn std::fmt::Display| StartupError::Store(format!("{}: {error}", path.display()));
    let text = std::fs::read_to_string(path).map_err(|error| refused(&error))?;
    let data = StoreData::builtin()
        .with_file(&text)
        .map_err(|error| refused(&error))?;
    Ok(Some(Arc::new(data)))
}

/// Step 8: the captured map columns `world.map_columns` names, if any.
///
/// # Errors
///
/// [`StartupError::MapColumns`].
pub(crate) fn load_map_columns(
    config: &Config,
) -> Result<Option<Arc<CapturedColumns>>, StartupError> {
    config
        .world
        .map_columns
        .as_deref()
        .map(|path| {
            CapturedColumns::load(path)
                .map(Arc::new)
                .map_err(StartupError::MapColumns)
        })
        .transpose()
}

/// The caves' kits: with `world.geode_caves` on, the dungeon archive's `geode/cave_<x>` kits
/// and the install's airlock blueprints ([`libretrv_world::geode::ground::CaveKits::read`]);
/// `None` with the switch off, or with a warning without an archive. Logged by counts only.
///
/// # Errors
///
/// [`StartupError::DungeonArchive`] for kits that do not read.
pub fn load_cave_kits(
    config: &Config,
) -> Result<Option<Arc<libretrv_world::geode::ground::CaveKits>>, StartupError> {
    if !config.world.geode_caves {
        return Ok(None);
    }
    let Some(root) = &config.world.dungeon_archive else {
        warn!(
            "world.geode_caves without world.dungeon_archive: the caves stand on trvd's own ground"
        );
        return Ok(None);
    };
    let blueprints = crate::world::stamp::Blueprints::from_install(&config.install.path);
    let airlock = |name: &str| blueprints.load(name).ok();
    // The block materials of the prefabs the caves' data names (G3: their component 0x64).
    let install = Install::open(&config.install.path).ok();
    let prefab = |path: &str| {
        let bytes = install
            .as_ref()?
            .read(&format!("prefabs/{path}.binfab"))
            .ok()?;
        Some(bytes.to_vec())
    };
    let kits = libretrv_world::geode::ground::CaveKits::read(root, &airlock)
        .map_err(StartupError::DungeonArchive)?
        .with_materials(&prefab);
    info!(
        kits = kits.kits.len(),
        airlocks = kits.airlocks.len(),
        materials = kits.materials.len(),
        "the caves' kits loaded"
    );
    Ok(Some(Arc::new(kits)))
}

/// Step 10: the delve data (data/delves/, [`libretrv_world::delves::DelveData`]) read, and the
/// delves' rooms: the dungeon archive's (`world.dungeon_archive`, its `geode/delve` folder, a set
/// per biome; [`libretrv_world::delves::ground::archive::read`]), with the shapes it lacks from
/// the capture cut `world.delve_rooms` names (D1t's form); the cut alone without the archive;
/// `None` and a warning without either, the delves then on trvd's own box rooms
/// (data/delves/fallback_rooms.yaml). Logged by counts only.
///
/// # Errors
///
/// [`StartupError::Delves`] for data, an archive folder or a cut that does not read.
pub fn load_delves(
    config: &Config,
) -> Result<Option<Arc<libretrv_world::delves::ground::templates::Rooms>>, StartupError> {
    use libretrv_world::delves::ground::{archive, templates::Rooms};
    libretrv_world::delves::DelveData::parse()
        .map_err(|error| StartupError::Delves(error.to_string()))?;
    let data = libretrv_world::delves::DelveData::builtin();
    let capture = match &config.world.delve_rooms {
        None => None,
        Some(path) => {
            let shown = path.display();
            if !path.exists() {
                return Err(StartupError::Delves(format!(
                    "world.delve_rooms {shown}: not found"
                )));
            }
            let rooms = Rooms::read(path).map_err(|error| {
                StartupError::Delves(format!("world.delve_rooms {shown}: {error}"))
            })?;
            Some(rooms)
        }
    };
    let folder = (config.world.dungeon_archive.as_ref())
        .map(|root| (root, root.join(&data.rooms.folder)))
        .filter(|(_, folder)| folder.is_dir());
    let Some((root, folder)) = folder else {
        if let Some(rooms) = capture {
            info!(
                families = rooms.templates().len(),
                "the delves' rooms loaded from world.delve_rooms alone: set world.dungeon_archive \
                 for the official rooms of every biome"
            );
            return Ok(Some(Arc::new(rooms)));
        }
        warn!(
            "the dungeon archive's delve rooms are not there (world.dungeon_archive, its {} folder): \
             the delves stand on trvd's own box rooms (data/delves/fallback_rooms.yaml)",
            data.rooms.folder
        );
        return Ok(None);
    };
    let mut read = archive::read(root, &data.rooms, &data.ground.contract).map_err(|error| {
        StartupError::Delves(format!(
            "world.dungeon_archive {}: {error}",
            folder.display()
        ))
    })?;
    if let Some(cut) = capture {
        let (added, matched) = read.rooms.add_missing(&cut, &read.shapes);
        info!(
            added,
            matched = matched.len(),
            "world.delve_rooms: the capture's families the archive lacks added"
        );
    }
    info!(
        files = read.files,
        sets = read.rooms.sets().len(),
        rooms = read
            .rooms
            .sets()
            .iter()
            .map(|set| set.templates().len())
            .sum::<usize>(),
        stamps = read
            .rooms
            .stamp_sets()
            .iter()
            .map(|set| set.stamps.len())
            .sum::<usize>(),
        "the delves' rooms loaded from the dungeon archive"
    );
    Ok(Some(Arc::new(read.rooms)))
}

/// Step 9: the geode hub `world.geode_hub` names, if any: its entry file, with its column manifest
/// filled from its map-column file as the hub's is, and the hub entry's players built into it
/// ([`HubEntry::sibling`]); `None` without the key, or without `hub` (the placeholder content).
/// Logged by counts only.
///
/// # Errors
///
/// [`StartupError::GeodeHub`] for a file that cannot be read or an entry trvd cannot build into.
pub fn load_geode_hub(
    config: &Config,
    hub: Option<&HubEntry>,
) -> Result<Option<crate::GeodeHub>, StartupError> {
    let Some(geode) = &config.world.geode_hub else {
        return Ok(None);
    };
    let failed = |what: &str, error: &dyn std::fmt::Display| {
        StartupError::GeodeHub(format!("{what}: {error}"))
    };
    let map_columns = match &geode.map_columns {
        Some(path) => {
            let columns = CapturedColumns::load(path).map_err(|e| failed("map_columns", &e))?;
            info!(
                file = %path.display(),
                summary = %columns.summary(),
                "the geode hub's captured map columns loaded"
            );
            for warning in content_mode_warnings("world.geode_hub.map_columns", path, PRIVATE) {
                warn!("{warning}");
            }
            Some(Arc::new(columns))
        }
        None => None,
    };
    let path = &geode.entry_content;
    let mut captured = CapturedEntryContent::load(path).map_err(|e| failed("entry_content", &e))?;
    let fill = captured.fill_manifest(map_columns.as_deref(), false);
    if fill.missing > 0 {
        warn!(
            missing = fill.missing,
            "the geode hub's column manifest lists columns neither its entry nor its map_columns \
             has: the client waits for them at \"Entering World\""
        );
    }
    info!(
        file = %path.display(),
        summary = %captured.summary(),
        "the geode hub's captured entry loaded"
    );
    for warning in content_mode_warnings("world.geode_hub.entry_content", path, PRIVATE) {
        warn!("{warning}");
    }
    let Some(hub) = hub else {
        return Ok(None);
    };
    let entry = hub
        .sibling(&captured)
        .map_err(|e| failed("entry_content", &e))?;
    let (entry, cleared) = entry.without_stale_flags();
    debug!(
        cleared,
        "the geode hub entry's spawns without the capture's visibility flags"
    );
    info!(model = %entry.summary(), "the geode hub's entry as trvd serves it");
    Ok(Some(crate::GeodeHub {
        entry: Arc::new(entry),
        map_columns,
    }))
}

/// What a private content file's mode warning says it holds.
const PRIVATE: &str = "it comes from a private capture";

/// What startup and `check-config` note about the modes of the captured map-column file and its
/// directory.
fn map_columns_mode_warnings(path: &Path) -> Vec<String> {
    content_mode_warnings("world.map_columns", path, "it comes from a private capture")
}

/// What startup and `check-config` note about the modes of the entry content file and its
/// directory: the file comes from a private capture.
fn entry_content_mode_warnings(path: &Path) -> Vec<String> {
    content_mode_warnings(
        "world.entry_content",
        path,
        "it comes from a private capture",
    )
}

/// The modes of a private content file (configuration key `key`) and its directory that group
/// or others can use.
fn content_mode_warnings(key: &str, path: &Path, holds: &str) -> Vec<String> {
    let mode = |path: &Path| {
        std::fs::metadata(path)
            .ok()
            .map(|meta| meta.permissions().mode() & 0o777)
            .filter(|mode| mode & 0o077 != 0)
    };
    let mut warnings = Vec::new();
    if let Some(mode) = mode(path) {
        warnings.push(format!(
            "{key} {}: mode {mode:03o}, group or others can read it, and {holds} (trvcap \
             writes it 0600)",
            path.display()
        ));
    }
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    if let Some(mode) = mode(dir) {
        warnings.push(format!(
            "{key} {}: its directory has mode {mode:03o}, group or others can open it (trvcap \
             makes it 0700)",
            path.display()
        ));
    }
    warnings
}

/// Raises the soft limit of open files to the hard one: every connection and world port holds a
/// descriptor, about 3 a player and 23 for the rest, and a soft limit of 1024, systemd's
/// default, would stop new players near 330. Gives the soft limit after the raise, `None` when
/// unlimited.
///
/// # Errors
///
/// The `setrlimit` error, the limit left as it was.
pub fn raise_open_files() -> std::io::Result<Option<u64>> {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let limit = getrlimit(Resource::Nofile);
    if limit.current != limit.maximum {
        let raised = Rlimit {
            current: limit.maximum,
            maximum: limit.maximum,
        };
        setrlimit(Resource::Nofile, raised)?;
    }
    Ok(getrlimit(Resource::Nofile).current)
}

/// Steps 1 to 8 of the module docs. On the placeholder content the players are left unbuilt
/// ([`Prepared::hub_entry`]), for a dry run.
///
/// # Errors
///
/// [`StartupError`] for the first step that fails.
pub fn prepare(config: &Config) -> Result<Prepared, StartupError> {
    let fingerprint = fingerprint(config)?;
    info!(
        build = %fingerprint.manifest_version,
        exe_sha256 = %fingerprint.exe_sha256,
        "install fingerprinted"
    );
    let profile = select_profile(config, &fingerprint)?;
    info!(
        profile = %profile.build,
        schema_set = %profile.schema_set,
        version_check = %profile.version_check.value,
        "protocol profile selected"
    );
    let (keys, key_source) = load_keys(config, &profile)?;
    let auth = crate::identity::AuthSettings::load(&config.auth).map_err(StartupError::Auth)?;
    info!(mode = ?config.auth.mode, key_exchange = ?config.auth.key_exchange, "auth");
    // Read by steps 4 to 6, dropped when this returns.
    let install = SharedInstall::new(config);
    let content = load_world_content(config, &install)?;
    if config.world.content == ContentSource::Placeholder {
        warn!("world.content is the placeholder: never for play, see deploy/trvd.example.yaml");
    }
    info!(
        source = %config.world.content,
        classes = content.classes.len(),
        blocks = content.blocks.len(),
        "world content loaded"
    );
    let map_columns = load_map_columns(config)?;
    let mut entry_content = load_entry_content(config)?;
    if let Some(captured) = Arc::get_mut(&mut entry_content) {
        let fill =
            captured.fill_manifest(map_columns.as_deref(), config.world.beyond().is_generated());
        match (fill.added, fill.missing) {
            (0, 0) => {}
            (added, 0) => info!(
                columns = added,
                "the entry's column manifest lists columns the entry lacks: taken from \
                 world.map_columns"
            ),
            (added, missing) => warn!(
                added,
                missing,
                "the entry's column manifest lists columns neither the entry nor world.map_columns \
                 has: the client waits for them at \"Entering World\""
            ),
        }
        if fill.stubbed > 0 {
            info!(
                columns = fill.stubbed,
                "the entry's column manifest lists columns no source holds: the hub's generated \
                 ground fills them"
            );
        }
    }
    let path = &config.world.entry_content;
    info!(
        file = %path.display(),
        summary = %entry_content.summary(),
        "captured world-entry content loaded"
    );
    for warning in entry_content_mode_warnings(path) {
        warn!("{warning}");
    }
    let hub_entry = match load_hub_entry(config, &entry_content, &content, &install) {
        Ok(hub_entry) => {
            info!(
                classes = CLASS_NUMBERS.len(),
                base_stats = %base_stats_source(config),
                starter = %config.world.starter_class,
                "players are built by trvd from the game's data; a new player owns the starter \
                 class only"
            );
            info!(model = %hub_entry.summary(), "the hub entry as trvd serves it");
            Some(hub_entry)
        }
        // A dry run: the rest is read, and Prepared::world_entry refuses to play.
        Err(StartupError::Placeholder) => None,
        Err(error) => return Err(error),
    };
    let mobs = load_mobs(config, &content);
    if let Some(mobs) = &mobs {
        info!(
            mobs = %mob_names(mobs),
            "mobs are born from the install's prefabs: !spawn takes these"
        );
        for (mob, refusal) in mobs.refused() {
            warn!(mob = mob.name.as_str(), %refusal, "a mob !spawn cannot bring into being");
            // The world spawns every mob of a kind (`libretrv_world::MobKind::all`), seen or not.
            let kind = content.data.find(&mob.name);
            if kind.is_some_and(|id| content.mob_kinds.contains_key(&id)) {
                warn!(
                    mob = mob.name.as_str(),
                    "the adventure worlds spawn this mob all the same, and no player sees it"
                );
            }
        }
    }
    let decorations = load_decorations(config, &install)?;
    let dungeons = load_dungeons(config, &install)?;
    let sky_arrival = load_sky_arrival(config);
    let hub_plaza = load_hub_plaza(config, &install);
    let sky_marker = load_sky_marker(config);
    let spawn_shrines = load_spawn_shrines(config);
    let tower = load_tower(config, dungeons.as_ref(), &content.recipes, &install);
    drop(install);
    if let Some(decorations) = &decorations {
        info!(
            decorations = decorations.len(),
            "the adventure worlds grow the install's environment blueprints"
        );
    }
    let store = load_store(config)?;
    if let (Some(data), Some(path)) = (&store, &config.world.store) {
        // The file's own rows, which it adds to the data's.
        let builtin = StoreData::builtin();
        let sales = data.sales.len().saturating_sub(builtin.sales.len());
        let lists = data
            .entitlements
            .len()
            .saturating_sub(builtin.entitlements.len());
        info!(file = %path.display(), sales, lists, "the store file is read over data/store.yaml");
    }
    if let (Some(columns), Some(path)) = (&map_columns, &config.world.map_columns) {
        info!(
            file = %path.display(),
            summary = %columns.summary(),
            "captured map columns loaded: streaming sends them past the entry's columns"
        );
        for warning in map_columns_mode_warnings(path) {
            warn!("{warning}");
        }
    }
    let geode_hub = load_geode_hub(config, hub_entry.as_deref())?;
    // The quests a switch left off leaves waiting (`crate::reach`).
    crate::reach::warn_switches(config, &content.activities);
    let delve_rooms = load_delves(config)?;
    let cave_kits = load_cave_kits(config)?;
    Ok(Prepared {
        fingerprint,
        profile,
        keys,
        key_source,
        content,
        entry_content,
        hub_entry,
        mobs,
        decorations,
        dungeons,
        sky_arrival,
        hub_plaza,
        sky_marker,
        spawn_shrines,
        delve_rooms,
        cave_kits,
        tower,
        store,
        map_columns,
        geode_hub,
        auth,
    })
}

/// What `check-config` warns of about the plaza cut of the hub's model (docs/worldgen.md
/// section 1): a spawn whose column is not protected, and origins next to the plaza the capture
/// lacks.
fn plaza_warnings(summary: &ColumnsSummary) -> Vec<String> {
    let Some(plaza) = &summary.plaza else {
        return Vec::new();
    };
    let mut warnings = Vec::new();
    if !plaza.around_spawn {
        warnings.push(
            "the spawn's map column is not protected: the hub's plaza is the entry's columns, \
             generated ground behind them"
                .to_owned(),
        );
    }
    if plaza.missing > 0 {
        warnings.push(format!(
            "the hub's plaza runs into {} map columns the capture lacks: generated ground cuts it \
             there (world.map_columns may hold them)",
            plaza.missing
        ));
    }
    warnings
}

/// What `check-config` found about the store path; `Err` is a problem.
fn check_store_path(path: &Path) -> Result<String, String> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            let mode = metadata.permissions().mode() & 0o777;
            let mut text = format!("exists ({} bytes, mode {mode:03o})", metadata.len());
            if mode & 0o077 != 0 {
                text.push_str(
                    "; warning: group or others can access it, it holds Glyph account ids",
                );
            }
            Ok(text)
        }
        Ok(_) => Err("exists but is not a regular file".to_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => Path::new("."),
            };
            match std::fs::metadata(parent) {
                Ok(metadata) if metadata.is_dir() => {
                    Ok(format!("will be created in {}", parent.display()))
                }
                Ok(_) => Err(format!("{} is not a directory", parent.display())),
                Err(error) => Err(format!("{}: {error}", parent.display())),
            }
        }
        Err(error) => Err(error.to_string()),
    }
}

/// `trvd check-config`: validates the configuration, the install fingerprint, the profile
/// match, the key digests, the content startup reads (the adventure worlds' folders included)
/// and the store path, and prints a summary without secrets to `out`.
/// Returns whether everything checked out.
pub fn check_config(path: &Path, out: &mut dyn Write) -> bool {
    let mut report = String::new();
    let mut problems = 0usize;
    let mut problem = |report: &mut String, text: String| {
        problems += 1;
        let _ = writeln!(report, "error: {text}");
    };
    let config = match Config::load(path) {
        Ok(config) => {
            let _ = writeln!(report, "config {}: ok", path.display());
            config
        }
        Err(error) => {
            problem(&mut report, error.to_string());
            let _ = out.write_all(report.as_bytes());
            let _ = writeln!(out, "result: 1 problem");
            return false;
        }
    };
    for warning in config.warnings() {
        let _ = writeln!(report, "warning: {warning}");
    }
    match crate::identity::AuthSettings::load(&config.auth) {
        Ok(_) => {
            let _ = writeln!(
                report,
                "auth {:?}: sign-up {:?}, approval {}, key exchange {:?}",
                config.auth.mode,
                config.auth.signup,
                config.auth.approval,
                config.auth.key_exchange
            );
        }
        Err(error) => problem(&mut report, format!("auth: {error}")),
    }
    let telemetry = &config.telemetry;
    if telemetry.enabled {
        let _ = writeln!(
            report,
            "telemetry on: files in {}, written every {} s, kept {} days and at most {} MiB",
            config.telemetry_dir().display(),
            telemetry.flush_every_s,
            telemetry.keep_days,
            telemetry.max_mb
        );
    } else {
        let _ = writeln!(report, "telemetry off (telemetry.enabled)");
    }

    match fingerprint(&config) {
        Err(error) => problem(&mut report, error.to_string()),
        Ok(fingerprint) => {
            let _ = writeln!(
                report,
                "install {}: build {}, {EXE} sha256 {}",
                config.install.path.display(),
                fingerprint.manifest_version,
                fingerprint.exe_sha256
            );
            match select_profile(&config, &fingerprint) {
                Err(error) => problem(&mut report, error.to_string()),
                Ok(profile) => {
                    let _ = writeln!(
                        report,
                        "protocol profile {} ({:?}), schema set {}, version check {} ({:?})",
                        profile.build,
                        profile.status,
                        profile.schema_set,
                        profile.version_check.value,
                        profile.version_check.status
                    );
                    if profile.manifest_version != fingerprint.manifest_version {
                        let _ = writeln!(
                            report,
                            "warning: no profile for build {}; using the newest, {}, with the \
                             version check derived from the manifest version",
                            fingerprint.manifest_version, profile.build
                        );
                    }
                    match load_keys(&config, &profile) {
                        Err(error) => problem(&mut report, error.to_string()),
                        Ok((_keys, KeySource::Install)) => {
                            let _ = writeln!(
                                report,
                                "framing key and IV: read from the install at the profile's \
                                 offsets; both digests match"
                            );
                        }
                        Ok((_keys, KeySource::InstallSearch(at))) => {
                            let _ = writeln!(
                                report,
                                "framing key and IV: found in the install by their digests at \
                                 0x{:X} and 0x{:X}, not at the profile's offsets; both digests \
                                 match",
                                at.key, at.iv
                            );
                        }
                        Ok((_keys, KeySource::SecretsFile(file))) => {
                            let _ = writeln!(
                                report,
                                "framing key and IV: read from {}; both digests match \
                                 (the install's bytes did not)",
                                file.display()
                            );
                        }
                    }
                }
            }
        }
    }

    let install = SharedInstall::new(&config);
    let content = match load_world_content(&config, &install) {
        Ok(content) => {
            let _ = writeln!(
                report,
                "world content ({}): {} classes, {} palette blocks",
                config.world.content,
                content.classes.len(),
                content.blocks.len()
            );
            if config.world.content == ContentSource::Placeholder {
                let _ = writeln!(
                    report,
                    "warning: world.content is the placeholder, never for play"
                );
            }
            Some(content)
        }
        Err(error) => {
            problem(&mut report, error.to_string());
            None
        }
    };

    let mut loaded_columns = None;
    if let Some(path) = config.world.map_columns.as_deref() {
        match CapturedColumns::load(path) {
            Ok(columns) => {
                let _ = writeln!(
                    report,
                    "captured map columns {}: {}",
                    path.display(),
                    columns.summary()
                );
                for warning in map_columns_mode_warnings(path) {
                    let _ = writeln!(report, "warning: {warning}");
                }
                loaded_columns = Some(columns);
            }
            Err(error) => problem(&mut report, StartupError::MapColumns(error).to_string()),
        }
    }
    let mut loaded_entry = None;
    // The hub's plaza blueprint and the terrain it stands in, for the entry's spawns below.
    let hub_plaza = load_hub_plaza(&config, &install);
    let stamp = hub_plaza.as_ref().and_then(HubPlaza::stamp);
    // The install's environment blueprints: the hub's generated ground and the adventure worlds
    // grow them (below).
    let decorations = load_decorations(&config, &install);
    match (&hub_plaza, &stamp) {
        (Some(_), Some(stamp)) => {
            let [x, y, z] = libretrv_world::hub_plaza::HUB_PLAZA_ORIGIN;
            let _ = writeln!(
                report,
                "the hub's plaza: world.dungeon_archive's {} at ({x}, {y}, {z}), {} markers",
                stamp.name(),
                stamp.objects().len()
            );
        }
        (Some(_), None) => problem(
            &mut report,
            "the hub's plaza blueprint does not stamp: the hub's plaza is the captured one"
                .to_owned(),
        ),
        // The captured plaza: the ground line below says what it holds.
        (None, _) => {}
    }
    let mut plaza_terrain = None;
    let path = &config.world.entry_content;
    match CapturedEntryContent::load(path) {
        Ok(mut captured) => {
            let filled = captured.fill_manifest(
                loaded_columns.as_ref(),
                config.world.beyond().is_generated(),
            );
            let captured = Arc::new(captured);
            loaded_entry = Some(Arc::clone(&captured));
            let _ = writeln!(
                report,
                "world entry content {}: {}",
                path.display(),
                captured.summary()
            );
            match (filled.added, filled.missing) {
                (0, 0) => {}
                (added, 0) => {
                    let _ = writeln!(
                        report,
                        "the entry's column manifest lists {added} columns the entry lacks: taken \
                         from world.map_columns"
                    );
                }
                (added, missing) => problem(
                    &mut report,
                    format!(
                        "the entry's column manifest lists {missing} columns neither the entry nor \
                         world.map_columns has ({added} taken from world.map_columns): the client \
                         waits for them at \"Entering World\""
                    ),
                ),
            }
            if filled.stubbed > 0 {
                let _ = writeln!(
                    report,
                    "the entry's column manifest lists {} columns no source holds: the hub's \
                     generated ground fills them",
                    filled.stubbed
                );
            }
            for warning in entry_content_mode_warnings(path) {
                let _ = writeln!(report, "warning: {warning}");
            }
            let messages = captured.map_columns();
            if config.world.map_stream || !messages.is_empty() {
                let beyond = config.world.beyond();
                let model = match beyond {
                    MapBeyond::Captured => HubModel::from_entry(&messages).map(|mut columns| {
                        if config.world.map_stream
                            && let Some(extra) = &loaded_columns
                        {
                            columns.add_captured(extra);
                        }
                        columns
                    }),
                    MapBeyond::Generated(settings) => HubModel::with_plaza(
                        &messages,
                        &captured.map_stubs(),
                        loaded_columns.as_ref().filter(|_| config.world.map_stream),
                        settings,
                        stamp.as_ref(),
                    )
                    .map(|model| {
                        let grown = decorations.as_ref().ok().and_then(Option::as_deref);
                        model.with_hub_decorations(grown)
                    }),
                };
                match model {
                    Ok(columns) => {
                        if config.world.map_stream {
                            let _ = writeln!(
                                report,
                                "map streaming: on, radius {} blocks; {}",
                                config.world.map_stream_radius,
                                columns.summary()
                            );
                        } else if beyond.is_generated() {
                            let _ = writeln!(report, "the hub's ground: {}", columns.summary());
                        }
                        let _ = writeln!(
                            report,
                            "the hub's official protection: {}; with `trvctl world protection \
                             <hub> off` or `!protection off` the columns go out opened",
                            columns.protection()
                        );
                        for warning in plaza_warnings(&columns.summary()) {
                            let _ = writeln!(report, "warning: {warning}");
                        }
                        if let (Some(_), Some(content)) = (&stamp, &content) {
                            plaza_terrain = columns.terrain(&content.blocks).ok();
                        }
                    }
                    Err(error) if config.world.map_stream => {
                        problem(&mut report, format!("world.map_stream: {error}"));
                    }
                    Err(error) => {
                        let _ = writeln!(
                            report,
                            "the entry's map columns are not used ({error}): the hub's terrain \
                             stays flat"
                        );
                    }
                }
            }
        }
        Err(error) => problem(&mut report, StartupError::EntryContent(error).to_string()),
    }
    // Only when the entry file loaded: a file that did not load is reported above. On the
    // placeholder content this says that the builder needs the install.
    if let Some(captured) = &loaded_entry {
        let placeholder = tables::placeholder();
        let content = content.as_ref().unwrap_or(&placeholder);
        match load_hub_entry(&config, captured, content, &install) {
            Ok(hub_entry) => {
                let _ = writeln!(
                    report,
                    "players: built by trvd from the game's data ({} classes, base stats {}); \
                     a new player owns {} only",
                    CLASS_NUMBERS.len(),
                    base_stats_source(&config),
                    config.world.starter_class
                );
                // Whether the file's CraftingSpeed is trvd's 100, not its value.
                if config.world.base_stats.is_some() {
                    let speed =
                        hub_entry.players().stats().0[libretrv_world::stats::CRAFTING_SPEED];
                    let normal = (speed - 100.0).abs() < f32::EPSILON;
                    let normal = if normal { "yes" } else { "no" };
                    let _ = writeln!(
                        report,
                        "base stats: crafts take their recipes' time, a Patron's half of it \
                         (CraftingSpeed 100): {normal}"
                    );
                }
                let _ = writeln!(report, "hub entry: {}", hub_entry.summary());
                if let (Some(plaza), Some(stamp), Some(terrain)) =
                    (&hub_plaza, &stamp, &plaza_terrain)
                {
                    let (on, placement) = crate::world::columns::stand_on_plaza(
                        &hub_entry,
                        stamp,
                        terrain,
                        &plaza.known,
                    );
                    let _ = writeln!(
                        report,
                        "hub entry on the plaza: {}; {placement}",
                        on.summary()
                    );
                    if !placement.spawn_stands {
                        problem(
                            &mut report,
                            "the hub entry's spawn point does not stand on the plaza blueprint's \
                             floor"
                                .to_owned(),
                        );
                    }
                }
            }
            Err(error) => problem(&mut report, error.to_string()),
        }
    }
    if !config.world.map_stream {
        let _ = writeln!(report, "map streaming: off (world.map_stream)");
    }

    match content.as_ref().map(|content| load_mobs(&config, content)) {
        Some(None) => {
            let _ = writeln!(
                report,
                "mobs: none on the placeholder content (!spawn builds mobs from the install's \
                 prefabs)"
            );
        }
        Some(Some(mobs)) => {
            let _ = writeln!(
                report,
                "mobs: !spawn builds {} from the install's prefabs",
                mob_names(&mobs)
            );
            for (mob, refusal) in mobs.refused() {
                let _ = writeln!(
                    report,
                    "warning: mob {}: {refusal}; !spawn refuses it",
                    mob.name
                );
            }
        }
        // The world content's problem is reported above.
        None => {}
    }
    // The adventure worlds' decorations and dungeon kits, read as startup reads them: a folder
    // startup would stop at (world.props, world.dungeons, world.dungeon_archive, world.lairs) is
    // a problem here too. Nothing to read on the placeholder content.
    match decorations {
        Ok(Some(_)) => {
            let _ = writeln!(report, "the adventure worlds' decorations: read");
        }
        Ok(None) => {}
        Err(error) => problem(&mut report, error.to_string()),
    }
    match load_dungeons(&config, &install) {
        Ok(Some(kits)) => {
            let _ = writeln!(
                report,
                "the adventure worlds' dungeon kits: {}",
                kits.list().len()
            );
        }
        Ok(None) => {}
        Err(error) => problem(&mut report, error.to_string()),
    }
    match load_delves(&config) {
        Ok(Some(rooms)) => {
            let counts: Vec<String> = (rooms.sets().iter())
                .map(|set| format!("{} {}", set.key, set.templates().len()))
                .collect();
            let _ = writeln!(report, "the delves' rooms: {}", counts.join(", "));
        }
        Ok(None) => {
            let _ = writeln!(
                report,
                "the delves' rooms: trvd's own box rooms (no archive)"
            );
        }
        Err(error) => problem(&mut report, error.to_string()),
    }
    if let Some(path) = &config.world.store {
        match load_store(&config) {
            Ok(_) => {
                let _ = writeln!(report, "store file {}: read", path.display());
            }
            Err(error) => problem(&mut report, error.to_string()),
        }
    }

    match check_store_path(&config.store.db_path) {
        Ok(text) => {
            let _ = writeln!(report, "store {}: {text}", config.store.db_path.display());
        }
        Err(text) => problem(
            &mut report,
            format!("store.db_path {}: {text}", config.store.db_path.display()),
        ),
    }

    match &config.admin.group {
        None => {
            let _ = writeln!(
                report,
                "admin socket {}: no admin group (root and trvd's user only)",
                config.admin.socket.display()
            );
        }
        Some(group) => match libretrv_admin::access::group_id_by_name(group) {
            Ok(Some(gid)) => {
                let _ = writeln!(
                    report,
                    "admin socket {}: group {group} (gid {gid})",
                    config.admin.socket.display()
                );
            }
            Ok(None) => problem(
                &mut report,
                format!("admin.group: no group named {group:?} (deploy/sysusers.d creates it)"),
            ),
            Err(error) => problem(&mut report, format!("admin.group: /etc/group: {error}")),
        },
    }
    match &config.admin.mod_group {
        None => {
            let _ = writeln!(report, "moderator socket: none (admin.mod_group is null)");
        }
        Some(group) => match libretrv_admin::access::group_id_by_name(group) {
            Ok(Some(gid)) => {
                let _ = writeln!(
                    report,
                    "moderator socket {}: group {group} (gid {gid})",
                    config.admin.mod_socket.display()
                );
            }
            Ok(None) => problem(
                &mut report,
                format!("admin.mod_group: no group named {group:?}"),
            ),
            Err(error) => problem(&mut report, format!("admin.mod_group: /etc/group: {error}")),
        },
    }
    if !config.admin.moderators.is_empty() {
        let ids: Vec<String> = (config.admin.moderators.iter())
            .map(ToString::to_string)
            .collect();
        let _ = writeln!(
            report,
            "moderation chat commands: on for local accounts {}",
            ids.join(", ")
        );
    }
    if config.admin.chat_accounts.is_empty() {
        let _ = writeln!(report, "chat commands: off (admin.chat_accounts is empty)");
    } else {
        let ids: Vec<String> = config
            .admin
            .chat_accounts
            .iter()
            .map(ToString::to_string)
            .collect();
        let _ = writeln!(
            report,
            "chat commands: on for local accounts {} (each must be allowed; `trvctl account \
             list` shows the ids)",
            ids.join(", ")
        );
    }

    let as_addrs: Vec<String> = config
        .listen
        .as_addrs
        .iter()
        .map(ToString::to_string)
        .collect();
    let world_ips: Vec<String> = config
        .listen
        .world
        .iter()
        .map(ToString::to_string)
        .collect();
    let _ = writeln!(
        report,
        "listen: AS {}; worlds on {}, a port each from {} up; world assignment address {}",
        as_addrs.join(", "),
        world_ips.join(", "),
        config.world.port_base,
        config.world.public_world_address
    );
    let cidrs: Vec<String> = config
        .access
        .allowed_cidrs
        .iter()
        .map(ToString::to_string)
        .collect();
    let _ = writeln!(report, "access: {}", cidrs.join(", "));
    let _ = writeln!(
        report,
        "limits: {} connections per address, client frames up to {} bytes ({} before login), {} \
         anomalies, {} pending logins; timeouts: login {} s, idle {}, dead peer {} s, AS \
         keepalive {} s, world login {} s",
        config.limits.connections_per_ip,
        config.limits.max_client_frame,
        config.limits.max_login_frame,
        config.limits.max_anomalies,
        config.limits.pending_logins,
        config.timeouts.login,
        if config.timeouts.idle == 0 {
            "off".to_owned()
        } else {
            format!("{} s", config.timeouts.idle)
        },
        config.timeouts.dead_peer,
        config.timeouts.keepalive,
        config.timeouts.world_login
    );
    let _ = writeln!(
        report,
        "import relay: not in this build ({} relay.upstream_as entries ignored); first entrances \
         need `trvctl import skip`",
        config.relay.upstream_as.len()
    );
    match problems {
        0 => {
            let _ = writeln!(report, "result: ok");
        }
        1 => {
            let _ = writeln!(report, "result: 1 problem");
        }
        n => {
            let _ = writeln!(report, "result: {n} problems");
        }
    }
    let _ = out.write_all(report.as_bytes());
    problems == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_soft_open_file_limit_is_raised_to_the_hard_one() {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let limit = getrlimit(Resource::Nofile);
        // One under the hard limit, so that there is something to raise (and nothing the other
        // tests of this process could miss).
        if let Some(hard) = limit.maximum {
            let lowered = Rlimit {
                current: Some(hard - 1),
                maximum: Some(hard),
            };
            setrlimit(Resource::Nofile, lowered).unwrap();
        }
        assert_eq!(raise_open_files().unwrap(), limit.maximum);
        assert_eq!(getrlimit(Resource::Nofile).current, limit.maximum);
    }

    #[test]
    fn store_path_checks() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("trvd.db");
        assert!(
            check_store_path(&missing)
                .unwrap()
                .starts_with("will be created")
        );
        std::fs::write(&missing, b"").unwrap();
        std::fs::set_permissions(&missing, std::fs::Permissions::from_mode(0o644)).unwrap();
        let text = check_store_path(&missing).unwrap();
        assert!(
            text.contains("mode 644") && text.contains("warning"),
            "{text}"
        );
        assert!(check_store_path(dir.path()).is_err());
        assert!(check_store_path(&dir.path().join("no/such/dir/trvd.db")).is_err());
    }

    #[test]
    fn entry_content_mode_warnings_name_open_files_and_directories() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let file = dir.path().join("entry.jsonl");
        std::fs::write(&file, b"").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(entry_content_mode_warnings(&file).is_empty());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        let warnings = entry_content_mode_warnings(&file);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("mode 640"), "{warnings:?}");
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let warnings = entry_content_mode_warnings(&file);
        assert_eq!(warnings.len(), 2);
        assert!(
            warnings[1].contains("directory has mode 755"),
            "{warnings:?}"
        );
    }
}
