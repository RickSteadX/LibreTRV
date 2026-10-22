//! The binary's startup path against a fake install: profile selection by manifest version and
//! exe digest, key loading with its secrets fallback, and `troved check-config`.
//!
//! The fake install is a made-up `Trove_x64.exe` with made-up key and IV bytes at fixed
//! offsets, and a profile written for it; the real install and `secrets/` are never touched. It
//! has no archives, so the configurations take the placeholder world content
//! (`world.content: placeholder`).

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::{FoundOffsets, FramingKeyMaterial, Message, RawField, RawMessage};
use troved::Config;
use troved::startup::{self, KeySource, StartupError};

mod support;

use support::profile;

const BUILD: &str = "STABLE-9-9-A-1";
const KEY: [u8; 16] = *b"fake-key-0123456";
const IV: [u8; 16] = *b"fake-iv-abcdefgh";
const KEY_OFFSET: usize = 0x40;
const IV_OFFSET: usize = 0x50;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn sha256_hex(path: &Path) -> String {
    trove_content::fingerprint::sha256_file(path)
        .unwrap()
        .to_string()
}

struct Fixture {
    dir: TempDir,
    live: PathBuf,
    profiles: PathBuf,
    schemas: PathBuf,
    secrets: PathBuf,
}

impl Fixture {
    /// A fake install, a protocol directory with its profile, and an empty secrets directory.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("Live");
        std::fs::create_dir_all(&live).unwrap();
        std::fs::write(
            live.join("manifest.txt"),
            format!("version {BUILD}\nTrove_x64.exe:00:1\n"),
        )
        .unwrap();
        let mut exe: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 251) as u8).collect();
        exe[KEY_OFFSET..KEY_OFFSET + 16].copy_from_slice(&KEY);
        exe[IV_OFFSET..IV_OFFSET + 16].copy_from_slice(&IV);
        std::fs::write(live.join("Trove_x64.exe"), &exe).unwrap();

        let protocol = dir.path().join("protocol");
        let schemas = protocol.join("schemas");
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/schemas"),
            &schemas,
        );
        let profiles = protocol.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        let secrets = dir.path().join("secrets");
        std::fs::create_dir_all(&secrets).unwrap();
        let fixture = Self {
            dir,
            live,
            profiles,
            schemas,
            secrets,
        };
        fixture.write_profile(KEY_OFFSET);
        fixture
    }

    fn write_profile(&self, key_offset: usize) {
        let material = FramingKeyMaterial::new(KEY, IV);
        let profile = format!(
            "build: {BUILD}
manifest_version: {BUILD}
status: provisional
schema_set: {schema_set}
executables:
  Trove_x64.exe: {exe}
version_check:
  value: STABLE-9-9
  status: inferred
  rule: test fixture
framing:
  cipher: aes-128-cfb128
  padding: x923-16
  compression: zlib-per-direction-sync-flush
  key:
    source: exe
    file: Trove_x64.exe
    offset: \"0x{key_offset:08X}\"
    len: 16
    sha256: {key}
  iv:
    source: exe
    file: Trove_x64.exe
    offset: \"0x{IV_OFFSET:08X}\"
    len: 16
    sha256: {iv}
  status: inferred
",
            schema_set = troved::protocol::SCHEMA_SET,
            exe = sha256_hex(&self.live.join("Trove_x64.exe")),
            key = material.key_sha256(),
            iv = material.iv_sha256(),
        );
        std::fs::write(self.profiles.join(format!("{BUILD}.yaml")), profile).unwrap();
    }

    fn config_text(&self) -> String {
        format!(
            "install:
  path: {live}
listen:
  as: [127.0.0.1:6560]
  world: [127.0.0.1]
world:
  public_world_address: 127.0.0.1
  content: placeholder
store:
  db_path: {db}
admin:
  socket: {socket}
  group: null
protocol:
  profiles_dir: {profiles}
  schemas_dir: {schemas}
  secrets_dir: {secrets}
",
            live = self.live.display(),
            db = self.dir.path().join("troved.db").display(),
            socket = self.dir.path().join("admin.sock").display(),
            profiles = self.profiles.display(),
            schemas = self.schemas.display(),
            secrets = self.secrets.display(),
        )
    }

    fn config(&self) -> Config {
        Config::parse(&self.config_text(), "fixture.yaml").unwrap()
    }

    fn config_file(&self) -> PathBuf {
        let path = self.dir.path().join("troved.yaml");
        std::fs::write(&path, self.config_text()).unwrap();
        path
    }
}

