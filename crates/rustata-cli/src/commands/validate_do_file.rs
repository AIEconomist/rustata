use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use clap::Args;
use rustata_kernel::runtime::source::{
    SourceItem, parse_source_items, parse_source_items_with_delimit,
};
use rustata_kernel::{ParserDiagnostic, SourceContext, parse_command_shape};
use serde::Serialize;

use crate::output::{CliResult, OutputMode, emit_error, emit_success};

#[derive(Debug, Clone, Args)]
pub struct ValidateDoFileArgs {
    #[arg(value_name = "DO_FILE")]
    pub do_file_path: PathBuf,

    #[arg(
        long,
        alias = "cwd",
        value_name = "WORKING_DIRECTORY",
        default_value = "."
    )]
    pub working_directory: PathBuf,
}

#[derive(Debug, Serialize)]
struct ValidatePayload {
    do_file_path: PathBuf,
    statement_count: usize,
    program_count: usize,
    diagnostics: Vec<ParserDiagnostic>,
}

pub fn run(args: ValidateDoFileArgs, mode: OutputMode) -> CliResult {
    let resolved = if args.do_file_path.is_absolute() {
        args.do_file_path.clone()
    } else {
        args.working_directory.join(&args.do_file_path)
    };
    let contents = match fs::read_to_string(&resolved) {
        Ok(c) => c,
        Err(err) => {
            return emit_error(
                "validate",
                601,
                format!("file {} not found: {err}", resolved.display()),
                mode,
            );
        }
    };

    let source_name = resolved.display().to_string();
    let items = match parse_source_items(&source_name, &contents) {
        Ok(items) => items,
        Err(err) => return emit_error("validate", err.rc(), err.to_string(), mode),
    };

    let mut statement_count = 0usize;
    let mut program_count = 0usize;
    let mut diagnostics = Vec::new();
    for item in items {
        match item {
            SourceItem::DefineProgram(program) => {
                program_count += 1;
                let body = program
                    .lines
                    .iter()
                    .map(|line| line.raw_source.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let body_items = match parse_source_items_with_delimit(
                    &program.name,
                    &body,
                    program.delimit_semicolon,
                ) {
                    Ok(body_items) => body_items,
                    Err(err) => return emit_error("validate", err.rc(), err.to_string(), mode),
                };
                for body_item in body_items {
                    if let SourceItem::Statement { text, .. } = body_item {
                        let parsed = parse_command_shape(
                            SourceContext {
                                source_path: Some(resolved.clone()),
                                source_name: program.name.clone(),
                            },
                            &text,
                        );
                        diagnostics.extend(parsed.diagnostics);
                    }
                }
            }
            SourceItem::Statement { text, .. } => {
                statement_count += 1;
                let parsed = parse_command_shape(
                    SourceContext {
                        source_path: Some(resolved.clone()),
                        source_name: source_name.clone(),
                    },
                    &text,
                );
                diagnostics.extend(parsed.diagnostics);
            }
        }
    }

    if !diagnostics.is_empty() {
        let msg = diagnostics
            .iter()
            .map(|d| format!("{}: {}", d.code, d.message))
            .collect::<Vec<_>>()
            .join("; ");
        return emit_error("validate", 198, msg, mode);
    }

    let payload = ValidatePayload {
        do_file_path: args.do_file_path,
        statement_count,
        program_count,
        diagnostics,
    };

    emit_success("validate", 0, &payload, mode, |p| {
        let mut out = String::new();
        let _ = writeln!(out, "validate: ok ({})", p.do_file_path.display());
        let _ = writeln!(
            out,
            "statements: {}, programs: {}",
            p.statement_count, p.program_count
        );
        out.trim_end().to_string()
    })
}
