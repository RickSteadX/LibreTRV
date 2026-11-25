//! trvctl binary; the commands live in the library crate of the same name.

use std::process::ExitCode;

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("trvctl: cannot start the async runtime: {error}");
            return ExitCode::from(libretrvctl::EXIT_ERROR);
        }
    };
    let mut io = libretrvctl::Io::stdio();
    ExitCode::from(runtime.block_on(libretrvctl::run(std::env::args_os(), &mut io)))
}