#[test]
fn the_matching_profile_and_the_install_keys_are_selected() {
    let fixture = Fixture::new();
    let prepared = startup::prepare(&fixture.config()).unwrap();
    assert_eq!(prepared.fingerprint.manifest_version, BUILD);
    assert_eq!(prepared.profile.build, BUILD);
    assert_eq!(prepared.profile.version_check.value, "STABLE-9-9");
    assert_eq!(prepared.key_source, KeySource::Install);
    assert!(format!("{:?}", prepared.keys).contains("redacted"));
}

#[test]
fn world_content_comes_from_the_install_unless_the_placeholder_is_named() {
    let fixture = Fixture::new();
    let prepared = startup::prepare(&fixture.config()).unwrap();
    assert_eq!(prepared.content.classes.len(), 20);
    assert!(!format!("{prepared:?}").contains("placeholder_ground"));

    // The fake install has no archives: reading its tables fails, and says what to do.
    let mut config = fixture.config();
    config.world.content = troved::ContentSource::Install;
    let error = startup::prepare(&config).unwrap_err();
    assert!(matches!(error, StartupError::Content { .. }), "{error}");
    assert!(error.to_string().contains("placeholder"), "{error}");
}

#[test]
fn profiles_and_schemas_may_live_apart() {
    let fixture = Fixture::new();
    let apart = fixture.dir.path().join("elsewhere");
    copy_dir(&fixture.profiles, &apart.join("profs"));
    copy_dir(&fixture.schemas, &apart.join("schm"));
    let mut config = fixture.config();
    config.protocol.profiles_dir = apart.join("profs");
    config.protocol.schemas_dir = apart.join("schm");
    let fingerprint = startup::fingerprint(&config).unwrap();
    let profile = startup::select_profile(&config, &fingerprint).unwrap();
    assert_eq!(profile.build, BUILD);

    // A profile naming a schema set that is not there is refused.
    std::fs::remove_dir_all(apart.join("schm").join(troved::protocol::SCHEMA_SET)).unwrap();
    assert!(matches!(
        startup::select_profile(&config, &fingerprint),
        Err(StartupError::Protocol(_))
    ));
}

#[test]
fn a_patched_client_gets_the_newest_profile() {
    let fixture = Fixture::new();
    // Another manifest version: no profile names it, so the newest serves, with the version
    // check derived from the manifest version.
    std::fs::write(
        fixture.live.join("manifest.txt"),
        "version STABLE-9-10-A-2\n",
    )
    .unwrap();
    let prepared = startup::prepare(&fixture.config()).unwrap();
    assert_eq!(prepared.profile.build, BUILD);
    assert_eq!(prepared.profile.version_check.value, "STABLE-9-10");
    assert_eq!(prepared.key_source, KeySource::Install);

    // A different exe whose key and IV moved: no digest check, and the key and IV are found.
    let mut exe: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 251) as u8).collect();
    exe[0x203..0x213].copy_from_slice(&KEY);
    exe[0x213..0x223].copy_from_slice(&IV);
    std::fs::write(fixture.live.join("Trove_x64.exe"), &exe).unwrap();
    let prepared = startup::prepare(&fixture.config()).unwrap();
    assert_eq!(
        prepared.key_source,
        KeySource::InstallSearch(FoundOffsets {
            key: 0x203,
            iv: 0x213
        })
    );

    // The profile's own manifest version with another exe: the digest check refuses it.
    std::fs::write(
        fixture.live.join("manifest.txt"),
        format!("version {BUILD}\n"),
    )
    .unwrap();
    let error = startup::prepare(&fixture.config()).unwrap_err();
    assert!(matches!(error, StartupError::ExeMismatch { .. }), "{error}");
}

#[test]
fn keys_fall_back_to_a_matching_secrets_file() {
    let fixture = Fixture::new();
    // A patched build whose exe holds no key: neither the profile's offsets nor a search find it.
    std::fs::write(
        fixture.live.join("manifest.txt"),
        "version STABLE-9-10-A-2\n",
    )
    .unwrap();
    let exe: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(fixture.live.join("Trove_x64.exe"), &exe).unwrap();
    let error = startup::prepare(&fixture.config()).unwrap_err();
    let message = error.to_string();
    assert!(matches!(error, StartupError::Keys { .. }), "{message}");
    for byte_text in ["66616b65", "fake-key"] {
        assert!(!message.contains(byte_text), "key bytes in {message}");
    }

    // A non-matching file is skipped, the matching one used.
    std::fs::write(
        fixture.secrets.join("a-wrong.yaml"),
        format!(
            "key_hex: {}\niv_hex: {}\n",
            "00".repeat(16),
            "11".repeat(16)
        ),
    )
    .unwrap();
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    std::fs::write(
        fixture.secrets.join("b-right.yaml"),
        format!("key_hex: {}\niv_hex: {}\n", hex(&KEY), hex(&IV)),
    )
    .unwrap();
    let prepared = startup::prepare(&fixture.config()).unwrap();
    assert_eq!(
        prepared.key_source,
        KeySource::SecretsFile(fixture.secrets.join("b-right.yaml"))
    );
}

