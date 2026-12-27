//! `rustata` in a terminal. Starts the desktop app's program, which lies beside this one, as the
//! command line (`src/terminal.rs`). It has no engine of its own, so the app and the command line
//! are always the same version.

use std::process::Command;

fn main() {
    let app = std::env::current_exe()
        // Through the link, to the folder of the app.
        .and_then(std::fs::canonicalize)
        .map(|this| this.with_file_name(format!("rustata-app{}", std::env::consts::EXE_SUFFIX)));
    let failed = match app {
        Ok(app) => {
            let mut command = Command::new(&app);
            // `rustata_cli::APP_FLAG`, without linking the engine for it.
            command.arg("--cli").args(std::env::args_os().skip(1));
            format!("cannot start {}: {}", app.display(), run(&mut command))
        }
        Err(err) => format!("cannot find the Rustata app: {err}"),
    };
    eprintln!("rustata: {failed}");
    std::process::exit(127);
}

/// Becomes the command line. Returns only when it cannot start.
#[cfg(unix)]
fn run(command: &mut Command) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    command.exec()
}

/// Waits for the command line and ends with its exit code. Returns only when it cannot start.
#[cfg(windows)]
fn run(command: &mut Command) -> std::io::Error {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }
    /// Ctrl+C is for the command line. This program stays to pass on how it ended.
    unsafe extern "system" fn ignore(_event: u32) -> i32 {
        1
    }
    // SAFETY: `ignore` lives as long as the program and touches nothing.
    unsafe { SetConsoleCtrlHandler(Some(ignore), 1) };
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(err) => err,
    }
}
