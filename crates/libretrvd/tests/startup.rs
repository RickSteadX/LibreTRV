//! The binary's startup path against a fake install: profile selection by manifest version and
//! exe digest, key loading with its secrets fallback, and `trvd check-config`.
//!
//! The fake install is a made-up `Trove_x64.exe` with made-up key and IV bytes at fixed
//! offsets, and a profile written for it; the real install and `secrets/` are never touched. It
//! has no archives, so the configurations take the placeholder world content
//! (`world.content: placeholder`), and a synthetic hub entry (`trv-world-entry/2`). The
//! placeholder has no class or skin files, so no player is built: startup reads the rest, for a
//! dry run, `check-config` reports that the player builder needs the install, and the binary does
//! not start. The binary's own run ([`the_binary_serves_and_stops_on_sigterm`]) takes a 103-457
//! install from `TRV_INSTALL` instead, and reads its game files only.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{FoundOffsets, FramingKeyMaterial, Message, RawField, RawMessage};
use libretrvd::startup::{self, KeySource, StartupError};
use libretrvd::{Config, ConfigError};
use tempfile::TempDir;

mod support;

const BUILD: &str = "STABLE-9-9-A-1";
const KEY: [u8; 16] = *b"fake-key-0123456";
const IV: [u8; 16] = *b"fake-iv-abcdefgh";
const KEY_OFFSET: usize = 0x40;
const IV_OFFSET: usize = 0x50;
/// What `check-config` says of the fake install's placeholder content.
const NEEDS_THE_INSTALL: &str = "error: world.content placeholder: the player builder needs the \
                                 install's class and skin files";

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

struct Fixture {
    dir: TempDir,
    live: PathBuf,
    profiles: PathBuf,
    schemas: PathBuf,
    secrets: PathBuf,
    /// The hub entry the configuration names: a synthetic `trv-world-entry/2` file.
    entry: PathBuf,
}

impl Fixture {
    /// A fake install, a protocol directory with its profile, an empty secrets directory and a
    /// synthetic hub entry (0600 in a 0700 directory, as trvcap writes it).
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;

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
        let entry_dir = dir.path().join("entry");
        std::fs::create_dir(&entry_dir).unwrap();
        std::fs::set_permissions(&entry_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let entry = entry_dir.join("hub.world-shared.jsonl");
        write_entry_content(&entry, true, true);
        let fixture = Self {
            dir,
            live,
            profiles,
            schemas,
            secrets,
            entry,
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
            schema_set = libretrvd::protocol::SCHEMA_SET,
            exe = libretrv_content::fingerprint::sha256_file(&self.live.join("Trove_x64.exe"))
                .unwrap(),
            key = material.key_sha256(),
            iv = material.iv_sha256(),
        );
        std::fs::write(self.profiles.join(format!("{BUILD}.yaml")), profile).unwrap();
    }

    fn config_text(&self) -> String {
        self.config_text_with(&self.entry)
    }