#[test]
fn check_config_prints_a_summary_and_its_verdict() {
    let fixture = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .args(["check-config", "--config"])
        .arg(fixture.config_file())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains(&format!("build {BUILD}")), "{stdout}");
    assert!(stdout.contains("both digests match"), "{stdout}");
    assert!(stdout.contains("will be created"), "{stdout}");
    assert!(
        stdout.contains("chat commands: off (admin.chat_accounts is empty)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("map streaming: off (world.map_stream)"),
        "{stdout}"
    );
    assert!(stdout.ends_with("result: ok\n"), "{stdout}");
    assert!(
        !stdout.contains("fake-key") && !stdout.contains("66616b65"),
        "{stdout}"
    );
    assert!(
        !fixture.dir.path().join("troved.db").exists(),
        "check-config writes nothing"
    );

    // Chat commands for two accounts.
    let chat = fixture.dir.path().join("chat.yaml");
    std::fs::write(
        &chat,
        fixture.config_text().replace(
            "  group: null\n",
            "  group: null\n  chat_accounts: [4, 1]\n",
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .args(["check-config", "--config"])
        .arg(&chat)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(
        stdout.contains("chat commands: on for local accounts 4, 1"),
        "{stdout}"
    );
    assert!(
        stdout.contains("spawn templates: none (world.spawn_templates names no file"),
        "{stdout}"
    );

    // Spawn templates: the fae's birth, which every mob but the spider may borrow; then a file
    // that is not one.
    let templates = fixture.dir.path().join("mobs.jsonl");
    write_spawn_templates(&templates);
    let with_templates = fixture.dir.path().join("mobs.yaml");
    std::fs::write(
        &with_templates,
        fixture.config_text().replace(
            "  content: placeholder\n",
            &format!(
                "  content: placeholder\n  spawn_templates: {}\n",
                templates.display()
            ),
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .args(["check-config", "--config"])
        .arg(&with_templates)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "spawn templates {}: 1 templates (1 from a hub, 0 with an activation update, 0 \
             hostile)",
            templates.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "!spawn names with a template: fae, tortoise, tortoise_small, hoppet, howlug, trex; \
             without: spider"
        ),
        "{stdout}"
    );
    std::fs::write(&templates, "{}\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .args(["check-config", "--config"])
        .arg(&with_templates)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("error: world.spawn_templates:"), "{stdout}");

    // An exe the profile does not list is reported, with a non-zero exit.
    std::fs::write(fixture.live.join("Trove_x64.exe"), b"patched").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .args(["--config"])
        .arg(fixture.config_file())
        .arg("check-config")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("error: protocol profile"), "{stdout}");
    assert!(stdout.ends_with("result: 1 problem\n"), "{stdout}");

    // An invalid configuration names the key.
    let bad = fixture.dir.path().join("bad.yaml");
    std::fs::write(
        &bad,
        fixture.config_text().replace(
            "public_world_address: 127.0.0.1",
            "public_world_address: 0.0.0.0",
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .args(["check-config", "--config"])
        .arg(&bad)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout.contains("world.public_world_address"), "{stdout}");
}

/// Standard base64 with padding, as trovecap writes it.
fn b64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut word = [0u8; 3];
        word[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from(word[0]) << 16 | u32::from(word[1]) << 8 | u32::from(word[2]);
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

/// A synthetic spawn template file: one made-up birth of the fae (a transform and a home block,
/// no abilities, no activation), never captured bytes.
fn write_spawn_templates(path: &Path) {
    let mut transform = vec![0x2e, 0x0f, 0x0c, 0x34];
    transform.extend([0u8; 12]);
    transform.push(0x1e);
    let home = [0x56, 0x07, 0xfc, 0x01, 0x30, 0x00, 0x00, 0x00, 0x1e];
    let overrides = [transform, home.to_vec()].concat();
    std::fs::write(
        path,
        format!(
            "{{\"type\":\"meta\",\"format\":\"troveps-spawn-templates/1\"}}\n\
             {{\"type\":\"template\",\"asset_path\":\"npc/fae_shadow_mwarrior\",\
             \"world_kind\":10,\"abilities\":[],\"components\":[46,86],\"overrides\":\"{}\"}}\n\
             {{\"type\":\"end\",\"templates\":1}}\n",
            b64(&overrides)
        ),
    )
    .unwrap();
}

/// A synthetic world-entry content file: `WORLD_DATA` and the own entity 4242.
fn write_entry_content(path: &Path, complete_file: bool) {
    let line = |phase: &str, message: RawMessage, subst: &str| {
        format!(
            r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]}}"#,
            message.type_id,
            b64(&message.encode().unwrap())
        )
    };
    let mut lines = vec![
        r#"{"type":"meta","format":"troveps-world-entry/1","own_entity":4242,"complete":false,"missing":[{"type_id":"0x0744D098","count":3}]}"#.to_owned(),
        line(
            "world_data",
            RawMessage {
                type_id: wire::WorldData::TYPE_ID,
                fields: vec![RawField::int(0, -81_000)],
            },
            r#"{"field":0,"kind":"world"}"#,
        ),
        line(
            "player_loaded",
            RawMessage {
                type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
                fields: vec![RawField::uint(0, 4242)],
            },
            r#"{"field":0,"kind":"entity"}"#,
        ),
    ];
    if complete_file {
        lines.push(r#"{"type":"end","messages":2}"#.to_owned());
    }
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
}

#[test]
fn captured_entry_content_is_loaded_and_reported_by_counts() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    // Where trovecap puts it: a 0600 file in a 0700 directory.
    let content_dir = fixture.dir.path().join("content");
    std::fs::create_dir(&content_dir).unwrap();
    std::fs::set_permissions(&content_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let content = content_dir.join("entry.world-entry.jsonl");
    write_entry_content(&content, true);
    std::fs::set_permissions(&content, std::fs::Permissions::from_mode(0o600)).unwrap();
    let with_content = |text: String| {
        text.replace(
            "  content: placeholder\n",
            &format!(
                "  content: placeholder\n  entry_content: {}\n",
                content.display()
            ),
        )
    };

    // Without the key: the minimal entry.
    assert!(
        startup::prepare(&fixture.config())
            .unwrap()
            .entry_content
            .is_none()
    );

    let config = Config::parse(&with_content(fixture.config_text()), "fixture.yaml").unwrap();
    let prepared = startup::prepare(&config).unwrap();
    let captured = prepared.entry_content.as_ref().expect("entry content");
    let summary = captured.summary();
    assert_eq!((summary.world_data, summary.player_loaded), (1, 1));
    assert_eq!(captured.max_entity_id(), 4242);
    assert!(format!("{prepared:?}").contains("CapturedEntryContent"));

    let path = fixture.dir.path().join("content.yaml");
    std::fs::write(&path, with_content(fixture.config_text())).unwrap();
    let check = |path: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_troved"))
            .args(["check-config", "--config"])
            .arg(path)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };
    let (code, stdout) = check(&path);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "world entry content {}: 2 messages (0 map data, 1 world data, 1 after WORLD_READY)",
            content.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("incomplete, 3 dropped by redaction"),
        "{stdout}"
    );
    assert!(!stdout.contains("warning: world.entry_content"), "{stdout}");
    // A file others can read, in a directory they can open, is accepted with two warnings: it
    // holds a player's profile.
    std::fs::set_permissions(&content, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::set_permissions(&content_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (code, stdout) = check(&path);
    assert_eq!(code, Some(0), "{stdout}");
    assert_eq!(
        stdout.matches("warning: world.entry_content").count(),
        2,
        "{stdout}"
    );

    // A file trovecap did not finish is refused, at startup and by check-config.
    write_entry_content(&content, false);
    let error = startup::prepare(&config).unwrap_err();
    assert!(matches!(error, StartupError::EntryContent(_)), "{error}");
    let message = error.to_string();
    assert!(message.starts_with("world.entry_content: "), "{message}");
    assert!(message.contains("no end record"), "{message}");
    let (code, stdout) = check(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(stdout.contains("error: world.entry_content: "), "{stdout}");

    // The minimal entry is reported when the key is absent.
    let (code, stdout) = check(&fixture.config_file());
    assert_eq!(code, Some(0), "{stdout}");
    assert!(stdout.contains("world entry content: minimal"), "{stdout}");
}

#[test]
fn product_books_and_class_templates_are_loaded_and_reported_by_counts() {
    let fixture = Fixture::new();
    let books = support::store::write_product_books(fixture.dir.path());
    let templates = support::store::write_class_templates(fixture.dir.path(), &[1, 6]);
    let with_files = |books: &Path, templates: &Path| {
        fixture.config_text().replace(
            "  content: placeholder\n",
            &format!(
                "  content: placeholder\n  product_books: {}\n  class_templates: {}\n",
                books.display(),
                templates.display()
            ),
        )
    };
    let check = |text: String| {
        let path = fixture.dir.path().join("store.yaml");
        std::fs::write(&path, text).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_troved"))
            .args(["check-config", "--config"])
            .arg(&path)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };

    // Without the keys: both reported as absent.
    let prepared = startup::prepare(&fixture.config()).unwrap();
    assert!(prepared.product_books.is_none() && prepared.class_templates.is_none());
    let (code, stdout) = check(fixture.config_text());
    assert_eq!(code, Some(0), "{stdout}");
    assert!(stdout.contains("product books: none"), "{stdout}");
    assert!(stdout.contains("class templates: none"), "{stdout}");

    // With them: loaded, and reported by counts only.
    let config = Config::parse(&with_files(&books, &templates), "fixture.yaml").unwrap();
    let prepared = startup::prepare(&config).unwrap();
    let loaded = prepared.product_books.as_ref().expect("product books");
    assert_eq!(loaded.summary().class_products, 3);
    let classes = prepared.class_templates.as_ref().expect("class templates");
    assert_eq!(classes.summary().classes, 2);
    let (code, stdout) = check(with_files(&books, &templates));
    assert_eq!(code, Some(0), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "product books {}: 1 books, 4 products, 3 of them classes, with the refusal form",
            books.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "class templates {}: 2 classes, 4 abilities",
            templates.display()
        )),
        "{stdout}"
    );
    for marker in ["ZQ", "zqabilitymark", support::store::CURRENCY] {
        assert!(!stdout.contains(marker), "{marker}: {stdout}");
    }

    // Files trovecap did not finish are refused, at startup and by check-config, by their keys.
    let broken = fixture.dir.path().join("broken.jsonl");
    std::fs::write(&broken, "{\"type\":\"meta\"}\n").unwrap();
    for (books, templates, key) in [
        (&broken, &templates, "world.product_books"),
        (&books, &broken, "world.class_templates"),
    ] {
        let config = Config::parse(&with_files(books, templates), "fixture.yaml").unwrap();
        let error = startup::prepare(&config).unwrap_err();
        assert!(
            matches!(
                error,
                StartupError::ProductBooks(_) | StartupError::ClassTemplates(_)
            ),
            "{error}"
        );
        assert!(error.to_string().starts_with(key), "{error}");
        let (code, stdout) = check(with_files(books, templates));
        assert_eq!(code, Some(1), "{stdout}");
        assert!(stdout.contains(&format!("error: {key}: ")), "{stdout}");
    }
}

