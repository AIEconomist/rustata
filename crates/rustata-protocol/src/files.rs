//! The file methods (`files.*`).
//!
//! Relative path parameters are relative to the session's root, never to its current `cd`: the
//! path of an open do-file names the same file after a `cd`. Paths in results are root-relative
//! and `/`-separated.
//!
//! # A confined session (`serve`)
//!
//! Every path parameter is resolved with the kernel
//! [`WorkspaceRootPolicy`](rustata_kernel::WorkspaceRootPolicy): the FINAL path (after extension
//! inference) is canonicalized, and anything resolving outside the root fails with
//! [`codes::WORKSPACE_DENIED`] — unless the host granted the file individually
//! ([`WorkspaceRootPolicy::grant_file`](rustata_kernel::WorkspaceRootPolicy::grant_file)), which
//! is then addressed by its absolute path and never widens the root. Other host paths never
//! leave the session.
//!
//! # A session with access to every file (the desktop app)
//!
//! With [`FileAccess::Everywhere`](crate::FileAccess::Everywhere) (`open_root` in this module)
//! a path parameter may name any file. One outside the root is reported by its absolute path.
//! Paths keep the names the user gave them, without following links to other names: `Z:/paper`
//! stays that and does not become the server behind the drive letter.
//!
//! Files are read and written through descriptors opened by the kernel's confined opener (a
//! walk of the authorised canonical path that never follows a symbolic link), never by
//! reopening a checked path. `.dta` files go through the kernel's typed
//! [`StataSession::open_dta_path`] / [`StataSession::save_dta_path`]: no Stata command text is
//! built, so any name the OS allows (`$`, backslashes, quotes) round-trips. Nothing inside a
//! StataCorp installation directory is ever listed or previewed (the same clean-room guard the
//! ado loader applies).

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use rustata_kernel::runtime::ado_loader::{
    clean_room_dir_check, clean_room_source_check, is_stata_installation_dir,
};
use rustata_kernel::{
    PathAccess, SessionError, StataSession, WORKSPACE_DENIED_PREFIX, WORKSPACE_DENIED_RC,
};
use serde_json::{Value, json};

use crate::paths;
use crate::rpc::{Params, RpcError};
use crate::{MAX_READ_DO_BYTES, MAX_WRITE_DO_BYTES, codes};

/// Extensions `files.read_do` / `files.write_do` accept (a missing extension means `.do`).
pub const DO_EXTENSIONS: [&str; 3] = ["do", "ado", "doh"];
/// Extensions `files.import_data` accepts (CSV/TSV delimited and Excel workbooks).
pub const IMPORT_DATA_EXTENSIONS: [&str; 4] = ["csv", "tsv", "xlsx", "xls"];
/// Largest number of entries `files.list` returns.
pub const MAX_LIST_ENTRIES: usize = 10_000;

/// A path parameter: the file to open and its name in results.
struct Resolved {
    canonical: PathBuf,
    display: String,
}

fn access_name(access: PathAccess) -> &'static str {
    match access {
        PathAccess::Read => "read",
        PathAccess::Write => "write",
        PathAccess::Dir => "dir",
    }
}

fn verb(access: PathAccess) -> &'static str {
    match access {
        PathAccess::Read => "read",
        PathAccess::Write => "write",
        PathAccess::Dir => "use directory",
    }
}

/// The denial error for `raw` (host paths are deliberately not echoed).
fn denied(raw: &str, access: PathAccess) -> RpcError {
    RpcError::new(
        codes::WORKSPACE_DENIED,
        format!(
            "{WORKSPACE_DENIED_PREFIX} cannot {} {raw}: it resolves outside the workspace root",
            verb(access)
        ),
    )
    .with_data(json!({
        "path": raw,
        "access": access_name(access),
        "rc": WORKSPACE_DENIED_RC,
    }))
}

fn file_error(rc: i32, message: impl Into<String>, path: &str) -> RpcError {
    RpcError::new(codes::FILE_ERROR, message).with_data(json!({ "rc": rc, "path": path }))
}