    /// [`Fixture::config_text`] with `entry` as the hub entry.
    fn config_text_with(&self, entry: &Path) -> String {
        format!(
            "install:
  path: {live}
listen:
  as: [127.0.0.1:6560]
  world: [127.0.0.1]
world:
  public_world_address: 127.0.0.1
  content: placeholder
  entry_content: {entry}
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
            entry = entry.display(),
            db = self.dir.path().join("trvd.db").display(),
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
        let path = self.dir.path().join("trvd.yaml");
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
    config.world.content = libretrvd::ContentSource::Install;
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
    std::fs::remove_dir_all(apart.join("schm").join(libretrvd::protocol::SCHEMA_SET)).unwrap();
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
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["check-config", "--config"])
        .arg(fixture.config_file())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The hub entry loads; the placeholder content builds no player, so trvd would not start:
    // the one problem.
    only_the_builder_problem(output.status.code(), &stdout);
    assert!(stdout.contains(&format!("build {BUILD}")), "{stdout}");
    assert!(stdout.contains("both digests match"), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "world entry content {}: 2 messages",
            fixture.entry.display()
        )),
        "{stdout}"
    );
    assert!(stdout.contains("own entity built by trvd"), "{stdout}");
    assert!(!stdout.contains("warning: world.entry_content"), "{stdout}");
    assert!(stdout.contains("will be created"), "{stdout}");
    assert!(
        stdout.contains("chat commands: off (admin.chat_accounts is empty)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("map streaming: off (world.map_stream)"),
        "{stdout}"
    );
    let telemetry = fixture.dir.path().join("telemetry");
    assert!(
        stdout.contains(&format!(
            "telemetry on: files in {}, written every 600 s, kept 30 days and at most 200 MiB",
            telemetry.display()
        )),
        "{stdout}"
    );
    assert!(
        !stdout.contains("fake-key") && !stdout.contains("66616b65"),
        "{stdout}"
    );
    assert!(
        !fixture.dir.path().join("trvd.db").exists(),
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
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["check-config", "--config"])
        .arg(&chat)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    only_the_builder_problem(output.status.code(), &stdout);
    assert!(
        stdout.contains("chat commands: on for local accounts 4, 1"),
        "{stdout}"
    );
    // The placeholder content has no prefabs to build mobs from, and no template file is named.
    assert!(
        stdout.contains(
            "mobs: none on the placeholder content (!spawn builds mobs from the install's prefabs)"
        ),
        "{stdout}"
    );
    assert!(!stdout.contains("spawn templates"), "{stdout}");

    // Spawn templates: loaded and checked, but not used; then a file that is not one.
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
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["check-config", "--config"])
        .arg(&with_templates)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    only_the_builder_problem(output.status.code(), &stdout);
    assert!(
        stdout.contains(&format!(
            "spawn templates {}: 1 templates (1 from a hub, 0 with an activation update, 0 \
             hostile)",
            templates.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("; not used: !spawn builds its mobs from the install's prefabs"),
        "{stdout}"
    );
    std::fs::write(&templates, "{}\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["check-config", "--config"])
        .arg(&with_templates)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("error: world.spawn_templates:"), "{stdout}");
    assert!(stdout.ends_with("result: 2 problems\n"), "{stdout}");

    // An exe the profile does not list is reported, with a non-zero exit.
    std::fs::write(fixture.live.join("Trove_x64.exe"), b"patched").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["--config"])
        .arg(fixture.config_file())
        .arg("check-config")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("error: protocol profile"), "{stdout}");
    assert!(stdout.contains(NEEDS_THE_INSTALL), "{stdout}");
    assert!(stdout.ends_with("result: 2 problems\n"), "{stdout}");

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
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["check-config", "--config"])
        .arg(&bad)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout.contains("world.public_world_address"), "{stdout}");
}

/// Standard base64 with padding, as trvcap writes it.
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
            "{{\"type\":\"meta\",\"format\":\"trv-spawn-templates/1\"}}\n\
             {{\"type\":\"template\",\"asset_path\":\"npc/fae_shadow_mwarrior\",\
             \"world_kind\":10,\"abilities\":[],\"components\":[46,86],\"overrides\":\"{}\"}}\n\
             {{\"type\":\"end\",\"templates\":1}}\n",
            b64(&overrides)
        ),
    )
    .unwrap();
}