#[test]
fn captured_map_columns_are_loaded_and_reported_by_counts() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    // Where trovecap puts them: 0600 files in a 0700 directory.
    let content = fixture.dir.path().join("content");
    std::fs::create_dir(&content).unwrap();
    std::fs::set_permissions(&content, std::fs::Permissions::from_mode(0o700)).unwrap();
    let entry = content.join("entry.world-entry.jsonl");
    support::columns::write_entry(&entry, &[(48, 48), (64, 48), (48, 64), (64, 64)], 40);
    let columns = content.join("hub.map-columns.jsonl");
    support::columns::write_captured(&columns, &[(-16, 0, 30), (64, 64, 70), (80, 48, 50)]);
    let with = |columns: &Path| {
        fixture.config_text().replace(
            "  content: placeholder\n",
            &format!(
                "  content: placeholder\n  entry_content: {}\n  map_stream: true\n  \
                 map_columns: {}\n",
                entry.display(),
                columns.display()
            ),
        )
    };
    let config = Config::parse(&with(&columns), "fixture.yaml").unwrap();
    let prepared = startup::prepare(&config).unwrap();
    let loaded = prepared.map_columns.as_ref().expect("captured map columns");
    assert_eq!(loaded.summary().columns, 3);
    assert_eq!(loaded.summary().bounds, Some([-16, 80, 0, 64]));

    let path = fixture.dir.path().join("columns.yaml");
    std::fs::write(&path, with(&columns)).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "captured map columns {}: 3 columns, ",
            columns.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("origins x -16 to 80, z 0 to 64"),
        "{stdout}"
    );
    assert!(
        stdout.contains("map streaming: on, radius 192 blocks, unloading off; 4 entry columns"),
        "{stdout}"
    );
    assert!(
        stdout
            .contains("; 2 captured columns past the entry's (1 at the entry's origins left out)"),
        "{stdout}"
    );
    // The synthetic entry's columns carry owner 1 without field 5, which the client does not
    // apply, and no protected cells.
    assert!(
        stdout.contains(
            "the hub's official protection: 0 owned columns (4 more with an owner not applied), \
             0 cells with bit 30, 0 cells of kind 23, 0 override cells; with `trovectl world \
             protection <hub> off` or `!protection off` the columns go out opened"
        ),
        "{stdout}"
    );
    assert!(!stdout.contains("warning: world.map_columns"), "{stdout}");

    // A file trovecap did not finish is refused, at startup and by check-config.
    let broken = content.join("broken.map-columns.jsonl");
    let mut lines = support::columns::captured_lines(&[(80, 48, 50)]);
    lines.pop();
    support::profile::write_lines(&broken, &lines);
    let config = Config::parse(&with(&broken), "fixture.yaml").unwrap();
    let error = startup::prepare(&config).unwrap_err();
    assert!(matches!(error, StartupError::MapColumns(_)), "{error}");
    let message = error.to_string();
    assert!(message.starts_with("world.map_columns: "), "{message}");
    assert!(message.contains("no end record"), "{message}");
    std::fs::write(&path, with(&broken)).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(stdout.contains("error: world.map_columns: "), "{stdout}");
}