/// The clean-room denial for `raw` (a StataCorp installation directory is never listed or read).
fn clean_room_denied(raw: &str, access: PathAccess) -> RpcError {
    RpcError::new(
        codes::WORKSPACE_DENIED,
        format!(
            "clean-room: cannot {} {raw}: it lies inside a StataCorp installation directory",
            verb(access)
        ),
    )
    .with_data(json!({
        "path": raw,
        "access": access_name(access),
        "rc": WORKSPACE_DENIED_RC,
        "clean_room": true,
    }))
}

/// Map a kernel failure for `raw`: a confinement denial (the path changed while it was being
/// opened) is [`codes::WORKSPACE_DENIED`]; anything else is [`codes::FILE_ERROR`] with the
/// kernel return code and any canonical host path scrubbed back to `display`.
fn kernel_error(
    err: &SessionError,
    raw: &str,
    canonical: &Path,
    display: &str,
    access: PathAccess,
) -> RpcError {
    let text = crate::handlers::error_text(err);
    if text.starts_with(WORKSPACE_DENIED_PREFIX) {
        return denied(raw, access);
    }
    let canonical_str = canonical.display().to_string();
    let scrubbed = if !canonical_str.is_empty() && canonical_str != display {
        text.replace(&canonical_str, display)
    } else {
        text
    };
    match err.rc() {
        601 => file_error(601, format!("file {raw} not found"), raw),
        602 => file_error(602, format!("file {raw} already exists"), raw),
        rc => file_error(rc, scrubbed, raw),
    }
}

fn validate_raw(raw: &str) -> Result<(), RpcError> {
    if raw.trim().is_empty() {
        return Err(RpcError::invalid_params("params.path must not be empty"));
    }
    if raw.chars().any(char::is_control) {
        return Err(RpcError::invalid_params(
            "params.path must not contain control characters",
        ));
    }
    Ok(())
}

/// `raw` with `ext` appended when its final component has no extension.
fn with_default_extension(raw: &str, ext: &str) -> String {
    let path = Path::new(raw);
    if path.extension().is_some() || raw.ends_with('/') {
        raw.to_string()
    } else {
        format!("{raw}.{ext}")
    }
}

/// The validated `params.path` with `ext` appended when it has no extension.
fn path_param(params: &Params<'_>, ext: &str) -> Result<String, RpcError> {
    let raw = params.required_str("path")?;
    validate_raw(raw)?;
    Ok(with_default_extension(raw, ext))
}

fn resolve(
    session: &StataSession,
    open_root: Option<&Path>,
    raw: &str,
    access: PathAccess,
) -> Result<Resolved, RpcError> {
    validate_raw(raw)?;
    if let Some(root) = open_root {
        let path = paths::locate(root, raw);
        let display = paths::display(root, &path);
        let canonical = if access == PathAccess::Write {
            write_target(path)
                .map_err(|err| file_error(603, format!("cannot write {raw}: {err}"), raw))?
        } else {
            path
        };
        return Ok(Resolved { canonical, display });
    }
    if let Some(mem_fs) = session.memory_fs() {
        let requested = Path::new(raw);
        let canonical = mem_fs
            .resolve_workspace(requested)
            .map_err(|_| denied(raw, access))?;
        let display = mem_fs
            .display_relative(&canonical)
            .unwrap_or_else(|| canonical.display().to_string());
        return Ok(Resolved { canonical, display });
    }
    let policy = session.workspace_policy();
    let requested = Path::new(raw);
    let canonical = if policy.is_confined() {
        policy
            .authorize(requested, access)
            .map_err(|_| denied(raw, access))?
    } else {
        session.working_directory().join(requested)
    };
    let display = policy
        .display_relative(&canonical)
        .unwrap_or_else(|| canonical.display().to_string());
    Ok(Resolved { canonical, display })
}

