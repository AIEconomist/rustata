use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::DifferentialError;
use crate::schema::DiffCase;

/// Executable fixture extensions admitted only when pinned (`DiffCase::with_pinned_source`).
const PINNABLE_EXECUTABLE_EXTENSIONS: [&str; 3] = [".ado", ".mata", ".class"];
/// Compiled / native artifacts that can never be scanned and are always rejected.
const FORBIDDEN_BINARY_EXTENSIONS: [&str; 6] = [".mlib", ".mo", ".plugin", ".dll", ".so", ".dylib"];
/// `sysdir` codewords that must never appear as a project-local `adopath` entry.
const SYSDIR_CODEWORDS: [&str; 7] = [
    "base", "site", "plus", "personal", "oldplace", "stata", "updates",
];

/// SHA-256 digests of every member of the pure-source community packages pinned in Rustata's
/// built-in package catalog (`rustata_kernel::commands::pkg_mirror::builtin_manifest`):
/// the exact reviewed bytes of the census community econometrics packages.
///
/// A pinned `.ado` / `.mata` fixture whose bytes hash to one of these digests is scanned under
/// [`ScanPolicy::CatalogPinnedCommunity`]: the community-`.ado` allowance plus a narrow set of
/// false-positive / dynamic-construct allowances (see [`is_catalog_pinned_digest`]). Every hard
/// block stays enforced for it.
fn catalog_pinned_digests() -> &'static BTreeSet<String> {
    use rustata_kernel::commands::pkg_mirror::{PackageKind, builtin_manifest};
    static DIGESTS: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    DIGESTS.get_or_init(|| {
        builtin_manifest()
            .packages
            .iter()
            .filter(|package| package.kind == PackageKind::PureSource)
            .flat_map(|package| package.members.iter())
            .filter(|member| {
                let file = member.file.to_ascii_lowercase();
                file.ends_with(".ado") || file.ends_with(".mata")
            })
            .filter_map(|member| member.sha256.as_deref())
            .map(|sha| sha.trim().to_ascii_lowercase())
            .filter(|sha| sha.len() == 64)
            .collect()
    })
}

/// `true` when `sha256` (lowercase hex) is the exact digest of a pure-source community `.ado` /
/// `.mata` member of the built-in package catalog. Such a pinned fixture is scanned under
/// [`ScanPolicy::CatalogPinnedCommunity`], which on top of the community-`.ado` allowance
/// admits ONLY: dynamic / macro-built Mata `stata()` / `_stata()` commands, `findfile` of any
/// target, `do` / `run` / `include` targets built from run-time macros (never descended; Rustata
/// still refuses any non-admitted source at run time), and commented-out `set trace` lines.
/// `viewsource`, uncaptured `which`, StataCorp installation / licence paths, `sysdir` and
/// `c(sysdir_*)` / `c(adopath)` queries, live `set trace`, shell escapes (`!`, `shell`,
/// `xshell`, uncaptured `winexec`), project-local `adopath`, file writers and compiled binaries
/// stay rejected.
#[must_use]
pub fn is_catalog_pinned_digest(sha256: &str) -> bool {
    catalog_pinned_digests().contains(&sha256.trim().to_ascii_lowercase())
}

/// Lowercase hex SHA-256 of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// `true` when `rel_path` is an ADMITTED executable source of `case`: a `.do` input or any
/// pinned source (SHA-256 + provenance), whatever its suffix. Only admitted sources may be
/// executed by `do` / `run` / `include` or autoloaded as an `.ado`; both engines' inputs are
/// clean-room scanned on the exact staged bytes, and Rustata enforces the admission set (with
/// SHA-256) at execution time.
#[must_use]
pub fn is_admitted_source(case: &DiffCase, rel_path: &str) -> bool {
    case.pinned_sources.contains_key(rel_path)
        || (rel_path.to_ascii_lowercase().ends_with(".do")
            && (case.input_files.contains_key(rel_path)
                || case.host_input_files.contains_key(rel_path)))
}

/// All declared input paths of `case` (inline and host-staged).
fn declared_inputs(case: &DiffCase) -> Vec<&str> {
    case.input_files
        .keys()
        .chain(case.host_input_files.keys())
        .map(String::as_str)
        .collect()
}

/// The exact bytes of every declared input of `case`: inline fixtures borrowed, host fixtures
/// read ONCE (refusing a symlinked final component).
pub type CaseInputBytes<'a> = BTreeMap<String, Cow<'a, [u8]>>;

/// Admission checks that need only the declared staging PATH, never the bytes: a compiled /
/// native fixture (`.mlib`, `.mo`, `.plugin`, `.dll`, `.so`, `.dylib`) is always forbidden, and
/// an executable `.ado` / `.mata` / `.class` fixture must be pinned (`DiffCase::pinned_sources`).
/// [`load_case_inputs`] runs this on EVERY declared input before a single host fixture is opened,
/// so the bytes of a forbidden or unpinned executable host file are never read.
pub fn precheck_fixture_path(case: &DiffCase, rel_path: &str) -> Result<(), DifferentialError> {
    let lower = rel_path.to_ascii_lowercase();
    if FORBIDDEN_BINARY_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        return Err(DifferentialError::CleanRoomViolation {
            line: 1,
            reason: format!(
                "compiled/native fixture `{rel_path}` cannot be scanned and is forbidden in clean-room differential inputs"
            ),
        });
    }
    let is_executable = PINNABLE_EXECUTABLE_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(ext));
    if is_executable && !case.pinned_sources.contains_key(rel_path) {
        return Err(DifferentialError::CleanRoomViolation {
            line: 1,
            reason: format!(
                "executable `.ado`/`.mata` fixture `{rel_path}` is forbidden in clean-room differential inputs unless pinned (sha256 + provenance)"
            ),
        });
    }
    Ok(())
}

/// Host-file suffixes that are never opened as a fixture, whatever staging name they are
/// declared under: compiled / native artifacts, Stata logs and licences.
const FORBIDDEN_HOST_SUFFIXES: [&str; 10] = [
    ".mlib", ".plugin", ".so", ".dll", ".dylib", ".class", ".jar", ".exe", ".log", ".lic",
];
/// Executable Stata host-file suffixes that may only be staged under an explicit source pin.
const PINNED_HOST_SUFFIXES: [&str; 3] = [".ado", ".mata", ".mo"];
/// Files whose presence marks a directory as (part of) a StataCorp installation.
const STATA_INSTALLATION_MARKERS: [&str; 10] = [
    "stata.lic",
    "stata",
    "stata-se",
    "stata-mp",
    "stata-be",
    "xstata",
    "xstata-se",
    "xstata-mp",
    "StataSE",
    "StataMP",
];

/// `host_path` made absolute (against the current directory) and lexically normalized; no
/// component of it is opened.
fn absolute_host_path(host_path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let joined = if host_path.is_absolute() {
        host_path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("/"))
            .join(host_path)
    };
    let mut out = std::path::PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `true` when the components of `path` name a StataCorp installation tree: an `ado/base` /
/// `ado/site` / `ado/updates` tree or a `/usr/local/stata*` / `/Applications/Stata*` tree
/// (case-insensitive). Purely lexical: nothing is opened or `stat`ed.
fn path_names_stata_installation_tree(path: &std::path::Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    parts
        .windows(2)
        .any(|w| w[0] == "ado" && matches!(w[1].as_str(), "base" | "site" | "updates"))
        || parts
            .windows(4)
            .any(|w| w[0] == "/" && w[1] == "usr" && w[2] == "local" && w[3].starts_with("stata"))
        || parts
            .windows(2)
            .any(|w| w[0] == "applications" && w[1].starts_with("stata"))
}

/// Whether directory `dir` (by path) holds a Stata executable or licence marker file. Fails
/// closed: a marker lookup failing with anything but `ENOENT` / `ENOTDIR` (`EACCES`, `ELOOP`,
/// `EIO`, ...) is an `Err`, never "no marker".
fn dir_holds_stata_marker(dir: &std::path::Path) -> std::io::Result<bool> {
    for marker in STATA_INSTALLATION_MARKERS {
        if crate::driver::safe_fs::path_is_regular_file(&dir.join(marker))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `host_path` lies in or below a StataCorp installation directory: a
/// `/usr/local/stata*` / `/Applications/Stata*` tree, an `ado/base` / `ado/site` /
/// `ado/updates` tree, or any ancestor directory holding a Stata executable or licence file
/// (which covers the configured reference binary's own directory). This is the PRE-OPEN
/// screen [`precheck_host_path`] runs on the supplied path (lexically normalized, and its
/// canonicalized parent where that resolves): only ancestor DIRECTORY entries are `stat`ed and
/// the host file itself is never opened. A marker lookup that fails with anything but
/// `ENOENT` / `ENOTDIR` is an `Err` (the caller refuses the fixture). The binding check is
/// [`opened_parent_in_stata_installation`], on the parent directory descriptor the bytes are
/// actually read through.
pub fn host_path_in_stata_installation(host_path: &std::path::Path) -> std::io::Result<bool> {
    let lexical = absolute_host_path(host_path);
    let mut candidates = vec![lexical.clone()];
    if let Some(parent) = lexical.parent()
        && let Ok(canonical) = std::fs::canonicalize(parent)
        && let Some(name) = lexical.file_name()
    {
        candidates.push(canonical.join(name));
    }
    for path in &candidates {
        if path_names_stata_installation_tree(path) {
            return Ok(true);
        }
        for dir in path.ancestors().skip(1) {
            if dir_holds_stata_marker(dir)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Upper bound on the `..` descriptor walk of [`opened_parent_in_stata_installation`]; a chain
/// that does not reach the filesystem root within it fails closed.
const MAX_ANCESTOR_DEPTH: usize = 4096;

/// One opened directory of the descriptor-based `..` walk: its markers are checked with
/// `fstatat` relative to the descriptor, so a rename racing a path lookup cannot hide the
/// marker of the directory actually opened.
struct MarkerWalkDir(crate::driver::safe_fs::Dir);

impl crate::driver::safe_fs::AncestorDir for MarkerWalkDir {
    fn holds_marker(&self) -> std::io::Result<bool> {
        for marker in STATA_INSTALLATION_MARKERS {
            if self.0.entry_is_regular_file(marker)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn parent_dir(&self) -> std::io::Result<Self> {
        self.0.open_dotdot().map(Self)
    }

    fn dir_identity(&self) -> std::io::Result<(u64, u64)> {
        self.0.identity()
    }
}

/// The Stata-installation exclusion on the EXACT parent directory descriptor a host fixture is
/// read through (see [`crate::driver::safe_fs::read_regular_file_in_checked_parent`]), run
/// before its leaf `leaf` is opened. `resolved` is the kernel's absolute path of that descriptor
/// (`/proc/self/fd/<parent_fd>`), so every `..` and ancestor symlink of the supplied host path
/// has already been resolved exactly as the read resolves it. `Ok(true)` (inside an
/// installation) when:
///
/// - `resolved/leaf` names an installation tree (`ado/base`, `/usr/local/stata*`, ...);
/// - the opened directory or ANY ancestor of `resolved` holds a Stata executable / licence
///   marker (by path); or
/// - the opened directory or any directory of its `..` chain holds a marker, checked through
///   descriptors (`fstatat` relative to each opened directory, see
///   [`crate::driver::safe_fs::walk_ancestry`]).
///
/// `Ok(false)` ONLY when every one of those checks completed: a marker lookup failing with
/// anything but `ENOENT` / `ENOTDIR`, a `..` that cannot be opened, a `(device, inode)` that
/// cannot be read, a descriptor that cannot be duplicated, or a `..` chain that does not reach
/// the filesystem root within [`MAX_ANCESTOR_DEPTH`] is an `Err`, and the caller never opens
/// the leaf (fail closed).
pub fn opened_parent_in_stata_installation(
    parent: &crate::driver::safe_fs::Dir,
    resolved: &std::path::Path,
    leaf: &str,
) -> std::io::Result<bool> {
    if path_names_stata_installation_tree(&resolved.join(leaf)) {
        return Ok(true);
    }
    for dir in resolved.ancestors() {
        if dir_holds_stata_marker(dir)? {
            return Ok(true);
        }
    }
    crate::driver::safe_fs::walk_ancestry(MarkerWalkDir(parent.try_clone()?), MAX_ANCESTOR_DEPTH)
}

/// Admission checks on the SUPPLIED HOST PATH of a host fixture, run before that path is opened
/// or read (and in addition to [`precheck_fixture_path`] on the staging name): a host file with a
/// compiled / native / log / licence suffix (`.mlib`, `.plugin`, `.so`, `.dll`, `.dylib`,
/// `.class`, `.jar`, `.exe`, `.log`, `.lic`, `stata.lic*`) is always forbidden, an executable
/// Stata host file (`.ado`, `.mata`, `.mo`) requires an explicit source pin on the case for its
/// staging name, and nothing in or below a StataCorp installation directory is ever opened —
/// whatever ordinary staging name (`data.csv`) the file is declared under.
pub fn precheck_host_path(
    case: &DiffCase,
    rel_path: &str,
    host_path: &std::path::Path,
) -> Result<(), DifferentialError> {
    let violation = |reason: String| DifferentialError::CleanRoomViolation { line: 1, reason };
    let leaf = host_path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if FORBIDDEN_HOST_SUFFIXES
        .iter()
        .any(|ext| leaf.ends_with(ext))
        || leaf.starts_with("stata.lic")
    {
        return Err(violation(format!(
            "host fixture `{rel_path}` is staged from forbidden compiled/native/log/licence host file {}; it is never opened",
            host_path.display()
        )));
    }
    if PINNED_HOST_SUFFIXES.iter().any(|ext| leaf.ends_with(ext))
        && !case.pinned_sources.contains_key(rel_path)
    {
        return Err(violation(format!(
            "host fixture `{rel_path}` is staged from executable Stata host file {} without a source pin (sha256 + provenance); it is never opened",
            host_path.display()
        )));
    }
    match host_path_in_stata_installation(host_path) {
        Ok(false) => Ok(()),
        Ok(true) => Err(violation(format!(
            "host fixture `{rel_path}` is staged from {}, inside a StataCorp installation directory; it is never opened",
            host_path.display()
        ))),
        Err(err) => Err(violation(format!(
            "host fixture `{rel_path}` is staged from {}, which could not be verified to lie outside every StataCorp installation directory ({err}); it is never opened (fail closed)",
            host_path.display()
        ))),
    }
}

/// Why the descriptor-bound installation check refused a host fixture's opened parent.
#[derive(Debug)]
enum ParentRefusal {
    /// The opened parent is inside a StataCorp installation.
    Installation(std::path::PathBuf),
    /// The check could not complete (fail closed).
    Unverifiable(std::path::PathBuf, std::io::Error),
}

/// Read every declared input of `case` exactly once (inline bytes are borrowed). Every declared
/// input first passes [`precheck_fixture_path`] (suffix + pin eligibility of the staging name),
/// and every host fixture [`precheck_host_path`] (suffix, pin and installation checks of the
/// supplied host path), BEFORE any host fixture is opened: a forbidden compiled fixture or an
/// unpinned executable host fixture is rejected without its host file ever being opened or read.
pub fn load_case_inputs(case: &DiffCase) -> Result<CaseInputBytes<'_>, DifferentialError> {
    for rel_path in declared_inputs(case) {
        precheck_fixture_path(case, rel_path)?;
    }
    for (rel_path, host_path) in &case.host_input_files {
        precheck_host_path(case, rel_path, host_path)?;
    }
    let mut out: CaseInputBytes<'_> = BTreeMap::new();
    for (rel_path, bytes) in &case.input_files {
        out.insert(rel_path.clone(), Cow::Borrowed(bytes.as_slice()));
    }
    for (rel_path, host_path) in &case.host_input_files {
        out.insert(
            rel_path.clone(),
            Cow::Owned(read_host_fixture(rel_path, host_path)?),
        );
    }
    Ok(out)
}

/// Read host fixture `host_path` (staged as `rel_path`) through one parent-directory
/// descriptor: the parent is opened with the kernel's own resolution, the Stata-installation
/// exclusion ([`opened_parent_in_stata_installation`]) runs on THAT opened descriptor, and only
/// then is the leaf opened from the same descriptor (`O_NOFOLLOW`, regular file only).
fn read_host_fixture(
    rel_path: &str,
    host_path: &std::path::Path,
) -> Result<Vec<u8>, DifferentialError> {
    use crate::driver::safe_fs::{CheckedReadError, read_regular_file_in_checked_parent};
    read_regular_file_in_checked_parent(host_path, |parent, resolved, leaf| {
        match opened_parent_in_stata_installation(parent, resolved, leaf) {
            Ok(false) => Ok(()),
            Ok(true) => Err(ParentRefusal::Installation(resolved.to_path_buf())),
            Err(err) => Err(ParentRefusal::Unverifiable(resolved.to_path_buf(), err)),
        }
    })
    .map_err(|err| DifferentialError::CleanRoomViolation {
        line: 1,
        reason: match err {
            CheckedReadError::Refused(ParentRefusal::Installation(resolved)) => format!(
                "host fixture `{rel_path}` is staged from {}, whose opened parent directory {} is inside a StataCorp installation directory; it is never opened",
                host_path.display(),
                resolved.display()
            ),
            CheckedReadError::Refused(ParentRefusal::Unverifiable(resolved, err)) => format!(
                "host fixture `{rel_path}` is staged from {}, whose opened parent directory {} could not be verified to lie outside every StataCorp installation directory ({err}); it is never opened (fail closed)",
                host_path.display(),
                resolved.display()
            ),
            CheckedReadError::Io(err) => format!(
                "host fixture `{rel_path}` ({}) is unreadable and cannot pass clean-room verification: {err}",
                host_path.display()
            ),
        },
    })
}

/// Clean-room input guard for an entire `DiffCase`: the main `.do` script plus every inline
/// (`input_files`) and host-staged (`host_input_files`) fixture (host files are read once).
///
/// - Every `.do` fixture and every pinned source (any suffix) is scanned with the strict rules;
///   every other UTF-8 fixture still gets the always-forbidden scan (suffix-independent).
/// - `.ado` / `.mata` / `.class` fixtures are admitted ONLY when pinned in
///   `DiffCase::pinned_sources` (SHA-256 + provenance); the bytes must match the pin.
/// - Nested `do` / `run` / `include` targets must resolve STATICALLY to admitted sources of the
///   case, for BOTH engines: the working directory is tracked from the staging root through
///   every `cd` (and into / out of nested scripts), and each relative target is resolved
///   lexically against it to an EXACT stage path (`do sub.do` from the root never matches
///   `nested/sub.do`; a `..` escaping the staging root is refused). Absolute paths,
///   non-admitted files (`do helper.txt`), undeclared targets (`do secret.do`) and macro-built
///   names that cannot be expanded from literal `global` / `local` definitions
///   (``do "`x'.do"``) are rejected. The only undeclared target admitted is one the case opts in
///   to with [`DiffCase::allow_missing_script`] (never staged, never written by the case).
/// - No file-writing command may create an executable source (`.do` / `.ado` / `.mata` /
///   `.class`), and a `file open ..., write` / `copy` / `filefilter` / `translate` target must
///   resolve statically.
/// - Compiled artifacts (`.mlib`, `.mo`, `.plugin`, `.dll`, `.so`, `.dylib`) are always rejected.
pub fn validate_case(case: &DiffCase) -> Result<(), DifferentialError> {
    let inputs = load_case_inputs(case)?;
    validate_case_inputs(case, &inputs)
}

/// [`validate_case`] on already-read input bytes (`inputs` must hold EVERY declared input of
/// `case`: these exact bytes are scanned, so the bytes staged afterwards are the bytes verified).
pub fn validate_case_inputs(
    case: &DiffCase,
    inputs: &CaseInputBytes<'_>,
) -> Result<(), DifferentialError> {
    for rel_path in declared_inputs(case) {
        if !inputs.contains_key(rel_path) {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!("declared input `{rel_path}` was not loaded for verification"),
            });
        }
    }
    validate_do_script(&case.do_script)?;
    let ctx = NestedCtx::new(case, inputs);
    check_nested_scripts(&ctx)?;
    for (rel_path, bytes) in inputs {
        validate_fixture(&ctx, rel_path, bytes)?;
    }
    for rel_path in case.pinned_sources.keys() {
        if !case.input_files.contains_key(rel_path) && !case.host_input_files.contains_key(rel_path)
        {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!("pinned source `{rel_path}` is not a declared input file"),
            });
        }
    }
    for target in &case.allowed_missing_scripts {
        let file = with_implicit_do(target);
        let base = basename(&file);
        if let Some(staged) = ctx.inputs.iter().find(|input| basename(input) == base) {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!(
                    "allowed missing script {target:?} is staged as input `{staged}` (an opted-in missing script must not exist in the stage)"
                ),
            });
        }
    }
    Ok(())
}