#[test]
fn running_with_an_invalid_config_exits_with_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.yaml");
    std::fs::write(&path, "install: {path: /x}\nnope: 1\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .arg("--config")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("nope"), "{stderr}");
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The binary end to end: starts from a configuration on the fake install, serves the AS and
/// the admin socket, and stops cleanly on SIGTERM.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binary_serves_and_stops_on_sigterm() {
    let fixture = Fixture::new();
    let sock_dir = tempfile::Builder::new()
        .prefix("trvb")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = sock_dir.path().join("admin.sock");
    let (as_port, world_port) = (free_port(), free_port());
    let config = fixture
        .config_text()
        .replace("127.0.0.1:6560", &format!("127.0.0.1:{as_port}"))
        .replace(
            "world:\n  public_world_address",
            &format!("world:\n  port_base: {world_port}\n  port_count: 1\n  public_world_address"),
        )
        .replace(
            &format!(
                "socket: {}",
                fixture.dir.path().join("admin.sock").display()
            ),
            &format!("socket: {}", socket.display()),
        );
    let path = fixture.dir.path().join("serve.yaml");
    std::fs::write(&path, config).unwrap();

    let child = std::process::Command::new(env!("CARGO_BIN_EXE_troved"))
        .arg("--config")
        .arg(&path)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();

    // Ready once the admin socket answers.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut admin = loop {
        if let Ok(client) = trove_admin::AdminClient::connect(&socket).await {
            break client;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "troved did not come up"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    let status: trove_admin::results::ServerStatus =
        admin.call_as(&trove_admin::Request::Status).await.unwrap();
    assert_eq!(status.build_profile.as_deref(), Some(BUILD));
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", as_port))
            .await
            .is_ok()
    );
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", world_port))
            .await
            .is_ok()
    );

    let killed = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let output = tokio::task::spawn_blocking(move || child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("SIGTERM received"), "{stderr}");
    assert!(stderr.contains("troved stopped"), "{stderr}");
    assert!(!socket.exists(), "the admin socket is removed");
    assert!(fixture.dir.path().join("troved.db").exists());
}