/// The file that saving to `path` changes. A new version takes the place of the file, so a link
/// is followed first: it stays, and the file it leads to is saved.
fn write_target(path: PathBuf) -> std::io::Result<PathBuf> {
    if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        fs::canonicalize(&path)
    } else {
        Ok(path)
    }
}

/// [`clean_room_source_check`] for a path that may contain links.
fn is_stata_source(path: &Path) -> bool {
    clean_room_source_check(path).is_err()
        || fs::canonicalize(path).is_ok_and(|real| clean_room_source_check(&real).is_err())
}

fn join_display(dir: &str, name: &str) -> String {
    if dir == "." {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// `files.list { dir? }`: entries of a directory (directories first, then by name). Dangling
/// links, in a confined session also links out of the root, and StataCorp installation
/// directories are omitted; listing an installation directory is refused.
pub fn list(
    session: &StataSession,
    open_root: Option<&Path>,
    params: &Value,
) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let raw = params.optional_str("dir")?.unwrap_or(".");
    let dir = resolve(session, open_root, raw, PathAccess::Dir)?;
    if let Some(mem_fs) = session.memory_fs() {
        if !mem_fs.is_dir(&dir.canonical) {
            return Err(file_error(601, format!("directory {raw} not found"), raw));
        }
        let dir_entries = mem_fs
            .list_dir(&dir.canonical)
            .map_err(|err| file_error(603, format!("cannot list {raw}: {err}"), raw))?;
        let truncated = dir_entries.len() > MAX_LIST_ENTRIES;
        let entries: Vec<Value> = dir_entries
            .into_iter()
            .take(MAX_LIST_ENTRIES)
            .map(|entry| {
                let kind = if entry.is_dir { "dir" } else { "file" };
                let extension = Path::new(&entry.name)
                    .extension()
                    .map(|ext| ext.to_string_lossy().to_ascii_lowercase());
                json!({
                    "name": entry.name,
                    "path": join_display(&dir.display, &entry.name),
                    "kind": kind,
                    "size": (!entry.is_dir).then_some(entry.size),
                    "extension": extension,
                    "symlink": false,
                })
            })
            .collect();
        return Ok(json!({
            "dir": dir.display,
            "entries": entries,
            "truncated": truncated,
        }));
    }
    if !dir.canonical.is_dir() {
        return Err(file_error(601, format!("directory {raw} not found"), raw));
    }
    if clean_room_dir_check(&dir.canonical).is_err() {
        return Err(clean_room_denied(raw, PathAccess::Dir));
    }
    let reader = fs::read_dir(&dir.canonical)
        .map_err(|err| file_error(603, format!("cannot list {raw}: {err}"), raw))?;
    let policy = session.workspace_policy();
    let mut entries: Vec<(bool, String, Value)> = Vec::new();
    let mut truncated = false;
    for entry in reader.flatten() {
        if entries.len() >= MAX_LIST_ENTRIES {
            truncated = true;
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let is_symlink = entry.file_type().is_ok_and(|kind| kind.is_symlink());
        if policy.is_confined() && policy.authorize(&path, PathAccess::Read).is_err() {
            continue;
        }
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.is_dir() && is_stata_installation_dir(&path) {
            continue;
        }
        let kind = if metadata.is_dir() {
            "dir"
        } else if metadata.is_file() {
            "file"
        } else {
            "other"
        };
        let extension = Path::new(&name)
            .extension()
            .map(|ext| ext.to_string_lossy().to_ascii_lowercase());
        let value = json!({
            "name": name,
            "path": join_display(&dir.display, &name),
            "kind": kind,
            "size": metadata.is_file().then_some(metadata.len()),
            "extension": extension,
            "symlink": is_symlink,
        });
        entries.push((kind != "dir", name, value));
    }
    entries.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    Ok(json!({
        "dir": dir.display,
        "entries": entries.into_iter().map(|(_, _, value)| value).collect::<Vec<_>>(),
        "truncated": truncated,
    }))
}

fn require_do_extension(raw_with_ext: &str) -> Result<(), RpcError> {
    let ext = Path::new(raw_with_ext)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if DO_EXTENSIONS.contains(&ext.as_str()) {
        Ok(())
    } else {
        Err(RpcError::invalid_params(format!(
            "params.path must name a .do, .ado or .doh file (got {raw_with_ext})"
        )))
    }
}

/// `files.read_do { path }`: the file is opened by descriptor, must pass the clean-room
/// installation check before any byte is read, and is read from that same descriptor.
pub fn read_do(
    session: &StataSession,
    open_root: Option<&Path>,
    params: &Value,
) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let raw = path_param(&params, "do")?;
    require_do_extension(&raw)?;
    let file = resolve(session, open_root, &raw, PathAccess::Read)?;
    if let Some(mem_fs) = session.memory_fs() {
        let bytes = mem_fs
            .read_bytes(&file.canonical)
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => {
                    file_error(601, format!("file {raw} not found"), &raw)
                }
                _ => file_error(603, format!("cannot read {raw}: {err}"), &raw),
            })?;
        if bytes.len() as u64 > MAX_READ_DO_BYTES {
            return Err(file_error(
                603,
                format!("file {raw} is larger than {MAX_READ_DO_BYTES} bytes"),
                &raw,
            ));
        }
        let size = bytes.len() as u64;
        let (content, lossy) = match String::from_utf8(bytes) {
            Ok(text) => (text, false),
            Err(err) => (String::from_utf8_lossy(err.as_bytes()).into_owned(), true),
        };
        return Ok(json!({
            "path": file.display,
            "content": content,
            "bytes": size,
            "lossy": lossy,
        }));
    }
    if is_stata_source(&file.canonical) {
        return Err(clean_room_denied(&raw, PathAccess::Read));
    }
    // Opening a named pipe would wait for a writer.
    if !file.canonical.is_file() {
        return Err(file_error(601, format!("file {raw} not found"), &raw));
    }
    let opened = session.open_read_confined(&file.canonical).map_err(|err| {
        if err.is_denied() {
            denied(&raw, PathAccess::Read)
        } else {
            file_error(601, format!("file {raw} not found"), &raw)
        }
    })?;
    // The descriptor's own path (canonical, symlink-free) passes the clean-room check too.
    if clean_room_source_check(&opened.path).is_err() {
        return Err(clean_room_denied(&raw, PathAccess::Read));
    }
    let metadata = opened
        .file
        .metadata()
        .map_err(|err| file_error(603, format!("cannot read {raw}: {err}"), &raw))?;
    if metadata.len() > MAX_READ_DO_BYTES {
        return Err(file_error(
            603,
            format!("file {raw} is larger than {MAX_READ_DO_BYTES} bytes"),
            &raw,
        ));
    }
    let mut bytes = Vec::new();
    opened
        .file
        .take(MAX_READ_DO_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| file_error(603, format!("cannot read {raw}: {err}"), &raw))?;
    if bytes.len() as u64 > MAX_READ_DO_BYTES {
        return Err(file_error(
            603,
            format!("file {raw} is larger than {MAX_READ_DO_BYTES} bytes"),
            &raw,
        ));
    }
    let size = bytes.len() as u64;
    let (content, lossy) = match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(err) => (String::from_utf8_lossy(err.as_bytes()).into_owned(), true),
    };
    Ok(json!({
        "path": file.display,
        "content": content,
        "bytes": size,
        "lossy": lossy,
    }))
}

