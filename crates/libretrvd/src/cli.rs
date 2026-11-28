//! The `trvd` command line.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::config::DEFAULT_CONFIG_PATH;

/// LibreTRV server daemon: AuthServer, world instances and the admin socket.
///
/// Without a command, trvd runs the server until SIGTERM or SIGINT.
#[derive(Debug, Parser)]
#[command(name = "trvd", version = concat!(env!("CARGO_PKG_VERSION"), " (LibreTRV)"))]
pub struct Cli {
    /// Configuration file.
    #[arg(
        long,
        global = true,
        value_name = "PATH",
        default_value = DEFAULT_CONFIG_PATH
    )]
    pub config: PathBuf,

    /// What to do instead of running the server.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Commands.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// Check the configuration, the install fingerprint, the protocol profile, the key digests
    /// and the store path; print a summary without secrets; exit non-zero on any problem.
    CheckConfig,
    /// Write a content pack: a mini-install of only what trvd reads from the configured install,
    /// for a small machine's disk. It is game content: keep it to yourself.
    ContentPack {
        /// The new folder, or an empty one, outside the install.
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
    /// trvd's own accounts (auth.mode libre).
    #[command(subcommand)]
    Auth(AuthCommand),
}

/// `trvd auth` commands.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum AuthCommand {
    /// Write the ticket signing key into auth.secrets_dir (mode 0600); an existing key is kept.
    Init {
        /// Write a new key over an existing one: every ticket issued under the old one stops
        /// logging in.
        #[arg(long)]
        force: bool,
    },
    /// Write the players' launch kit (the launch scripts, libre-server.cfg and the key
    /// exchange's server.pem) into a folder.
    Kit {
        /// The folder, made when missing.
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn command_line_forms() {
        Cli::command().debug_assert();
        let cli = Cli::try_parse_from(["trvd"]).unwrap();
        assert_eq!(cli.config, PathBuf::from(DEFAULT_CONFIG_PATH));
        assert_eq!(cli.command, None);
        let cli = Cli::try_parse_from(["trvd", "--config", "/x.yaml"]).unwrap();
        assert_eq!(cli.config, PathBuf::from("/x.yaml"));
        for args in [
            &["trvd", "check-config", "--config", "/y.yaml"][..],
            &["trvd", "--config", "/y.yaml", "check-config"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            assert_eq!(cli.command, Some(Command::CheckConfig));
            assert_eq!(cli.config, PathBuf::from("/y.yaml"));
        }
        let cli = Cli::try_parse_from(["trvd", "content-pack", "--out", "/p"]).unwrap();
        let out = PathBuf::from("/p");
        assert_eq!(cli.command, Some(Command::ContentPack { out }));
        let cli = Cli::try_parse_from(["trvd", "auth", "init", "--force"]).unwrap();
        let init = AuthCommand::Init { force: true };
        assert_eq!(cli.command, Some(Command::Auth(init)));
    }
}