/// Clean-room verification of ONE fixture on its exact bytes. Its nested-script targets are
/// resolved from the staging root against the inline fixtures and `bytes` only; prefer
/// [`validate_case_inputs`] with every input loaded (which follows the case's real working
/// directories).
pub fn validate_fixture_bytes(
    case: &DiffCase,
    rel_path: &str,
    bytes: &[u8],
) -> Result<(), DifferentialError> {
    let mut inputs: CaseInputBytes<'_> = case
        .input_files
        .iter()
        .map(|(path, data)| (path.clone(), Cow::Borrowed(data.as_slice())))
        .collect();
    inputs.insert(rel_path.to_string(), Cow::Borrowed(bytes));
    let ctx = NestedCtx::new(case, &inputs);
    validate_fixture(&ctx, rel_path, bytes)?;
    if is_admitted_source(case, rel_path) {
        let mut walk = NestedWalk::new(&ctx);
        walk.descend(rel_path, Some(String::new()))?;
        walk.check_programs()?;
    }
    Ok(())
}

fn file_stem(rel_path: &str) -> &str {
    let base = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    base.split('.').next().unwrap_or(base)
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// `path` with an implicit `.do` suffix when its final component has no extension.
fn with_implicit_do(path: &str) -> String {
    if basename(path).contains('.') {
        path.to_string()
    } else {
        format!("{path}.do")
    }
}

fn validate_fixture(
    ctx: &NestedCtx<'_>,
    rel_path: &str,
    bytes: &[u8],
) -> Result<(), DifferentialError> {
    let case = ctx.case;
    let lower = rel_path.to_ascii_lowercase();
    precheck_fixture_path(case, rel_path)?;
    if let Some(pin) = case.pinned_sources.get(rel_path) {
        let actual = sha256_hex(bytes);
        if actual != pin.sha256 {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!(
                    "pinned fixture `{rel_path}` hash mismatch: pinned sha256 {} but bytes hash to {actual}",
                    pin.sha256
                ),
            });
        }
        if pin.provenance.trim().is_empty() {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!("pinned fixture `{rel_path}` has no provenance"),
            });
        }
        if pin.community_ado && !lower.ends_with(".ado") {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!(
                    "pinned fixture `{rel_path}` sets community_ado allowance on a non-.ado file"
                ),
            });
        }
        // The catalog allowance keys on the digest of the EXACT bytes (verified equal to the
        // pin above), so a tampered copy of a catalog file falls back to its pin policy.
        let policy = if is_catalog_pinned_digest(&actual) {
            ScanPolicy::CatalogPinnedCommunity
        } else if pin.community_ado {
            ScanPolicy::PinnedCommunityAdo
        } else {
            ScanPolicy::Strict
        };
        scan_fixture_text(ctx, rel_path, bytes, policy)?;
        return require_utf8_script(rel_path, bytes);
    }
    if lower.ends_with(".do") {
        scan_fixture_text(ctx, rel_path, bytes, ScanPolicy::Strict)?;
        return require_utf8_script(rel_path, bytes);
    }
    // Suffix-independent: any other text fixture (data, helper text, renamed scripts) still
    // gets the always-forbidden scan; it can never execute because it is not admitted.
    if let Ok(text) = std::str::from_utf8(bytes) {
        for (line_idx, raw_line) in text.lines().enumerate() {
            check_always_forbidden(&raw_line.to_ascii_lowercase(), line_idx + 1).map_err(
                |err| match err {
                    DifferentialError::CleanRoomViolation { line, reason } => {
                        DifferentialError::CleanRoomViolation {
                            line,
                            reason: format!("in input file `{rel_path}`: {reason}"),
                        }
                    }
                    other => other,
                },
            )?;
        }
    }
    Ok(())
}

/// An admitted source must be UTF-8 text (its nested targets are resolved by the case-wide
/// walk in [`check_nested_scripts`]).
fn require_utf8_script(rel_path: &str, bytes: &[u8]) -> Result<(), DifferentialError> {
    std::str::from_utf8(bytes)
        .map(|_| ())
        .map_err(|_| DifferentialError::CleanRoomViolation {
            line: 1,
            reason: format!("non-UTF-8 fixture `{rel_path}` cannot pass clean-room verification"),
        })
}

// ---------------------------------------------------------------------------------------------
// Static macro resolution for nested-script / writer targets
// ---------------------------------------------------------------------------------------------

/// Expansion of the harness stage-root global (`$RUSTATA_STAGE_ROOT`): the staging root.
const STAGE_SENTINEL: char = '\u{1}';
/// Upper bound on the alternative expansions of one target (several literal definitions).
const MAX_STATIC_EXPANSIONS: usize = 64;
/// Executable source suffixes no differential script may write.
const EXECUTABLE_SOURCE_SUFFIXES: [&str; 5] = [".do", ".ado", ".mata", ".class", ".doh"];

/// Literal definitions of macros: `Some(value)` for a literal `global`/`local` definition,
/// `None` for a definition whose value is only known at run time (`=` expression, extended
/// function, loop variable, `args`, `tempfile`, ...).
type MacroDefs = BTreeMap<String, Vec<Option<String>>>;

/// Case-wide context for nested-script and writer resolution.
struct NestedCtx<'a> {
    case: &'a DiffCase,
    inputs: Vec<&'a str>,
    staged_basenames: BTreeSet<&'a str>,
    /// Text of every admitted source (UTF-8 only), walked by [`check_nested_scripts`].
    texts: BTreeMap<&'a str, &'a str>,
    /// Globals defined anywhere in the case script or an admitted source.
    globals: MacroDefs,
    /// Pinned sources whose exact bytes are catalog-pinned community members
    /// ([`is_catalog_pinned_digest`]): their nested `do` / `run` / `include` targets may be
    /// built from run-time macros.
    catalog_pinned: BTreeSet<&'a str>,
}

impl<'a> NestedCtx<'a> {
    fn new(case: &'a DiffCase, inputs: &'a CaseInputBytes<'_>) -> Self {
        let mut names: Vec<&'a str> = declared_inputs(case);
        for key in inputs.keys() {
            if !names.contains(&key.as_str()) {
                names.push(key.as_str());
            }
        }
        let staged_basenames = names.iter().map(|path| basename(path)).collect();
        let mut globals = MacroDefs::new();
        collect_macro_defs(&case.do_script, true, &mut globals, &mut MacroDefs::new());
        let mut texts = BTreeMap::new();
        let mut catalog_pinned = BTreeSet::new();
        for (rel_path, bytes) in inputs {
            if !is_admitted_source(case, rel_path) {
                continue;
            }
            if let Some(pin) = case.pinned_sources.get(rel_path) {
                let actual = sha256_hex(bytes);
                if actual == pin.sha256 && is_catalog_pinned_digest(&actual) {
                    catalog_pinned.insert(rel_path.as_str());
                }
            }
            if let Ok(text) = std::str::from_utf8(bytes) {
                collect_macro_defs(text, false, &mut globals, &mut MacroDefs::new());
                texts.insert(rel_path.as_str(), text);
            }
        }
        Self {
            case,
            inputs: names,
            staged_basenames,
            texts,
            globals,
            catalog_pinned,
        }
    }
}

/// Statements of `script` in execution order with their (first) line numbers; see
/// [`walker_statements`].
fn script_statements(script: &str) -> Vec<(usize, String)> {
    walker_statements(script)
}

/// `true` when `code` (a complete logical line / statement) is a `#delimit` directive switching
/// to `;`-delimited statements (`Some(true)`) or back to end-of-line statements (`Some(false)`).
fn delimit_directive(code: &str) -> Option<bool> {
    let lower = code.trim().to_ascii_lowercase();
    let (word, arg) = lower
        .split_once(|c: char| c.is_whitespace() || c == ';')
        .map_or((lower.as_str(), ""), |(w, a)| (w, a));
    if !matches!(
        word,
        "#d" | "#de" | "#del" | "#deli" | "#delim" | "#delimi" | "#delimit"
    ) {
        return None;
    }
    let arg = arg.trim().trim_end_matches(';').trim();
    if lower[word.len()..].trim_start().starts_with(';') {
        Some(true)
    } else if arg == "cr" {
        Some(false)
    } else {
        None
    }
}

/// Statements of `script` in execution order, with their (first) line numbers. Comments are
/// stripped and `///` continuations joined; each logical line is split at `;` outside quotes (a
/// conservative over-split). Under `#delimit ;` a statement runs to the next `;` ACROSS lines
/// (newlines are blanks, so `do` + newline + `x.do;` is ONE statement), a `*` statement is a
/// comment through its `;`, and `#delimit cr` switches back.
fn walker_statements(script: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut in_block_comment = false;
    let mut semicolon = false;
    // cr mode: the logical line being joined across `///` continuations.
    let mut buf = String::new();
    let mut buf_line = 1usize;
    let mut continuing = false;
    // `;` mode: the statement text pending its terminating `;`.
    let mut pending = String::new();
    let mut pending_line = 1usize;
    let push = |out: &mut Vec<(usize, String)>, line: usize, text: &str| {
        let text = text.trim();
        if !text.is_empty() {
            out.push((line, text.to_string()));
        }
    };
    for (idx, raw_line) in script.lines().enumerate() {
        let line_no = idx + 1;
        if semicolon {
            let (cleaned, _) =
                strip_comments_and_continuation(raw_line, &mut in_block_comment, true);
            if delimit_directive(&cleaned) == Some(false) {
                if !pending.trim_start().starts_with('*') {
                    push(&mut out, pending_line, &pending);
                }
                pending.clear();
                semicolon = false;
                continue;
            }
            if pending.trim().is_empty() && !cleaned.trim().is_empty() {
                pending_line = line_no;
            }
            pending.push_str(&cleaned);
            pending.push(' ');
            let mut parts = split_outside_quotes(&pending, ';');
            let rest = parts.pop().unwrap_or("").to_string();
            for part in parts {
                if !part.trim_start().starts_with('*') {
                    push(&mut out, pending_line, part);
                }
                pending_line = line_no;
            }
            pending = rest;
            continue;
        }
        let (cleaned, line_continues) =
            strip_comments_and_continuation(raw_line, &mut in_block_comment, continuing);
        if buf.is_empty() && !cleaned.trim().is_empty() {
            buf_line = line_no;
        }
        if !cleaned.is_empty() {
            if !buf.is_empty() && !buf.ends_with(' ') && !cleaned.starts_with(' ') {
                buf.push(' ');
            }
            buf.push_str(&cleaned);
        }
        if line_continues {
            continuing = true;
            continue;
        }
        continuing = false;
        let code = std::mem::take(&mut buf);
        match delimit_directive(&code) {
            Some(true) => {
                semicolon = true;
                pending.clear();
                pending_line = line_no + 1;
            }
            Some(false) => {}
            None => {
                for statement in split_outside_quotes(&code, ';') {
                    push(&mut out, buf_line, statement);
                }
            }
        }
    }
    if semicolon {
        if !pending.trim_start().starts_with('*') {
            push(&mut out, pending_line, &pending);
        }
    } else {
        for statement in split_outside_quotes(&buf, ';') {
            push(&mut out, buf_line, statement);
        }
    }
    out
}

/// `version #[, options]:` prefix (`lower` is lowercase): the text after its colon.
fn strip_version_prefix(lower: &str) -> Option<&str> {
    let (word, after) = lower.split_once(|c: char| c.is_ascii_whitespace())?;
    if !matches!(word, "vers" | "versi" | "versio" | "version") {
        return None;
    }
    let colon = after.find(':')?;
    let spec = after[..colon].trim();
    (!spec.is_empty()
        && spec
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ',' | ' ' | '_')))
    .then(|| &after[colon + 1..])
}

/// `frame <name>:` prefix (`lower` is lowercase): the text after its colon.
fn strip_frame_prefix(lower: &str) -> Option<&str> {
    let (word, after) = lower.split_once(|c: char| c.is_ascii_whitespace())?;
    if !matches!(word, "fr" | "fra" | "fram" | "frame") {
        return None;
    }
    let after = after.trim_start();
    let name_len = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(after.len());
    let rest = after[name_len..].trim_start();
    (name_len > 0 && rest.starts_with(':')).then(|| &rest[1..])
}

/// Split the leading execution prefixes off `statement`: `quietly` / `noisily` / `capture` (any
/// abbreviation, optionally with `:`), `by ...:` / `bysort ...:`, `version #:` and
/// `frame <name>:`. Returns `(captured, rest)`.
fn split_statement_prefixes(statement: &str) -> (bool, &str) {
    let mut rest = statement.trim_start();
    let mut captured = false;
    loop {
        let lower = rest.to_ascii_lowercase();
        if let Some((first, after)) = split_prefix_command(&lower) {
            if first.starts_with("cap") {
                captured = true;
            }
            let consumed = lower.len() - after.len();
            rest = rest[consumed..].trim_start();
            continue;
        }
        if let Some(after) = strip_by_prefix(&lower)
            .or_else(|| strip_version_prefix(&lower))
            .or_else(|| strip_frame_prefix(&lower))
        {
            let consumed = lower.len() - after.len();
            rest = rest[consumed..].trim_start();
            continue;
        }
        return (captured, rest);
    }
}

/// `statement` without leading `quietly` / `noisily` / `capture` / `by ...:` / `version #:` /
/// `frame <name>:` prefixes.
fn strip_statement_prefixes(statement: &str) -> &str {
    split_statement_prefixes(statement).1
}

fn is_macro_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Literal value of a macro definition's right-hand side, or `None` when it is computed at run
/// time (`= expression`, `: extended function`).
fn literal_macro_value(rhs: &str) -> Option<String> {
    let rhs = rhs.trim();
    if rhs.starts_with('=') || rhs.starts_with(':') {
        return None;
    }
    if let Some(inner) = rhs.strip_prefix("`\"").and_then(|r| r.strip_suffix("\"'")) {
        return Some(inner.to_string());
    }
    if let Some(inner) = rhs.strip_prefix('"').and_then(|r| r.strip_suffix('"'))
        && !inner.contains('"')
    {
        return Some(inner.to_string());
    }
    Some(rhs.to_string())
}

/// Record every macro definition in `script` (globals case-wide, locals per file). With
/// `harness`, a first logical line `global RUSTATA_STAGE_ROOT "`c(pwd)'"` (run while the working
/// directory is the staging root) defines the stage root.
fn collect_macro_defs(
    script: &str,
    harness: bool,
    globals: &mut MacroDefs,
    locals: &mut MacroDefs,
) {
    let stage_line = format!("global {} \"`c(pwd)'\"", crate::bundles::STAGE_ROOT_GLOBAL);
    let first_name = |text: &str| -> String {
        text.trim_start_matches(['+', '-'])
            .chars()
            .take_while(|c| is_macro_name_char(*c))
            .collect()
    };
    for (idx, (_, statement)) in script_statements(script).into_iter().enumerate() {
        if harness && idx == 0 && statement == stage_line {
            globals
                .entry(crate::bundles::STAGE_ROOT_GLOBAL.to_string())
                .or_default()
                .push(Some(STAGE_SENTINEL.to_string()));
            continue;
        }
        let rest = strip_statement_prefixes(&statement);
        let (word, args) = rest
            .split_once(|c: char| c.is_whitespace())
            .unwrap_or((rest, ""));
        let word = word.to_ascii_lowercase();
        let args = args.trim_start();
        match word.as_str() {
            "gl" | "glo" | "glob" | "globa" | "global" | "loc" | "loca" | "local" => {
                let incremented = args.starts_with("++") || args.starts_with("--");
                let name = first_name(args);
                if name.is_empty() {
                    continue;
                }
                let value = if incremented {
                    None
                } else {
                    let after = args[name.len().min(args.len())..].trim_start();
                    if after.starts_with("++") || after.starts_with("--") {
                        None
                    } else {
                        literal_macro_value(after)
                    }
                };
                let target = if word.starts_with('g') {
                    &mut *globals
                } else {
                    &mut *locals
                };
                target.entry(name).or_default().push(value);
            }
            "foreach" | "forv" | "forva" | "forval" | "forvalu" | "forvalue" | "forvalues" => {
                let name = first_name(args);
                if !name.is_empty() {
                    locals.entry(name).or_default().push(None);
                }
            }
            "args" | "tempfile" | "tempname" | "tempvar" => {
                for name in args.split_whitespace().map(first_name) {
                    if !name.is_empty() {
                        locals.entry(name).or_default().push(None);
                    }
                }
            }
            "gettoken" => {
                let names = args.split(':').next().unwrap_or("");
                for name in names.split_whitespace().map(first_name) {
                    if !name.is_empty() {
                        locals.entry(name).or_default().push(None);
                    }
                }
            }
            _ => {}
        }
    }
}

fn lookup_macro<'m>(defs: &'m MacroDefs, kind: &str, name: &str) -> Result<Vec<&'m str>, String> {
    let values = defs
        .get(name)
        .ok_or_else(|| format!("{kind} `{name}` has no literal definition"))?;
    values
        .iter()
        .map(|value| {
            value
                .as_deref()
                .ok_or_else(|| format!("{kind} `{name}` is assigned at run time"))
        })
        .collect()
}

fn cartesian(prefixes: &[String], suffixes: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for prefix in prefixes {
        for suffix in suffixes {
            out.push(format!("{prefix}{suffix}"));
            if out.len() > MAX_STATIC_EXPANSIONS {
                return Err("too many alternative macro definitions".to_string());
            }
        }
    }
    Ok(out)
}