/// The path of the existing do-file named by `params.path`.
pub(crate) fn read_do_path(
    session: &StataSession,
    open_root: Option<&Path>,
    params: &Value,
) -> Result<PathBuf, RpcError> {
    let params = Params::new(params);
    let raw = path_param(&params, "do")?;
    require_do_extension(&raw)?;
    let file = resolve(session, open_root, &raw, PathAccess::Read)?;
    if let Some(mem_fs) = session.memory_fs() {
        if !mem_fs.is_file(&file.canonical) {
            return Err(file_error(601, format!("file {raw} not found"), &raw));
        }
        return Ok(file.canonical);
    }
    if is_stata_source(&file.canonical) {
        return Err(clean_room_denied(&raw, PathAccess::Read));
    }
    if !file.canonical.is_file() {
        return Err(file_error(601, format!("file {raw} not found"), &raw));
    }
    Ok(file.canonical)
}

/// `files.write_do { path, content }`: atomically create or replace a do-file, through the
/// authorised parent directory's descriptor (exclusive temporary file, then `renameat`).
pub fn write_do(
    session: &StataSession,
    open_root: Option<&Path>,
    params: &Value,
) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let raw = path_param(&params, "do")?;
    let content = params.required_str("content")?;
    require_do_extension(&raw)?;
    if content.len() > MAX_WRITE_DO_BYTES {
        return Err(RpcError::invalid_params(format!(
            "params.content is larger than {MAX_WRITE_DO_BYTES} bytes"
        )));
    }
    let file = resolve(session, open_root, &raw, PathAccess::Write)?;
    if let Some(mem_fs) = session.memory_fs() {
        if mem_fs.is_dir(&file.canonical) {
            return Err(file_error(603, format!("{raw} is a directory"), &raw));
        }
        if !file.canonical.parent().is_some_and(|p| mem_fs.is_dir(p)) {
            return Err(file_error(
                601,
                format!("directory of {raw} not found"),
                &raw,
            ));
        }
        mem_fs
            .write_bytes(&file.canonical, content.as_bytes(), true, false)
            .map_err(|err| file_error(603, format!("cannot write {raw}: {err}"), &raw))?;
        return Ok(json!({ "path": file.display, "bytes": content.len() }));
    }
    if file.canonical.is_dir() {
        return Err(file_error(603, format!("{raw} is a directory"), &raw));
    }
    if !file.canonical.parent().is_some_and(Path::is_dir) {
        return Err(file_error(
            601,
            format!("directory of {raw} not found"),
            &raw,
        ));
    }
    let (dir, name) = session
        .open_parent_confined(&file.canonical)
        .map_err(|err| {
            if err.is_denied() {
                denied(&raw, PathAccess::Write)
            } else {
                file_error(601, format!("directory of {raw} not found"), &raw)
            }
        })?;
    dir.write_durably(&name, content.as_bytes(), true)
        .map_err(|err| file_error(603, format!("cannot write {raw}: {err}"), &raw))?;
    Ok(json!({ "path": file.display, "bytes": content.len() }))
}