/// What `troved check-config` prints for the configuration file `path`, and its exit code.
fn check_config(path: &Path) -> (Option<i32>, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_troved"))
        .args(["check-config", "--config"])
        .arg(path)
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// The generic profile's files and the listen addresses: every combination of the loopback rule
/// (docs/showcase.md, P3), at startup and in `check-config`.
#[test]
fn the_generic_profile_and_the_loopback_rule() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let content = fixture.dir.path().join("content");
    std::fs::create_dir(&content).unwrap();
    std::fs::set_permissions(&content, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (shared, template) = profile::write_pair(&content, b"zq.template.marker.startup", true);
    let unscrubbed = content.join("unscrubbed.profile-template.jsonl");
    profile::write_lines(
        &unscrubbed,
        &profile::template_lines(&profile::template_components(b"zq"), false),
    );
    let captured = content.join("captured.world-entry.jsonl");
    profile::write_lines(&captured, &profile::shared_lines("troveps-world-entry/1"));
    let lan = |text: String| text.replace("as: [127.0.0.1:6560]", "as: [10.0.1.12:6560]");
    let with = |entry: &Path, template: Option<&Path>| {
        let mut keys = format!(
            "  content: placeholder\n  entry_content: {}\n",
            entry.display()
        );
        if let Some(template) = template {
            keys.push_str(&format!("  profile_template: {}\n", template.display()));
        }
        fixture
            .config_text()
            .replace("  content: placeholder\n", &keys)
    };
    let prepare = |text: &str| startup::prepare(&Config::parse(text, "fixture.yaml").unwrap());
    let exposure = |text: &str| match prepare(text) {
        Err(StartupError::EntryExposure { key, reason }) => (key, reason),
        Err(other) => panic!("another error: {other}"),
        Ok(_) => panic!("accepted"),
    };

    // The pair on loopback and elsewhere: the assembled entry, with the template's starter.
    for text in [
        with(&shared, Some(&template)),
        lan(with(&shared, Some(&template))),
    ] {
        let prepared = prepare(&text).unwrap();
        assert!(prepared.assembled.is_some());
        let entry = prepared.world_entry().expect("an entry");
        assert_eq!(entry.starter_class(), Some(profile::STARTER));
        assert_eq!(entry.embedded_entities(), 3);
        assert!(prepared.entry_content.as_ref().unwrap().is_shared());
        let debug = format!("{prepared:?}");
        assert!(debug.contains("ProfileTemplate"), "{debug}");
        assert!(!debug.contains("zq.template"), "{debug}");
    }
    // A --keep variant only on loopback.
    assert!(prepare(&with(&shared, Some(&unscrubbed))).is_ok());
    let (key, reason) = exposure(&lan(with(&shared, Some(&unscrubbed))));
    assert_eq!(key, "world.profile_template");
    assert!(
        reason.contains("10.0.1.12") && reason.contains("--keep"),
        "{reason}"
    );
    // A /2 file without its template has no own entity.
    let (key, reason) = exposure(&with(&shared, None));
    assert_eq!(key, "world.entry_content");
    assert!(reason.contains("no own entity"), "{reason}");
    // A /1 file goes with no template, on loopback or not.
    for text in [
        with(&captured, Some(&template)),
        lan(with(&captured, Some(&template))),
    ] {
        let (key, reason) = exposure(&text);
        assert_eq!(key, "world.entry_content");
        assert!(reason.contains("troveps-world-entry/1"), "{reason}");
    }
    // A /1 file alone: on loopback only, refused before anything is read.
    let prepared = prepare(&with(&captured, None)).unwrap();
    assert!(prepared.assembled.is_none() && prepared.world_entry().is_some());
    let error = Config::parse(&lan(with(&captured, None)), "fixture.yaml").unwrap_err();
    assert!(
        error
            .issues()
            .iter()
            .any(|issue| issue.key == "world.entry_content"
                && issue
                    .message
                    .contains("needs every listen address on loopback")),
        "{error}"
    );
    // A template from another capture.
    let other = content.join("other.world-shared.jsonl");
    profile::write_lines(
        &other,
        &profile::shared_lines_for("troveps-world-entry/2", profile::CAPTURED_OWN + 1),
    );
    let (key, reason) = exposure(&with(&other, Some(&template)));
    assert_eq!(key, "world.profile_template");
    assert!(reason.contains("different captures"), "{reason}");
    // A template trovecap did not finish.
    let unfinished = content.join("unfinished.profile-template.jsonl");
    let mut lines = profile::template_lines(&profile::template_components(b"zq"), true);
    lines.pop();
    profile::write_lines(&unfinished, &lines);
    let error = prepare(&with(&shared, Some(&unfinished))).unwrap_err();
    assert!(matches!(error, StartupError::ProfileTemplate(_)), "{error}");
    assert!(
        error.to_string().starts_with("world.profile_template: "),
        "{error}"
    );

    // check-config reports the same, by counts.
    let path = fixture.dir.path().join("pair.yaml");
    std::fs::write(&path, lan(with(&shared, Some(&template)))).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "profile template {}: 7 components",
            template.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("own entity from a profile template"),
        "{stdout}"
    );
    assert!(stdout.contains("generic profile: on"), "{stdout}");
    assert!(
        !stdout.contains("warning: world.profile_template"),
        "{stdout}"
    );
    assert!(!stdout.contains("zq.template"), "{stdout}");
    std::fs::set_permissions(&template, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(0), "{stdout}");
    assert_eq!(
        stdout.matches("warning: world.profile_template").count(),
        1,
        "{stdout}"
    );
    std::fs::write(&path, lan(with(&shared, Some(&unscrubbed)))).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.contains("error: world.profile_template: needs every listen address on loopback"),
        "{stdout}"
    );
    assert!(stdout.contains("NOT scrubbed"), "{stdout}");
    std::fs::write(&path, with(&captured, Some(&template))).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.contains("error: world.entry_content: the entry file is a troveps-world-entry/1"),
        "{stdout}"
    );
}

