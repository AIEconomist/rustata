use rustata_kernel::commands::pkg_mirror::{
    BinaryPackageDiagnostic, parse_binary_package_diagnostic,
};
use serde::Serialize;
use serde_json::Value;

pub type CliResult = Result<(), CliError>;

#[derive(Debug)]
pub enum CliError {
    ExecutionFailed,
    Json(serde_json::Error),
}

impl From<serde_json::Error> for CliError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Text,
    Json,
}

#[derive(Debug, Serialize)]
struct JsonEnvelope<T: Serialize> {
    ok: bool,
    operation: &'static str,
    rc: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    payload: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonErrorBody>,
}

#[derive(Debug, Serialize)]
struct JsonErrorBody {
    rc: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<BinaryPackageDiagnostic>,
}

pub fn emit_success<T: Serialize>(
    operation: &'static str,
    rc: i32,
    payload: &T,
    mode: OutputMode,
    render_text: impl FnOnce(&T) -> String,
) -> CliResult {
    match mode {
        OutputMode::Text => {
            let text = render_text(payload);
            if !text.is_empty() {
                println!("{text}");
            }
        }
        OutputMode::Json => {
            let envelope = JsonEnvelope {
                ok: true,
                operation,
                rc,
                payload: Some(payload),
                error: None,
            };
            println!("{}", serde_json::to_string_pretty(&envelope)?);
        }
    }
    Ok(())
}

/// The code comes first, so the same one at the end of an engine message is left out.
fn error_line(operation: &str, rc: i32, message: &str) -> String {
    let code = format!("(r({rc}))");
    let message = message.strip_suffix(&code).map_or(message, str::trim_end);
    format!("{operation}: error {code}: {message}")
}

pub fn emit_error(
    operation: &'static str,
    rc: i32,
    message: impl Into<String>,
    mode: OutputMode,
) -> CliResult {
    let raw_message = message.into();
    let diagnostic = parse_binary_package_diagnostic(rc, &raw_message);
    let display_message = match &diagnostic {
        Some(diag) => diag.format_cli_message(),
        None => raw_message,
    };
    match mode {
        OutputMode::Text => {
            eprintln!("{}", error_line(operation, rc, &display_message));
        }
        OutputMode::Json => {
            let envelope = JsonEnvelope::<Value> {
                ok: false,
                operation,
                rc,
                payload: None,
                error: Some(JsonErrorBody {
                    rc,
                    message: display_message,
                    diagnostic,
                }),
            };
            println!("{}", serde_json::to_string_pretty(&envelope)?);
        }
    }
    Err(CliError::ExecutionFailed)
}

#[cfg(test)]
mod tests {
    use super::error_line;

    #[test]
    fn an_error_shows_its_code_once() {
        for (rc, message, shown) in [
            (
                111,
                "variable y not found (r(111))",
                "run: error (r(111)): variable y not found",
            ),
            (198, "invalid syntax", "run: error (r(198)): invalid syntax"),
            // Another code than the command's own says something.
            (
                111,
                "stopped after (r(601))",
                "run: error (r(111)): stopped after (r(601))",
            ),
        ] {
            assert_eq!(error_line("run", rc, message), shown);
        }
    }
}