/// `files.open_dta { path }`: `use` a `.dta` file (replacing the dataset), through the
/// kernel's typed [`StataSession::open_dta_path`] (no command text, so no quoting limits).
pub fn open_dta(
    session: &mut StataSession,
    open_root: Option<&Path>,
    params: &Value,
) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let raw = path_param(&params, "dta")?;
    let file = resolve(session, open_root, &raw, PathAccess::Read)?;
    if !session.fs_is_file(&file.canonical) {
        return Err(file_error(601, format!("file {raw} not found"), &raw));
    }
    session
        .open_dta_path(&file.canonical, true)
        .map_err(|err| {
            kernel_error(&err, &raw, &file.canonical, &file.display, PathAccess::Read)
        })?;
    Ok(json!({
        "path": file.display,
        "n_obs": session.dataset().n_obs(),
        "n_vars": session.dataset().n_vars(),
        "dataset_revision": session.dataset_revision(),
        "structural_revision": session.structural_revision(),
    }))
}

/// `files.import_data { path }`: import a CSV/TSV or Excel file directly by literal
/// path (replacing the dataset), through [`StataSession::import_delimited_path`] or
/// [`StataSession::import_excel_path`] (immune to `cd` and Stata command-line quoting).
pub fn import_data(
    session: &mut StataSession,
    open_root: Option<&Path>,
    params: &Value,
) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let raw = params.required_str("path")?;
    validate_raw(raw)?;
    let ext = Path::new(raw)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !IMPORT_DATA_EXTENSIONS.contains(&ext.as_str()) {
        return Err(RpcError::invalid_params(format!(
            "params.path must name a .csv, .tsv, .xlsx or .xls file (got {raw})"
        )));
    }
    let file = resolve(session, open_root, raw, PathAccess::Read)?;
    if !session.fs_is_file(&file.canonical) {
        return Err(file_error(601, format!("file {raw} not found"), raw));
    }
    let import_res = match ext.as_str() {
        "csv" | "tsv" => session.import_delimited_path(&file.canonical, true),
        "xlsx" | "xls" => session.import_excel_path(&file.canonical, true, true),
        _ => unreachable!(),
    };
    import_res
        .map_err(|err| kernel_error(&err, raw, &file.canonical, &file.display, PathAccess::Read))?;
    Ok(json!({
        "path": file.display,
        "n_obs": session.dataset().n_obs(),
        "n_vars": session.dataset().n_vars(),
        "dataset_revision": session.dataset_revision(),
        "structural_revision": session.structural_revision(),
    }))
}

