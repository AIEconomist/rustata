//! Hidden `rustata-cli __build-fingerprint` subcommand: prints the source-content fingerprint
//! embedded at build time by `build.rs` (internal release-harness protocol, not a public
//! interface).
//!
//! The release benchmark harness recomputes the same SHA-256 manifest from the live workspace
//! bytes and requires it to equal this one, so a stale binary is detected from file CONTENT
//! (never from modification times, which can be backdated).

use serde::Serialize;

use crate::output::{CliError, CliResult};

/// Schema tag of the printed JSON document.
pub const BUILD_FINGERPRINT_SCHEMA: &str = "rustata.build_fingerprint";

/// `<sha256>  <workspace-relative path>` per fingerprinted file, sorted by path.
pub const SOURCE_MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/source_manifest.txt"));
/// SHA-256 of [`SOURCE_MANIFEST`].
pub const SOURCE_SHA256: &str = env!("RUSTATA_SOURCE_SHA256");
/// Cargo profile the binary was built with (`release` / `debug`).
pub const BUILD_PROFILE: &str = env!("RUSTATA_BUILD_PROFILE");
/// Optimization level the binary was built with.
pub const BUILD_OPT_LEVEL: &str = env!("RUSTATA_BUILD_OPT_LEVEL");

#[derive(Debug, Serialize)]
struct FingerprintFile<'a> {
    path: &'a str,
    sha256: &'a str,
}

#[derive(Debug, Serialize)]
struct Fingerprint<'a> {
    schema: &'a str,
    source_sha256: &'a str,
    profile: &'a str,
    opt_level: &'a str,
    files: Vec<FingerprintFile<'a>>,
}

/// Print the embedded fingerprint as one JSON document.
pub fn run() -> CliResult {
    let files: Vec<FingerprintFile<'_>> = SOURCE_MANIFEST
        .lines()
        .filter_map(|line| line.split_once("  "))
        .map(|(sha256, path)| FingerprintFile { path, sha256 })
        .collect();
    let fingerprint = Fingerprint {
        schema: BUILD_FINGERPRINT_SCHEMA,
        source_sha256: SOURCE_SHA256,
        profile: BUILD_PROFILE,
        opt_level: BUILD_OPT_LEVEL,
        files,
    };
    let json = serde_json::to_string(&fingerprint).map_err(CliError::Json)?;
    println!("{json}");
    Ok(())
}