/// A synthetic world-entry content file: `WORLD_DATA` and the own entity 4242, three messages
/// dropped by redaction, mode 0600. `shared`, a `trv-world-entry/2` file whose own entity
/// trvd builds, as `trvcap world-entry --without-own-entity` writes it; otherwise a `/1`
/// file, which carries its owner's.
fn write_entry_content(path: &Path, shared: bool, complete_file: bool) {
    let line = |phase: &str, message: RawMessage, subst: &str, marking: &str| {
        format!(
            r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]{marking}}}"#,
            message.type_id,
            b64(&message.encode().unwrap())
        )
    };
    let (format, source, marking) = if shared {
        (
            "trv-world-entry/2",
            r#","own_entity_source":"built""#,
            r#","own_entity":"built""#,
        )
    } else {
        ("trv-world-entry/1", "", "")
    };
    let mut lines = vec![
        format!(
            r#"{{"type":"meta","format":"{format}","own_entity":4242{source},"complete":false,"missing":[{{"type_id":"0x0744D098","count":3}}]}}"#
        ),
        line(
            "world_data",
            RawMessage {
                type_id: wire::WorldData::TYPE_ID,
                fields: vec![RawField::int(0, -81_000)],
            },
            r#"{"field":0,"kind":"world"}"#,
            "",
        ),
        line(
            "player_loaded",
            RawMessage {
                type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
                fields: vec![RawField::uint(0, 4242)],
            },
            r#"{"field":0,"kind":"entity"}"#,
            marking,
        ),
    ];
    if complete_file {
        lines.push(r#"{"type":"end","messages":2}"#.to_owned());
    }
    support::entry::write_lines(path, &lines);
}