/// `files.save_dta { path, replace? }`: `save` the dataset, through the kernel's typed
/// [`StataSession::save_dta_path`]: the bytes are committed through the authorised directory's
/// descriptor, and without `replace` an existing file is never overwritten (`r(602)`, checked
/// atomically).
pub fn save_dta(
    session: &mut StataSession,
    open_root: Option<&Path>,
    params: &Value,
) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let raw = path_param(&params, "dta")?;
    let replace = params.bool_or("replace", false)?;
    let file = resolve(session, open_root, &raw, PathAccess::Write)?;
    if session.fs_exists(&file.canonical) && !replace {
        return Err(file_error(602, format!("file {raw} already exists"), &raw));
    }
    if session.fs_is_dir(&file.canonical) {
        return Err(file_error(603, format!("{raw} is a directory"), &raw));
    }
    if !file
        .canonical
        .parent()
        .is_some_and(|p| session.fs_is_dir(p))
    {
        return Err(file_error(
            601,
            format!("directory of {raw} not found"),
            &raw,
        ));
    }
    let (_, bytes) = session
        .save_dta_path(&file.canonical, replace)
        .map_err(|err| {
            kernel_error(
                &err,
                &raw,
                &file.canonical,
                &file.display,
                PathAccess::Write,
            )
        })?;
    Ok(json!({ "path": file.display, "bytes": bytes }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows-style and Unix-hostile characters in a path parameter are passed through
    /// unchanged: only control characters and empty paths are refused, and the default
    /// extension is appended verbatim (no Stata quoting, escaping or macro expansion).
    #[test]
    fn path_parameters_keep_backslashes_dollars_quotes_and_drive_letters() {
        for raw in [
            r"C:\Users\Ann Lee\cost$2026",
            r"\\server\share\panel`x'",
            r"D:\data\wave 1\$HOME",
            "dir_or_back\\slash",
            "quote\"name",
        ] {
            assert!(validate_raw(raw).is_ok(), "{raw}");
            let with_ext = with_default_extension(raw, "dta");
            assert!(with_ext.starts_with(raw), "{raw} -> {with_ext}");
            assert!(with_ext.ends_with(".dta"), "{raw} -> {with_ext}");
            let params = json!({ "path": raw });
            let params = Params::new(&params);
            assert_eq!(path_param(&params, "dta").unwrap(), with_ext);
        }
        // An explicit extension is kept exactly.
        assert_eq!(
            with_default_extension(r"C:\x\cost$2026.dta", "dta"),
            r"C:\x\cost$2026.dta"
        );
        assert!(validate_raw("bad\u{7}bell").is_err());
        assert!(validate_raw("  ").is_err());
    }
}
