//! Picking the build profile and loading the framing keys, the way troved does.
//!
//! From an install: fingerprint it with `trove-content` (manifest version and `Trove_x64.exe`
//! sha256), select the profile from `protocol/` with `trove-schema` (both lookups must name the
//! same profile), and read the key and IV at the profile's offsets with
//! `trove_codec::load_framing_keys`, which checks both digests. From a secrets directory: read
//! `framing-p1.yaml` with `trove_codec::load_framing_keys_from_secrets` and check it against the
//! profile's digests. Key bytes are never printed; only where they came from is reported.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use trove_codec::{FramingKeyMaterial, load_framing_keys, load_framing_keys_from_secrets};
use trove_content::BuildFingerprint;
use trove_frame::FramingKeys;
use trove_schema::{Catalog, Profile};

/// Name of the key file inside a secrets directory.
pub const KEYS_FILE: &str = "framing-p1.yaml";

/// Where the keys came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    /// Read from the install's exe at the profile's offsets.
    Install,
    /// Read from `<secrets>/framing-p1.yaml`.
    Secrets,
}

/// The profile and keys a run uses.
pub struct Loaded {
    /// The build profile.
    pub profile: Profile,
    /// The framing keys (redacted `Debug`, zeroed on drop).
    pub keys: FramingKeys,
    /// Where they came from.
    pub source: KeySource,
}

/// Where to look.
pub struct KeyArgs<'a> {
    /// The install's `Live` folder.
    pub install: Option<&'a Path>,
    /// The `protocol/` directory.
    pub protocol: &'a Path,
    /// A directory holding `framing-p1.yaml`.
    pub secrets: Option<&'a Path>,
    /// An explicit build id.
    pub build: Option<&'a str>,
}

/// Selects the profile and loads the keys.
///
/// # Errors
///
/// When no key source is given, the catalog does not load, no profile fits, or the keys do not
/// match the profile's digests. Messages name files and builds, never key bytes.
pub fn load(args: &KeyArgs<'_>) -> Result<Loaded> {
    if args.install.is_none() && args.secrets.is_none() {
        bail!(
            "no key source: pass --install DIR (the game's Live folder) or --secrets DIR (a \
             directory holding {KEYS_FILE})"
        );
    }
    let catalog = Catalog::load(args.protocol)
        .with_context(|| format!("loading the protocol catalog {}", args.protocol.display()))?;
    let profile = select_profile(&catalog, args)?.clone();
    let (material, source) = if let Some(dir) = args.secrets {
        let path: PathBuf = dir.join(KEYS_FILE);
        let material = load_framing_keys_from_secrets(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        material.verify(&profile.framing).with_context(|| {
            format!(
                "{} does not hold the key and IV of profile {}",
                path.display(),
                profile.build
            )
        })?;
        (material, KeySource::Secrets)
    } else if let Some(install) = args.install {
        let material = load_framing_keys(&profile, install).with_context(|| {
            format!(
                "reading the framing keys of profile {} from {}",
                profile.build,
                install.display()
            )
        })?;
        (material, KeySource::Install)
    } else {
        bail!("no key source");
    };
    Ok(Loaded {
        keys: keys_of(&material),
        profile,
        source,
    })
}

fn keys_of(material: &FramingKeyMaterial) -> FramingKeys {
    FramingKeys::new(material.key, material.iv)
}

fn select_profile<'c>(catalog: &'c Catalog, args: &KeyArgs<'_>) -> Result<&'c Profile> {
    if let Some(install) = args.install {
        let fingerprint = BuildFingerprint::from_install(install)
            .with_context(|| format!("fingerprinting the install {}", install.display()))?;
        let by_manifest = catalog
            .profile_by_manifest_version(&fingerprint.manifest_version)
            .with_context(|| {
                format!(
                    "no profile in {} for manifest version {} (add protocol/profiles/{}.yaml)",
                    args.protocol.display(),
                    fingerprint.manifest_version,
                    fingerprint.manifest_version
                )
            })?;
        let digest = fingerprint.exe_sha256.to_string();
        let by_exe = catalog
            .profile_by_exe_sha256(&digest)
            .with_context(|| format!("no profile lists Trove_x64.exe with sha256 {digest}"))?;
        ensure!(
            by_manifest.build == by_exe.build,
            "the install's manifest names profile {} but its exe matches profile {}",
            by_manifest.build,
            by_exe.build
        );
        if let Some(build) = args.build {
            ensure!(
                build == by_manifest.build,
                "--build {build} does not match the install's build {}",
                by_manifest.build
            );
        }
        return Ok(by_manifest);
    }
    if let Some(build) = args.build {
        return catalog
            .profile(build)
            .with_context(|| format!("no profile {build} in {}", args.protocol.display()));
    }
    let profiles: Vec<&Profile> = catalog.profiles().collect();
    match profiles.as_slice() {
        [only] => Ok(only),
        [] => bail!("{} holds no profile", args.protocol.display()),
        _ => bail!(
            "{} holds several profiles; pass --build or --install",
            args.protocol.display()
        ),
    }
}
