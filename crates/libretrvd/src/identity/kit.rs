//! `trvd auth kit --out DIR`: the launch kit an admin hands players, for the game's own login
//! window (docs/runbooks/players.md). It holds the two launch scripts, and `libre-server.cfg`
//! with the login endpoint's public address and the AS's. It also holds `README.txt` for the
//! player ([`PLAYER_TEXT`]), and `server.pem`, the key exchange's public key, unless
//! `auth.key_exchange` is off: a client given it starts every connection with the exchange.

use std::io::Write;
use std::net::IpAddr;
use std::path::Path;

use crate::config::{Config, KeyExchangeMode};

/// The Linux launcher (Steam's Proton).
const LAUNCH_SH: &str = include_str!("../../../../tools/libre-launch.sh");

/// The Windows launcher.
const LAUNCH_BAT: &str = include_str!("../../../../tools/libre-launch.bat");

/// The kit's `README.txt`: how a player starts and signs up (docs/runbooks/players.md).
pub const PLAYER_TEXT: &str = "\
Playing on this LibreTRV server
===============================

Start TRV with this kit: double-click libre-launch.bat (Windows), or run
./libre-launch.sh (Linux, Steam's Proton). The first start may ask for the
folder holding Trove_x64.exe (Games/Trove/Live).

First login: type a new username and password, then your invite code in the box.

- The username (3 to 24 letters, digits, _ - .) is private; the password is
  8 characters or more.
- A box opens with \"Welcome! Type the code you were given in this box.\"
  Type the code there without its dash and press OK.
- \"Invite accepted!\": type the name you want in game in the same box.
- Finish within 15 minutes, or the username is free again and you start over.
- Open sign-up asks no code: the box asks your name at once.
- A setup code from the admin (an account from before) goes in the same box
  and brings back your old account.

Next time the window fills in your username: type your password.
Forgot it? Ask the admin for a reset code, log in with your username and a new
password, and type the code in the box.
";

/// The public key of the key exchange in `auth.secrets_dir`, which the kit carries as
/// `server.pem`.
pub const KX_PUBLIC_FILE: &str = "kx-public.pem";

/// `libre-server.cfg` of `config`: `AUTH_URL` from `auth.public_url`, `AS_ADDRESS` from
/// `world.public_world_address` and the first `listen.as` port.
pub fn server_cfg(config: &Config) -> Result<String, String> {
    let url = config.auth.public_url.as_deref().ok_or(
        "auth.public_url is not set: the kit needs the address players reach the login endpoint at",
    )?;
    let port = config
        .listen
        .as_addrs
        .first()
        .ok_or("listen.as is empty")?
        .port();
    let host = &config.world.public_world_address;
    let host = match host.parse::<IpAddr>() {
        Ok(IpAddr::V6(ip)) => format!("[{ip}]"),
        _ => host.clone(),
    };
    Ok(format!(
        "# The LibreTRV server the launch scripts start TRV against (`trvd auth kit`).\n\
         AUTH_URL={url}\nAS_ADDRESS={host}:{port}\n"
    ))
}

/// Writes the kit into `dir` (made when missing); prints what it wrote to `out`. Returns whether
/// it succeeded.
pub fn write_kit(config: &Config, dir: &Path, out: &mut dyn Write) -> bool {
    match write(config, dir, out) {
        Ok(()) => true,
        Err(error) => {
            let _ = writeln!(out, "error: {error}");
            false
        }
    }
}

fn write(config: &Config, dir: &Path, out: &mut dyn Write) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let cfg = server_cfg(config)?;
    let pem = match config.auth.key_exchange {
        KeyExchangeMode::Off => None,
        KeyExchangeMode::Allow | KeyExchangeMode::Require => {
            let path = config.auth.secrets_dir.join(KX_PUBLIC_FILE);
            let pem = std::fs::read(&path).map_err(|error| {
                format!(
                    "the kit's server.pem, {}: {error} (`trvd auth init` writes it; run both as \
                     root or trvd's user)",
                    path.display()
                )
            })?;
            Some(pem)
        }
    };
    let shown = |error: std::io::Error| format!("{}: {error}", dir.display());
    std::fs::create_dir_all(dir).map_err(shown)?;
    let mut files: Vec<(&str, &[u8])> = vec![
        ("libre-launch.sh", LAUNCH_SH.as_bytes()),
        ("libre-launch.bat", LAUNCH_BAT.as_bytes()),
        ("libre-server.cfg", cfg.as_bytes()),
        ("README.txt", PLAYER_TEXT.as_bytes()),
    ];
    if let Some(pem) = &pem {
        files.push(("server.pem", pem));
    }
    for (name, bytes) in files {
        let path = dir.join(name);
        std::fs::write(&path, bytes).map_err(shown)?;
        let mode = if name.ends_with(".sh") { 0o755 } else { 0o644 };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).map_err(shown)?;
        let _ = writeln!(out, "wrote {}", path.display());
    }
    if pem.is_none() {
        // One left by an earlier kit in this folder would still start the exchange.
        let stale = dir.join("server.pem");
        if stale.exists() {
            std::fs::remove_file(&stale).map_err(shown)?;
        }
        let _ = writeln!(
            out,
            "no server.pem: auth.key_exchange is off, so the kit runs without the key exchange"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client with `server.pem` starts with the key exchange, which `off` refuses: that kit goes
    /// without it, and the others are not written without it.
    #[test]
    fn server_pem_follows_the_key_exchange() {
        let dir = tempfile::tempdir().unwrap();
        let (keys, kit) = (dir.path().join("auth"), dir.path().join("kit"));
        let mut config = Config::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/trvd.example.yaml"
        ))
        .unwrap();
        config.auth.public_url = Some("https://trv.example.org".to_owned());
        config.auth.secrets_dir.clone_from(&keys);
        let mut out = Vec::new();
        config.auth.key_exchange = KeyExchangeMode::Require;
        assert!(!write_kit(&config, &kit, &mut out), "no key to hand out");
        assert!(crate::identity_init(&keys, false, &mut out));
        assert!(write_kit(&config, &kit, &mut out));
        assert!(kit.join("server.pem").exists());
        config.auth.key_exchange = KeyExchangeMode::Off;
        assert!(write_kit(&config, &kit, &mut out));
        assert!(kit.join("libre-server.cfg").exists() && !kit.join("server.pem").exists());
    }
}
