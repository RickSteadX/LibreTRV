//! The binary's startup path and `troved check-config`.
//!
//! 1. Fingerprint the install (`manifest.txt` version and the sha256 of `Trove_x64.exe`,
//!    trove-content).
//! 2. Load the protocol profiles and schema sets (trove-schema) and select the profile of the
//!    manifest version; troved refuses to start when that profile lists another exe digest. A
//!    build without a profile (a client patch) gets the newest profile, with the version check
//!    derived from its manifest version, and a warning that says how to add a profile
//!    (protocol/README.md, "Migrating after a client patch").
//! 3. Read the framing key and IV from the install at the profile's offsets, both digests
//!    checked (trove_codec::load_framing_keys). If the bytes moved, find them in the install by
//!    their digests (trove_codec::find_framing_keys). Only if that fails too, try the `*.yaml`
//!    key files in `protocol.secrets_dir` and keep the first whose digests match the profile.
//! 4. Read the block palette and the class table the worlds need, from the install unless
//!    `world.content` names the placeholder ([`crate::world::tables`]).
//! 5. Read the captured world-entry content `world.entry_content` names, if any
//!    ([`CapturedEntryContent`]); without it players get troved's minimal entry. With
//!    `world.profile_template`, read the template too ([`ProfileTemplate`]) and put the two
//!    together ([`AssembledEntryContent`]); [`check_entry_exposure`] decides whether the pair (or
//!    the entry alone) may be served on the configured listen addresses. With
//!    `world.component_stubs`, read the stubs too ([`ComponentStubs`]): the other players' view of
//!    each player takes them for the private components ([`crate::world::content::OtherView`]).
//! 6. Read the spawn templates `world.spawn_templates` names, if any ([`SpawnTemplates`]); without
//!    them an admin's `!spawn` answers that none are loaded.
//! 7. Read the product books `world.product_books` names ([`ProductBooks`]) and the class
//!    templates `world.class_templates` names ([`ClassTemplates`]), if any; without them the store
//!    answers product lists with an empty book and a class switch gets its reply alone.
//! 8. Read the captured map columns `world.map_columns` names, if any ([`CapturedColumns`]):
//!    streaming sends them past the entry's columns instead of the flat one, where they have one.
//!
//! With `world.map_stream`, the server reads the entry's map columns when it starts
//! ([`crate::world::columns`]) and refuses to start when they cannot be streamed from;
//! `check-config` reads them the same way, with the captured columns, and reports what it found,
//! the official protection the hub's columns carry among it (what `trovectl world protection`
//! opens, by counts).
//!
//! Nothing here prints or logs key bytes, ticket data or account identifiers; the entry content
//! (it holds a player's profile), the profile template and the spawn templates are described by
//! counts only.

use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tracing::{info, warn};
use trove_codec::FoundOffsets;
use trove_content::{BuildFingerprint, Install};
use trove_frame::FramingKeys;
use trove_schema::{Catalog, Confidence, Profile, SchemaSet, derive_version_check};
use trove_world::WorldContent;