/// The component stubs (docs/showcase.md, P4): the others' view of the generic profile takes them
/// at startup and in `check-config`; without them it keeps the template's form; a broken file is
/// refused.
#[test]
fn component_stubs_cut_the_others_view() {
    use std::os::unix::fs::PermissionsExt;

    use troved::world::content::{OwnIds, PlayerProfile};

    const STUB_MARKER: &[u8] = b"zq.stub.marker.startup";

    let fixture = Fixture::new();
    let content = fixture.dir.path().join("content");
    std::fs::create_dir(&content).unwrap();
    std::fs::set_permissions(&content, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (shared, template) = profile::write_pair(&content, b"zq.template.marker.stubs", true);
    let stubs = profile::write_stubs(&content, STUB_MARKER);
    let with = |stubs: Option<&Path>| {
        let mut keys = format!(
            "  content: placeholder\n  entry_content: {}\n  profile_template: {}\n",
            shared.display(),
            template.display()
        );
        if let Some(stubs) = stubs {
            keys.push_str(&format!("  component_stubs: {}\n", stubs.display()));
        }
        fixture
            .config_text()
            .replace("  content: placeholder\n", &keys)
    };
    let prepare = |text: &str| startup::prepare(&Config::parse(text, "fixture.yaml").unwrap());

    let prepared = prepare(&with(Some(&stubs))).unwrap();
    assert_eq!(
        prepared.component_stubs.as_ref().unwrap().summary().stubs,
        2
    );
    let others = prepared
        .assembled
        .as_ref()
        .unwrap()
        .others()
        .summary()
        .clone();
    assert_eq!((others.components, others.from_stubs), (7, 2));
    // The entry content served shows the others that view, the stub of 0x84 in it.
    let player = PlayerProfile::new("Zq", profile::STARTER, [0.5, 85.0, 0.5]);
    let ids = OwnIds {
        entity: 9,
        embedded: Vec::new(),
    };
    let entity = prepared
        .world_entry()
        .unwrap()
        .others_entity(&player, &ids, 1)
        .unwrap();
    let assembled = prepared.assembled.as_ref().unwrap();
    assert_eq!(entity, assembled.others().render(&player, &ids));
    assert!(entity.windows(STUB_MARKER.len()).any(|w| w == STUB_MARKER));
    let debug = format!("{prepared:?}");
    assert!(debug.contains("ComponentStubs"), "{debug}");
    assert!(!debug.contains("zq."), "{debug}");
    // Without stubs, the template's form throughout.
    let prepared = prepare(&with(None)).unwrap();
    assert!(prepared.component_stubs.is_none());
    let others = prepared
        .assembled
        .as_ref()
        .unwrap()
        .others()
        .summary()
        .clone();
    assert_eq!((others.from_stubs, others.stub_file), (0, false));
    // A stub file trovecap did not finish.
    let unfinished = content.join("unfinished.component-stubs.jsonl");
    let mut lines = profile::stub_lines(&profile::synthetic_stubs(b"zq"));
    lines.pop();
    profile::write_lines(&unfinished, &lines);
    let error = prepare(&with(Some(&unfinished))).unwrap_err();
    assert!(matches!(error, StartupError::ComponentStubs(_)), "{error}");
    assert!(
        error.to_string().starts_with("world.component_stubs: "),
        "{error}"
    );

    // check-config reports both, by counts.
    let path = fixture.dir.path().join("stubs.yaml");
    std::fs::write(&path, with(Some(&stubs))).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "component stubs {}: 2 stubs of 2 component types",
            stubs.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "other players: 7 components: 4 written per player, 1 the template's, 2 stubs"
        ),
        "{stdout}"
    );
    assert!(!stdout.contains("zq."), "{stdout}");
    std::fs::write(&path, with(None)).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(0), "{stdout}");
    assert!(stdout.contains("component stubs: none"), "{stdout}");
    std::fs::write(&path, with(Some(&unfinished))).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.contains("error: world.component_stubs: "),
        "{stdout}"
    );
}