#[test]
fn captured_entry_content_is_loaded_and_reported_by_counts() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    // Where trvcap puts it: a 0600 file in a 0700 directory.
    let content_dir = fixture.dir.path().join("content");
    std::fs::create_dir(&content_dir).unwrap();
    std::fs::set_permissions(&content_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let content = content_dir.join("entry.world-shared.jsonl");
    write_entry_content(&content, true, true);

    // The key is required: no player enters without a hub entry.
    let without = fixture.config_text().replace(
        &format!("  entry_content: {}\n", fixture.entry.display()),
        "",
    );
    let error = Config::parse(&without, "fixture.yaml").unwrap_err();
    assert!(matches!(error, ConfigError::Parse { .. }), "{error}");
    assert!(error.to_string().contains("entry_content"), "{error}");

    let config = Config::parse(&fixture.config_text_with(&content), "fixture.yaml").unwrap();
    let prepared = startup::prepare(&config).unwrap();
    let captured = &prepared.entry_content;
    let summary = captured.summary();
    assert_eq!((summary.world_data, summary.player_loaded), (1, 1));
    assert!(captured.is_shared());
    assert_eq!(captured.max_entity_id(), 4242);
    assert!(format!("{prepared:?}").contains("CapturedEntryContent"));
    // The placeholder content builds no player: the rest is read, and the binary would not play.
    assert!(prepared.hub_entry.is_none());
    let refused = prepared.world_entry().expect_err("no player is built");
    assert!(matches!(refused, StartupError::Placeholder), "{refused}");
    assert!(
        refused
            .to_string()
            .contains("the player builder needs the install"),
        "{refused}"
    );

    let path = fixture.dir.path().join("content.yaml");
    std::fs::write(&path, fixture.config_text_with(&content)).unwrap();
    let (code, stdout) = check_config(&path);
    only_the_builder_problem(code, &stdout);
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
    assert!(stdout.contains("own entity built by trvd"), "{stdout}");
    assert!(!stdout.contains("warning: world.entry_content"), "{stdout}");
    // A file others can read, in a directory they can open, is accepted with two warnings: it
    // comes from a private capture.
    std::fs::set_permissions(&content, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::set_permissions(&content_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (code, stdout) = check_config(&path);
    only_the_builder_problem(code, &stdout);
    assert_eq!(
        stdout.matches("warning: world.entry_content").count(),
        2,
        "{stdout}"
    );

    // A trv-world-entry/1 file carries its owner's whole profile: refused at startup and by
    // check-config, before the content source is looked at.
    let whole = content_dir.join("entry.world-entry.jsonl");
    write_entry_content(&whole, false, true);
    let text = fixture.config_text_with(&whole);
    let error = startup::prepare(&Config::parse(&text, "fixture.yaml").unwrap()).unwrap_err();
    assert!(matches!(error, StartupError::HubEntry(_)), "{error}");
    let refusal = "world.entry_content: the entry file is a trv-world-entry/1 file";
    assert!(error.to_string().starts_with(refusal), "{error}");
    std::fs::write(&path, &text).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(stdout.contains(&format!("error: {refusal}")), "{stdout}");
    assert!(stdout.ends_with("result: 1 problem\n"), "{stdout}");

    // A file trvcap did not finish is refused, at startup and by check-config.
    write_entry_content(&content, true, false);
    let error = startup::prepare(&config).unwrap_err();
    assert!(matches!(error, StartupError::EntryContent(_)), "{error}");
    let message = error.to_string();
    assert!(message.starts_with("world.entry_content: "), "{message}");
    assert!(message.contains("no end record"), "{message}");
    std::fs::write(&path, fixture.config_text_with(&content)).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(stdout.contains("error: world.entry_content: "), "{stdout}");
    assert!(stdout.ends_with("result: 1 problem\n"), "{stdout}");
}

#[test]
fn product_books_are_loaded_and_reported_by_counts() {
    let fixture = Fixture::new();
    let books = support::store::write_product_books(fixture.dir.path());
    let with_books = |books: &Path| {
        fixture.config_text().replace(
            "  content: placeholder\n",
            &format!(
                "  content: placeholder\n  product_books: {}\n",
                books.display()
            ),
        )
    };
    let check = |text: String| {
        let path = fixture.dir.path().join("store.yaml");
        std::fs::write(&path, text).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
            .args(["check-config", "--config"])
            .arg(&path)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };

    // Without the key: reported as absent.
    let prepared = startup::prepare(&fixture.config()).unwrap();
    assert!(prepared.product_books.is_none());
    let (code, stdout) = check(fixture.config_text());
    only_the_builder_problem(code, &stdout);
    assert!(stdout.contains("product books: none"), "{stdout}");

    // With it: loaded, and reported by counts only.
    let config = Config::parse(&with_books(&books), "fixture.yaml").unwrap();
    let prepared = startup::prepare(&config).unwrap();
    let loaded = prepared.product_books.as_ref().expect("product books");
    assert_eq!(loaded.summary().class_products, 3);
    let (code, stdout) = check(with_books(&books));
    only_the_builder_problem(code, &stdout);
    assert!(
        stdout.contains(&format!(
            "product books {}: 1 books, 4 products, 3 of them classes, with the refusal form",
            books.display()
        )),
        "{stdout}"
    );
    // The fixture's random folder name may hold a marker.
    let told = stdout.replace(&fixture.dir.path().display().to_string(), "");
    for marker in ["ZQ", support::store::CURRENCY] {
        assert!(!told.contains(marker), "{marker}: {stdout}");
    }

    // A file trvcap did not finish is refused, at startup and by check-config, by its key.
    let broken = fixture.dir.path().join("broken.jsonl");
    std::fs::write(&broken, "{\"type\":\"meta\"}\n").unwrap();
    let config = Config::parse(&with_books(&broken), "fixture.yaml").unwrap();
    let error = startup::prepare(&config).unwrap_err();
    assert!(matches!(error, StartupError::ProductBooks(_)), "{error}");
    assert!(
        error.to_string().starts_with("world.product_books"),
        "{error}"
    );
    let (code, stdout) = check(with_books(&broken));
    assert_eq!(code, Some(1), "{stdout}");
    assert!(stdout.contains("error: world.product_books: "), "{stdout}");
}

#[test]
fn captured_map_columns_are_loaded_and_reported_by_counts() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    // Where trvcap puts them: 0600 files in a 0700 directory.
    let content = fixture.dir.path().join("content");
    std::fs::create_dir(&content).unwrap();
    std::fs::set_permissions(&content, std::fs::Permissions::from_mode(0o700)).unwrap();
    let entry = content.join("entry.world-shared.jsonl");
    support::columns::write_shared_entry(&entry, &[(48, 48), (64, 48), (48, 64), (64, 64)], 40);
    let columns = content.join("hub.map-columns.jsonl");
    support::columns::write_captured(&columns, &[(-16, 0, 30), (64, 64, 70), (80, 48, 50)]);
    let with = |columns: &Path| {
        fixture.config_text_with(&entry).replace(
            "  content: placeholder\n",
            &format!(
                "  content: placeholder\n  map_stream: true\n  map_columns: {}\n",
                columns.display()
            ),
        )
    };
    let config = Config::parse(&with(&columns), "fixture.yaml").unwrap();
    let prepared = startup::prepare(&config).unwrap();
    let loaded = prepared.map_columns.as_ref().expect("captured map columns");
    assert_eq!(loaded.summary().columns, 3);
    assert_eq!(loaded.summary().bounds, Some([-16, 80, 0, 64]));

    // As before world generation (world.map_beyond: captured): the entry's columns, the file's
    // past them, the flat column beyond.
    let path = fixture.dir.path().join("columns.yaml");
    let captured = with(&columns).replace(
        "  map_stream: true\n",
        "  map_stream: true\n  map_beyond: captured\n",
    );
    std::fs::write(&path, &captured).unwrap();
    let (code, stdout) = check_config(&path);
    only_the_builder_problem(code, &stdout);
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
        stdout.contains("map streaming: on, radius 192 blocks; 4 entry columns"),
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
             0 cells with bit 30, 0 cells of kind 23, 0 override cells; with `trvctl world \
             protection <hub> off` or `!protection off` the columns go out opened"
        ),
        "{stdout}"
    );
    assert!(!stdout.contains("warning: world.map_columns"), "{stdout}");
    assert!(!stdout.contains("plaza"), "{stdout}");

    // By default the ground behind the plaza is generated. The synthetic entry protects no
    // column, so the plaza is the entry's four columns, with a warning; the file's columns are
    // left out.
    std::fs::write(&path, with(&columns)).unwrap();
    let (code, stdout) = check_config(&path);
    only_the_builder_problem(code, &stdout);
    assert!(
        stdout.contains(
            "map streaming: on, radius 192 blocks; plaza of the entry's 4 columns \
             (the spawn's column is not protected); 0 protected columns in 0 components"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("file: 0 columns kept, 2 left out, 1 at the entry's origins"),
        "{stdout}"
    );
    assert!(
        stdout.contains("H0 40 (the edge's median); layers from 124 edge cells"),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "warning: the spawn's map column is not protected: the hub's plaza is the entry's \
             columns, generated ground behind them"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("the hub's official protection: 0 owned columns (4 more with an owner"),
        "{stdout}"
    );
    // Without streaming the summary is printed too.
    let quiet = fixture.dir.path().join("generated.yaml");
    std::fs::write(&quiet, fixture.config_text_with(&entry)).unwrap();
    let (code, stdout) = check_config(&quiet);
    only_the_builder_problem(code, &stdout);
    assert!(
        stdout.contains("the hub's ground: plaza of the entry's 4 columns"),
        "{stdout}"
    );
    assert!(
        stdout.contains("map streaming: off (world.map_stream)"),
        "{stdout}"
    );

    // A file trvcap did not finish is refused, at startup and by check-config.
    let broken = content.join("broken.map-columns.jsonl");
    let mut lines = support::columns::captured_lines(&[(80, 48, 50)]);
    lines.pop();
    support::entry::write_lines(&broken, &lines);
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
    let path = dir.path().join("trvd.yaml");
    std::fs::write(&path, "install: {path: /x}\nnope: 1\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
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

/// The binary serves on a 103-457 install `TRV_INSTALL` names and stops cleanly on SIGTERM.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binary_serves_and_stops_on_sigterm() {
    let Some(install) = std::env::var_os("TRV_INSTALL").map(PathBuf::from) else {
        eprintln!(
            "TRV_INSTALL is not set: skipped (the binary builds its players from a 103-457 \
             install's class and skin files)"
        );
        return;
    };
    let fixture = Fixture::new();
    let sock_dir = tempfile::Builder::new()
        .prefix("trvb")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = sock_dir.path().join("admin.sock");
    // The worlds take every port from world.port_base up, so the AS's lies below it.
    let (one, other) = (free_port(), free_port());
    let (as_port, world_port) = (one.min(other), one.max(other));
    let protocol = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol");
    // Made-up base stats: stat i at i + 0.5.
    let base_stats = fixture.dir.path().join("hub.base-stats.jsonl");
    let stats: Vec<f32> = (0..47u8).map(|i| f32::from(i) + 0.5).collect();
    let lines = [
        serde_json::json!({"type": "meta", "format": "trv-base-stats/1"}),
        serde_json::json!({"type": "base", "stats": stats}),
        serde_json::json!({"type": "end"}),
    ];
    let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
    std::fs::write(&base_stats, text.join("\n") + "\n").unwrap();
    let config = format!(
        "install:
  path: {install}
listen:
  as: [127.0.0.1:{as_port}]
  world: [127.0.0.1]
world:
  port_base: {world_port}
  public_world_address: 127.0.0.1
  entry_content: {entry}
  base_stats: {base_stats}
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
        install = install.display(),
        entry = fixture.entry.display(),
        base_stats = base_stats.display(),
        db = fixture.dir.path().join("trvd.db").display(),
        socket = socket.display(),
        profiles = protocol.join("profiles").display(),
        schemas = protocol.join("schemas").display(),
        secrets = fixture.secrets.display(),
    );
    let path = fixture.dir.path().join("serve.yaml");
    std::fs::write(&path, config).unwrap();

    // The configuration it serves with is one check-config finds no problem in.
    let checked = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["check-config", "--config"])
        .arg(&path)
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&checked.stdout);
    assert_eq!(checked.status.code(), Some(0), "{report}");
    assert!(report.contains("result: ok"), "{report}");
    // It names where the base stats come from, never their values.
    let source = format!("base stats from {}", base_stats.display());
    assert!(report.contains(&source), "{report}");
    assert!(!report.contains("46.5"), "{report}");
    // A file that is not one is a problem, named by its key.
    let bad = fixture.dir.path().join("bad.base-stats.jsonl");
    std::fs::write(&bad, "{\"type\": \"meta\", \"format\": \"other\"}\n").unwrap();
    let bad_config = fixture.dir.path().join("bad.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &bad_config,
        text.replace(
            &base_stats.display().to_string(),
            &bad.display().to_string(),
        ),
    )
    .unwrap();
    let (code, bad_report) = check_config(&bad_config);
    assert_eq!(code, Some(1), "{bad_report}");
    assert!(bad_report.contains("world.base_stats: "), "{bad_report}");

    let child = std::process::Command::new(env!("CARGO_BIN_EXE_trvd"))
        .arg("--config")
        .arg(&path)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();

    // Ready once the admin socket answers.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut admin = loop {
        if let Ok(client) = libretrv_admin::AdminClient::connect(&socket).await {
            break client;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "trvd did not come up"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    let status: libretrv_admin::results::ServerStatus = admin
        .call_as(&libretrv_admin::Request::Status)
        .await
        .unwrap();
    let build = status.build_profile.unwrap_or_default();
    assert!(build.starts_with("STABLE-103-457"), "{build}");
    let telemetry: libretrv_admin::results::TelemetryReport = admin
        .call_as(&libretrv_admin::Request::TelemetryReport(
            libretrv_admin::TelemetryReportParams::default(),
        ))
        .await
        .unwrap();
    assert_eq!(telemetry.summary.runs, 1, "{telemetry:?}");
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
    assert!(stderr.contains("trvd stopped"), "{stderr}");
    let logged = format!("base_stats=from {}", base_stats.display());
    assert!(stderr.contains(&logged), "{stderr}");
    assert!(!socket.exists(), "the admin socket is removed");
    assert!(fixture.dir.path().join("trvd.db").exists());
    // The telemetry wrote its record at the shutdown, into its own file beside the database.
    let files = std::fs::read_dir(fixture.dir.path().join("telemetry")).unwrap();
    assert_eq!(files.count(), 1, "one daily file");
}