use crate::config::{Config, ContentSource, PlayerSource};
use crate::protocol;
use crate::world::classes::CLASS_NUMBERS;
use crate::world::columns::{CapturedColumns, CapturedColumnsError, HubColumns};
use crate::world::content::{
    AssembledEntryContent, AssembledError, BaseStats, BuiltEntryContent, CapturedEntryContent,
    CapturedError, ClassTemplates, ClassTemplatesError, ComponentStubs, ComponentStubsError,
    PlayerBuilder, ProductBooks, ProductBooksError, ProfileTemplate, ProfileTemplateError,
    SpawnTemplates, SpawnTemplatesError, WorldEntryContent,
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
    /// The captured world-entry content, when `world.entry_content` names one.
    pub entry_content: Option<Arc<CapturedEntryContent>>,
    /// The profile template, when `world.profile_template` names one.
    pub profile_template: Option<Arc<ProfileTemplate>>,
    /// The component stubs, when `world.component_stubs` names a file.
    pub component_stubs: Option<Arc<ComponentStubs>>,
    /// The entry content and the profile template together (with the stubs, when given), when
    /// both are configured.
    pub assembled: Option<Arc<AssembledEntryContent>>,
    /// The entry content with players built by troved, with `world.player: built`.
    pub built: Option<Arc<BuiltEntryContent>>,
    /// The spawn templates, when `world.spawn_templates` names a file.
    pub spawn_templates: Option<Arc<SpawnTemplates>>,
    /// The store's product books, when `world.product_books` names a file.
    pub product_books: Option<Arc<ProductBooks>>,
    /// The class templates, when `world.class_templates` names a file.
    pub class_templates: Option<Arc<ClassTemplates>>,
    /// The captured map columns past the entry's, when `world.map_columns` names a file.
    pub map_columns: Option<Arc<CapturedColumns>>,
}

