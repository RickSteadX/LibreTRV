//! trove-admin-gui binary: binds, prints the start link and serves until Ctrl-C or SIGTERM.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use trove_admin::DEFAULT_SOCKET_PATH;
use trove_admin_gui::{DEFAULT_LISTEN, Gui, Settings};

/// A local web page for troved's admin methods, over its admin socket.
#[derive(Debug, Parser)]
#[command(name = "trove-admin-gui", version)]
struct Cli {
    /// troved's admin socket.
    #[arg(long, env = "TROVED_ADMIN_SOCK", default_value = DEFAULT_SOCKET_PATH, value_name = "PATH")]
    socket: PathBuf,
    /// Address to listen on; a loopback one unless --allow-remote.
    #[arg(long, default_value = DEFAULT_LISTEN, value_name = "ADDR")]
    listen: SocketAddr,
    /// Listen on a non-loopback address too. The GUI speaks plain HTTP: anyone who can see the
    /// traffic sees the token.
    #[arg(long)]
    allow_remote: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("trove-admin-gui: cannot start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(run(cli))
}

async fn run(cli: Cli) -> ExitCode {
    let gui = match Gui::bind(Settings {
        socket: cli.socket.clone(),
        listen: cli.listen,
        allow_remote: cli.allow_remote,
    })
    .await
    {
        Ok(gui) => gui,
        Err(error) => {
            eprintln!("trove-admin-gui: {error}");
            return ExitCode::FAILURE;
        }
    };
    if !gui.local_addr().ip().is_loopback() {
        eprintln!(
            "trove-admin-gui: warning: listening on {} in plain HTTP; the token travels unencrypted",
            gui.local_addr()
        );
    }
    println!(
        "trove-admin-gui: admin socket {}\ntrove-admin-gui: open {}\n\
         trove-admin-gui: Ctrl-C stops it",
        cli.socket.display(),
        gui.start_url()
    );
    gui.serve_until(shutdown()).await;
    ExitCode::SUCCESS
}

/// Ctrl-C or SIGTERM.
async fn shutdown() {
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
}
