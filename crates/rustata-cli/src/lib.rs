//! The `rustata` command line. `rustata-cli` is this and nothing else; the desktop app runs it when
//! it is started with [`APP_FLAG`], so that one install gives both.

mod commands;
mod live_output;
mod output;

use std::ffi::OsString;

use clap::{Args, Parser, Subcommand};

use crate::output::{CliError, CliResult, OutputMode};

/// Starts the desktop app's program as the command line instead: `rustata-app --cli run a.do`.
pub const APP_FLAG: &str = "--cli";

#[derive(Debug, Parser)]
#[command(name = "rustata-cli")]
#[command(about = "Pure-Rust Stata execution CLI", version)]
struct Cli {
    #[command(flatten)]
    output: OutputArgs,

    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Debug, Clone, Args)]
struct OutputArgs {
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum CliCommand {
    /// Execute a Stata `.do` file in a process-scoped session.
    #[command(alias = "run-do-file")]
    Run(commands::run_do_file::RunDoFileArgs),

    /// Evaluate a single Stata command or inline snippet in a process-scoped session.
    #[command(alias = "run-command")]
    Eval(commands::run_command::RunCommandArgs),

    /// Scan a project directory for `.do` entrypoints, data inputs, and static findings.
    #[command(alias = "inspect-project")]
    Inspect(commands::inspect_project::InspectProjectArgs),

    /// Dry-run parse/syntax validation of a `.do` file (no execution or admission matrix).
    #[command(alias = "validate-do-file")]
    Validate(commands::validate_do_file::ValidateDoFileArgs),

    /// Inspect persisted session command transcripts (live dataset/estimate state is process-scoped).
    SessionHistory(commands::session_history::SessionHistoryArgs),

    /// Export a cleaned replayable `.do` script from a persisted session transcript.
    SessionScript(commands::session_script::SessionScriptArgs),

    /// Serve the browser workbench (HTTP + WebSocket) for one confined Rustata session.
    Serve(commands::serve::ServeArgs),

    /// Internal differential-harness capture protocol (not a public interface).
    #[command(name = "__diff-capture", hide = true)]
    DiffCapture(commands::diff_capture::DiffCaptureArgs),

    /// Internal release-harness protocol: print the embedded source-content fingerprint.
    #[command(name = "__build-fingerprint", hide = true)]
    BuildFingerprint,
}

/// Runs the command line with `args`, the program's name first, and returns its exit code. Wrong
/// arguments, `--help` and `--version` end the process here, as clap does.
pub fn run<I>(args: I) -> i32
where
    I: IntoIterator<Item = OsString>,
{
    exit_code(execute(Cli::parse_from(args)))
}

/// [`run`] for the desktop app, whose install has no files for `serve` to hand to a browser.
pub fn run_in_app<I>(args: I) -> i32
where
    I: IntoIterator<Item = OsString>,
{
    let cli = Cli::parse_from(args);
    if let CliCommand::Serve(args) = &cli.command
        && args.assets_dir.is_none()
    {
        eprintln!(
            "`rustata serve` is not part of the desktop app. Use the app itself, or get the \
             command-line download from https://rustata.org/downloads."
        );
        return 1;
    }
    exit_code(execute(cli))
}

fn exit_code(result: CliResult) -> i32 {
    match result {
        Ok(()) => 0,
        Err(CliError::ExecutionFailed) => 1,
        Err(CliError::Json(json_error)) => {
            eprintln!("json serialization error: {json_error}");
            2
        }
    }
}

/// Output that nobody reads any more, as in `rustata run a.do | head`, ends the program without the
/// crash report that `println!` would give. A full disk still gets its report.
fn end_quietly_when_the_reader_stops() {
    // The shell's own code for a program stopped by a closed pipe.
    const CLOSED_PIPE: i32 = 141;
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if panic.payload_as_str().is_some_and(is_closed_pipe) {
            std::process::exit(CLOSED_PIPE);
        }
        report(panic);
    }));
}

/// Whether `println!` stopped because its reader has gone: 32 on Unix, 109 and 232 on Windows.
fn is_closed_pipe(message: &str) -> bool {
    let codes: &[&str] = if cfg!(windows) {
        &["(os error 109)", "(os error 232)"]
    } else {
        &["(os error 32)"]
    };
    message.starts_with("failed printing to stdout")
        && codes.iter().any(|code| message.ends_with(code))
}

fn execute(cli: Cli) -> CliResult {
    // `serve` goes on for its browser whether or not anyone reads what it prints.
    if !matches!(cli.command, CliCommand::Serve(_)) {
        end_quietly_when_the_reader_stops();
    }
    let output_mode = if cli.output.json {
        OutputMode::Json
    } else {
        OutputMode::Text
    };

    match cli.command {
        CliCommand::Run(args) => commands::run_do_file::run(args, output_mode),
        CliCommand::Eval(args) => commands::run_command::run(args, output_mode),
        CliCommand::Inspect(args) => commands::inspect_project::run(args, output_mode),
        CliCommand::Validate(args) => commands::validate_do_file::run(args, output_mode),
        CliCommand::SessionHistory(args) => commands::session_history::run(args, output_mode),
        CliCommand::SessionScript(args) => commands::session_script::run(args, output_mode),
        CliCommand::Serve(args) => commands::serve::run(&args, output_mode),
        CliCommand::DiffCapture(args) => commands::diff_capture::run(args),
        CliCommand::BuildFingerprint => commands::build_fingerprint::run(),
    }
}

#[cfg(test)]
mod tests {
    use super::is_closed_pipe;

    #[test]
    fn only_a_reader_that_has_gone_is_quiet() {
        let gone = if cfg!(windows) { 232 } else { 32 };
        let closed = std::io::Error::from_raw_os_error(gone);
        assert!(is_closed_pipe(&format!(
            "failed printing to stdout: {closed}"
        )));
        assert!(!is_closed_pipe(
            "failed printing to stdout: No space left on device (os error 28)"
        ));
        assert!(!is_closed_pipe(&format!("could not write a.dta: {closed}")));
    }
}