impl Prepared {
    /// What players get when they enter a world: the built entry with `world.player: built`, the
    /// assembled entry when a profile template is configured, else the captured entry; `None` for
    /// troved's minimal entry.
    #[must_use]
    pub fn world_entry(&self) -> Option<Arc<dyn WorldEntryContent>> {
        if let Some(built) = &self.built {
            return Some(Arc::clone(built) as Arc<dyn WorldEntryContent>);
        }
        match (&self.assembled, &self.entry_content) {
            (Some(assembled), _) => Some(Arc::clone(assembled) as Arc<dyn WorldEntryContent>),
            (None, Some(captured)) => Some(Arc::clone(captured) as Arc<dyn WorldEntryContent>),
            (None, None) => None,
        }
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
            .field("profile_template", &self.profile_template)
            .field("component_stubs", &self.component_stubs)
            .field("spawn_templates", &self.spawn_templates)
            .field("product_books", &self.product_books)
            .field("class_templates", &self.class_templates)
            .field("map_columns", &self.map_columns)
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
        source: trove_content::Error,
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
        "protocol profile {build} speaks schema set {set}, but this troved is written against {}; \
         it needs regenerated message types (cargo xtask gen-proto) and a review of troved's \
         protocol module",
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
    /// The world-entry content file could not be used.
    #[error("world.entry_content: {0}; remove the key to use the minimal entry")]
    EntryContent(#[source] CapturedError),
    /// The profile template could not be used.
    #[error(
        "world.profile_template: {0}; write it again with trovecap profile-template, or remove \
         the key"
    )]
    ProfileTemplate(#[source] ProfileTemplateError),
    /// The component stub file could not be used.
    #[error(
        "world.component_stubs: {0}; write it again with trovecap entity-census, or remove the key"
    )]
    ComponentStubs(#[source] ComponentStubsError),
    /// The entry content, the profile template and the listen addresses do not go together
    /// ([`check_entry_exposure`]).
    #[error("{key}: {reason}")]
    EntryExposure {
        /// The configuration key to change.
        key: &'static str,
        /// Why (fixed text and addresses).
        reason: String,
    },
    /// The player builder could not load its game data (`world.player: built`).
    #[error("world.player: built: {0}")]
    PlayerBuilder(String),
    /// The spawn template file could not be used.
    #[error(
        "world.spawn_templates: {0}; write it again with trovecap spawn-templates, or remove the key"
    )]
    SpawnTemplates(#[source] SpawnTemplatesError),
    /// The product-book file could not be used.
    #[error(
        "world.product_books: {0}; write it again with trovecap product-books, or remove the key"
    )]
    ProductBooks(#[source] ProductBooksError),
    /// The class-template file could not be used.
    #[error(
        "world.class_templates: {0}; write it again with trovecap class-templates, or remove the \
         key"
    )]
    ClassTemplates(#[source] ClassTemplatesError),
    /// The captured map-column file could not be used.
    #[error("world.map_columns: {0}; write it again with trovecap map-columns, or remove the key")]
    MapColumns(#[source] CapturedColumnsError),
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
/// digest, else the newest profile with its version check derived from the manifest version (a
/// patch that keeps the protocol needs no new profile; the key and IV are found by their
/// digests), and checks that its schema set loads and is the one this build implements.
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
            build: profile.build.clone(),
            set: profile.schema_set.clone(),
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
    let at_offsets = match trove_codec::load_framing_keys(profile, &config.install.path) {
        Ok(material) => {
            return Ok((
                FramingKeys::new(material.key, material.iv),
                KeySource::Install,
            ));
        }
        Err(error) => error.to_string(),
    };
    let install_error = match trove_codec::find_framing_keys(profile, &config.install.path) {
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
                match trove_codec::load_framing_keys_from_secrets(&path) {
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

/// Step 4: the world content `world.content` names.
///
/// # Errors
///
/// [`StartupError::Content`].
pub fn load_world_content(config: &Config) -> Result<Arc<WorldContent>, StartupError> {
    let content = config.world.content;
    tables::load(content, &config.install.path).map_err(|error| StartupError::Content {
        content,
        error: error.to_string(),
    })
}

/// Step 5: the captured world-entry content `world.entry_content` names, if any.
///
/// # Errors
///
/// [`StartupError::EntryContent`].
pub fn load_entry_content(
    config: &Config,
) -> Result<Option<Arc<CapturedEntryContent>>, StartupError> {
    config
        .world
        .entry_content
        .as_deref()
        .map(|path| {
            CapturedEntryContent::load(path)
                .map(Arc::new)
                .map_err(StartupError::EntryContent)
        })
        .transpose()
}

/// Step 5: the profile template `world.profile_template` names, if any.
///
/// # Errors
///
/// [`StartupError::ProfileTemplate`].
pub fn load_profile_template(
    config: &Config,
) -> Result<Option<Arc<ProfileTemplate>>, StartupError> {
    config
        .world
        .profile_template
        .as_deref()
        .map(|path| {
            ProfileTemplate::load(path)
                .map(Arc::new)
                .map_err(StartupError::ProfileTemplate)
        })
        .transpose()
}

/// Step 5: the component stubs `world.component_stubs` names, if any.
///
/// # Errors
///
/// [`StartupError::ComponentStubs`].
pub fn load_component_stubs(config: &Config) -> Result<Option<Arc<ComponentStubs>>, StartupError> {
    config
        .world
        .component_stubs
        .as_deref()
        .map(|path| {
            ComponentStubs::load(path)
                .map(Arc::new)
                .map_err(StartupError::ComponentStubs)
        })
        .transpose()
}

/// Step 5, with `world.player: built`: the shared entry file with players built from the install's
/// class and skin files ([`BuiltEntryContent`]); `None` for `world.player: template`. Nothing of a
/// captured profile reaches a player, so no listen address is refused.
///
/// # Errors
///
/// [`StartupError::EntryExposure`] for a missing or `troveps-world-entry/1` entry file;
/// [`StartupError::PlayerBuilder`] when the install lacks a class or skin file.
pub fn load_built_entry(
    config: &Config,
    captured: Option<&Arc<CapturedEntryContent>>,
) -> Result<Option<Arc<BuiltEntryContent>>, StartupError> {
    if config.world.player != PlayerSource::Built {
        return Ok(None);
    }
    let Some(captured) = captured else {
        return Err(StartupError::EntryExposure {
            key: "world.entry_content",
            reason: "world.player: built needs the troveps-world-entry/2 file".to_owned(),
        });
    };
    let stem = config
        .world
        .starter_class
        .as_deref()
        .unwrap_or(DEFAULT_STARTER_CLASS);
    let starter = CLASS_NUMBERS
        .iter()
        .find(|(_, known)| *known == stem)
        .map(|(number, _)| *number)
        .ok_or_else(|| StartupError::PlayerBuilder(format!("no class file stem {stem:?}")))?;
    let install = Install::open(&config.install.path)
        .map_err(|error| StartupError::PlayerBuilder(error.to_string()))?;
    let players = PlayerBuilder::load(&install, BaseStats::troved())
        .map_err(|error| StartupError::PlayerBuilder(error.to_string()))?;
    BuiltEntryContent::new(Arc::clone(captured), Arc::new(players), starter)
        .map(|built| Some(Arc::new(built)))
        .map_err(|error| StartupError::EntryExposure {
            key: "world.entry_content",
            reason: error.to_string(),
        })
}

/// The class a built player starts in when `world.starter_class` is absent.
pub const DEFAULT_STARTER_CLASS: &str = "knight";

/// Step 5: whether the entry content and the profile template may be served on the configured
/// listen addresses, and the two put together when both are there, the others' view cut to
/// `stubs` when given.
///
/// - A `troveps-world-entry/1` file carries its owner's whole profile, which every player who
///   enters gets: with a template it is refused, and without one every listen address must be on
///   loopback (`config.rs` checks that before anything is read, with the same message).
/// - A `troveps-world-entry/2` file has no own entity: it needs the template written beside it
///   (their captured own entity ids must agree).
/// - Other addresses than loopback need the `/2` file and a template whose meta record says
///   `scrubbed: true`; a `--keep` variant keeps parts of the owner's profile.
///
/// # Errors
///
/// [`StartupError::EntryExposure`] naming the key to change.
pub fn check_entry_exposure(
    config: &Config,
    captured: Option<&Arc<CapturedEntryContent>>,
    template: Option<&Arc<ProfileTemplate>>,
    stubs: Option<&ComponentStubs>,
) -> Result<Option<Arc<AssembledEntryContent>>, StartupError> {
    let refuse = |key, reason: String| StartupError::EntryExposure { key, reason };
    let open = config.non_loopback_listen();
    match (captured, template) {
        (None, _) => Ok(None),
        (Some(captured), None) => {
            if captured.is_shared() {
                return Err(refuse(
                    "world.entry_content",
                    "a troveps-world-entry/2 file has no own entity; set \
                     world.profile_template to the template trovecap profile-template wrote \
                     beside it"
                        .to_owned(),
                ));
            }
            if !open.is_empty() {
                return Err(refuse(
                    "world.entry_content",
                    format!(
                        "needs every listen address on loopback (not {}): the file holds its \
                         owner's profile, which every player who enters gets",
                        open.join(", ")
                    ),
                ));
            }
            Ok(None)
        }
        (Some(captured), Some(template)) => {
            let key_of = |error: &AssembledError| match error {
                AssembledError::NotShared => "world.entry_content",
                AssembledError::Mismatch | AssembledError::Others(_) => "world.profile_template",
            };
            let mut assembled =
                AssembledEntryContent::new(Arc::clone(captured), Arc::clone(template))
                    .map_err(|error| refuse(key_of(&error), error.to_string()))?;
            if let Some(stubs) = stubs {
                assembled = assembled
                    .with_stubs(stubs)
                    .map_err(|error| refuse(key_of(&error), error.to_string()))?;
            }
            if !template.is_scrubbed() && !open.is_empty() {
                return Err(refuse(
                    "world.profile_template",
                    format!(
                        "needs every listen address on loopback (not {}): the template was \
                         written with --keep (scrubbed: false) and keeps parts of its owner's \
                         profile",
                        open.join(", ")
                    ),
                ));
            }
            Ok(Some(Arc::new(assembled)))
        }
    }
}

/// Step 6: the spawn templates `world.spawn_templates` names, if any.
///
/// # Errors
///
/// [`StartupError::SpawnTemplates`].
pub fn load_spawn_templates(config: &Config) -> Result<Option<Arc<SpawnTemplates>>, StartupError> {
    config
        .world
        .spawn_templates
        .as_deref()
        .map(|path| {
            SpawnTemplates::load(path)
                .map(Arc::new)
                .map_err(StartupError::SpawnTemplates)
        })
        .transpose()
}

/// Step 7: the product books `world.product_books` names, if any.
///
/// # Errors
///
/// [`StartupError::ProductBooks`].
pub fn load_product_books(config: &Config) -> Result<Option<Arc<ProductBooks>>, StartupError> {
    config
        .world
        .product_books
        .as_deref()
        .map(|path| {
            ProductBooks::load(path)
                .map(Arc::new)
                .map_err(StartupError::ProductBooks)
        })
        .transpose()
}

/// Step 7: the class templates `world.class_templates` names, if any.
///
/// # Errors
///
/// [`StartupError::ClassTemplates`].
pub fn load_class_templates(config: &Config) -> Result<Option<Arc<ClassTemplates>>, StartupError> {
    config
        .world
        .class_templates
        .as_deref()
        .map(|path| {
            ClassTemplates::load(path)
                .map(Arc::new)
                .map_err(StartupError::ClassTemplates)
        })
        .transpose()
}

/// Step 8: the captured map columns `world.map_columns` names, if any.
///
/// # Errors
///
/// [`StartupError::MapColumns`].
pub fn load_map_columns(config: &Config) -> Result<Option<Arc<CapturedColumns>>, StartupError> {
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

/// What startup and `check-config` note about the modes of the captured map-column file and its
/// directory.
fn map_columns_mode_warnings(path: &Path) -> Vec<String> {
    content_mode_warnings("world.map_columns", path, "it comes from a private capture")
}

/// The `!spawn` names whose template `templates` holds, and those whose it does not.
fn mobs_with_templates(templates: &SpawnTemplates) -> (Vec<&'static str>, Vec<&'static str>) {
    let (with, without): (Vec<&protocol::Mob>, Vec<&protocol::Mob>) = protocol::mobs()
        .iter()
        .partition(|mob| mob.templates.iter().any(|path| templates.contains(path)));
    let names = |mobs: Vec<&protocol::Mob>| mobs.into_iter().map(|mob| mob.name).collect();
    (names(with), names(without))
}

/// What startup and `check-config` note about the modes of the entry content file and its
/// directory: the file holds a player's profile.
fn entry_content_mode_warnings(path: &Path) -> Vec<String> {
    content_mode_warnings("world.entry_content", path, "it holds a player's profile")
}

/// What startup and `check-config` note about the modes of the profile template and its
/// directory: the template is derived from a player's profile.
fn profile_template_mode_warnings(path: &Path) -> Vec<String> {
    content_mode_warnings(
        "world.profile_template",
        path,
        "it holds data derived from a player's profile",
    )
}

/// What startup and `check-config` note about the modes of the component stub file and its
/// directory: the stubs come from private captures.
fn component_stubs_mode_warnings(path: &Path) -> Vec<String> {
    content_mode_warnings(
        "world.component_stubs",
        path,
        "it holds component bodies of private captures",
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
            "{key} {}: mode {mode:03o}, group or others can read it, and {holds} (trovecap \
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
            "{key} {}: its directory has mode {mode:03o}, group or others can open it (trovecap \
             makes it 0700)",
            path.display()
        ));
    }
    warnings
}

/// Steps 1 to 5 of the module docs.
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
    let content = load_world_content(config)?;
    if config.world.content == ContentSource::Placeholder {
        warn!("world.content is the placeholder: never for play, see deploy/troved.example.yaml");
    }
    info!(
        source = %config.world.content,
        classes = content.classes.len(),
        blocks = content.blocks.len(),
        "world content loaded"
    );
    let map_columns = load_map_columns(config)?;
    let mut entry_content = load_entry_content(config)?;
    if let Some(captured) = entry_content.as_mut().and_then(Arc::get_mut) {
        match captured.fill_manifest(map_columns.as_deref()) {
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
    }
    match (&entry_content, &config.world.entry_content) {
        (Some(captured), Some(path)) => {
            info!(
                file = %path.display(),
                summary = %captured.summary(),
                "captured world-entry content loaded"
            );
            for warning in entry_content_mode_warnings(path) {
                warn!("{warning}");
            }
        }
        _ => info!("world entry: troved's minimal content (no world.entry_content)"),
    }
    let profile_template = load_profile_template(config)?;
    if let (Some(template), Some(path)) = (&profile_template, &config.world.profile_template) {
        info!(
            file = %path.display(),
            summary = %template.summary(),
            "profile template loaded: every player's own entity is rendered from it"
        );
        if !template.is_scrubbed() {
            warn!(
                "the profile template is a --keep variant (scrubbed: false): it keeps parts of \
                 its owner's profile, so troved serves it on loopback only"
            );
        }
        for warning in profile_template_mode_warnings(path) {
            warn!("{warning}");
        }
    }
    let component_stubs = load_component_stubs(config)?;
    if let (Some(stubs), Some(path)) = (&component_stubs, &config.world.component_stubs) {
        info!(
            file = %path.display(),
            summary = %stubs.summary(),
            "component stubs loaded: the other players' view of each player takes them"
        );
        for warning in component_stubs_mode_warnings(path) {
            warn!("{warning}");
        }
    }
    let built = load_built_entry(config, entry_content.as_ref())?;
    if let Some(built) = &built {
        info!(
            classes = CLASS_NUMBERS.len(),
            stats = ?built.players().stats(),
            "players are built by troved from the game's data (world.player: built)"
        );
    }
    let assembled = if built.is_some() {
        None
    } else {
        check_entry_exposure(
            config,
            entry_content.as_ref(),
            profile_template.as_ref(),
            component_stubs.as_deref(),
        )?
    };
    if let Some(assembled) = &assembled {
        info!(
            summary = %assembled.others().summary(),
            "the other players see each player through the generic profile"
        );
    }
    let spawn_templates = load_spawn_templates(config)?;
    if let (Some(templates), Some(path)) = (&spawn_templates, &config.world.spawn_templates) {
        let (with, without) = mobs_with_templates(templates);
        info!(
            file = %path.display(),
            summary = %templates.summary(),
            mobs = %with.join(", "),
            without = %without.join(", "),
            "spawn templates loaded"
        );
    }
    let product_books = load_product_books(config)?;
    if let (Some(books), Some(path)) = (&product_books, &config.world.product_books) {
        info!(
            file = %path.display(),
            summary = %books.summary(),
            "product books loaded"
        );
        for warning in content_mode_warnings(
            "world.product_books",
            path,
            "it comes from a private capture",
        ) {
            warn!("{warning}");
        }
    }
    let class_templates = load_class_templates(config)?;
    if let (Some(templates), Some(path)) = (&class_templates, &config.world.class_templates) {
        info!(
            file = %path.display(),
            summary = %templates.summary(),
            "class templates loaded"
        );
        for warning in content_mode_warnings(
            "world.class_templates",
            path,
            "it holds data derived from a player's captured updates",
        ) {
            warn!("{warning}");
        }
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
    Ok(Prepared {
        fingerprint,
        profile,
        keys,
        key_source,
        content,
        entry_content,
        profile_template,
        component_stubs,
        assembled,
        built,
        spawn_templates,
        product_books,
        class_templates,
        map_columns,
    })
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

/// `troved check-config`: validates the configuration, the install fingerprint, the profile
/// match, the key digests and the store path, and prints a summary without secrets to `out`.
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

    match load_world_content(&config) {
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
        }
        Err(error) => problem(&mut report, error.to_string()),
    }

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
    match config.world.entry_content.as_deref() {
        None => {
            let _ = writeln!(
                report,
                "world entry content: minimal (built in; world.entry_content names no file)"
            );
        }
        Some(path) => match CapturedEntryContent::load(path) {
            Ok(mut captured) => {
                let filled = captured.fill_manifest(loaded_columns.as_ref());
                let captured = Arc::new(captured);
                loaded_entry = Some(Arc::clone(&captured));
                let _ = writeln!(
                    report,
                    "world entry content {}: {}",
                    path.display(),
                    captured.summary()
                );
                match filled {
                    (0, 0) => {}
                    (added, 0) => {
                        let _ = writeln!(
                            report,
                            "the entry's column manifest lists {added} columns the entry lacks: \
                             taken from world.map_columns"
                        );
                    }
                    (added, missing) => problem(
                        &mut report,
                        format!(
                            "the entry's column manifest lists {missing} columns neither the entry \
                             nor world.map_columns has ({added} taken from world.map_columns): the \
                             client waits for them at \"Entering World\""
                        ),
                    ),
                }
                for warning in entry_content_mode_warnings(path) {
                    let _ = writeln!(report, "warning: {warning}");
                }
                let messages = captured.map_columns();
                if config.world.map_stream || !messages.is_empty() {
                    match HubColumns::from_entry(&messages) {
                        Ok(mut columns) => {
                            if config.world.map_stream {
                                if let Some(extra) = &loaded_columns {
                                    columns.add_captured(extra);
                                }
                                let _ = writeln!(
                                    report,
                                    "map streaming: on, radius {} blocks, unloading {}; {}",
                                    config.world.map_stream_radius,
                                    if config.world.map_unload { "on" } else { "off" },
                                    columns.summary()
                                );
                            }
                            let _ = writeln!(
                                report,
                                "the hub's official protection: {}; with `trovectl world \
                                 protection <hub> off` or `!protection off` the columns go out \
                                 opened",
                                columns.protection()
                            );
                        }
                        Err(error) if config.world.map_stream => {
                            problem(&mut report, format!("world.map_stream: {error}"));
                        }
                        Err(error) => {
                            let _ = writeln!(
                                report,
                                "the entry's map columns are not used ({error}): the hub's \
                                 terrain stays flat"
                            );
                        }
                    }
                }
            }
            Err(error) => problem(&mut report, StartupError::EntryContent(error).to_string()),
        },
    }
    let mut loaded_template = None;
    match config.world.profile_template.as_deref() {
        None => {
            let _ = writeln!(
                report,
                "profile template: none (world.profile_template names no file; the entry is sent \
                 as it is, and every class is available)"
            );
        }
        Some(path) => match ProfileTemplate::load(path) {
            Ok(template) => {
                let _ = writeln!(
                    report,
                    "profile template {}: {}",
                    path.display(),
                    template.summary()
                );
                for warning in profile_template_mode_warnings(path) {
                    let _ = writeln!(report, "warning: {warning}");
                }
                loaded_template = Some(Arc::new(template));
            }
            Err(error) => problem(
                &mut report,
                StartupError::ProfileTemplate(error).to_string(),
            ),
        },
    }
    let mut loaded_stubs = None;
    match config.world.component_stubs.as_deref() {
        None if config.world.profile_template.is_some() => {
            let _ = writeln!(
                report,
                "component stubs: none (world.component_stubs names no file; the other players \
                 see each player's whole template form)"
            );
        }
        None => {}
        Some(path) => match ComponentStubs::load(path) {
            Ok(stubs) => {
                let _ = writeln!(
                    report,
                    "component stubs {}: {}",
                    path.display(),
                    stubs.summary()
                );
                for warning in component_stubs_mode_warnings(path) {
                    let _ = writeln!(report, "warning: {warning}");
                }
                loaded_stubs = Some(stubs);
            }
            Err(error) => problem(&mut report, StartupError::ComponentStubs(error).to_string()),
        },
    }
    // Only when what is configured loaded: a file that did not load is reported above.
    let entry_loaded = config.world.entry_content.is_none() || loaded_entry.is_some();
    let template_loaded = config.world.profile_template.is_none() || loaded_template.is_some();
    let stubs_loaded = config.world.component_stubs.is_none() || loaded_stubs.is_some();
    if entry_loaded && config.world.player == PlayerSource::Built {
        match load_built_entry(&config, loaded_entry.as_ref()) {
            Ok(Some(built)) => {
                let _ = writeln!(
                    report,
                    "players: built by troved from the game's data ({} classes, base stats {:?}); \
                     a new player owns {} only",
                    CLASS_NUMBERS.len(),
                    built.players().stats(),
                    config
                        .world
                        .starter_class
                        .as_deref()
                        .unwrap_or(DEFAULT_STARTER_CLASS)
                );
            }
            Ok(None) => {}
            Err(error) => problem(&mut report, error.to_string()),
        }
    } else if entry_loaded && template_loaded && stubs_loaded {
        match check_entry_exposure(
            &config,
            loaded_entry.as_ref(),
            loaded_template.as_ref(),
            loaded_stubs.as_ref(),
        ) {
            Ok(Some(assembled)) => {
                let _ = writeln!(
                    report,
                    "generic profile: on; every player's own entity is rendered from the \
                     template, and a new player owns its starter class only"
                );
                let _ = writeln!(report, "other players: {}", assembled.others().summary());
            }
            Ok(None) => {}
            Err(error) => problem(&mut report, error.to_string()),
        }
    }
    if !config.world.map_stream {
        let _ = writeln!(report, "map streaming: off (world.map_stream)");
    }

    match config.world.spawn_templates.as_deref() {
        None => {
            let _ = writeln!(
                report,
                "spawn templates: none (world.spawn_templates names no file; !spawn answers that \
                 none are loaded)"
            );
        }
        Some(path) => match SpawnTemplates::load(path) {
            Ok(templates) => {
                let (with, without) = mobs_with_templates(&templates);
                let _ = writeln!(
                    report,
                    "spawn templates {}: {}; !spawn names with a template: {}; without: {}",
                    path.display(),
                    templates.summary(),
                    if with.is_empty() {
                        "none".to_owned()
                    } else {
                        with.join(", ")
                    },
                    if without.is_empty() {
                        "none".to_owned()
                    } else {
                        without.join(", ")
                    }
                );
            }
            Err(error) => problem(&mut report, StartupError::SpawnTemplates(error).to_string()),
        },
    }

    match config.world.product_books.as_deref() {
        None => {
            let _ = writeln!(
                report,
                "product books: none (world.product_books names no file; product lists get an \
                 empty book, purchases no answer)"
            );
        }
        Some(path) => match ProductBooks::load(path) {
            Ok(books) => {
                let _ = writeln!(
                    report,
                    "product books {}: {}",
                    path.display(),
                    books.summary()
                );
            }
            Err(error) => problem(&mut report, StartupError::ProductBooks(error).to_string()),
        },
    }
    match config.world.class_templates.as_deref() {
        None => {
            let _ = writeln!(
                report,
                "class templates: none (world.class_templates names no file; a class switch gets \
                 its reply alone)"
            );
        }
        Some(path) => match ClassTemplates::load(path) {
            Ok(templates) => {
                let _ = writeln!(
                    report,
                    "class templates {}: {}",
                    path.display(),
                    templates.summary()
                );
            }
            Err(error) => problem(&mut report, StartupError::ClassTemplates(error).to_string()),
        },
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
                "admin socket {}: no admin group (root and troved's user only)",
                config.admin.socket.display()
            );
        }
        Some(group) => match trove_admin::access::group_id_by_name(group) {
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
            "chat commands: on for local accounts {} (each must be allowed; `trovectl account \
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
        "listen: AS {}; worlds on {} ports {}-{}; world assignment address {}",
        as_addrs.join(", "),
        world_ips.join(", "),
        config.world.port_base,
        u32::from(config.world.port_base) + u32::from(config.world.port_count) - 1,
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
         need `trovectl import skip`",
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
    fn store_path_checks() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("troved.db");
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
        assert!(check_store_path(&dir.path().join("no/such/dir/troved.db")).is_err());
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
