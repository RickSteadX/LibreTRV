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
use trove_codec::FramingKeyMaterial;
use troved::Config;
use troved::startup::{self, KeySource, StartupError};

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
schema_set: p1-103-453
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
    std::fs::remove_dir_all(apart.join("schm/p1-103-453")).unwrap();
    assert!(matches!(
        startup::select_profile(&config, &fingerprint),
        Err(StartupError::Protocol(_))
    ));
}

#[test]
fn a_patched_client_is_refused_with_advice() {
    let fixture = Fixture::new();
    // Another manifest version: no profile.
    std::fs::write(
        fixture.live.join("manifest.txt"),
        "version STABLE-9-10-A-2\n",
    )
    .unwrap();
    let error = startup::prepare(&fixture.config()).unwrap_err();
    assert!(matches!(error, StartupError::NoProfile { .. }), "{error}");
    let message = error.to_string();
    assert!(message.contains("STABLE-9-10-A-2"), "{message}");
    assert!(
        message.contains("Migrating after a client patch"),
        "{message}"
    );

    // Same manifest version, different exe: the digest check refuses it.
    std::fs::write(
        fixture.live.join("manifest.txt"),
        format!("version {BUILD}\n"),
    )
    .unwrap();
    std::fs::write(fixture.live.join("Trove_x64.exe"), b"something else").unwrap();
    let error = startup::prepare(&fixture.config()).unwrap_err();
    assert!(matches!(error, StartupError::ExeMismatch { .. }), "{error}");
}

#[test]
fn keys_fall_back_to_a_matching_secrets_file() {
    let fixture = Fixture::new();
    // The profile points the key at the wrong bytes, so the install read fails its digest.
    fixture.write_profile(0x80);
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
    assert!(stdout.ends_with("result: ok\n"), "{stdout}");
    assert!(
        !stdout.contains("fake-key") && !stdout.contains("66616b65"),
        "{stdout}"
    );
    assert!(
        !fixture.dir.path().join("troved.db").exists(),
        "check-config writes nothing"
    );

    // A broken profile and a broken key are both reported, with a non-zero exit.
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
