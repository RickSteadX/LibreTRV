//! The binary's startup path and `troved check-config`.
//!
//! 1. Fingerprint the install (`manifest.txt` version and the sha256 of `Trove_x64.exe`,
//!    trove-content).
//! 2. Load the protocol profiles and schema sets (trove-schema) and select the profile matching
//!    both the manifest version and the exe digest; without one troved refuses to start and
//!    says how to add a profile (protocol/README.md, "Migrating after a client patch").
//! 3. Read the framing key and IV from the install at the profile's offsets, both digests
//!    checked (trove_codec::load_framing_keys). Only if that fails, try the `*.yaml` key files
//!    in `protocol.secrets_dir` and keep the first whose digests match the profile.
//! 4. Read the block palette and the class table the worlds need, from the install unless
//!    `world.content` names the placeholder ([`crate::world::tables`]).
//!
//! Nothing here prints or logs key bytes, ticket data or account identifiers.

use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tracing::{info, warn};
use trove_content::BuildFingerprint;
use trove_frame::FramingKeys;
use trove_schema::{Catalog, Profile, SchemaSet};
use trove_world::WorldContent;

use crate::config::{Config, ContentSource};
use crate::protocol;
use crate::world::tables;

/// The executable whose digest selects the profile.
const EXE: &str = "Trove_x64.exe";

/// Where the framing key and IV came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    /// Read from the install at the profile's offsets.
    Install,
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
    /// No profile describes the install's build.
    #[error(
        "no protocol profile for build {manifest_version} (Trove_x64.exe sha256 {exe_sha256}) in \
         {}; the client was probably patched: add protocol/profiles/{manifest_version}.yaml as \
         protocol/README.md (\"Migrating after a client patch\") describes, install it and restart",
        profiles_dir.display()
    )]
    NoProfile {
        /// The install's manifest version.
        manifest_version: String,
        /// The install's exe digest.
        exe_sha256: String,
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

/// Selects the profile matching both the manifest version and the exe digest, and checks that
/// its schema set loads and is the one this build implements.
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
    let Some(profile) = profiles
        .iter()
        .find(|profile| profile.manifest_version == fingerprint.manifest_version)
    else {
        return Err(StartupError::NoProfile {
            manifest_version: fingerprint.manifest_version.clone(),
            exe_sha256: digest,
            profiles_dir: config.protocol.profiles_dir.clone(),
        });
    };
    match profile.executables.get(EXE) {
        Some(expected) if expected.eq_ignore_ascii_case(&digest) => {}
        Some(expected) => {
            return Err(StartupError::ExeMismatch {
                build: profile.build.clone(),
                expected: expected.clone(),
                found: digest,
            });
        }
        None => {
            return Err(StartupError::ExeMismatch {
                build: profile.build.clone(),
                expected: format!("(none: the profile lists no {EXE})"),
                found: digest,
            });
        }
    }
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
    Ok(profile.clone())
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
    let install_error = match trove_codec::load_framing_keys(profile, &config.install.path) {
        Ok(material) => {
            return Ok((
                FramingKeys::new(material.key, material.iv),
                KeySource::Install,
            ));
        }
        Err(error) => error.to_string(),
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

/// Steps 1 to 4 of the module docs.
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
    Ok(Prepared {
        fingerprint,
        profile,
        keys,
        key_source,
        content,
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
                    match load_keys(&config, &profile) {
                        Err(error) => problem(&mut report, error.to_string()),
                        Ok((_keys, KeySource::Install)) => {
                            let _ = writeln!(
                                report,
                                "framing key and IV: read from the install at the profile's \
                                 offsets; both digests match"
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
         anomalies, {} pending logins; timeouts: login {} s, idle {}, dead peer {} s, keepalive \
         {} s, world login {} s",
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
}