/// Every value `text` can take when its `$global` / `` `local' `` references are expanded from
/// literal definitions only (`` `c(pwd)' `` expands to `.`). Fails on a macro without a
/// literal definition, a run-time assignment, or a nested / extended-function reference.
fn expand_static(
    text: &str,
    globals: &MacroDefs,
    locals: &MacroDefs,
    depth: usize,
) -> Result<Vec<String>, String> {
    if depth > 8 {
        return Err("macro expansion nests too deeply".to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut outs = vec![String::new()];
    let mut literal = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let reference: Option<(Vec<String>, usize)> = if c == '$' {
            let (name, next) = if chars.get(i + 1) == Some(&'{') {
                let close = chars[i + 2..]
                    .iter()
                    .position(|ch| *ch == '}')
                    .ok_or_else(|| "unterminated ${...} reference".to_string())?;
                (
                    chars[i + 2..i + 2 + close].iter().collect::<String>(),
                    i + 3 + close,
                )
            } else {
                let len = chars[i + 1..]
                    .iter()
                    .take_while(|ch| is_macro_name_char(**ch))
                    .count();
                (
                    chars[i + 1..i + 1 + len].iter().collect::<String>(),
                    i + 1 + len,
                )
            };
            if name.is_empty() {
                None
            } else {
                if !name.chars().all(is_macro_name_char) {
                    return Err(format!(
                        "global reference `${{{name}}}` is not a plain name"
                    ));
                }
                let mut values = Vec::new();
                for value in lookup_macro(globals, "global", &name)? {
                    values.extend(expand_static(value, globals, locals, depth + 1)?);
                }
                Some((values, next))
            }
        } else if c == '`' && chars.get(i + 1) != Some(&'"') {
            let close = chars[i + 1..]
                .iter()
                .position(|ch| *ch == '\'')
                .ok_or_else(|| "unterminated `...' reference".to_string())?;
            let inner: String = chars[i + 1..i + 1 + close].iter().collect();
            if inner.contains('`') || inner.starts_with('=') || inner.starts_with(':') {
                return Err(format!("macro reference `{inner}' is computed at run time"));
            }
            let values = if inner == "c(pwd)" {
                vec![".".to_string()]
            } else {
                if inner.is_empty() || !inner.chars().all(is_macro_name_char) {
                    return Err(format!(
                        "macro reference `{inner}' is not a plain local name"
                    ));
                }
                if inner.chars().all(|ch| ch.is_ascii_digit()) {
                    return Err(format!(
                        "positional argument `{inner}' is known only at run time"
                    ));
                }
                let mut values = Vec::new();
                for value in lookup_macro(locals, "local", &inner)? {
                    values.extend(expand_static(value, globals, locals, depth + 1)?);
                }
                values
            };
            Some((values, i + 2 + close))
        } else {
            None
        };
        match reference {
            Some((values, next)) => {
                if !literal.is_empty() {
                    outs = cartesian(&outs, &[std::mem::take(&mut literal)])?;
                }
                outs = cartesian(&outs, &values)?;
                i = next;
            }
            None => {
                literal.push(c);
                i += 1;
            }
        }
    }
    if !literal.is_empty() {
        outs = cartesian(&outs, &[literal])?;
    }
    Ok(outs)
}

// ---------------------------------------------------------------------------------------------
// Working-directory-resolved nested-script targets (static call-graph walk)
// ---------------------------------------------------------------------------------------------

/// A statically tracked working directory: `Some(rel)` is a directory beneath the staging root
/// (`""` = the root itself); `None` is a directory that cannot be resolved statically inside the
/// stage (`cd` to an absolute, macro-built or escaping path, or a bare `cd`, which is HOME).
type WorkDir = Option<String>;
/// Every working directory a statement may run in.
type WorkDirs = BTreeSet<WorkDir>;

/// Upper bound on the alternative working directories tracked at one statement.
const MAX_WORK_DIRS: usize = 64;
/// Upper bound on the (script, working directory) walks of one case.
const MAX_NESTED_WALKS: usize = 4096;

fn stage_root_dirs() -> WorkDirs {
    WorkDirs::from([Some(String::new())])
}

fn display_work_dir(cwd: &WorkDir) -> String {
    match cwd {
        Some(dir) if dir.is_empty() => "the staging root".to_string(),
        Some(dir) => format!("{dir:?}"),
        None => "an unresolvable directory".to_string(),
    }
}

/// Lexically resolve the relative `/`-separated `path` against the stage directory `base`
/// (`.` dropped, `..` pops one component); `None` when a `..` escapes above the staging root.
fn resolve_stage_relative(base: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|seg| !seg.is_empty()).collect();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Resolve one static path value to an exact stage-relative path: a stage-root anchored value
/// (`$RUSTATA_STAGE_ROOT/...`) from the root, a relative value from the working directory
/// `cwd`. Absolute paths, wildcards, non-literal values, an unresolvable working directory and
/// any `..` escaping above the staging root are refused.
fn resolve_in_stage(value: &str, cwd: &WorkDir) -> Result<String, String> {
    if value.contains('*') || value.contains('?') {
        return Err("uses a wildcard".to_string());
    }
    if value.contains(['`', '\'', '$', '"']) {
        return Err(format!(
            "resolves to {value:?}, which is not a literal path"
        ));
    }
    if let Some(rest) = value.strip_prefix(STAGE_SENTINEL) {
        if rest.contains(STAGE_SENTINEL) {
            return Err("nests the stage root".to_string());
        }
        return resolve_stage_relative("", rest)
            .ok_or_else(|| "traverses above the staging root".to_string());
    }
    if value.contains(STAGE_SENTINEL) {
        return Err("embeds the stage root inside a path".to_string());
    }
    if value.starts_with('/') || value.starts_with('~') || value.as_bytes().get(1) == Some(&b':') {
        return Err("is an absolute path outside the stage".to_string());
    }
    let Some(base) = cwd else {
        return Err(
            "is relative to a working directory that cannot be resolved statically inside the stage (after a `cd` to an absolute, macro-built or escaping directory)"
                .to_string(),
        );
    };
    resolve_stage_relative(base, value).ok_or_else(|| {
        format!(
            "traverses with `..` above the staging root (working directory {})",
            display_work_dir(cwd)
        )
    })
}

/// Raw target when `statement` is a `cd` / `chdir` statement (an empty target is a bare `cd`).
fn cd_statement(statement: &str) -> Option<String> {
    let rest = strip_statement_prefixes(statement);
    let (command, args) = rest
        .split_once(|c: char| c.is_whitespace())
        .unwrap_or((rest, ""));
    if !matches!(command.to_ascii_lowercase().as_str(), "cd" | "chdir") {
        return None;
    }
    Some(first_path_argument(args))
}

/// Working directories after `cd <target>` from each of `cwds` (`None` where the new directory
/// cannot be resolved statically inside the stage).
fn cd_work_dirs(
    ctx: &NestedCtx<'_>,
    locals: &MacroDefs,
    target: &str,
    cwds: &WorkDirs,
) -> WorkDirs {
    if target.trim().is_empty() {
        return WorkDirs::from([None]);
    }
    let Ok(values) = static_values(ctx, locals, target) else {
        return WorkDirs::from([None]);
    };
    let mut out = WorkDirs::new();
    for value in &values {
        for cwd in cwds {
            out.insert(resolve_in_stage(value, cwd).ok());
        }
    }
    out
}

fn bounded_work_dirs(
    dirs: WorkDirs,
    line: usize,
    origin: &str,
) -> Result<WorkDirs, DifferentialError> {
    if dirs.len() > MAX_WORK_DIRS {
        return Err(DifferentialError::CleanRoomViolation {
            line,
            reason: format!(
                "in `{origin}`: more than {MAX_WORK_DIRS} alternative working directories cannot be tracked statically"
            ),
        });
    }
    Ok(dirs)
}

// ---------------------------------------------------------------------------------------------
// Control-flow structure of a script (parsed before the working-directory dataflow walk)
// ---------------------------------------------------------------------------------------------

/// Static value of an `if` condition: only a plain numeric literal is decided statically
/// (`if 0` never runs its body, `if 1` always does); everything else is dynamic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cond {
    True,
    False,
    Dynamic,
}

/// `text` without one pair of parentheses wrapping ALL of it (`(0)` -> `0`; `(0)+(1)` is not
/// wrapped).
fn strip_wrapping_parens(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let mut depth = 0usize;
    for b in inner.bytes() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0).then_some(inner)
}

/// `true` for ONE plain decimal numeric literal: optional sign, digits with an optional `.`
/// (at least one digit), optional `e` / `E` exponent with optional sign and at least one digit.
fn is_plain_numeric_literal(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exponent) = match digits.find(['e', 'E']) {
        Some(at) => (&digits[..at], Some(&digits[at + 1..])),
        None => (digits, None),
    };
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    !(int_part.is_empty() && frac_part.is_empty())
        && int_part.bytes().all(|b| b.is_ascii_digit())
        && frac_part.bytes().all(|b| b.is_ascii_digit())
        && exponent.is_none_or(|e| {
            let e = e.strip_prefix(['+', '-']).unwrap_or(e);
            !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit())
        })
}

/// Static truthiness of a condition with Stata's IEEE-754 double semantics. Only ONE plain
/// numeric literal (optionally inside wrapping parentheses: `if(0) {`) is decided; it is parsed
/// as a correctly rounded `f64`, exactly like Stata (black-box verified against Stata 19.5,
/// `w2_review5_if_paren_and_underflow_conditions_match_both_engines`):
///
/// - `== 0.0` -> [`Cond::False`]: `0`, `-0`, `0e5`, and literals that UNDERFLOW to zero
///   (`1e-400`, `2e-324`) never run their body;
/// - finite and nonzero -> [`Cond::True`] (including subnormals: `2.5e-324` rounds to the
///   smallest subnormal and runs its body);
/// - anything else -> [`Cond::Dynamic`] (both branches): an overflowing literal (`1e400`), and
///   every expression, macro, variable or operator.
fn classify_cond(text: &str) -> Cond {
    let mut text = text.trim();
    while let Some(inner) = strip_wrapping_parens(text) {
        text = inner.trim();
    }
    if !is_plain_numeric_literal(text) {
        return Cond::Dynamic;
    }
    let Ok(value) = text.parse::<f64>() else {
        return Cond::Dynamic;
    };
    // `-0.0 == 0.0`: every zero (written, signed or underflowed) is false.
    if value == 0.0 {
        Cond::False
    } else if value.is_finite() {
        Cond::True
    } else {
        Cond::Dynamic
    }
}

/// One node of a parsed script.
#[derive(Debug, Clone)]
enum Node {
    /// An ordinary statement (possibly `cd`, `do`, a writer, an `exit` / `continue`, ...).
    Stmt { line: usize, text: String },
    /// `if` / `else` (block or single-line form). `els` is empty without an `else`.
    If {
        captured: bool,
        cond: Cond,
        then: Vec<Node>,
        els: Vec<Node>,
    },
    /// Alternative statements of which any (or none, via the enclosing dynamic `if`) may run:
    /// the possible commands of a single-line `if <expression> <command>`.
    AnyOf(Vec<Vec<Node>>),
    /// `foreach` / `forvalues` / `while` body: runs zero or more times.
    Loop { captured: bool, body: Vec<Node> },
    /// `quietly {` / `noisily {` / `capture {` block.
    Block { captured: bool, body: Vec<Node> },
    /// A Mata block or one-line Mata statement: its `stata()` / `_stata()` command literals and
    /// `chdir()` / `_chdir()` calls.
    Mata {
        line: usize,
        captured: bool,
        code: Vec<(usize, String)>,
        one_liner: bool,
    },
    /// `program define <name> ... end`: the body runs only at (untrackable) call sites.
    Program {
        line: usize,
        name: String,
        body: Vec<Node>,
    },
}

/// Classification of one statement for the structure parser.
enum Shape {
    Close,
    /// Block opener: `if <cond> {`, `else {`, `else if <cond> {`, loops, `quietly {`, ...
    /// Code after the `{` on the same line never runs and never closes the block, even when it
    /// ends in `}` (black-box verified, `w2_review4_code_after_an_opening_brace_never_runs`): an
    /// `if` / `else if` opener ignores it and runs the block from the next line; every other
    /// opener (bare `{`, loops, `else`, `quietly` / `noisily` / `capture` blocks) stops with
    /// r(198) / r(199), so modeling the body as the following lines over-approximates it.
    Open {
        captured: bool,
        kind: OpenKind,
    },
    /// Single-line `if <expression> <command>`.
    SingleIf {
        captured: bool,
        rest: String,
    },
    /// Single-line `else <command>`.
    SingleElse {
        captured: bool,
        rest: String,
    },
    ProgramStart(String),
    MataStart {
        captured: bool,
    },
    MataLine {
        captured: bool,
        code: String,
    },
    /// `python` / `java` blocks (their bodies are not Stata statements).
    OpaqueStart,
    End,
    Plain,
}

enum OpenKind {
    If(Cond),
    Else,
    ElseIf(Cond),
    Loop,
    Block,
}

fn is_loop_word(word: &str) -> bool {
    matches!(
        word,
        "foreach" | "forv" | "forva" | "forval" | "forvalu" | "forvalue" | "forvalues" | "while"
    )
}

/// The block keyword (`if`, `else`, a loop word) that `text` starts with, delimited like a Stata
/// command name: by the first character that cannot continue a name, so `if(0) {`, `if(x>0) {`,
/// `while(0) {` and `else{` are recognized exactly like their spaced forms (`if1` / `if_x` are
/// other names).
fn block_command_word(text: &str) -> Option<String> {
    let len = text
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    let name = text[..len].to_ascii_lowercase();
    (name == "if" || name == "else" || is_loop_word(&name)).then_some(name)
}

