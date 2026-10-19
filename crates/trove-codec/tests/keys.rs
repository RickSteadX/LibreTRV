//! Framing keys from the user's install and from `secrets/framing-p1.yaml`, checked against the profile.
//!
//! Both sources are optional on a given machine: each test skips (with a note on stderr) when its source
//! is absent. Key bytes are never printed, not even by a failing assertion: comparisons use `assert!`
//! with messages that carry no bytes.

mod common;

use std::path::PathBuf;

use common::{catalog, workspace};
use trove_codec::schema::Profile;
use trove_codec::{
    FramingKeyMaterial, KeyError, load_framing_keys, load_framing_keys_from_secrets,
};

/// The build the committed profile describes (used when no install is present).
const BUILD: &str = "STABLE-103-455-A-339046";

/// `TROVE_INSTALL`, or the copy of the install inside the workspace.
fn install_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("TROVE_INSTALL")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace().join("Trove/Games/Trove/Live"));
    dir.join("Trove_x64.exe").is_file().then_some(dir)
}

/// The profile of the install's build (from the first line of its `manifest.txt`), or of [`BUILD`].
fn profile() -> &'static Profile {
    let Some(dir) = install_dir() else {
        return catalog().profile(BUILD).expect("profile");
    };
    let manifest =
        std::fs::read_to_string(dir.join("manifest.txt")).expect("manifest.txt readable");
    let version = manifest
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("version "))
        .expect("manifest starts with a version line")
        .trim()
        .to_owned();
    catalog()
        .profile_by_manifest_version(&version)
        .unwrap_or_else(|| {
            panic!("no profile for build {version}: add protocol/profiles/{version}.yaml")
        })
}

fn secrets_file() -> Option<PathBuf> {
    let path = workspace().join("secrets/framing-p1.yaml");
    path.is_file().then_some(path)
}

fn same(a: &FramingKeyMaterial, b: &FramingKeyMaterial) -> bool {
    a.key == b.key && a.iv == b.iv
}

#[test]
fn keys_from_the_install() {
    let Some(dir) = install_dir() else {
        eprintln!("skipped: no Trove_x64.exe (set TROVE_INSTALL)");
        return;
    };
    let material = match load_framing_keys(profile(), &dir) {
        Ok(material) => material,
        Err(err) => panic!("{err}"),
    };
    assert!(
        material.verify(&profile().framing).is_ok(),
        "digests do not match the profile"
    );
    assert_eq!(material.key_sha256(), profile().framing.key.sha256);
    assert_eq!(material.iv_sha256(), profile().framing.iv.sha256);
    let debug = format!("{material:?}");
    assert_eq!(
        debug,
        "FramingKeyMaterial { key: <redacted>, iv: <redacted> }"
    );
}

#[test]
fn wrong_offsets_are_rejected_without_leaking_bytes() {
    let Some(dir) = install_dir() else {
        eprintln!("skipped: no Trove_x64.exe (set TROVE_INSTALL)");
        return;
    };
    let mut shifted = profile().clone();
    shifted.framing.key.offset += 1;
    match load_framing_keys(&shifted, &dir) {
        Err(err @ KeyError::DigestMismatch { item: "key", .. }) => {
            let text = err.to_string();
            let offset = format!("offset 0x{:X}", profile().framing.key.offset + 1);
            assert!(text.contains(&offset), "{text}");
            assert!(!text.contains(&profile().framing.key.sha256), "{text}");
        }
        Err(other) => panic!("unexpected error: {other}"),
        Ok(_) => panic!("a shifted offset must not verify"),
    }
    let mut escaping = profile().clone();
    escaping.framing.iv.file = "../Trove_x64.exe".to_owned();
    assert!(matches!(
        load_framing_keys(&escaping, &dir),
        Err(KeyError::UnsafePath { item: "iv", .. })
    ));
}

#[test]
fn keys_from_the_secrets_file() {
    let Some(path) = secrets_file() else {
        eprintln!("skipped: no secrets/framing-p1.yaml");
        return;
    };
    let material = match load_framing_keys_from_secrets(&path) {
        Ok(material) => material,
        Err(err) => panic!("{err}"),
    };
    assert!(
        material.verify(&profile().framing).is_ok(),
        "secrets file does not match the profile digests"
    );
    if let Some(dir) = install_dir() {
        let from_exe = load_framing_keys(profile(), &dir).expect("install keys");
        assert!(
            same(&from_exe, &material),
            "the install and the secrets file disagree"
        );
    }
}

#[test]
fn missing_install_is_an_io_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    match load_framing_keys(profile(), dir.path()) {
        Err(KeyError::Io { path, .. }) => assert!(path.ends_with("Trove_x64.exe")),
        other => panic!("expected an I/O error, got {:?}", other.map(|_| "keys")),
    }
}
