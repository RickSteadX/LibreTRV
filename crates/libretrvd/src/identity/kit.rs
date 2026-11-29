//! `trvd auth kit --out DIR`: the launch kit an admin hands players, for the game's own login
//! window (docs/runbooks/players.md): the two launch scripts, `libre-server.cfg` with the login
//! endpoint's public address and the AS's, `README.txt` for the player ([`PLAYER_TEXT`]), and
//! `server.pem`, the key exchange's public key, when `trvd auth init` wrote one. No ticket, no
//! hosts edit, no administrator rights.

use std::io::Write;
use std::net::IpAddr;
use std::path::Path;

use crate::config::Config;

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
///
/// # Errors
///
/// What the configuration lacks.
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
    let shown = |error: std::io::Error| format!("{}: {error}", dir.display());
    std::fs::create_dir_all(dir).map_err(shown)?;
    let pem = std::fs::read(config.auth.secrets_dir.join(KX_PUBLIC_FILE)).ok();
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
        let _ = writeln!(
            out,
            "no {} in auth.secrets_dir: the kit runs without the key exchange (`trvd auth init` \
             writes one)",
            KX_PUBLIC_FILE
        );
    }
    Ok(())
}
