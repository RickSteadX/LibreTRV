//! The trove-hc binary: the guard runs first, keys load the way troved loads them, and `login`,
//! `walk` and `class` work end to end against the scripted fake server of trove-client's tests,
//! which plays the official server's side as the S1 capture shows it.
//!
//! Every connection goes to 127.0.0.1. Refusal tests use official and reserved addresses that
//! the guard refuses before any socket exists. Tests that need the real key material (the
//! git-ignored `secrets/framing-p1.yaml`, or the install copy under `Trove/`) skip with a note
//! when it is absent and never print it.

#[path = "../../trove-client/tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use serde_json::Value;
use support::{
    ENTITY, FakeServer, SPAWN, WORLD_ID, class_component, class_replies, entity_update, keepalive,
    player_full_data, serve_login,
};
use trove_client::choices::{self, msgs};
use trove_client::{NetParam, Vec3};
use trove_codec::{FramingKeyMaterial, Message};
use trove_frame::{Flag, FramingKeys};

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

async fn trove_hc(args: &[&str]) -> Output {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_trove-hc"))
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .expect("trove-hc runs")
}

fn json_lines(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}")))
        .collect()
}

fn kinds(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .map(|l| l["kind"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir");
    for entry in std::fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

/// A protocol directory with the committed schema set and one test profile whose digests are
/// those of `key` and `iv`, plus a secrets directory holding them (arbitrary test values).
struct TestDirs {
    _root: tempfile::TempDir,
    protocol: PathBuf,
    secrets: PathBuf,
}

fn test_dirs(key: [u8; 16], iv: [u8; 16], file_key: [u8; 16]) -> TestDirs {
    let root = tempfile::tempdir().expect("tempdir");
    let protocol = root.path().join("protocol");
    copy_dir(
        &workspace().join("protocol/schemas/exe-103-457"),
        &protocol.join("schemas/exe-103-457"),
    );
    let material = FramingKeyMaterial::new(key, iv);
    let profile = format!(
        "build: TEST-1-2-A-3\n\
         manifest_version: TEST-1-2-A-3\n\
         status: provisional\n\
         schema_set: exe-103-457\n\
         executables:\n  Trove_x64.exe: {exe}\n\
         version_check:\n  value: STABLE-103-455\n  status: inferred\n  rule: test profile\n\
         framing:\n  cipher: aes-128-cfb128\n  padding: x923-16\n  compression: zlib-per-direction-sync-flush\n\
         \x20 key: {{source: exe, file: Trove_x64.exe, offset: \"0x0\", len: 16, sha256: {key}}}\n\
         \x20 iv: {{source: exe, file: Trove_x64.exe, offset: \"0x10\", len: 16, sha256: {iv}}}\n\
         \x20 status: inferred\n",
        exe = "0".repeat(63) + "1",
        key = material.key_sha256(),
        iv = material.iv_sha256(),
    );
    std::fs::create_dir_all(protocol.join("profiles")).expect("mkdir");
    std::fs::write(protocol.join("profiles/TEST-1-2-A-3.yaml"), profile).expect("profile");
    let secrets = root.path().join("secrets");
    std::fs::create_dir_all(&secrets).expect("mkdir");
    std::fs::write(
        secrets.join("framing-p1.yaml"),
        format!("key_hex: {}\niv_hex: {}\n", hex(&file_key), hex(&iv)),
    )
    .expect("key file");
    TestDirs {
        _root: root,
        protocol,
        secrets,
    }
}

fn arg(path: &Path) -> String {
    path.display().to_string()
}

/// The AS keepalives the trace test's server sends while the client stays, and the gap after
/// each: two seconds of them inside its three-second stay.
const KEEPALIVES: usize = 8;
const KEEPALIVE_GAP: Duration = Duration::from_millis(250);

#[tokio::test]
async fn the_guard_refuses_before_anything_else() {
    for (command, address, rule) in [
        (
            "login",
            "51.77.91.76:6560",
            "public (globally routed) IPv4 address",
        ),
        (
            "walk",
            "13.115.152.46:80",
            "public (globally routed) IPv4 address",
        ),
        ("login", "0.0.0.0:6560", "unspecified address 0.0.0.0"),
        ("login", "224.0.0.1:6560", "multicast 224.0.0.0/4"),
        ("walk", "[fe80::1]:6560", "IPv6 link-local fe80::/10"),
        (
            "login",
            "[::ffff:51.77.91.76]:6560",
            "public (globally routed) IPv4 address",
        ),
    ] {
        // The install and protocol paths do not exist: had anything run before the guard, the
        // error would name them.
        let output = trove_hc(&[
            command,
            "--as",
            address,
            "--account-id",
            "12345678",
            "--install",
            "/nonexistent-install-dir",
            "--protocol",
            "/nonexistent-protocol-dir",
        ])
        .await;
        assert_eq!(output.status.code(), Some(1), "{address}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(rule), "{address}: {stderr}");
        assert!(!stderr.contains("nonexistent"), "{address}: {stderr}");
        assert!(output.stdout.is_empty());

        let output = trove_hc(&[command, "--as", address, "--account-id", "1", "--json"]).await;
        assert_eq!(output.status.code(), Some(1));
        let lines = json_lines(&output);
        assert_eq!(kinds(&lines), ["error"]);
        assert!(
            lines[0]["error"]
                .as_str()
                .unwrap_or_default()
                .contains(rule)
        );
    }
}

/// A script that stops reading the JSON lines (`trove-hc ... --json | head -1`) must not make
/// trove-hc panic. Regression: `println!` panicked on the closed pipe (exit status 101).
#[test]
fn a_closed_stdout_is_not_a_panic() {
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_trove-hc"))
        .args([
            "login",
            "--as",
            "51.77.91.76:6560",
            "--account-id",
            "1",
            "--json",
        ])
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("trove-hc runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "stderr: {stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[tokio::test]
async fn usage_and_key_source_errors() {
    let output = trove_hc(&["login", "--account-id", "1"]).await;
    assert_eq!(
        output.status.code(),
        Some(2),
        "missing --as is a usage error"
    );
    let output = trove_hc(&["login", "--as", "localhost", "--account-id", "1"]).await;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no :port"));
    // The guard passes a loopback address; then the missing key source stops the run before any
    // connection (nothing listens on port 1 anyway).
    let output = trove_hc(&["login", "--as", "127.0.0.1:1", "--account-id", "1"]).await;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no key source"));
}

#[tokio::test]
async fn keys_that_do_not_match_the_profile_are_refused() {
    let (key, iv) = support::test_key_bytes();
    let dirs = test_dirs(key, iv, [0x11; 16]);
    let output = trove_hc(&[
        "login",
        "--as",
        "127.0.0.1:1",
        "--account-id",
        "12345678",
        "--protocol",
        &arg(&dirs.protocol),
        "--secrets",
        &arg(&dirs.secrets),
    ])
    .await;
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("does not hold the key and IV of profile TEST-1-2-A-3"),
        "{stderr}"
    );
    assert!(
        !stderr.contains(&hex(&[0x11; 16])),
        "no key bytes in errors"
    );
}

#[tokio::test]
async fn login_prints_the_trace_as_json_lines() {
    let (key, iv) = support::test_key_bytes();
    let dirs = test_dirs(key, iv, key);
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr().to_string();
    let script = tokio::spawn(async move {
        let mut seen = serve_login(&server).await;
        // While the client stays: another player arrives, and AS keepalives must get the
        // clock ping. The run ends with the logout notice of a game exit. A keepalive the
        // client reads before its entry is done is answered but not traced (its events start
        // in game), and the AS connection can overtake the world's entry frame under load:
        // keepalives through the stay make some of them arrive in game.
        seen.world.send(&player_full_data(77, SPAWN)).await;
        for _ in 0..KEEPALIVES {
            seen.as_conn.send(&keepalive()).await;
            seen.as_conn.expect(msgs::AuthPing::TYPE_ID).await;
            tokio::time::sleep(KEEPALIVE_GAP).await;
        }
        let notice = seen.as_conn.expect(msgs::AuthLogout::TYPE_ID).await;
        assert_eq!(notice.raw, choices::logout(trove_client::Logout::Exit));
        (server, seen)
    });
    let output = trove_hc(&[
        "login",
        "--as",
        &as_addr,
        "--account-id",
        "12345678",
        "--protocol",
        &arg(&dirs.protocol),
        "--secrets",
        &arg(&dirs.secrets),
        // Longer than the script's keepalives (KEEPALIVES x KEEPALIVE_GAP).
        "--stay",
        "3",
        "--json",
    ])
    .await;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines = json_lines(&output);
    let kinds = kinds(&lines);
    assert_eq!(kinds[0], "start");
    assert_eq!(lines[0]["build"], "TEST-1-2-A-3");
    assert_eq!(lines[0]["keys"], "secrets");
    assert_eq!(lines[0]["rules"][0], "loopback 127.0.0.0/8");
    let stages: Vec<&str> = lines
        .iter()
        .filter(|l| l["kind"] == "stage")
        .map(|l| l["stage"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        stages,
        [
            "as_connect",
            "as_handshake",
            "as_login",
            "world_connect",
            "world_handshake",
            "world_login",
            "map_data",
            "join_world",
            "load_player"
        ]
    );
    let in_game = lines
        .iter()
        .find(|l| l["kind"] == "in_game")
        .expect("in_game line");
    assert_eq!(in_game["entity_id"], ENTITY);
    assert_eq!(in_game["world_id"], WORLD_ID);
    assert_eq!(in_game["position"]["y"], 85.0);
    let events: Vec<&Value> = lines.iter().filter(|l| l["kind"] == "event").collect();
    assert!(
        events
            .iter()
            .any(|e| e["event"]["event"] == "player_arrived"
                && e["event"]["entity_id"] == 77
                && e["event"]["position"]["x"] == 63.5),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| e["event"]["event"] == "keepalive" && e["event"]["answered"] == true),
        "{events:?}"
    );
    assert_eq!(kinds.last().map(String::as_str), Some("closed"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("12345678"),
        "the account id is not printed"
    );
    assert!(!stdout.contains("authTicket") && !stdout.contains(&hex(&key)));
    let _ = script.await.expect("server script");
}

#[tokio::test]
async fn login_failure_prints_the_trace_and_the_error() {
    let (key, iv) = support::test_key_bytes();
    let dirs = test_dirs(key, iv, key);
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr().to_string();
    let script = tokio::spawn(async move {
        let mut conn = server.accept_as().await;
        conn.expect(msgs::AuthHandshake::TYPE_ID).await;
        conn.send(&support::raw(msgs::AuthHandshakeAck::TYPE_ID, vec![]))
            .await;
        (server, conn)
    });
    let output = trove_hc(&[
        "login",
        "--as",
        &as_addr,
        "--account-id",
        "12345678",
        "--protocol",
        &arg(&dirs.protocol),
        "--secrets",
        &arg(&dirs.secrets),
    ])
    .await;
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("as_handshake"), "{stdout}");
    assert!(stdout.contains("AUTH_HANDSHAKE_ACK"), "{stdout}");
    assert!(stderr.contains("failed in stage as_handshake"), "{stderr}");
    assert!(stderr.contains("rejected the client version"), "{stderr}");
    drop(script.await.expect("server script"));
}

#[tokio::test]
async fn walk_sends_a_square_and_prints_its_steps() {
    let (key, iv) = support::test_key_bytes();
    let dirs = test_dirs(key, iv, key);
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr().to_string();
    let script = tokio::spawn(async move {
        let mut seen = serve_login(&server).await;
        let mut positions = Vec::new();
        while positions.len() < 4 {
            let got = seen.world.expect(msgs::WorldNetEvent::TYPE_ID).await;
            let event = msgs::WorldNetEvent::from_raw(&got.raw).expect("typed");
            assert_eq!(event.event_name, "MovementUpdate");
            let params = trove_codec::netevent::parse_params(&event.params.bytes).expect("params");
            let Some(NetParam::Vec3f(position)) = params.first() else {
                panic!("a position first: {params:?}");
            };
            positions.push((event.entity_id, Vec3::from_array(*position)));
        }
        (server, seen, positions)
    });
    let output = trove_hc(&[
        "walk",
        "--as",
        &as_addr,
        "--account-id",
        "12345678",
        "--protocol",
        &arg(&dirs.protocol),
        "--secrets",
        &arg(&dirs.secrets),
        "--side",
        "2",
        "--steps",
        "1",
        "--interval-ms",
        "20",
        "--json",
    ])
    .await;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines = json_lines(&output);
    let moved = lines.iter().filter(|l| l["kind"] == "moved").count();
    assert_eq!(moved, 4);
    let (_server, _seen, positions) = script.await.expect("server script");
    // The walk starts where the server put the player.
    let corners: Vec<Vec3> = positions.iter().map(|(_, p)| *p).collect();
    let at = |dx: f32, dz: f32| Vec3::new(SPAWN.x + dx, SPAWN.y, SPAWN.z + dz);
    assert_eq!(
        corners,
        [at(2.0, 0.0), at(2.0, 2.0), at(0.0, 2.0), at(0.0, 0.0)]
    );
    assert!(positions.iter().all(|(entity, _)| *entity == ENTITY));
}

#[tokio::test]
async fn class_sends_set_class_and_prints_the_others_events() {
    let (key, iv) = support::test_key_bytes();
    let dirs = test_dirs(key, iv, key);
    let server = FakeServer::bind().await;
    let as_addr = server.as_addr().to_string();
    let script = tokio::spawn(async move {
        let mut seen = serve_login(&server).await;
        let sent = seen.world.expect(msgs::WorldNetEvent::TYPE_ID).await;
        // The official replies to the switcher, then another player's class in its entity
        // update, the only way the official server tells the others.
        seen.world
            .send_frame(Flag::Deflated, &class_replies(ENTITY, 11))
            .await;
        seen.world
            .send_deflated(&entity_update(77, class_component(4)))
            .await;
        (server, seen, sent)
    });
    let output = trove_hc(&[
        "class",
        "--as",
        &as_addr,
        "--account-id",
        "12345678",
        "--protocol",
        &arg(&dirs.protocol),
        "--secrets",
        &arg(&dirs.secrets),
        "--class",
        "lunarlancer",
        "--stay",
        "1",
        "--json",
    ])
    .await;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (_server, _seen, sent) = script.await.expect("server script");
    let event = msgs::WorldNetEvent::from_raw(&sent.raw).expect("typed");
    assert_eq!(
        (event.entity_id, event.event_name.as_str()),
        (ENTITY, "SetClass")
    );
    assert_eq!(
        trove_codec::netevent::parse_params(&event.params.bytes),
        Ok(vec![NetParam::Int(11), NetParam::Uint(0)])
    );
    let lines = json_lines(&output);
    let class = lines
        .iter()
        .find(|l| l["kind"] == "class")
        .expect("a class line");
    assert_eq!(class["class"], 11);
    assert_eq!(class["name"], "lunarlancer");
    let changes: Vec<&Value> = lines
        .iter()
        .filter(|l| l["kind"] == "event" && l["event"]["event"] == "class_changed")
        .map(|l| &l["event"])
        .collect();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert_eq!(changes[0]["entity_id"], ENTITY);
    assert_eq!(changes[0]["class"], 11);
    assert_eq!(changes[0]["is_self"], true);
    assert_eq!(changes[1]["entity_id"], 77);
    assert_eq!(changes[1]["class"], 4);
    assert_eq!(changes[1]["is_self"], false);
    assert_eq!(kinds(&lines).last().map(String::as_str), Some("closed"));
}

/// The real key file and the committed profile: skipped when `secrets/framing-p1.yaml` is absent.
#[tokio::test]
async fn real_secrets_match_the_committed_profile() {
    let secrets = workspace().join("secrets");
    let file = secrets.join("framing-p1.yaml");
    if !file.is_file() {
        eprintln!(
            "note: real_secrets_match_the_committed_profile: secrets/framing-p1.yaml is absent (git-ignored); skipping"
        );
        return;
    }
    let material = trove_codec::load_framing_keys_from_secrets(&file).expect("key file reads");
    let server = FakeServer::bind_with(FramingKeys::new(material.key, material.iv)).await;
    drop(material);
    let as_addr = server.as_addr().to_string();
    let script = tokio::spawn(async move {
        let seen = serve_login(&server).await;
        (server, seen)
    });
    let output = trove_hc(&[
        "login",
        "--as",
        &as_addr,
        "--account-id",
        "12345678",
        "--protocol",
        &arg(&workspace().join("protocol")),
        "--secrets",
        &arg(&secrets),
        "--build",
        "STABLE-103-455-A-339046",
        "--json",
    ])
    .await;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines = json_lines(&output);
    assert_eq!(lines[0]["build"], "STABLE-103-455-A-339046");
    assert!(lines.iter().any(|l| l["kind"] == "in_game"));
    let _ = script.await.expect("server script");
}

/// Keys read from the install copy the way troved reads them: skipped without the install.
#[tokio::test]
async fn keys_from_the_install_like_troved() {
    let install = workspace().join("Trove/Games/Trove/Live");
    if !install.join("Trove_x64.exe").is_file() {
        eprintln!(
            "note: keys_from_the_install_like_troved: no install copy under Trove/; skipping"
        );
        return;
    }
    let catalog = trove_schema::Catalog::load(workspace().join("protocol")).expect("catalog");
    let fingerprint = trove_content::BuildFingerprint::from_install(&install).expect("fingerprint");
    let Some(profile) = catalog.profile_by_manifest_version(&fingerprint.manifest_version) else {
        eprintln!(
            "note: keys_from_the_install_like_troved: no profile for {}; skipping",
            fingerprint.manifest_version
        );
        return;
    };
    let material =
        trove_codec::load_framing_keys(profile, &install).expect("keys from the install");
    let server = FakeServer::bind_with(FramingKeys::new(material.key, material.iv)).await;
    drop(material);
    let as_addr = server.as_addr().to_string();
    let script = tokio::spawn(async move {
        let seen = serve_login(&server).await;
        (server, seen)
    });
    let output = trove_hc(&[
        "login",
        "--as",
        &as_addr,
        "--account-id",
        "12345678",
        "--install",
        &arg(&install),
        "--protocol",
        &arg(&workspace().join("protocol")),
    ])
    .await;
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("keys from the install"), "{stdout}");
    assert!(stdout.contains("in game after"), "{stdout}");
    let _ = script.await.expect("server script");
}