fn first_word_lower(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Byte offset of the first block-opening `{` of `text`: outside ordinary / compound string
/// literals and not part of a `${name}` global reference. With `paired_is_text`
/// (catalog-pinned community files only) a `{` whose matching `}` follows on the same line (`Matrix{Float64}(undef,0,0)` in Julia code
/// passed through a one-line `else`, `if c local m {`x'}`) is text, not a block opener, as in
/// Stata, whose block brace ends its line.
fn open_brace_offset_in(text: &str, paired_is_text: bool) -> Option<usize> {
    let mask = string_literal_mask(text);
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if mask[i] {
            i += 1;
            continue;
        }
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'}' {
                i += 1;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'{' {
            if paired_is_text && let Some(close) = same_line_brace_match(bytes, &mask, i) {
                i = close + 1;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Offset of the `}` matching the unmasked `{` at `open` within `bytes` (nested pairs counted;
/// string-literal bytes in `mask` skipped), or `None` when it is not closed on this line.
fn same_line_brace_match(bytes: &[u8], mask: &[bool], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, byte) in bytes.iter().enumerate().skip(open) {
        if mask[j] {
            continue;
        }
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
fn classify_statement(text: &str, line: usize, origin: &str) -> Result<Shape, DifferentialError> {
    classify_statement_in(text, line, origin, false)
}

/// Classify one statement; `catalog` (a catalog-pinned community file) reads a `{` closed on
/// the same line as text (see [`open_brace_offset_in`]).
fn classify_statement_in(
    text: &str,
    line: usize,
    origin: &str,
    catalog: bool,
) -> Result<Shape, DifferentialError> {
    let open_brace_offset = |text: &str| open_brace_offset_in(text, catalog);
    let violation = |reason: String| DifferentialError::CleanRoomViolation {
        line,
        reason: format!("in `{origin}`: {reason}"),
    };
    let trimmed = text.trim();
    if trimmed == "}" {
        return Ok(Shape::Close);
    }
    let (captured, rest) = split_statement_prefixes(trimmed);
    let rest = rest.trim();
    let word = block_command_word(rest).unwrap_or_else(|| first_word_lower(rest));
    // Code after an opening `{` on the same line never runs (see [`Shape::Open`]); a second
    // `{` in it could still change how Stata pairs the braces, so it fails closed.
    let check_trailing = |after: &str| -> Result<(), DifferentialError> {
        if open_brace_offset(after).is_some() {
            return Err(violation(format!(
                "a second `{{` after the opening `{{` of {rest:?} cannot be verified statically"
            )));
        }
        Ok(())
    };
    // (In a catalog-pinned file a leading `{` closed on the same line is text.)
    if let Some(after) = rest
        .strip_prefix('{')
        .filter(|_| open_brace_offset(rest) == Some(0))
    {
        check_trailing(after)?;
        return Ok(Shape::Open {
            captured,
            kind: OpenKind::Block,
        });
    }
    let block_word = word == "if" || word == "else" || is_loop_word(&word);
    if block_word {
        let after_word = rest[word.len()..].trim_start();
        if let Some(open) = open_brace_offset(rest) {
            check_trailing(&rest[open + 1..])?;
            let header = rest[word.len()..open].trim();
            let kind = if word == "if" {
                if header
                    .split_whitespace()
                    .any(|w| is_loop_word(&w.to_ascii_lowercase()))
                {
                    OpenKind::Loop
                } else {
                    OpenKind::If(classify_cond(header))
                }
            } else if word == "else" {
                if header.is_empty() {
                    OpenKind::Else
                } else if block_command_word(header).as_deref() == Some("if") {
                    OpenKind::ElseIf(classify_cond(&header[2..]))
                } else {
                    OpenKind::ElseIf(Cond::Dynamic)
                }
            } else {
                OpenKind::Loop
            };
            return Ok(Shape::Open { captured, kind });
        }
        if word == "if" {
            return Ok(Shape::SingleIf {
                captured,
                rest: after_word.to_string(),
            });
        }
        if word == "else" {
            return Ok(Shape::SingleElse {
                captured,
                rest: after_word.to_string(),
            });
        }
        return Ok(Shape::Plain);
    }
    if word == "end" && rest.eq_ignore_ascii_case("end") {
        return Ok(Shape::End);
    }
    if matches!(
        word.as_str(),
        "pr" | "pro" | "prog" | "progr" | "progra" | "program"
    ) {
        let mut words = rest[word.len()..]
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty());
        let sub = words.next().unwrap_or("").to_ascii_lowercase();
        let name = match sub.as_str() {
            "" => return Ok(Shape::Plain),
            "drop" | "dir" | "di" | "list" | "l" | "li" | "lis" | "describe" | "des" | "desc"
            | "descr" | "descri" | "describ" => return Ok(Shape::Plain),
            "define" | "defin" | "defi" | "def" | "de" => words.next().unwrap_or("").to_string(),
            _ => sub.clone(),
        };
        return Ok(Shape::ProgramStart(name));
    }
    let lower = rest.to_ascii_lowercase();
    if let Some(after) = lower.strip_prefix("mata")
        && (after.is_empty() || after.starts_with([' ', '\t', ':', ',']))
    {
        let body = rest[4..].trim_start();
        let body = body.strip_prefix(':').unwrap_or(body).trim();
        return Ok(if body.is_empty() || body.starts_with(',') {
            Shape::MataStart { captured }
        } else {
            Shape::MataLine {
                captured,
                code: body.to_string(),
            }
        });
    }
    for opaque in ["python", "java"] {
        if let Some(after) = lower.strip_prefix(opaque) {
            let after = after.trim();
            if after.is_empty() || after == ":" || after.starts_with(',') {
                return Ok(Shape::OpaqueStart);
            }
        }
    }
    Ok(Shape::Plain)
}

/// Where a parsed sequence ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminator {
    Eof,
    CloseBrace,
    End,
}

/// Structure parser over the statements of one script.
struct Parser<'s> {
    stmts: &'s [(usize, String)],
    pos: usize,
    origin: &'s str,
    /// The origin is a catalog-pinned community file ([`classify_statement_in`]).
    catalog: bool,
}

impl Parser<'_> {
    fn violation(&self, line: usize, reason: String) -> DifferentialError {
        DifferentialError::CleanRoomViolation {
            line,
            reason: format!("in `{}`: {reason}", self.origin),
        }
    }

    /// Parse `stmts`; a statement starting with `}` followed by more code (`} else {`) is
    /// first split into the `}` and the rest of the line.
    fn parse(
        origin: &str,
        stmts: &[(usize, String)],
        catalog: bool,
    ) -> Result<Vec<Node>, DifferentialError> {
        let mut split: Vec<(usize, String)> = Vec::with_capacity(stmts.len());
        for (line, text) in stmts {
            let trimmed = text.trim();
            match trimmed.strip_prefix('}') {
                Some(after) if !after.trim().is_empty() => {
                    split.push((*line, "}".to_string()));
                    split.push((*line, after.trim().to_string()));
                }
                _ => split.push((*line, trimmed.to_string())),
            }
        }
        let mut parser = Parser {
            stmts: &split,
            pos: 0,
            origin,
            catalog,
        };
        parser.parse_seq(Terminator::Eof, 1)
    }

    /// Parse statements up to `term` (consumed). `opened_at` is the opener's line.
    fn parse_seq(
        &mut self,
        term: Terminator,
        opened_at: usize,
    ) -> Result<Vec<Node>, DifferentialError> {
        let mut nodes: Vec<Node> = Vec::new();
        while self.pos < self.stmts.len() {
            let (line, text) = &self.stmts[self.pos];
            let line = *line;
            let shape = classify_statement_in(text, line, self.origin, self.catalog)?;
            self.pos += 1;
            match shape {
                Shape::Close => {
                    if term == Terminator::CloseBrace {
                        return Ok(nodes);
                    }
                    // An unbalanced `}` is a Stata error at that statement (the script stops
                    // there); continuing past it over-approximates what can run.
                }
                Shape::End => {
                    if term == Terminator::End {
                        return Ok(nodes);
                    }
                    if term == Terminator::CloseBrace {
                        return Err(self.violation(
                            line,
                            format!("`end` inside the `{{` block opened on line {opened_at}"),
                        ));
                    }
                    nodes.push(Node::Stmt {
                        line,
                        text: text.clone(),
                    });
                }
                Shape::Open { captured, kind } => {
                    let body = self.parse_seq(Terminator::CloseBrace, line)?;
                    let node = match kind {
                        OpenKind::If(cond) => {
                            let els = self.parse_else()?;
                            Node::If {
                                captured,
                                cond,
                                then: body,
                                els,
                            }
                        }
                        // A stray `else` (no `if` before it): conservatively dynamic.
                        OpenKind::Else | OpenKind::ElseIf(_) => {
                            let els = self.parse_else()?;
                            Node::If {
                                captured,
                                cond: Cond::Dynamic,
                                then: body,
                                els,
                            }
                        }
                        OpenKind::Loop => Node::Loop { captured, body },
                        OpenKind::Block => Node::Block { captured, body },
                    };
                    nodes.push(node);
                }
                Shape::SingleIf { captured, rest } => {
                    let then = self.single_if_then(line, &rest)?;
                    let cond = single_if_cond(&rest);
                    let els = self.parse_else()?;
                    nodes.push(Node::If {
                        captured,
                        cond,
                        then,
                        els,
                    });
                }
                Shape::SingleElse { captured, rest } => {
                    let then = self.single_command(line, &rest)?;
                    nodes.push(Node::If {
                        captured,
                        cond: Cond::Dynamic,
                        then,
                        els: Vec::new(),
                    });
                }
                Shape::ProgramStart(name) => {
                    let body = self.parse_seq(Terminator::End, line)?;
                    nodes.push(Node::Program { line, name, body });
                }
                Shape::MataStart { captured } => {
                    let mut code = Vec::new();
                    while self.pos < self.stmts.len() {
                        let (l, t) = &self.stmts[self.pos];
                        self.pos += 1;
                        if t.trim().eq_ignore_ascii_case("end") {
                            break;
                        }
                        code.push((*l, t.clone()));
                    }
                    nodes.push(Node::Mata {
                        line,
                        captured,
                        code,
                        one_liner: false,
                    });
                }
                Shape::MataLine { captured, code } => nodes.push(Node::Mata {
                    line,
                    captured,
                    code: vec![(line, code)],
                    one_liner: true,
                }),
                Shape::OpaqueStart => {
                    while self.pos < self.stmts.len() {
                        let t = &self.stmts[self.pos].1;
                        self.pos += 1;
                        if t.trim().eq_ignore_ascii_case("end") {
                            break;
                        }
                    }
                }
                Shape::Plain => nodes.push(Node::Stmt {
                    line,
                    text: text.clone(),
                }),
            }
        }
        // The end of the script closes everything still open: a program body running to the
        // end, or a `{` block never closed (a Stata error; treating its body as possibly run,
        // with nothing after it, over-approximates).
        Ok(nodes)
    }

    /// An `else` / `else if` directly after an `if` (block or single-line).
    fn parse_else(&mut self) -> Result<Vec<Node>, DifferentialError> {
        let Some((line, text)) = self.stmts.get(self.pos).cloned() else {
            return Ok(Vec::new());
        };
        match classify_statement_in(&text, line, self.origin, self.catalog)? {
            Shape::Open {
                captured,
                kind: OpenKind::Else,
            } => {
                self.pos += 1;
                let body = self.parse_seq(Terminator::CloseBrace, line)?;
                if captured {
                    Ok(vec![Node::Block {
                        captured: true,
                        body,
                    }])
                } else {
                    Ok(body)
                }
            }
            Shape::Open {
                captured,
                kind: OpenKind::ElseIf(cond),
            } => {
                self.pos += 1;
                let then = self.parse_seq(Terminator::CloseBrace, line)?;
                let els = self.parse_else()?;
                Ok(vec![Node::If {
                    captured,
                    cond,
                    then,
                    els,
                }])
            }
            Shape::SingleElse { captured, rest } => {
                self.pos += 1;
                let body = self.single_command(line, &rest)?;
                if captured {
                    Ok(vec![Node::Block {
                        captured: true,
                        body,
                    }])
                } else {
                    Ok(body)
                }
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The command of a single-line `if <condition> <command>`: with a literal numeric
    /// condition the command is exactly the rest; otherwise the boundary between expression
    /// and command is unknown, so EVERY suffix starting at a token boundary is a possible
    /// command ([`Node::AnyOf`]).
    fn single_if_then(&mut self, line: usize, rest: &str) -> Result<Vec<Node>, DifferentialError> {
        let starts = token_starts(rest);
        if single_if_cond(rest) != Cond::Dynamic {
            let command = &rest[starts[1]..];
            return self.single_command(line, command);
        }
        let mut alts = Vec::new();
        for &start in starts.iter().skip(1) {
            alts.push(self.single_command(line, &rest[start..])?);
        }
        Ok(vec![Node::AnyOf(alts)])
    }

    /// One command of a single-line `if` / `else`: itself possibly a single-line `if` or a Mata
    /// statement.
    fn single_command(
        &mut self,
        line: usize,
        command: &str,
    ) -> Result<Vec<Node>, DifferentialError> {
        Ok(
            match classify_statement_in(command, line, self.origin, self.catalog)? {
                Shape::SingleIf { captured, rest } => {
                    let then = self.single_if_then(line, &rest)?;
                    vec![Node::If {
                        captured,
                        cond: single_if_cond(&rest),
                        then,
                        els: Vec::new(),
                    }]
                }
                Shape::MataLine { captured, code } => vec![Node::Mata {
                    line,
                    captured,
                    code: vec![(line, code)],
                    one_liner: true,
                }],
                Shape::Open { .. } | Shape::Close => {
                    return Err(self.violation(
                    line,
                    format!("a block brace inside the single-line command {command:?} cannot be verified statically"),
                ));
                }
                _ => vec![Node::Stmt {
                    line,
                    text: command.to_string(),
                }],
            },
        )
    }
}

/// Byte offsets where the whitespace-separated tokens of `text` start (whitespace inside string
/// literals, parentheses and brackets does not separate tokens).
fn token_starts(text: &str) -> Vec<usize> {
    let mask = string_literal_mask(text);
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_token = false;
    for (i, &b) in bytes.iter().enumerate() {
        if !mask[i] {
            match b {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        let separator = !mask[i] && depth == 0 && b.is_ascii_whitespace();
        if separator {
            in_token = false;
        } else if !in_token {
            in_token = true;
            out.push(i);
        }
    }
    out
}

/// Condition of a single-line `if <condition> <command>`: static only when the condition is one
/// numeric literal token directly followed by a command word.
fn single_if_cond(rest: &str) -> Cond {
    let starts = token_starts(rest);
    if starts.len() < 2 {
        return Cond::Dynamic;
    }
    let first = &rest[starts[0]..starts[1]];
    let command_start = rest[starts[1]..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if command_start {
        classify_cond(first)
    } else {
        Cond::Dynamic
    }
}

// ---------------------------------------------------------------------------------------------
// Working-directory dataflow over the parsed structure
// ---------------------------------------------------------------------------------------------

/// Upper bound on the iterations of one loop's working-directory fixed point.
const MAX_LOOP_ITERATIONS: usize = MAX_WORK_DIRS + 2;
/// Upper bound on the fixed-point rounds of a recursive nested-script walk.
const MAX_RECURSION_ROUNDS: usize = 8;
/// Upper bound on the program / `.ado` re-walk rounds over the observed working directories.
const MAX_PROGRAM_ROUNDS: usize = 16;

/// Working directories flowing out of a statement sequence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Flow {
    /// Directories at normal completion.
    end: WorkDirs,
    /// Directories at an `exit` (which leaves the current script / program).
    exits: WorkDirs,
    /// Directories at a `continue` (next loop iteration).
    cont: WorkDirs,
    /// Directories at a `continue, break` (leaves the loop).
    brk: WorkDirs,
    /// Every directory a statement started or finished in: an error caught by an enclosing
    /// `capture` may stop execution at any of them.
    seen: WorkDirs,
}

impl Flow {
    fn at(cwd: WorkDir) -> Self {
        Self {
            end: WorkDirs::from([cwd.clone()]),
            seen: WorkDirs::from([cwd]),
            ..Self::default()
        }
    }

    /// Merge the side channels (everything but `end`) of `other` into `self`.
    fn absorb(&mut self, other: &Self) {
        self.exits.extend(other.exits.iter().cloned());
        self.cont.extend(other.cont.iter().cloned());
        self.brk.extend(other.brk.iter().cloned());
        self.seen.extend(other.seen.iter().cloned());
    }

    /// Every directory this flow can be in at any point.
    fn all_dirs(&self) -> WorkDirs {
        let mut all = self.seen.clone();
        for set in [&self.end, &self.exits, &self.cont, &self.brk] {
            all.extend(set.iter().cloned());
        }
        all
    }
}

/// A parsed script: its structure and its literal local-macro definitions.
struct ParsedScript {
    nodes: Vec<Node>,
    locals: MacroDefs,
}

/// A `program define` body found by the walk (it may run wherever the program is called).
#[derive(Clone)]
struct ProgramDef {
    origin: String,
    line: usize,
    name: String,
    body: std::rc::Rc<Vec<Node>>,
    locals: std::rc::Rc<MacroDefs>,
}

/// Static control-flow-sound walk of the case. Every statement is visited with the SET of
/// working directories it may run in (starting at the staging root `{""}`), so each nested `do`
/// / `run` / `include` target is resolved to the EXACT stage path the engines would open from
/// every reachable directory:
///
/// - `if 0` bodies are untaken and `if 1` bodies taken deterministically (block and single-line
///   forms); any other condition merges both branches (`then ∪ else`, or `then ∪ before`
///   without an `else`); untaken branches are still checked from the directories before them.
/// - `foreach` / `forvalues` / `while` bodies run zero or more times (a fixed point over the
///   directories; a relative `cd` that moves deeper on every iteration is refused).
/// - `capture` (statement, block or nested script) may stop at any point.
/// - `#delimit ;` statements, `version #:` / `frame <name>:` prefixes, Mata `stata()` /
///   `chdir()` and nested scripts are followed; a `program` body may not change the working
///   directory at all (it runs at call sites that cannot be tracked) and is checked from every
///   directory observed anywhere in the case.
struct NestedWalk<'c, 'a> {
    ctx: &'c NestedCtx<'a>,
    /// Parsed admitted sources (and the case script), by path.
    parsed: BTreeMap<String, std::rc::Rc<ParsedScript>>,
    /// Flow of each completed (script, start directory) walk.
    memo: BTreeMap<(String, WorkDir), Flow>,
    /// Walks in progress, with their provisional result for recursive re-entry.
    active: BTreeMap<(String, WorkDir), Option<Flow>>,
    /// Walks that re-entered themselves recursively during the current round.
    recursed: BTreeSet<(String, WorkDir)>,
    /// Every working directory any statement was visited with.
    observed: WorkDirs,
    /// `false` while walking code that is never executed statically (unreached sources).
    record: bool,
    /// Scripts reached by a static nested call.
    reached: BTreeSet<String>,
    /// Program definitions found so far.
    programs: Vec<ProgramDef>,
    /// (program index, start directory) bodies already checked.
    programs_checked: BTreeSet<(usize, WorkDir)>,
    walks: usize,
}

impl<'c, 'a> NestedWalk<'c, 'a> {
    fn new(ctx: &'c NestedCtx<'a>) -> Self {
        Self {
            ctx,
            parsed: BTreeMap::new(),
            memo: BTreeMap::new(),
            active: BTreeMap::new(),
            recursed: BTreeSet::new(),
            observed: WorkDirs::new(),
            record: true,
            reached: BTreeSet::new(),
            programs: Vec::new(),
            programs_checked: BTreeSet::new(),
            walks: 0,
        }
    }

    fn parse(
        &mut self,
        origin: &str,
        script: &str,
    ) -> Result<std::rc::Rc<ParsedScript>, DifferentialError> {
        if let Some(done) = self.parsed.get(origin) {
            return Ok(done.clone());
        }
        let mut locals = MacroDefs::new();
        collect_macro_defs(script, false, &mut MacroDefs::new(), &mut locals);
        let catalog = self.ctx.catalog_pinned.contains(origin);
        let nodes = Parser::parse(origin, &walker_statements(script), catalog)?;
        let parsed = std::rc::Rc::new(ParsedScript { nodes, locals });
        self.parsed.insert(origin.to_string(), parsed.clone());
        Ok(parsed)
    }

    /// Walk `script` from the working directories `start`; `exit` / stray `continue` leave the
    /// script, so they join its end directories.
    fn walk_script(
        &mut self,
        origin: &str,
        script: &str,
        start: WorkDirs,
    ) -> Result<Flow, DifferentialError> {
        let parsed = self.parse(origin, script)?;
        let mut flow = self.exec_seq(origin, &parsed.locals, &parsed.nodes, start)?;
        let leaving: Vec<WorkDir> = flow
            .exits
            .iter()
            .chain(flow.cont.iter())
            .chain(flow.brk.iter())
            .cloned()
            .collect();
        flow.end.extend(leaving);
        flow.exits.clear();
        flow.cont.clear();
        flow.brk.clear();
        flow.seen.extend(flow.end.iter().cloned());
        Ok(flow)
    }

    fn exec_seq(
        &mut self,
        origin: &str,
        locals: &MacroDefs,
        nodes: &[Node],
        start: WorkDirs,
    ) -> Result<Flow, DifferentialError> {
        let mut flow = Flow::default();
        let mut cur = start;
        for node in nodes {
            flow.seen.extend(cur.iter().cloned());
            if self.record {
                self.observed.extend(cur.iter().cloned());
            }
            let step = self.exec_node(origin, locals, node, &cur)?;
            flow.absorb(&step);
            cur = bounded_work_dirs(step.end, node_line(node), origin)?;
        }
        flow.seen.extend(cur.iter().cloned());
        if self.record {
            self.observed.extend(cur.iter().cloned());
        }
        flow.end = cur;
        Ok(flow)
    }

    fn exec_node(
        &mut self,
        origin: &str,
        locals: &MacroDefs,
        node: &Node,
        cur: &WorkDirs,
    ) -> Result<Flow, DifferentialError> {
        match node {
            Node::Stmt { line, text } => self.exec_stmt(origin, locals, *line, text, cur),
            Node::If {
                captured,
                cond,
                then,
                els,
            } => {
                let (then_taken, else_taken) = match cond {
                    Cond::True => (true, false),
                    Cond::False => (false, true),
                    Cond::Dynamic => (true, true),
                };
                let then_flow = self.exec_branch(origin, locals, then, cur, then_taken)?;
                let else_flow = self.exec_branch(origin, locals, els, cur, else_taken)?;
                let mut flow = match cond {
                    // The untaken branch is still CHECKED (above), from the directories before
                    // the `if`; only the taken branch's directories flow on.
                    Cond::True => then_flow,
                    Cond::False => else_flow,
                    Cond::Dynamic => {
                        let mut merged = then_flow;
                        merged.absorb(&else_flow);
                        merged.end.extend(else_flow.end.iter().cloned());
                        merged
                    }
                };
                if *captured {
                    let seen = flow.seen.clone();
                    flow.end.extend(seen);
                }
                Ok(flow)
            }
            Node::AnyOf(alts) if alts.is_empty() => Ok(Flow {
                end: cur.clone(),
                seen: cur.clone(),
                ..Flow::default()
            }),
            Node::AnyOf(alts) => {
                let mut flow = Flow::default();
                for alt in alts {
                    let alt_flow = self.exec_seq(origin, locals, alt, cur.clone())?;
                    flow.absorb(&alt_flow);
                    flow.end.extend(alt_flow.end.iter().cloned());
                }
                Ok(flow)
            }
            Node::Loop { captured, body } => {
                self.exec_loop(origin, locals, node_line(node), body, cur, *captured)
            }
            Node::Block { captured, body } => {
                let mut flow = self.exec_seq(origin, locals, body, cur.clone())?;
                if *captured {
                    let seen = flow.seen.clone();
                    flow.end.extend(seen);
                }
                Ok(flow)
            }
            Node::Mata {
                line,
                captured,
                code,
                one_liner,
            } => {
                let effects = mata_effects(code, *one_liner);
                let body: Vec<Node> = effects
                    .statements
                    .into_iter()
                    .map(|(l, text)| Node::Stmt { line: l, text })
                    .collect();
                let mut flow = if effects.sequential {
                    self.exec_seq(origin, locals, &body, cur.clone())?
                } else {
                    // Mata control flow is not parsed: every effect may run any number of times.
                    let alts = body.into_iter().map(|n| vec![n]).collect();
                    self.exec_loop(origin, locals, *line, &[Node::AnyOf(alts)], cur, false)?
                };
                if *captured {
                    let seen = flow.seen.clone();
                    flow.end.extend(seen);
                }
                Ok(flow)
            }
            Node::Program { line, name, body } => {
                // The body runs only where the program is called; it is checked (and must not
                // change the working directory) from every observed directory after the walk.
                self.programs.push(ProgramDef {
                    origin: origin.to_string(),
                    line: *line,
                    name: name.clone(),
                    body: std::rc::Rc::new(body.clone()),
                    locals: std::rc::Rc::new(locals.clone()),
                });
                Ok(Flow {
                    end: cur.clone(),
                    seen: cur.clone(),
                    ..Flow::default()
                })
            }
        }
    }

    /// Walk one `if` / `else` branch. An UNTAKEN branch (`if 0`, the `else` of `if 1`) is still
    /// checked from the directories before the `if`, but its directories are not recorded as
    /// observed (it never runs).
    fn exec_branch(
        &mut self,
        origin: &str,
        locals: &MacroDefs,
        nodes: &[Node],
        cur: &WorkDirs,
        taken: bool,
    ) -> Result<Flow, DifferentialError> {
        if taken {
            return self.exec_seq(origin, locals, nodes, cur.clone());
        }
        let saved = self.record;
        self.record = false;
        let flow = self.exec_seq(origin, locals, nodes, cur.clone());
        self.record = saved;
        flow
    }

    /// Zero or more iterations of `body` from `cur`: the loop-head directories are a fixed
    /// point (`head ∪ end ∪ continue` of one more iteration); the loop is left from the head or
    /// a `continue, break`.
    fn exec_loop(
        &mut self,
        origin: &str,
        locals: &MacroDefs,
        line: usize,
        body: &[Node],
        cur: &WorkDirs,
        captured: bool,
    ) -> Result<Flow, DifferentialError> {
        let mut head = cur.clone();
        let mut acc = Flow::default();
        let mut converged = false;
        for _ in 0..MAX_LOOP_ITERATIONS {
            let iteration = self.exec_seq(origin, locals, body, head.clone())?;
            acc.exits.extend(iteration.exits.iter().cloned());
            acc.brk.extend(iteration.brk.iter().cloned());
            acc.seen.extend(iteration.seen.iter().cloned());
            let mut next = head.clone();
            next.extend(iteration.end.iter().cloned());
            next.extend(iteration.cont.iter().cloned());
            if next == head {
                converged = true;
                break;
            }
            if next.len() > MAX_WORK_DIRS {
                break;
            }
            head = next;
        }
        if !converged {
            return Err(DifferentialError::CleanRoomViolation {
                line,
                reason: format!(
                    "in `{origin}`: a working-directory change inside a loop does not converge (a relative `cd` moves to a new directory on every iteration), so nested-script targets after it cannot be resolved statically"
                ),
            });
        }
        let mut flow = Flow {
            end: head,
            exits: acc.exits,
            cont: WorkDirs::new(),
            brk: WorkDirs::new(),
            seen: acc.seen,
        };
        flow.end.extend(acc.brk);
        if captured {
            let seen = flow.seen.clone();
            flow.end.extend(seen);
        }
        Ok(flow)
    }

    fn exec_stmt(
        &mut self,
        origin: &str,
        locals: &MacroDefs,
        line: usize,
        statement: &str,
        cur: &WorkDirs,
    ) -> Result<Flow, DifferentialError> {
        let ctx = self.ctx;
        let violation = |reason: String| DifferentialError::CleanRoomViolation {
            line,
            reason: format!("in `{origin}`: {reason}"),
        };
        let mut flow = Flow {
            end: cur.clone(),
            seen: cur.clone(),
            ..Flow::default()
        };
        let (captured, rest) = split_statement_prefixes(statement);
        let word = first_word_lower(rest);
        if let Some(target) = cd_statement(statement) {
            let mut next = cd_work_dirs(ctx, locals, &target, cur);
            if captured {
                next.extend(cur.iter().cloned());
            }
            flow.end = next;
        } else if let Some((command, target)) = nested_script_target(statement) {
            let resolved = match resolve_nested_target(ctx, locals, &target, cur) {
                Ok(resolved) => resolved,
                // A catalog-pinned community file may run a script it located at run time
                // (`findfile x.mata` + `do "<r(fn)>"`): the target is never descended, and
                // Rustata still refuses a non-admitted source at execution time.
                Err(_) if ctx.catalog_pinned.contains(origin) && has_macro(&target) => {
                    return Ok(flow);
                }
                Err(reason) => {
                    return Err(violation(format!(
                        "nested `{command}` target {target:?} {reason}"
                    )));
                }
            };
            let mut next = WorkDirs::new();
            for (path, cwd) in resolved {
                match path {
                    Some(path) => {
                        let nested = self.descend(&path, cwd.clone())?;
                        next.extend(nested.end.iter().cloned());
                        // An `include`d file runs inline in the caller: an `exit` /
                        // `continue` / `continue, break` inside it may leave the CALLER's
                        // script or loop, so every directory it can leave in propagates as
                        // a possible exit, continue and break of the caller as well.
                        if command.eq_ignore_ascii_case("include") {
                            flow.exits.extend(nested.end.iter().cloned());
                            flow.cont.extend(nested.end.iter().cloned());
                            flow.brk.extend(nested.end.iter().cloned());
                        }
                        // A captured call may stop anywhere inside the nested script.
                        if captured {
                            next.extend(nested.seen.iter().cloned());
                        }
                        flow.seen.extend(nested.seen.iter().cloned());
                    }
                    // An opted-in missing script never runs (r(601)).
                    None => {
                        next.insert(cwd.clone());
                    }
                }
                if captured {
                    next.insert(cwd);
                }
            }
            flow.end = next;
        } else if word == "exit" {
            flow.exits.extend(cur.iter().cloned());
            // Control never falls through an `exit` (a captured one may, conservatively).
            if !captured {
                flow.end.clear();
            }
        } else if word == "continue" {
            let is_break = rest
                .split_once(',')
                .is_some_and(|(_, opts)| opts.to_ascii_lowercase().contains("break"));
            if is_break {
                flow.brk.extend(cur.iter().cloned());
            } else {
                flow.cont.extend(cur.iter().cloned());
            }
            if !captured {
                flow.end.clear();
            }
        }
        check_writer_statement(ctx, locals, statement, ctx.catalog_pinned.contains(origin))
            .map_err(violation)?;
        // Commands nested after a top-level `:` of a prefix command (`simulate ...: do x`,
        // `bootstrap ...:`, ...) and Mata `stata()` literals inside the statement may run any
        // number of times.
        let mut extra: Vec<Node> = colon_suffixes(rest)
            .into_iter()
            .map(|text| Node::Stmt { line, text })
            .collect();
        extra.extend(
            stata_call_literals(statement)
                .into_iter()
                .map(|text| Node::Stmt { line, text }),
        );
        if !extra.is_empty() {
            let alts = extra.into_iter().map(|n| vec![n]).collect();
            let start = flow.end.clone();
            let more =
                self.exec_loop(origin, locals, line, &[Node::AnyOf(alts)], &start, captured)?;
            flow.absorb(&more);
            flow.end.extend(more.end.iter().cloned());
        }
        Ok(flow)
    }

    /// Walk the admitted staged script `path` entered from working directory `cwd`. A script
    /// re-entering itself is resolved by a fixed point over its provisional result.
    fn descend(&mut self, path: &str, cwd: WorkDir) -> Result<Flow, DifferentialError> {
        let ctx = self.ctx;
        self.reached.insert(path.to_string());
        let key = (path.to_string(), cwd.clone());
        if let Some(done) = self.memo.get(&key).cloned() {
            if self.record {
                self.observed.extend(done.seen.iter().cloned());
            }
            return Ok(done);
        }
        if let Some(provisional) = self.active.get(&key) {
            let result = provisional.clone().unwrap_or_else(|| Flow::at(cwd.clone()));
            self.recursed.insert(key);
            return Ok(result);
        }
        self.walks += 1;
        if self.walks > MAX_NESTED_WALKS {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!(
                    "the nested-script graph is too large to resolve statically (more than {MAX_NESTED_WALKS} script/working-directory walks)"
                ),
            });
        }
        // A non-UTF-8 admitted source is rejected by `validate_fixture`; nothing to walk.
        let Some(text) = ctx.texts.get(path).copied() else {
            return Ok(Flow::at(cwd));
        };
        self.active.insert(key.clone(), None);
        let mut result = Flow::at(cwd.clone());
        let mut converged = false;
        for _ in 0..MAX_RECURSION_ROUNDS {
            let memo_before = self.memo.clone();
            self.recursed.remove(&key);
            let round = self.walk_script(path, text, WorkDirs::from([cwd.clone()]));
            let round = match round {
                Ok(round) => round,
                Err(err) => {
                    self.active.remove(&key);
                    return Err(err);
                }
            };
            let provisional = self.active.get(&key).cloned().flatten();
            if !self.recursed.contains(&key) || provisional.as_ref() == Some(&round) {
                result = round;
                converged = true;
                break;
            }
            // Re-walk with the grown provisional result; results computed from the old one
            // are discarded.
            self.memo = memo_before;
            let mut grown = provisional.unwrap_or_else(|| Flow::at(cwd.clone()));
            grown.end.extend(round.end.iter().cloned());
            grown.seen.extend(round.seen.iter().cloned());
            self.active.insert(key.clone(), Some(grown));
        }
        self.active.remove(&key);
        if !converged {
            return Err(DifferentialError::CleanRoomViolation {
                line: 1,
                reason: format!(
                    "the recursive nested script `{path}` changes the working directory without converging; it cannot be resolved statically"
                ),
            });
        }
        if self.record {
            self.observed.extend(result.seen.iter().cloned());
        }
        self.memo.insert(key, result.clone());
        Ok(result)
    }

    /// Check every program body found so far from every observed working directory: the body
    /// must not change the working directory at any point (it runs wherever the program is
    /// called, which cannot be tracked statically).
    fn check_programs(&mut self) -> Result<bool, DifferentialError> {
        let mut progressed = false;
        let observed: Vec<WorkDir> = self.observed.iter().cloned().collect();
        let mut index = 0usize;
        while index < self.programs.len() {
            let def = self.programs[index].clone();
            for cwd in &observed {
                if !self.programs_checked.insert((index, cwd.clone())) {
                    continue;
                }
                progressed = true;
                let flow = self.exec_seq(
                    &def.origin,
                    &def.locals,
                    &def.body,
                    WorkDirs::from([cwd.clone()]),
                )?;
                if flow.all_dirs() != WorkDirs::from([cwd.clone()]) {
                    return Err(DifferentialError::CleanRoomViolation {
                        line: def.line,
                        reason: format!(
                            "in `{}`: program `{}` changes the working directory (cd / chdir, or a nested script that does); a program runs at call sites that cannot be tracked statically, so it may not change directory",
                            def.origin, def.name
                        ),
                    });
                }
            }
            index += 1;
        }
        Ok(progressed)
    }
}

fn node_line(node: &Node) -> usize {
    match node {
        Node::Stmt { line, .. } | Node::Mata { line, .. } | Node::Program { line, .. } => *line,
        Node::If { then, els, .. } => then.first().or_else(|| els.first()).map_or(1, node_line),
        Node::AnyOf(alts) => alts.iter().find_map(|alt| alt.first()).map_or(1, node_line),
        Node::Loop { body, .. } | Node::Block { body, .. } => body.first().map_or(1, node_line),
    }
}

/// Commands after a top-level `:` of `rest` (outside string literals, parentheses and
/// brackets): the command of a prefix such as `simulate ...:` / `bootstrap ...:` / `xi:`.
/// Macro definitions (`local x : extended function`) have no such command.
fn colon_suffixes(rest: &str) -> Vec<String> {
    let word = first_word_lower(rest);
    if matches!(
        word.as_str(),
        "gl" | "glo"
            | "glob"
            | "globa"
            | "global"
            | "loc"
            | "loca"
            | "local"
            | "cd"
            | "chdir"
            | "do"
            | "run"
            | "include"
    ) {
        return Vec::new();
    }
    let mask = string_literal_mask(rest);
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut out = Vec::new();
    for (i, &b) in bytes.iter().enumerate() {
        if mask[i] {
            continue;
        }
        match b {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b':' if depth == 0 => {
                let suffix = rest[i + 1..].trim();
                if !suffix.is_empty() {
                    out.push(suffix.to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// Stata statements a Mata block / one-liner may execute: its `stata()` / `_stata()` command
/// literals and its `chdir()` / `_chdir()` calls (as `cd "<literal>"`, or a bare `cd` — an
/// unresolvable directory — for a non-literal argument). `sequential` when the code is a
/// one-liner made only of such calls (no Mata control flow), so each runs exactly once in order.
struct MataEffects {
    statements: Vec<(usize, String)>,
    sequential: bool,
}

fn mata_effects(code: &[(usize, String)], one_liner: bool) -> MataEffects {
    let mut statements = Vec::new();
    let mut sequential = one_liner;
    for (line, text) in code {
        let mut calls: Vec<(usize, String)> = Vec::new();
        for (at, callee, literal) in stata_calls(text) {
            if let Some(lit) = literal {
                let prefix = if callee.starts_with('_') {
                    "capture "
                } else {
                    ""
                };
                calls.push((at, format!("{prefix}{lit}")));
            }
        }
        for (at, callee, literal) in mata_chdir_calls(text) {
            let prefix = if callee.starts_with('_') {
                "capture "
            } else {
                ""
            };
            let statement = match literal {
                Some(dir) => format!("{prefix}cd `\"{dir}\"'"),
                None => format!("{prefix}cd"),
            };
            calls.push((at, statement));
        }
        calls.sort_by_key(|(at, _)| *at);
        if one_liner && !mata_is_call_sequence(text) {
            sequential = false;
        }
        statements.extend(calls.into_iter().map(|(_, stmt)| (*line, stmt)));
    }
    MataEffects {
        statements,
        sequential,
    }
}

/// `true` when the Mata one-liner `text` is a `;`-separated sequence of plain calls
/// (`[name =] [(void)] callee(...)`) with no Mata control flow.
fn mata_is_call_sequence(text: &str) -> bool {
    split_outside_quotes(text, ';').into_iter().all(|piece| {
        let piece = piece.trim();
        if piece.is_empty() {
            return true;
        }
        let lower = piece.to_ascii_lowercase();
        let control = [
            "if", "else", "for", "while", "do", "goto", "return", "break", "continue",
        ];
        let first = lower
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        if control.contains(&first) || piece.contains('{') || piece.contains('}') {
            return false;
        }
        piece.ends_with(')')
    })
}

/// Every Mata `chdir(` / `_chdir(` call of `code` in executable token position: `(offset,
/// callee, Some(literal))` when the argument is one complete string literal.
fn mata_chdir_calls(code: &str) -> Vec<(usize, String, Option<String>)> {
    let bytes = code.as_bytes();
    let lower = code.to_ascii_lowercase();
    let in_string = string_literal_mask(code);
    let mut out = Vec::new();
    for callee in ["_chdir", "chdir"] {
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find(callee) {
            let start = from + rel;
            let end = start + callee.len();
            from = end;
            if in_string[start] {
                continue;
            }
            let left_ok = start == 0 || !is_word_byte(bytes[start - 1]);
            let right_ok = end == bytes.len() || !is_word_byte(bytes[end]);
            if !left_ok || !right_ok {
                continue;
            }
            let Some(args) = code[end..].trim_start().strip_prefix('(') else {
                continue;
            };
            let args = args.trim_start();
            let parsed = if let Some(body) = args.strip_prefix("`\"") {
                body.find("\"'")
                    .map(|idx| (body[..idx].to_string(), &body[idx + 2..]))
            } else if let Some(body) = args.strip_prefix('"') {
                body.find('"')
                    .map(|idx| (body[..idx].to_string(), &body[idx + 1..]))
            } else {
                None
            };
            let literal = parsed
                .and_then(|(lit, tail)| tail.trim_start().starts_with(')').then_some(lit))
                .filter(|lit| !has_macro(lit));
            out.push((start, callee.to_string(), literal));
        }
    }
    out
}

/// Resolve the nested-script targets of the whole case: the case script is walked from the
/// staging root; then every program body (and every pinned `.ado`, autoloaded at any point) is
/// checked from every working directory observed anywhere in that walk and must leave the
/// working directory unchanged; admitted sources no static call reaches are checked from every
/// observed directory too.
fn check_nested_scripts(ctx: &NestedCtx<'_>) -> Result<(), DifferentialError> {
    let mut walk = NestedWalk::new(ctx);
    walk.walk_script("<case script>", &ctx.case.do_script, stage_root_dirs())?;
    let ados: Vec<&str> = ctx
        .texts
        .keys()
        .copied()
        .filter(|rel| rel.to_ascii_lowercase().ends_with(".ado"))
        .collect();
    let mut ados_checked: BTreeSet<(String, WorkDir)> = BTreeSet::new();
    let mut settled = false;
    for _ in 0..MAX_PROGRAM_ROUNDS {
        let observed_before = walk.observed.clone();
        let mut progressed = walk.check_programs()?;
        for rel_path in &ados {
            for cwd in observed_before.iter() {
                if !ados_checked.insert(((*rel_path).to_string(), cwd.clone())) {
                    continue;
                }
                progressed = true;
                let flow = walk.descend(rel_path, cwd.clone())?;
                if flow.all_dirs() != WorkDirs::from([cwd.clone()]) {
                    return Err(DifferentialError::CleanRoomViolation {
                        line: 1,
                        reason: format!(
                            "pinned `.ado` `{rel_path}` changes the working directory when loaded; it is autoloaded at points that cannot be tracked statically"
                        ),
                    });
                }
            }
        }
        if !progressed && walk.observed == observed_before {
            settled = true;
            break;
        }
    }
    if !settled {
        return Err(DifferentialError::CleanRoomViolation {
            line: 1,
            reason: "the programs of the case do not settle on a finite set of working directories"
                .to_string(),
        });
    }
    // Admitted sources no static call reaches never run; check them (without recording their
    // directories) from every observed directory.
    walk.record = false;
    let observed = walk.observed.clone();
    let unreached: Vec<&str> = ctx
        .texts
        .keys()
        .copied()
        .filter(|rel| !walk.reached.contains(*rel) && !rel.to_ascii_lowercase().ends_with(".ado"))
        .collect();
    for rel_path in unreached {
        for cwd in &observed {
            walk.descend(rel_path, cwd.clone())?;
        }
    }
    walk.check_programs()?;
    Ok(())
}

/// `(command, raw target)` when `statement` is a `do` / `run` / `include` statement.
fn nested_script_target(statement: &str) -> Option<(String, String)> {
    let rest = strip_statement_prefixes(statement);
    let (command, args) = rest
        .split_once(|c: char| c.is_whitespace())
        .unwrap_or((rest, ""));
    let command = command.to_ascii_lowercase();
    if !matches!(command.as_str(), "do" | "run" | "include") {
        return None;
    }
    let args = args.trim_start();
    // Mata `do { ... } while (...)` loops are not nested-script statements.
    if args.is_empty() || args.starts_with('{') {
        return None;
    }
    Some((command, first_path_argument(args)))
}

/// The first (path) argument of a command: a compound-quoted, quoted or bare token.
fn first_path_argument(args: &str) -> String {
    let args = args.trim_start();
    if let Some(body) = args.strip_prefix("`\"") {
        body.split("\"'").next().unwrap_or(body).to_string()
    } else if let Some(body) = args.strip_prefix('"') {
        body.split('"').next().unwrap_or(body).to_string()
    } else {
        args.split(|c: char| c.is_whitespace() || c == ',')
            .next()
            .unwrap_or("")
            .to_string()
    }
}

/// `args` after its first (path) argument.
fn after_first_argument(args: &str) -> &str {
    let args = args.trim_start();
    if let Some(body) = args.strip_prefix("`\"") {
        body.find("\"'").map_or("", |idx| &body[idx + 2..])
    } else if let Some(body) = args.strip_prefix('"') {
        body.find('"').map_or("", |idx| &body[idx + 1..])
    } else {
        let end = args
            .find(|c: char| c.is_whitespace() || c == ',')
            .unwrap_or(args.len());
        &args[end..]
    }
}

fn has_macro(text: &str) -> bool {
    text.contains('$') || text.contains('`')
}

/// Every statically known value of `target` (one entry for a literal target).
fn static_values(
    ctx: &NestedCtx<'_>,
    locals: &MacroDefs,
    target: &str,
) -> Result<Vec<String>, String> {
    let target = target.trim().replace('\\', "/");
    if has_macro(&target) {
        expand_static(&target, &ctx.globals, locals, 0)
    } else {
        Ok(vec![target])
    }
}

/// Resolve a nested-script target from EVERY working directory in `cwds`: each static value
/// (implicit `.do` suffix when the final component has no extension) must name an admitted
/// staged source EXACTLY (stage-root anchored, or resolved lexically against the working
/// directory; never a mere path-suffix match elsewhere in the stage) -> `(Some(path), cwd)`, or
/// be an opted-in missing script ([`DiffCase::allow_missing_script`]) -> `(None, cwd)`.
fn resolve_nested_target(
    ctx: &NestedCtx<'_>,
    locals: &MacroDefs,
    target: &str,
    cwds: &WorkDirs,
) -> Result<Vec<(Option<String>, WorkDir)>, String> {
    if target.trim().is_empty() {
        return Err("is empty".to_string());
    }
    let values = static_values(ctx, locals, target).map_err(|why| {
        format!(
            "is built from macros that cannot be resolved statically to an admitted staged source ({why})"
        )
    })?;
    let mut out = Vec::new();
    for value in &values {
        for cwd in cwds {
            out.push((admit_resolved_target(ctx, value, cwd)?, cwd.clone()));
        }
    }
    Ok(out)
}

const NOT_ADMITTED: &str =
    "is not an admitted source (only `.do` inputs and SHA-256-pinned sources may execute)";

/// The exact staged source `value` names from working directory `cwd` (`None`: an opted-in
/// missing script).
fn admit_resolved_target(
    ctx: &NestedCtx<'_>,
    value: &str,
    cwd: &WorkDir,
) -> Result<Option<String>, String> {
    let case = ctx.case;
    let resolved = resolve_in_stage(value, cwd)?;
    let file = with_implicit_do(&resolved);
    if ctx.inputs.contains(&file.as_str()) {
        return if is_admitted_source(case, &file) {
            Ok(Some(file))
        } else {
            Err(NOT_ADMITTED.to_string())
        };
    }
    if !value.starts_with(STAGE_SENTINEL) {
        let trimmed = value.trim_start_matches("./");
        let opted_in = case.allowed_missing_scripts.iter().any(|allowed| {
            let allowed = allowed.replace('\\', "/");
            allowed == trimmed
                || with_implicit_do(&allowed) == with_implicit_do(trimmed)
                || with_implicit_do(&allowed) == file
        });
        if opted_in {
            let base = basename(&file);
            if ctx.staged_basenames.contains(base) {
                return Err(format!(
                    "is opted in as a missing script, but an input named {base:?} is staged"
                ));
            }
            return Ok(None);
        }
    }
    Err(format!(
        "resolves to stage path {file:?} from {}, which is not a declared input of the case (undeclared nested-script targets are rejected for both engines; stage it as an input or opt in with DiffCase::allow_missing_script)",
        display_work_dir(cwd)
    ))
}

/// Target of a `using` clause in `text` (`None` without one).
fn using_target(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("using") {
        let at = from + rel;
        from = at + 5;
        let left_ok = at == 0 || !is_word_byte(bytes[at - 1]);
        let right_ok = bytes
            .get(at + 5)
            .is_none_or(|b| b.is_ascii_whitespace() || *b == b'"' || *b == b'`');
        if left_ok && right_ok {
            return Some(first_path_argument(&text[at + 5..]));
        }
    }
    None
}

/// `(command label, target, strict)` for a file-writing statement: `strict` targets (`file open
/// ..., write`, `copy`, `filefilter`, `translate`) must resolve statically.
fn writer_target(statement: &str) -> Option<(String, String, bool)> {
    let rest = strip_statement_prefixes(statement);
    let (command, args) = rest
        .split_once(|c: char| c.is_whitespace())
        .unwrap_or((rest, ""));
    let command = command.to_ascii_lowercase();
    let args = args.trim_start();
    let (sub, tail) = args
        .split_once(|c: char| c.is_whitespace())
        .unwrap_or((args, ""));
    match command.as_str() {
        "file" => {
            if !sub.eq_ignore_ascii_case("open") {
                return None;
            }
            let options = tail.rsplit_once(',').map_or("", |(_, opts)| opts);
            let writes = options.split_whitespace().any(|opt| {
                matches!(
                    opt.to_ascii_lowercase().as_str(),
                    "w" | "wr"
                        | "wri"
                        | "writ"
                        | "write"
                        | "a"
                        | "ap"
                        | "app"
                        | "appe"
                        | "appen"
                        | "append"
                )
            });
            if !writes {
                return None;
            }
            using_target(tail).map(|target| ("file open".to_string(), target, true))
        }
        "copy" | "filefilter" | "translate" => {
            let target = first_path_argument(after_first_argument(args));
            (!target.is_empty()).then_some((command, target, true))
        }
        "save" | "saveold" | "sa" | "sav" => {
            let target = first_path_argument(args);
            (!target.is_empty() && !target.starts_with(',')).then_some((command, target, false))
        }
        "log" | "cmdlog" | "outfile" | "outsheet" | "export" | "esttab" | "estout" | "texdoc"
        | "putdocx" | "putpdf" => using_target(args).map(|target| (command, target, false)),
        "putexcel" => sub
            .eq_ignore_ascii_case("set")
            .then(|| (command, first_path_argument(tail), false)),
        "estimates" | "estimate" | "est" | "esti" | "estim" | "estima" | "estimat" => {
            sub.eq_ignore_ascii_case("save").then(|| {
                (
                    "estimates save".to_string(),
                    first_path_argument(tail),
                    false,
                )
            })
        }
        "graph" | "gr" => sub
            .eq_ignore_ascii_case("export")
            .then(|| ("graph export".to_string(), first_path_argument(tail), false)),
        _ => None,
    }
}

/// No file-writing statement may create an executable source or an opted-in missing script; a
/// strict writer's target (and, in a case with opted-in missing scripts, every writer's target)
/// must resolve statically.
fn check_writer_statement(
    ctx: &NestedCtx<'_>,
    locals: &MacroDefs,
    statement: &str,
    catalog_pinned: bool,
) -> Result<(), String> {
    let Some((command, target, strict)) = writer_target(statement) else {
        return Ok(());
    };
    let values = match static_values(ctx, locals, &target) {
        Ok(values) => values,
        // Catalog-pinned community `.ado`s (e.g. `binscatter`/`binscatter2` `savedata()`) open
        // caller-named output files through macro targets; non-admitted generated scripts remain
        // refused by Rustata's runtime execution policy.
        Err(_) if catalog_pinned && has_macro(&target) => return Ok(()),
        Err(why) if strict || !ctx.case.allowed_missing_scripts.is_empty() => {
            return Err(format!(
                "`{command}` writes to {target:?}, which cannot be resolved statically ({why}); a differential script may not write a file it could later execute"
            ));
        }
        Err(_) => return Ok(()),
    };
    for value in values {
        let leaf = basename(&value).to_ascii_lowercase();
        if EXECUTABLE_SOURCE_SUFFIXES
            .iter()
            .any(|suffix| leaf.ends_with(suffix))
        {
            return Err(format!(
                "`{command}` writes executable source {target:?}; differential scripts may not create `.do` / `.ado` / `.mata` / `.class` files"
            ));
        }
        if ctx.case.allowed_missing_scripts.iter().any(|allowed| {
            basename(&with_implicit_do(allowed)).eq_ignore_ascii_case(&leaf)
                || basename(allowed).eq_ignore_ascii_case(&leaf)
        }) {
            return Err(format!(
                "`{command}` writes {target:?}, an opted-in missing script"
            ));
        }
    }
    Ok(())
}

/// Literal command strings passed to Mata `stata()` / `_stata()` on this logical line.
fn stata_call_literals(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (_, _, literal) in stata_calls(code) {
        if let Some(lit) = literal {
            out.push(lit);
        }
    }
    out
}

/// Byte mask of `code`: `true` for every byte inside an ordinary Stata string literal (`"..."`
/// or compound `` `"..."' ``, delimiters included).
fn string_literal_mask(code: &str) -> Vec<bool> {
    let bytes = code.as_bytes();
    let mut mask = vec![false; bytes.len()];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' && bytes.get(i + 1) == Some(&b'"') {
            let start = i;
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'`' && bytes.get(i + 1) == Some(&b'"') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'"' && bytes.get(i + 1) == Some(&b'\'') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            let end = i.min(bytes.len());
            mask[start..end].iter_mut().for_each(|m| *m = true);
            continue;
        }
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            mask[start..i].iter_mut().for_each(|m| *m = true);
            continue;
        }
        i += 1;
    }
    mask
}

/// Every Mata `stata(` / `_stata(` call on a logical line, recognized only in executable token
/// position (outside ordinary string literals, so `label var y "stata(x)"` is not a call):
/// `(byte offset, callee, Some(literal))`, or `None` for the literal when the first argument is
/// not a single complete string literal.
fn stata_calls(code: &str) -> Vec<(usize, String, Option<String>)> {
    let bytes = code.as_bytes();
    let lower = code.to_ascii_lowercase();
    let in_string = string_literal_mask(code);
    let mut out = Vec::new();
    for callee in ["_stata", "stata"] {
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find(callee) {
            let start = from + rel;
            let end = start + callee.len();
            from = end;
            if in_string[start] {
                continue;
            }
            let left_ok = start == 0 || !is_word_byte(bytes[start - 1]);
            let right_ok = end == bytes.len() || !is_word_byte(bytes[end]);
            if !left_ok || !right_ok {
                continue;
            }
            let after = code[end..].trim_start();
            let Some(args) = after.strip_prefix('(') else {
                continue;
            };
            let args = args.trim_start();
            let parsed = if let Some(body) = args.strip_prefix("`\"") {
                body.find("\"'")
                    .map(|idx| (body[..idx].to_string(), &body[idx + 2..]))
            } else if let Some(body) = args.strip_prefix('"') {
                body.find('"')
                    .map(|idx| (body[..idx].to_string(), &body[idx + 1..]))
            } else {
                None
            };
            let literal = parsed.and_then(|(lit, tail)| {
                let tail = tail.trim_start();
                (tail.starts_with(')') || tail.starts_with(',')).then_some(lit)
            });
            out.push((start, callee.to_string(), literal));
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanPolicy {
    Strict,
    PinnedCommunityAdo,
    /// A pinned `.ado` / `.mata` whose exact bytes are a member of the built-in pure-source
    /// package catalog (see [`is_catalog_pinned_digest`]): the community-`.ado` allowance plus
    /// the catalog allowance; every hard block stays enforced.
    CatalogPinnedCommunity,
}

impl ScanPolicy {
    /// The community-`.ado` allowance (captured `which` / `winexec`, own-file `findfile`).
    fn community(self) -> bool {
        matches!(
            self,
            Self::PinnedCommunityAdo | Self::CatalogPinnedCommunity
        )
    }

    /// The catalog allowance (dynamic Mata `stata()`, any `findfile`, macro-built nested
    /// script targets, commented-out `set trace`).
    fn catalog(self) -> bool {
        self == Self::CatalogPinnedCommunity
    }
}

/// `true` when the physical line `lower` is a whole-line comment (`*` or `//`).
fn is_comment_line(lower: &str) -> bool {
    let trimmed = lower.trim_start();
    trimmed.starts_with('*') || trimmed.starts_with("//")
}

fn scan_fixture_text(
    ctx: &NestedCtx<'_>,
    rel_path: &str,
    bytes: &[u8],
    policy: ScanPolicy,
) -> Result<(), DifferentialError> {
    let text = std::str::from_utf8(bytes).map_err(|_| DifferentialError::CleanRoomViolation {
        line: 1,
        reason: format!("non-UTF-8 fixture `{rel_path}` cannot pass clean-room verification"),
    })?;
    let own = OwnFiles {
        stem: file_stem(rel_path),
        staged_basenames: &ctx.staged_basenames,
    };
    validate_script_with_policy(text, policy, Some(&own)).map_err(|err| match err {
        DifferentialError::CleanRoomViolation { line, reason } => {
            DifferentialError::CleanRoomViolation {
                line,
                reason: format!("in input file `{rel_path}`: {reason}"),
            }
        }
        other => other,
    })
}

/// Clean-room input guard for differential `.do` scripts.
///
/// Scans both physical lines AND continuation-joined logical statements (after stripping inline
/// `/* ... */` comments) so `///` continuations and inline block comments cannot bypass checks.
pub fn validate_do_script(script: &str) -> Result<(), DifferentialError> {
    validate_script_with_policy(script, ScanPolicy::Strict, None)
}

/// The pinned community ado being scanned: its stem and the case's staged file names (a
/// `findfile` may only locate an EXACT staged companion file).
struct OwnFiles<'a> {
    stem: &'a str,
    staged_basenames: &'a BTreeSet<&'a str>,
}

fn validate_script_with_policy(
    script: &str,
    policy: ScanPolicy,
    own: Option<&OwnFiles<'_>>,
) -> Result<(), DifferentialError> {
    // Pass 1: physical lines (rejects forbidden paths, viewsource, set trace even in comments;
    // a catalog-pinned community file may carry a commented-out `*set trace on` debugging line,
    // while a live `set trace` is still rejected by pass 2).
    for (line_idx, raw_line) in script.lines().enumerate() {
        let line_no = line_idx + 1;
        let lower_raw = raw_line.to_ascii_lowercase();
        if policy.catalog() && is_comment_line(&lower_raw) {
            check_forbidden_paths_and_viewsource(&lower_raw, line_no)?;
        } else {
            check_always_forbidden(&lower_raw, line_no)?;
        }
    }

    // Pass 2: join `///` continuations and strip comments cleanly, then scan every logical line.
    let logical_lines = extract_logical_code_lines(script);
    // Inside a `mata` ... `end` block of a catalog-pinned file, a leading `!` is Mata's logical
    // negation (a continuation line of an expression), never Stata's shell escape.
    let mut in_mata_block = false;
    for (line_no, code) in logical_lines {
        let lower_code = code.to_ascii_lowercase();
        check_always_forbidden(&lower_code, line_no)?;
        let mata_line = policy.catalog() && in_mata_block;
        if policy.catalog() {
            if in_mata_block {
                in_mata_block = lower_code.trim() != "end";
            } else {
                in_mata_block = opens_mata_block(&lower_code);
            }
        }

        // A catalog-pinned file may name the (private, per-run) PLUS directory (e.g.
        // `mata mlib create ..., dir("`c(sysdir_plus)'l")`), or `maptile`'s default
        // `c(sysdir_personal)'maptile_geographies` subdirectory; every other `c(sysdir_*)` and
        // `c(adopath)` query stays rejected.
        let sysdir_scan: Cow<'_, str> = if policy.catalog() {
            Cow::Owned(
                lower_code
                    .replace("c(sysdir_plus)", "")
                    .replace("c(sysdir_personal)'maptile_geographies", ""),
            )
        } else {
            Cow::Borrowed(lower_code.as_str())
        };
        if sysdir_scan.contains("c(sysdir_") || sysdir_scan.contains("c(adopath") {
            return Err(DifferentialError::CleanRoomViolation {
                line: line_no,
                reason: "forbidden Stata installation directory query".to_string(),
            });
        }

        // Mata `stata()` / `_stata()` may only run a single complete, macro-free string literal
        // (scanned below like any other code): a dynamic command string, or a literal whose
        // command could be synthesized by macro expansion (``stata("`cmd' regress")``,
        // `_stata("$cmd")`), cannot be verified. Catalog-pinned community files (exact reviewed
        // bytes) may build their `stata()` commands at run time.
        for (_, callee, literal) in stata_calls(&code) {
            if policy.catalog() {
                continue;
            }
            match literal {
                None => {
                    return Err(DifferentialError::CleanRoomViolation {
                        line: line_no,
                        reason: format!(
                            "forbidden dynamic Mata `{callee}()` command (only a single string literal can be verified)"
                        ),
                    });
                }
                Some(lit) if has_macro(&lit) => {
                    return Err(DifferentialError::CleanRoomViolation {
                        line: line_no,
                        reason: format!(
                            "forbidden macro expansion inside Mata `{callee}()` command literal {lit:?} (a macro could synthesize a forbidden command)"
                        ),
                    });
                }
                Some(_) => {}
            }
        }

        // Mask non-`stata(...)` quoted string literals so ordinary labels/footnotes containing
        // English words like `"Which ..."` do not falsely trigger command-name checks, while
        // `mata: stata("which regress")` remains unmasked and hard-rejected.
        let unquoted_code = mask_non_stata_string_literals(&code);
        let lower_unquoted = unquoted_code.to_ascii_lowercase();

        if contains_word(&lower_unquoted, "adopath") {
            check_adopath_statements(&code, line_no)?;
        }

        for forbidden_word in ["sysdir", "shell", "xshell"] {
            if contains_word(&lower_unquoted, forbidden_word) {
                return Err(DifferentialError::CleanRoomViolation {
                    line: line_no,
                    reason: format!("forbidden clean-room command `{forbidden_word}`"),
                });
            }
        }

        if contains_word(&lower_unquoted, "which") {
            let allowed = (policy.community()
                && all_word_occurrences_captured(&lower_unquoted, "which"))
                || (policy.catalog()
                    && own.is_some_and(|own| {
                        which_captured_or_own_stem(&lower_unquoted, &own.stem.to_ascii_lowercase())
                    }));
            if !allowed {
                return Err(DifferentialError::CleanRoomViolation {
                    line: line_no,
                    reason: "forbidden clean-room command `which`".to_string(),
                });
            }
        }

        if contains_word(&lower_unquoted, "findfile") {
            let allowed = policy.catalog()
                || (policy.community()
                    && own.is_some_and(|own| findfile_targets_own_files(&code, own)));
            if !allowed {
                return Err(DifferentialError::CleanRoomViolation {
                    line: line_no,
                    reason: "forbidden clean-room command `findfile` (a pinned community ado may only locate an exact staged companion file of its own by literal name)".to_string(),
                });
            }
        }

        if contains_word(&lower_unquoted, "winexec") {
            let allowed =
                policy.community() && all_word_occurrences_captured(&lower_unquoted, "winexec");
            if !allowed {
                return Err(DifferentialError::CleanRoomViolation {
                    line: line_no,
                    reason: "forbidden clean-room command `winexec`".to_string(),
                });
            }
        }

        if !mata_line && has_bang_shell_escape(&lower_unquoted, policy) {
            return Err(DifferentialError::CleanRoomViolation {
                line: line_no,
                reason: "forbidden shell escape `!` at command position".to_string(),
            });
        }
    }

    Ok(())
}

/// `true` when the logical line `lower` (lowercase, comments stripped) opens a Mata block: a
/// bare `mata` / `mata:` (optionally behind `capture` / `quietly` / `noisily` prefixes).
fn opens_mata_block(lower: &str) -> bool {
    let mut rest = lower.trim();
    while let Some((_, after)) = split_prefix_command(rest) {
        rest = after.trim_start();
    }
    let rest = rest.trim_end();
    rest == "mata"
        || rest
            .strip_prefix("mata")
            .is_some_and(|tail| tail.trim() == ":")
}

/// `true` when every `;`-delimited segment of `lower_unquoted` that mentions `which` either
/// runs it under `capture` or names exactly `own_stem` (`which ftools` inside `ftools.ado`), as
/// a single occurrence.
fn which_captured_or_own_stem(lower_unquoted: &str, own_stem: &str) -> bool {
    let mut saw = false;
    for segment in lower_unquoted.split(';') {
        if !contains_word(segment, "which") {
            continue;
        }
        saw = true;
        if all_word_occurrences_captured(segment, "which") {
            continue;
        }
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        let hits: Vec<usize> = tokens
            .iter()
            .enumerate()
            .filter(|(_, tok)| **tok == "which")
            .map(|(i, _)| i)
            .collect();
        let [idx] = hits.as_slice() else {
            return false;
        };
        if segment.matches("which").count() != 1 {
            return false;
        }
        let target = tokens
            .get(idx + 1)
            .map(|tok| tok.trim_end_matches(','))
            .unwrap_or("");
        if own_stem.is_empty() || target != own_stem || tokens.len() > idx + 2 {
            return false;
        }
    }
    saw
}

/// Returns `true` when every `;`-delimited segment containing `target_word` invokes it under an
/// explicit `capture` prefix (optionally combined with `quietly`/`noisily`, e.g.,
/// `cap which pkg`, `qui cap which pkg`, `cap winexec ...`).
fn all_word_occurrences_captured(lower_unquoted: &str, target_word: &str) -> bool {
    let mut saw_target = false;
    for segment in lower_unquoted.split(';') {
        if !contains_word(segment, target_word) {
            continue;
        }
        saw_target = true;
        let mut rest = segment.trim_start();
        let mut saw_capture = false;
        loop {
            if let Some((prefix, after)) = split_prefix_command(rest) {
                if matches!(prefix, "cap" | "capt" | "captu" | "captur" | "capture") {
                    saw_capture = true;
                }
                rest = after.trim_start();
                continue;
            }
            break;
        }
        let first_cmd = rest
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        if !saw_capture || first_cmd != target_word {
            return false;
        }
    }
    saw_target
}

/// Replace the interior of Stata double-quoted (`"..."`) and compound double-quoted
/// (`` `"..."' ``) string literals with spaces so English prose in labels/notes does not falsely
/// trigger Stata command-name checks. String literals immediately following `stata(` (e.g.,
/// `mata: stata("which regress")`) are preserved intact so Mata command injection stays scanned.
fn mask_non_stata_string_literals(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_plain_quote = false;
    let mut mask_plain_quote = false;
    let mut compound_depth = 0usize;
    let mut mask_compound_quote = false;

    while i < bytes.len() {
        if compound_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'`' && bytes[i + 1] == b'"' {
                compound_depth += 1;
                if mask_compound_quote {
                    out.push_str("  ");
                } else {
                    out.push_str("`\"");
                }
                i += 2;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i] == b'"' && bytes[i + 1] == b'\'' {
                compound_depth -= 1;
                if mask_compound_quote {
                    if compound_depth == 0 {
                        out.push_str("\"'");
                        mask_compound_quote = false;
                    } else {
                        out.push_str("  ");
                    }
                } else {
                    out.push_str("\"'");
                }
                i += 2;
                continue;
            }
            let ch = input[i..].chars().next().expect("valid char boundary");
            if mask_compound_quote {
                out.push(' ');
            } else {
                out.push(ch);
            }
            i += ch.len_utf8();
            continue;
        }

        if in_plain_quote {
            if bytes[i] == b'"' {
                in_plain_quote = false;
                mask_plain_quote = false;
                out.push('"');
                i += 1;
                continue;
            }
            let ch = input[i..].chars().next().expect("valid char boundary");
            if mask_plain_quote {
                out.push(' ');
            } else {
                out.push(ch);
            }
            i += ch.len_utf8();
            continue;
        }

        if i + 1 < bytes.len() && bytes[i] == b'`' && bytes[i + 1] == b'"' {
            compound_depth = 1;
            mask_compound_quote = !preceded_by_stata_call(&input[..i]);
            out.push_str("`\"");
            i += 2;
            continue;
        }

        if bytes[i] == b'"' {
            in_plain_quote = true;
            mask_plain_quote = !preceded_by_stata_call(&input[..i]);
            out.push('"');
            i += 1;
            continue;
        }

        let ch = input[i..].chars().next().expect("valid char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn preceded_by_stata_call(prefix: &str) -> bool {
    let trimmed = prefix.trim_end();
    let Some(before_paren) = trimmed.strip_suffix('(') else {
        return false;
    };
    let ident_end = before_paren.trim_end();
    let ident_start = ident_end
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |pos| pos + 1);
    let ident = &ident_end[ident_start..];
    ident.eq_ignore_ascii_case("stata") || ident.eq_ignore_ascii_case("_stata")
}

/// `true` when every `findfile` statement on the line names, by a macro-free literal, a file
/// whose stem is the pinned community ado's own stem (`findfile <stem>.<ext>`) AND whose EXACT
/// file name is staged by the case — never another program's `.ado` / `.mata` / `.mlib`, never
/// an unstaged file, never a directory search outside the adopath.
fn findfile_targets_own_files(code: &str, own: &OwnFiles<'_>) -> bool {
    let mut saw = false;
    for segment in split_outside_quotes(code, ';') {
        let lower = segment.to_ascii_lowercase();
        if !contains_word(&lower, "findfile") {
            continue;
        }
        saw = true;
        let Some(idx) = lower.find("findfile") else {
            return false;
        };
        let rest = segment[idx + "findfile".len()..].trim_start();
        let target = if let Some(body) = rest.strip_prefix('"') {
            body.split('"').next().unwrap_or("")
        } else {
            rest.split(|c: char| c.is_whitespace() || c == ',')
                .next()
                .unwrap_or("")
        };
        if target.is_empty()
            || has_macro(target)
            || target.contains(['/', '\\', '\''])
            || rest.to_ascii_lowercase().contains("path(")
        {
            return false;
        }
        if !file_stem(target).eq_ignore_ascii_case(own.stem)
            || !own.staged_basenames.contains(target)
        {
            return false;
        }
    }
    saw
}

/// Admit only project-local `adopath +` / `adopath ++` statements with a relative directory
/// (optionally rooted at `` `c(pwd)' ``); reject everything else that mentions `adopath`.
fn check_adopath_statements(code: &str, line_no: usize) -> Result<(), DifferentialError> {
    for segment in split_outside_quotes(code, ';') {
        let lower = segment.to_ascii_lowercase();
        if !contains_word(&lower, "adopath") {
            continue;
        }
        if let Err(reason) = parse_project_local_adopath(segment) {
            return Err(DifferentialError::CleanRoomViolation {
                line: line_no,
                reason: format!("forbidden clean-room command `adopath`: {reason}"),
            });
        }
    }
    Ok(())
}

fn parse_project_local_adopath(segment: &str) -> Result<(), String> {
    let mut rest = segment.trim_start();
    loop {
        let lower = rest.to_ascii_lowercase();
        if let Some(after) = strip_prefix_command(&lower) {
            let consumed = lower.len() - after.len();
            rest = rest[consumed..].trim_start();
            continue;
        }
        break;
    }
    let (command, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if !command.eq_ignore_ascii_case("adopath") {
        return Err("only a standalone `adopath +`/`adopath ++` statement is allowed".to_string());
    }
    let args = args.trim();
    let path = if let Some(p) = args.strip_prefix("++") {
        p
    } else if let Some(p) = args.strip_prefix('+') {
        p
    } else {
        return Err(
            "only `adopath +` / `adopath ++` (prepend a project-local directory) is allowed"
                .to_string(),
        );
    };
    let path = path.trim();
    let path = path
        .strip_prefix('"')
        .and_then(|p| p.strip_suffix('"'))
        .unwrap_or(path);
    let relative = path
        .strip_prefix("`c(pwd)'")
        .map_or(path, |p| p.trim_start_matches(['/', '\\']));
    if relative.is_empty() {
        return Err("adopath entry must name a project-local subdirectory".to_string());
    }
    if relative.contains('`') || relative.contains('$') || relative.contains('\'') {
        return Err("adopath entry may not use macros other than a leading `c(pwd)'".to_string());
    }
    if relative.starts_with('/')
        || relative.starts_with('\\')
        || relative.starts_with('~')
        || relative.as_bytes().get(1) == Some(&b':')
    {
        return Err(format!(
            "adopath entry {relative:?} must be a relative project path"
        ));
    }
    if relative
        .trim_end_matches(['/', '\\'])
        .split(['/', '\\'])
        .any(|seg| seg == ".." || seg.is_empty())
    {
        return Err(format!(
            "adopath entry {relative:?} may not traverse outside the project"
        ));
    }
    if relative.contains(char::is_whitespace) {
        return Err(format!("adopath entry {relative:?} must be a single path"));
    }
    let lowered = relative.trim_end_matches('/').to_ascii_lowercase();
    if SYSDIR_CODEWORDS.contains(&lowered.as_str()) {
        return Err(format!("adopath entry {relative:?} is a sysdir codeword"));
    }
    Ok(())
}

fn split_outside_quotes(input: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    for (idx, ch) in input.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == delim && !in_quotes {
            parts.push(&input[start..idx]);
            start = idx + ch.len_utf8();
        }
    }
    parts.push(&input[start..]);
    parts
}

fn check_always_forbidden(lower: &str, line_no: usize) -> Result<(), DifferentialError> {
    check_forbidden_paths_and_viewsource(lower, line_no)?;
    if contains_set_trace(lower) {
        return Err(DifferentialError::CleanRoomViolation {
            line: line_no,
            reason: "forbidden clean-room command `set trace`".to_string(),
        });
    }
    Ok(())
}

/// [`check_always_forbidden`] without the `set trace` check: StataCorp installation-tree /
/// licence paths and `viewsource`.
fn check_forbidden_paths_and_viewsource(
    lower: &str,
    line_no: usize,
) -> Result<(), DifferentialError> {
    if lower.contains("/usr/local/stata")
        || lower.contains("stata.lic")
        || lower.contains("c(sysdir_base)")
        || lower.contains("c(sysdir_stata)")
    {
        return Err(DifferentialError::CleanRoomViolation {
            line: line_no,
            reason: "forbidden Stata installation-tree or license path".to_string(),
        });
    }
    if contains_word(lower, "viewsource") {
        return Err(DifferentialError::CleanRoomViolation {
            line: line_no,
            reason: "forbidden clean-room command `viewsource`".to_string(),
        });
    }
    Ok(())
}

fn extract_logical_code_lines(script: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_block_comment = false;
    let mut buf = String::new();
    let mut start_line = 1usize;
    let mut continuing = false;

    for (idx, raw_line) in script.lines().enumerate() {
        let line_no = idx + 1;
        let (cleaned, line_continues) =
            strip_comments_and_continuation(raw_line, &mut in_block_comment, continuing);

        if buf.is_empty() && !cleaned.trim().is_empty() {
            start_line = line_no;
        }
        if !cleaned.is_empty() {
            if !buf.is_empty() && !buf.ends_with(' ') && !cleaned.starts_with(' ') {
                buf.push(' ');
            }
            buf.push_str(&cleaned);
        }

        if line_continues {
            continuing = true;
            continue;
        }
        continuing = false;

        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            out.push((start_line, trimmed.to_string()));
        }
        buf.clear();
    }

    let trimmed = buf.trim();
    if !trimmed.is_empty() {
        out.push((start_line, trimmed.to_string()));
    }
    out
}

fn strip_comments_and_continuation(
    line: &str,
    in_block_comment: &mut bool,
    is_continuation_tail: bool,
) -> (String, bool) {
    if !*in_block_comment && !is_continuation_tail && line.trim_start().starts_with('*') {
        return (String::new(), false);
    }

    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    let mut in_quotes = false;

    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        if bytes[i] == b'"' {
            in_quotes = !in_quotes;
            out.push('"');
            i += 1;
            continue;
        }

        if !in_quotes {
            if i + 2 < bytes.len()
                && bytes[i] == b'/'
                && bytes[i + 1] == b'/'
                && bytes[i + 2] == b'/'
                && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            {
                return (out.trim_end().to_string(), true);
            }
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                break;
            }
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                *in_block_comment = true;
                i += 2;
                continue;
            }
        }

        let ch = line[i..].chars().next().expect("valid char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }

    (out, false)
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() {
        return false;
    }
    let mut idx = 0usize;
    while idx + w.len() <= h.len() {
        if &h[idx..idx + w.len()] == w {
            let left_ok = idx == 0 || !is_word_byte(h[idx - 1]);
            let right_ok = idx + w.len() == h.len() || !is_word_byte(h[idx + w.len()]);
            if left_ok && right_ok {
                return true;
            }
        }
        idx += 1;
    }
    false
}

fn contains_set_trace(lower: &str) -> bool {
    let tokens: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|tok| !tok.is_empty())
        .collect();
    for pair in tokens.windows(2) {
        if pair[0] == "set" && matches!(pair[1], "tr" | "tra" | "trac" | "trace") {
            return true;
        }
    }
    false
}

fn has_bang_shell_escape(lower_code: &str, policy: ScanPolicy) -> bool {
    for segment in lower_code.split(';') {
        let mut rest = segment.trim_start();
        let mut saw_capture = false;
        loop {
            if rest.starts_with('!') && !rest.starts_with("!=") {
                let after_bang = rest[1..].trim_start();
                let is_captured_windows_start = policy.community()
                    && saw_capture
                    && after_bang.strip_prefix("start").is_some_and(|tail| {
                        tail.is_empty() || tail.starts_with(char::is_whitespace)
                    });
                if is_captured_windows_start {
                    break;
                }
                return true;
            }
            if let Some((prefix, after_prefix)) = split_prefix_command(rest) {
                if matches!(prefix, "cap" | "capt" | "captu" | "captur" | "capture") {
                    saw_capture = true;
                }
                rest = after_prefix.trim_start();
                continue;
            }
            if let Some(after_by) = strip_by_prefix(rest) {
                rest = after_by.trim_start();
                continue;
            }
            break;
        }
    }
    false
}

fn strip_by_prefix(input: &str) -> Option<&str> {
    let first_word = input
        .split(|c: char| c.is_ascii_whitespace() || c == ':')
        .next()?;
    if matches!(first_word, "by" | "bys" | "byso" | "bysor" | "bysort") {
        let colon_idx = input.find(':')?;
        return Some(&input[colon_idx + 1..]);
    }
    None
}

fn strip_prefix_command(input: &str) -> Option<&str> {
    split_prefix_command(input).map(|(_, rest)| rest)
}

fn split_prefix_command(input: &str) -> Option<(&str, &str)> {
    let (first, remainder) = input.split_once(|c: char| c.is_ascii_whitespace() || c == ':')?;
    let is_prefix = matches!(
        first,
        "qui"
            | "quie"
            | "quiet"
            | "quietl"
            | "quietly"
            | "noi"
            | "nois"
            | "noisi"
            | "noisil"
            | "noisily"
            | "cap"
            | "capt"
            | "captu"
            | "captur"
            | "capture"
    );
    if !is_prefix {
        return None;
    }
    Some((first, remainder.trim_start().trim_start_matches(':')))
}

const fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// Plain literal conditions follow Stata's IEEE-754 double truthiness
    /// (black-box verified against Stata 19.5); overflow and every non-literal is dynamic.
    #[test]
    fn condition_literals_use_ieee754_double_truthiness() {
        for text in [
            "0", "-0", "0.0", "+0", "0e5", "1e-400", "-1e-400", "2e-324", "1e-324", "(0)", "((0))",
            "( 0 )", "(1e-400)", "(-0)",
        ] {
            assert_eq!(classify_cond(text), Cond::False, "{text}");
        }
        for text in [
            "1",
            "-2.5",
            ".5",
            "5.",
            "1e-300",
            "2.2250738585072014e-308",
            "1e-310",
            "5e-324",
            "2.5e-324",
            "1.7976931348623157e308",
            "(1)",
            "((1))",
        ] {
            assert_eq!(classify_cond(text), Cond::True, "{text}");
        }
        for text in [
            "1e400", "1.8e308", "(1e400)", "x>0", "(0)+(1)", "(0)+(0)", "`x'", "$x", ".", "",
            "inf", "nan", "0x1", "- 1", "1e", "e5", "(0", "0)",
        ] {
            assert_eq!(classify_cond(text), Cond::Dynamic, "{text}");
        }
    }

    /// `if(`, `while(`, `else if(` and `else{` open blocks like their
    /// spaced forms; `if1` / `if_x` / `elsewhere` are other command names.
    #[test]
    fn block_keywords_are_recognized_without_whitespace() {
        let shape = |text: &str| classify_statement(text, 1, "t").unwrap();
        assert!(matches!(
            shape("if(0) {"),
            Shape::Open {
                kind: OpenKind::If(Cond::False),
                ..
            }
        ));
        assert!(matches!(
            shape("if(1e-400){"),
            Shape::Open {
                kind: OpenKind::If(Cond::False),
                ..
            }
        ));
        assert!(matches!(
            shape("IF(x>0) {"),
            Shape::Open {
                kind: OpenKind::If(Cond::Dynamic),
                ..
            }
        ));
        assert!(matches!(
            shape("while(0) {"),
            Shape::Open {
                kind: OpenKind::Loop,
                ..
            }
        ));
        assert!(matches!(
            shape("else if(0) {"),
            Shape::Open {
                kind: OpenKind::ElseIf(Cond::False),
                ..
            }
        ));
        assert!(matches!(
            shape("else{"),
            Shape::Open {
                kind: OpenKind::Else,
                ..
            }
        ));
        assert!(matches!(shape("if(0) cd sub"), Shape::SingleIf { .. }));
        for other in ["if1 {", "if_x = 1", "elsewhere {", "whilex(0) {"] {
            assert!(
                !matches!(
                    shape(other),
                    Shape::Open {
                        kind: OpenKind::If(_) | OpenKind::Else | OpenKind::ElseIf(_),
                        ..
                    } | Shape::SingleIf { .. }
                        | Shape::SingleElse { .. }
                ),
                "{other}"
            );
        }
    }

    fn host_case(host_path: &std::path::Path) -> DiffCase {
        DiffCase::new("w2_r5_fd_bound", "display 1\n* @OBSERVE\n")
            .with_host_input_file("data.csv", host_path)
    }

    /// a symlinked parent plus `..` LEXICALLY points outside a (fake)
    /// Stata installation while the kernel resolves it INSIDE: the pre-open lexical screen
    /// passes, but the check on the exact opened parent descriptor refuses it before the leaf is
    /// opened (the leaf is mode 000, so opening it would report "unreadable" instead).
    #[test]
    fn opened_parent_descriptor_is_checked_lexically_outside_resolved_inside() {
        let root = tempfile::tempdir().unwrap();
        let t = root.path();
        let install = t.join("fakestata");
        fs::create_dir_all(install.join("sub/deeper")).unwrap();
        fs::write(install.join("stata-se"), b"").unwrap();
        let inside = install.join("sub/data.csv");
        fs::write(&inside, b"a\n1\n").unwrap();
        fs::set_permissions(&inside, fs::Permissions::from_mode(0o000)).unwrap();
        fs::create_dir_all(t.join("outside")).unwrap();
        symlink(install.join("sub/deeper"), t.join("outside/link")).unwrap();
        // A decoy at the lexical target, so the lexical reading is a real, readable file.
        fs::write(t.join("outside/data.csv"), b"decoy\n").unwrap();
        let host_path = t.join("outside/link/../data.csv");

        // Lexically (and by the canonicalized LEXICAL parent) the path is outside the tree.
        assert!(!host_path_in_stata_installation(&host_path).unwrap());
        let case = host_case(&host_path);
        precheck_host_path(&case, "data.csv", &host_path).expect("lexical screen passes");
        // The descriptor-bound check resolves the parent the way the read does: refused.
        for err in [
            read_host_fixture("data.csv", &host_path).unwrap_err(),
            load_case_inputs(&case).unwrap_err(),
            validate_case(&case).unwrap_err(),
        ] {
            let text = err.to_string();
            assert!(
                matches!(err, DifferentialError::CleanRoomViolation { .. }),
                "{text}"
            );
            assert!(
                text.contains("opened parent directory")
                    && text.contains("StataCorp installation")
                    && text.contains("never opened")
                    && !text.contains("unreadable"),
                "{text}"
            );
            assert!(
                text.contains(&install.join("sub").display().to_string()),
                "the refusal names the kernel-resolved parent: {text}"
            );
        }
    }

    /// P0 #6 (vice versa): the path LEXICALLY points into the installation while
    /// the kernel resolves it OUTSIDE. The pre-open lexical screen still refuses it (fail
    /// closed), and the descriptor-bound read alone inspects and reads the kernel-resolved
    /// outside directory (never the lexical one).
    #[test]
    fn opened_parent_descriptor_is_checked_lexically_inside_resolved_outside() {
        let root = tempfile::tempdir().unwrap();
        let t = root.path();
        let install = t.join("fakestata");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("stata.lic"), b"").unwrap();
        fs::write(install.join("data.csv"), b"inside\n").unwrap();
        fs::create_dir_all(t.join("outside/deep")).unwrap();
        fs::write(t.join("outside/data.csv"), b"outside\n").unwrap();
        symlink(t.join("outside/deep"), install.join("link")).unwrap();
        let host_path = install.join("link/../data.csv");

        assert!(host_path_in_stata_installation(&host_path).unwrap());
        let err = validate_case(&host_case(&host_path))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("StataCorp installation") && err.contains("never opened"),
            "{err}"
        );
        assert_eq!(
            read_host_fixture("data.csv", &host_path).unwrap(),
            b"outside\n".to_vec(),
            "the descriptor-bound read binds to the kernel-resolved parent"
        );
        // A marker in the resolved parent's ANCESTOR (not the parent itself) also refuses.
        fs::write(t.join("stata"), b"").unwrap();
        let err = read_host_fixture("data.csv", &host_path)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("opened parent directory") && err.contains("never opened"),
            "{err}"
        );
    }

    /// The leaf is opened from the checked descriptor with `O_NOFOLLOW` and must be a regular
    /// file: a symlinked leaf, a directory and a FIFO are refused.
    #[test]
    fn opened_parent_descriptor_leaf_must_be_a_regular_non_symlink() {
        let root = tempfile::tempdir().unwrap();
        let t = root.path();
        fs::write(t.join("real.csv"), b"a\n").unwrap();
        symlink(t.join("real.csv"), t.join("link.csv")).unwrap();
        fs::create_dir_all(t.join("dir.csv")).unwrap();
        let fifo = std::ffi::CString::new(t.join("fifo.csv").to_str().unwrap()).unwrap();
        // Safety: valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        assert_eq!(read_host_fixture("d", &t.join("real.csv")).unwrap(), b"a\n");
        for name in ["link.csv", "dir.csv", "fifo.csv", "absent.csv"] {
            let err = read_host_fixture("d", &t.join(name))
                .unwrap_err()
                .to_string();
            assert!(err.contains("unreadable"), "{name}: {err}");
        }
    }

    // -----------------------------------------------------------------------------------------
    // Every error of the ancestry / marker checks fails CLOSED.
    // -----------------------------------------------------------------------------------------

    use crate::driver::safe_fs::{AncestorDir, Dir, absent_entry, walk_ancestry};

    fn is_root() -> bool {
        // Safety: geteuid has no preconditions.
        unsafe { libc::geteuid() == 0 }
    }

    /// A refusal of `read_host_fixture` / `precheck_host_path` because the installation check
    /// could not complete (never an "unreadable" leaf, never a pass).
    fn assert_unverifiable(err: &DifferentialError) {
        let text = err.to_string();
        assert!(
            matches!(err, DifferentialError::CleanRoomViolation { .. }),
            "{text}"
        );
        assert!(
            text.contains("could not be verified")
                && text.contains("never opened")
                && text.contains("fail closed")
                && !text.contains("unreadable"),
            "{text}"
        );
    }

    /// Only `ENOENT` / `ENOTDIR` mean "marker absent"; every other lookup errno is an error.
    #[test]
    fn marker_lookup_errors_other_than_absence_fail_closed() {
        for errno in [libc::ENOENT, libc::ENOTDIR] {
            assert!(
                !absent_entry(std::io::Error::from_raw_os_error(errno)).unwrap(),
                "errno {errno} means absent"
            );
        }
        for errno in [
            libc::EACCES,
            libc::EPERM,
            libc::ELOOP,
            libc::EIO,
            libc::ENAMETOOLONG,
            libc::EOVERFLOW,
            libc::ENOMEM,
            libc::EBADF,
        ] {
            let err = absent_entry(std::io::Error::from_raw_os_error(errno))
                .expect_err("a non-absence lookup error must fail closed");
            assert_eq!(err.raw_os_error(), Some(errno));
        }
    }

    /// A marker entry whose lookup fails with `ELOOP` (a self-referential symlink named
    /// `stata-se`) fails closed by path AND through the descriptor, at every entry point.
    #[test]
    fn marker_symlink_loop_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("p");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("data.csv"), b"a\n1\n").unwrap();
        symlink("stata-se", dir.join("stata-se")).unwrap();
        let leaf = dir.join("data.csv");

        let opened = Dir::open_resolving(&dir).unwrap();
        let err = opened.entry_is_regular_file("stata-se").unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::ELOOP), "{err}");
        assert!(
            !opened.entry_is_regular_file("stata.lic").unwrap(),
            "ENOENT is absent"
        );
        assert!(
            MarkerWalkDir(opened.try_clone().unwrap())
                .holds_marker()
                .is_err()
        );
        assert!(
            walk_ancestry(
                MarkerWalkDir(opened.try_clone().unwrap()),
                MAX_ANCESTOR_DEPTH
            )
            .is_err()
        );
        assert!(dir_holds_stata_marker(&dir).is_err());
        assert!(host_path_in_stata_installation(&leaf).is_err());
        let resolved = opened.resolved_path().unwrap();
        assert!(opened_parent_in_stata_installation(&opened, &resolved, "data.csv").is_err());

        let case = host_case(&leaf);
        assert_unverifiable(&precheck_host_path(&case, "data.csv", &leaf).unwrap_err());
        assert_unverifiable(&read_host_fixture("data.csv", &leaf).unwrap_err());
        assert_unverifiable(&load_case_inputs(&case).unwrap_err());
        assert_unverifiable(&validate_case(&case).unwrap_err());

        // Control: without the looping marker the same fixture is admitted and read.
        fs::remove_file(dir.join("stata-se")).unwrap();
        assert!(!host_path_in_stata_installation(&leaf).unwrap());
        assert_eq!(read_host_fixture("data.csv", &leaf).unwrap(), b"a\n1\n");
        validate_case(&case).unwrap();
    }

    /// A marker lookup refused with `EACCES` (the opened parent is readable but not
    /// searchable) fails closed BEFORE the leaf is opened: previously it was treated as "no
    /// marker" and only the later leaf open failed.
    #[test]
    fn marker_permission_denied_fails_closed() {
        if is_root() {
            eprintln!("skipped: EACCES cannot be provoked as root");
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("p");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("data.csv"), b"a\n").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o400)).unwrap();
        let leaf = dir.join("data.csv");
        let opened = Dir::open_resolving(&dir).unwrap();
        let err = opened.entry_is_regular_file("stata").unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EACCES), "{err}");
        assert!(
            MarkerWalkDir(opened.try_clone().unwrap())
                .holds_marker()
                .is_err()
        );
        assert!(dir_holds_stata_marker(&dir).is_err());
        let resolved = opened.resolved_path().unwrap();
        assert!(opened_parent_in_stata_installation(&opened, &resolved, "data.csv").is_err());
        let read = read_host_fixture("data.csv", &leaf);
        let precheck = precheck_host_path(&host_case(&leaf), "data.csv", &leaf);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_unverifiable(&read.unwrap_err());
        assert_unverifiable(&precheck.unwrap_err());
    }

    /// Synthetic ancestry: a failure at ANY step of the walk, or a chain that does not reach
    /// the root within the depth bound, is an error; only a complete walk reports "no marker".
    #[test]
    fn incomplete_ancestry_walk_fails_closed() {
        #[derive(Clone, Copy, PartialEq)]
        enum Step {
            Marker,
            Parent,
            Identity,
        }
        #[derive(Clone, Copy)]
        struct Fake {
            depth: usize,
            root: usize,
            marker_at: Option<usize>,
            fail: Option<(Step, usize)>,
        }
        impl Fake {
            fn fails(&self, step: Step) -> bool {
                self.fail == Some((step, self.depth))
            }
        }
        impl AncestorDir for Fake {
            fn holds_marker(&self) -> std::io::Result<bool> {
                if self.fails(Step::Marker) {
                    return Err(std::io::Error::from_raw_os_error(libc::EACCES));
                }
                Ok(self.marker_at == Some(self.depth))
            }
            fn parent_dir(&self) -> std::io::Result<Self> {
                if self.fails(Step::Parent) {
                    return Err(std::io::Error::from_raw_os_error(libc::EACCES));
                }
                Ok(Self {
                    depth: (self.depth + 1).min(self.root),
                    ..*self
                })
            }
            fn dir_identity(&self) -> std::io::Result<(u64, u64)> {
                if self.fails(Step::Identity) {
                    return Err(std::io::Error::from_raw_os_error(libc::EIO));
                }
                Ok((7, self.depth as u64))
            }
        }
        let fake = |root, marker_at, fail| Fake {
            depth: 0,
            root,
            marker_at,
            fail,
        };
        // Complete walks.
        assert!(!walk_ancestry(fake(5, None, None), 64).unwrap());
        assert!(walk_ancestry(fake(5, Some(3), None), 64).unwrap());
        assert!(
            walk_ancestry(fake(5, Some(5), None), 64).unwrap(),
            "root marker"
        );
        assert!(
            !walk_ancestry(fake(4, None, None), 5).unwrap(),
            "root at the bound"
        );
        // Every failing step fails closed, at the start, in the middle and at the root.
        for step in [Step::Marker, Step::Parent, Step::Identity] {
            for at in [0, 2, 5] {
                assert!(
                    walk_ancestry(fake(5, None, Some((step, at))), 64).is_err(),
                    "a failure at depth {at} must not report `no marker`"
                );
                // A marker ABOVE the failure point is never reached: still an error.
                if at < 4 {
                    assert!(walk_ancestry(fake(5, Some(4), Some((step, at))), 64).is_err());
                }
            }
        }
        // The depth bound is exhausted before the root: an error, never "no marker".
        assert!(walk_ancestry(fake(4, None, None), 4).is_err());
        assert!(walk_ancestry(fake(10_000, None, None), MAX_ANCESTOR_DEPTH).is_err());
    }

    /// Real descriptors: a walk that cannot reach the root (depth bound, or a `..` that cannot
    /// be opened) fails closed, and the leaf is never opened.
    #[test]
    fn real_incomplete_ancestry_walk_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        let deep = root.path().join("a/b");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("data.csv"), b"x\n").unwrap();
        let open = || MarkerWalkDir(Dir::open_resolving(&deep).unwrap());
        assert!(
            walk_ancestry(open(), 1).is_err(),
            "the bound stops short of /"
        );
        assert!(
            !walk_ancestry(open(), MAX_ANCESTOR_DEPTH).unwrap(),
            "complete walk"
        );
        assert!(
            !walk_ancestry(
                MarkerWalkDir(Dir::open_resolving(std::path::Path::new("/")).unwrap()),
                1
            )
            .unwrap(),
            "`/` is its own `..`"
        );
        if is_root() {
            eprintln!("skipped the EACCES `..` case: it cannot be provoked as root");
            return;
        }
        // `a` is searchable but not readable: `a/b` opens, its `..` cannot be opened.
        let a = root.path().join("a");
        fs::set_permissions(&a, fs::Permissions::from_mode(0o311)).unwrap();
        let walk = walk_ancestry(open(), MAX_ANCESTOR_DEPTH);
        let read = read_host_fixture("data.csv", &deep.join("data.csv"));
        fs::set_permissions(&a, fs::Permissions::from_mode(0o755)).unwrap();
        let err = walk.expect_err("an unopenable `..` must fail closed");
        assert_eq!(err.raw_os_error(), Some(libc::EACCES), "{err}");
        assert_unverifiable(&read.unwrap_err());
        // Control: readable again, the same fixture is read.
        assert_eq!(
            read_host_fixture("data.csv", &deep.join("data.csv")).unwrap(),
            b"x\n"
        );
    }

    /// Scan `text` as a catalog-pinned community file whose stem is `stem`.
    fn scan_catalog(text: &str, stem: &str) -> Result<(), DifferentialError> {
        let staged = BTreeSet::new();
        let own = OwnFiles {
            stem,
            staged_basenames: &staged,
        };
        validate_script_with_policy(text, ScanPolicy::CatalogPinnedCommunity, Some(&own))
    }

    /// Scan `text` as a pinned (non-catalog) community `.ado` whose stem is `stem`.
    fn scan_pinned_community(text: &str, stem: &str) -> Result<(), DifferentialError> {
        let staged = BTreeSet::new();
        let own = OwnFiles {
            stem,
            staged_basenames: &staged,
        };
        validate_script_with_policy(text, ScanPolicy::PinnedCommunityAdo, Some(&own))
    }

    /// The catalog allowance constructs: admitted ONLY for a catalog-pinned
    /// file; an unpinned script and a pinned non-catalog community `.ado` still fail closed.
    #[test]
    fn catalog_allowances_are_admitted_only_in_catalog_pinned_files() {
        let cases: [(&str, &str); 6] = [
            (
                "mata mlib create lboottest, dir(\"`c(sysdir_plus)'l\") replace\n",
                "boottest",
            ),
            ("which ftools\n", "ftools"),
            (
                "mata:\nreal scalar f(real scalar x)\n{\n    return(x > 0 &\n        !missing(x))\n}\nend\n",
                "f",
            ),
            (
                "mata:\nvoid g(string scalar cmd)\n{\n    stata(cmd)\n}\nend\n",
                "g",
            ),
            ("*set trace on\ndisplay 1\n", "h"),
            (
                "program define k\n    if c(stata_version) < 15 local m {`x'}\nend\n",
                "k",
            ),
        ];
        for (text, stem) in cases {
            scan_catalog(text, stem)
                .unwrap_or_else(|e| panic!("catalog-pinned file must admit {text:?}: {e}"));
        }
        // Every catalog-only construct (all but the brace one, which is a parser fix that only
        // changes how a same-line `{...}` is read) fails closed outside the catalog policy.
        for (text, stem) in &cases[..5] {
            assert!(
                validate_do_script(text).is_err(),
                "an unpinned script must reject {text:?}"
            );
            assert!(
                scan_pinned_community(text, stem).is_err(),
                "a pinned non-catalog community .ado must reject {text:?}"
            );
        }
    }

    /// Hard blocks stay enforced inside a catalog-pinned file:
    /// StataCorp paths, `viewsource`, `which` of another command, every other `c(sysdir_*)`
    /// query, `sysdir` mutation, `c(adopath)`, live `set trace`, shell escapes, licences.
    #[test]
    fn catalog_pinned_files_keep_every_hard_block() {
        for text in [
            "viewsource regress.ado\n",
            "which regress\n",
            "display c(sysdir_base)\n",
            "display \"`c(sysdir_stata)'\"\n",
            "local d \"`c(sysdir_site)'\"\n",
            "local d \"`c(sysdir_personal)'\"\n",
            "local d \"`c(sysdir_plus)'`c(sysdir_base)'\"\n",
            "sysdir set PLUS \"/tmp/x\"\n",
            "display c(adopath)\n",
            "set trace on\n",
            "shell ls\n",
            "! ls\n",
            "winexec notepad\n",
            "adopath ++ \"/usr/local/stata19/ado/base\"\n",
            "use \"/usr/local/stata19/auto.dta\"\n",
            "type \"stata.lic\"\n",
        ] {
            assert!(
                scan_catalog(text, "ftools").is_err(),
                "a catalog-pinned file must still reject {text:?}"
            );
            assert!(
                validate_do_script(text).is_err(),
                "an unpinned script must reject {text:?}"
            );
        }
        // `which <own stem>` is admitted only for the file's own stem.
        scan_catalog("which ftools\n", "ftools").expect("own stem");
        assert!(scan_catalog("which ftools\n", "boottest").is_err());
        assert!(scan_catalog("which ftools regress\n", "ftools").is_err());
        // A leading `!` is Mata negation only inside a `mata` ... `end` block.
        assert!(scan_catalog("mata:\nx = 1\nend\n!ls\n", "f").is_err());
    }

    /// The catalog policy keys on the digest of the EXACT bytes: a pin alone (synthetic bytes, a
    /// 1-byte-tampered copy re-pinned to its own digest) never grants it, and a copy that no
    /// longer matches its pin fails closed outright.
    #[test]
    fn catalog_policy_requires_exact_catalog_member_bytes() {
        let original = b"*! v1\nprogram define mypkg\n    local d \"`c(sysdir_plus)'\"\nend\n";
        let pinned = sha256_hex(original);
        assert!(!is_catalog_pinned_digest(&pinned));
        let case = DiffCase::workflow("aie110_catalog_pin", "* @OBSERVE scalar x\nscalar x = 1\n")
            .with_input_file("pkg/mypkg.ado", original.to_vec())
            .with_pinned_community_ado("pkg/mypkg.ado", pinned.clone(), "synthetic");
        assert!(
            validate_fixture_bytes(&case, "pkg/mypkg.ado", original).is_err(),
            "a non-catalog pin must not admit c(sysdir_plus)"
        );
        let mut tampered = original.to_vec();
        tampered[4] = b'2';
        assert!(
            validate_fixture_bytes(&case, "pkg/mypkg.ado", &tampered).is_err(),
            "a copy that no longer matches its pin must fail closed"
        );
        // Every catalog digest is a 64-hex pure-source `.ado` / `.mata` member digest, and a
        // digest one nibble away from one is not admitted.
        let some = catalog_pinned_digests()
            .iter()
            .next()
            .expect("the built-in catalog pins community members")
            .clone();
        assert!(is_catalog_pinned_digest(&some));
        assert!(is_catalog_pinned_digest(&some.to_ascii_uppercase()));
        let flipped = if some.starts_with('0') { "1" } else { "0" };
        let near = format!("{flipped}{}", &some[1..]);
        assert!(!is_catalog_pinned_digest(&near));
    }
}