/// The binary on the fake install: the placeholder content builds no player, so trvd stops
/// before it opens the store or binds anything, and says why.
#[test]
fn the_binary_does_not_play_on_the_placeholder_content() {
    let fixture = Fixture::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .arg("--config")
        .arg(fixture.config_file())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            child.kill().unwrap();
            panic!("trvd started on the placeholder content");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("the player builder needs the install"),
        "{stderr}"
    );
    assert!(!fixture.dir.path().join("trvd.db").exists(), "no store");
    assert!(
        !fixture.dir.path().join("admin.sock").exists(),
        "no admin socket"
    );
}

/// A dungeon archive startup cannot read fails `check-config` by its key, as it fails startup.
#[test]
fn check_config_reads_the_dungeon_folders_as_startup_does() {
    let fixture = Fixture::new();
    let missing = fixture.dir.path().join("no-archive");
    let text = fixture
        .config_text()
        .replace("  content: placeholder\n", "  content: install\n")
        .replace(
            "world:\n",
            &format!("world:\n  dungeon_archive: {}\n", missing.display()),
        );
    let path = fixture.dir.path().join("archive.yaml");
    std::fs::write(&path, text).unwrap();
    let (code, stdout) = check_config(&path);
    assert_eq!(code, Some(1), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "error: world.dungeon_archive: {}: no such folder",
            missing.display()
        )),
        "{stdout}"
    );
}

/// What `trvd check-config` prints for the configuration file `path`, and its exit code.
fn check_config(path: &Path) -> (Option<i32>, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
        .args(["check-config", "--config"])
        .arg(path)
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// That `check-config` (exit `code`, output `stdout`) found the fake install's one problem: its
/// placeholder content builds no player, so trvd would not start.
fn only_the_builder_problem(code: Option<i32>, stdout: &str) {
    assert_eq!(code, Some(1), "{stdout}");
    assert!(stdout.contains(NEEDS_THE_INSTALL), "{stdout}");
    assert!(stdout.ends_with("result: 1 problem\n"), "{stdout}");
}

/// An old config with player or template keys is refused by name at startup and by `check-config`.
#[test]
fn an_old_config_with_player_or_template_keys_is_refused_by_name() {
    let fixture = Fixture::new();
    let with = |keys: &str| {
        fixture.config_text().replace(
            "  content: placeholder\n",
            &format!("  content: placeholder\n{keys}"),
        )
    };
    for (name, keys, named) in [
        (
            "built.yaml",
            "  player: built\n  starter_class: bard\n",
            "world.player: removed key: ",
        ),
        (
            "template.yaml",
            "  player: template\n",
            "world.player: removed key: ",
        ),
        (
            "generic.yaml",
            "  profile_template: /srv/t.jsonl\n  component_stubs: /srv/s.jsonl\n  \
             class_templates: /srv/c.jsonl\n",
            "world.profile_template, world.component_stubs, world.class_templates: removed keys: ",
        ),
    ] {
        let path = fixture.dir.path().join(name);
        std::fs::write(&path, with(keys)).unwrap();
        let error = Config::load(&path).unwrap_err();
        assert!(matches!(error, ConfigError::Parse { .. }), "{error}");
        let message = error.to_string();
        assert!(
            message.starts_with(&format!("{}: {named}", path.display())),
            "{message}"
        );
        assert!(
            message.contains("world.entry_content names the trv-world-entry/2 file"),
            "{message}"
        );
        let (code, stdout) = check_config(&path);
        assert_eq!(code, Some(1), "{stdout}");
        assert!(
            stdout.contains(&format!("error: {}: {named}", path.display())),
            "{stdout}"
        );
        assert!(stdout.ends_with("result: 1 problem\n"), "{stdout}");
        let output = Command::new(env!("CARGO_BIN_EXE_trvd"))
            .arg("--config")
            .arg(&path)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(named), "{stderr}");
    }
}
