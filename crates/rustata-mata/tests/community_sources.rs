//! Parser smoke test over the Mata bodies of the eleven community econometrics packages.
//!
//! The package sources are third-party code that is never committed: the test reads them from
//! the census directory (`RUSTATA_CENSUS_SOURCES`, or `~/.cache/rustata-census-sources`) and
//! skips with a note when the directory is absent. When present, every `mata:` / `mata` block and every `mata <stmt>`
//! one-liner of every `.ado` and `.mata` file must parse.
//!
//! Extraction mimics what Stata does before Mata sees the text: `local` definitions found in
//! the package are expanded (`` `name' ``; an unknown run-time macro becomes the `m__`
//! placeholder name, or nothing when it is glued to the token before it as a suffix;
//! `` `=exp' `` becomes `1` and `` `:fn' `` becomes `x`), Stata `///` continuations join
//! one-liners, and a block runs to its `end` line.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rustata_mata::parser::parse_program;

/// The eleven census packages (directory names under the census root).
const PACKAGES: [&str; 11] = [
    "pkg_EventStudyInteract",
    "pkg_boottest_Roodman",
    "pkg_csdid_drdid",
    "pkg_did_imputation",
    "pkg_ftools_Correia",
    "pkg_ivcrc_Torgovitsky",
    "pkg_moremata_Jann",
    "pkg_rdperm_CanayKamat",
    "pkg_regsensitivity_Masten",
    "pkg_sdid_Clarke",
    "pkg_sreg_TabordMeehan",
];

/// What an unknown (run-time) macro expands to.
const PLACEHOLDER: &str = "m__";

fn census_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("RUSTATA_CENSUS_SOURCES") {
        candidates.push(PathBuf::from(dir));
    }
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(Path::new(&home).join(".cache/rustata-census-sources"));
    }
    candidates.into_iter().find(|dir| dir.is_dir())
}

fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            source_files(&path, out);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("ado" | "mata")
        ) {
            out.push(path);
        }
    }
}

/// `local name text` / `loc name text` definitions (not `local name = exp`).
fn collect_locals(text: &str, locals: &mut BTreeMap<String, String>) {
    for line in text.lines() {
        let t = line.trim_start();
        let rest = t
            .strip_prefix("local ")
            .or_else(|| t.strip_prefix("loc "))
            .or_else(|| t.strip_prefix("local\t"))
            .or_else(|| t.strip_prefix("loc\t"));
        let Some(rest) = rest else { continue };
        let rest = rest.trim_start();
        let name_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if name_len == 0 {
            continue;
        }
        let (name, value) = rest.split_at(name_len);
        let value = value.trim();
        if value.starts_with('=') || value.starts_with(':') || value.starts_with('+') {
            continue;
        }
        let value = value.split(" //").next().unwrap_or("").trim();
        // Stata strips one level of enclosing (compound) double quotes.
        let value = value
            .strip_prefix("`\"")
            .and_then(|v| v.strip_suffix("\"'"))
            .or_else(|| value.strip_prefix('"').and_then(|v| v.strip_suffix('"')))
            .unwrap_or(value);
        locals
            .entry(name.to_string())
            .or_insert_with(|| value.to_string());
    }
}

/// Expand Stata local macros: `` `name' `` (nested references expand inside out), with
/// compound quotes `` `"..."' `` kept. Undefined macros expand to [`PLACEHOLDER`].
fn expand_macros(text: &str, locals: &BTreeMap<String, String>, loose: bool) -> String {
    let mut s = expand_once(text, locals, loose);
    // Macro values may hold references of their own.
    for _ in 0..4 {
        let next = expand_once(&s, locals, loose);
        if next == s {
            break;
        }
        s = next;
    }
    s
}

fn expand_once(text: &str, locals: &BTreeMap<String, String>, loose: bool) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' && b.get(i + 1) != Some(&b'"') {
            // The matching `'`, counting nested references and compound quotes.
            let mut depth = 1usize;
            let mut j = i + 1;
            while j < b.len() {
                match b[j] {
                    b'`' => {
                        depth += 1;
                        if b.get(j + 1) == Some(&b'"') {
                            j += 1;
                        }
                    }
                    b'"' if b.get(j + 1) == Some(&b'\'') => {
                        depth -= 1;
                        j += 1;
                    }
                    b'\'' => depth -= 1,
                    b'\n' => break,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            if depth == 0 && j < b.len() && b[j] == b'\'' {
                let inner = expand_once(&text[i + 1..j], locals, loose);
                if inner.starts_with('=') {
                    out.push('1');
                } else if inner.starts_with(':') {
                    out.push('x');
                } else if let Some(value) = locals.get(inner.trim()) {
                    out.push_str(value);
                } else {
                    // Run-time macros (program arguments, tempnames) become the placeholder, except
                    // one glued to the token before it (`0`fuller'`), which is a suffix.
                    let glued = out
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                    // Loosely, also one after a name and blanks (`sig `opts'`), which holds
                    // optional trailing syntax.
                    let trailing = loose
                        && out.ends_with([' ', '\t'])
                        && out
                            .trim_end()
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                    if !glued && !trailing {
                        out.push_str(PLACEHOLDER);
                    }
                }
                i = j + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().expect("char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// A Stata line opening a Mata block (`mata`, `mata:`, possibly prefixed and commented).
fn opens_block(line: &str) -> bool {
    let t = strip_prefixes(line.trim());
    let t = t.split("//").next().unwrap_or("").trim();
    t == "mata"
        || t.strip_prefix("mata")
            .is_some_and(|rest| rest.trim() == ":")
}

fn strip_prefixes(mut t: &str) -> &str {
    loop {
        let before = t;
        for prefix in [
            "capture ", "cap ", "capt ", "quietly ", "qui ", "quiet ", "noisily ", "noi ",
        ] {
            if let Some(rest) = t.strip_prefix(prefix) {
                t = rest.trim_start();
            }
        }
        if t == before {
            return t;
        }
    }
}

/// A Mata one-liner (`mata: stmt` or `mata stmt`): its statement text.
fn one_liner(line: &str) -> Option<&str> {
    let t = strip_prefixes(line.trim());
    let rest = t.strip_prefix("mata")?;
    if let Some(stmt) = rest.trim_start().strip_prefix(':') {
        let stmt = stmt.trim();
        return (!stmt.is_empty() && !stmt.starts_with("//")).then_some(stmt);
    }
    if rest.starts_with([' ', '\t']) {
        let stmt = rest.trim();
        return (!stmt.is_empty() && !stmt.starts_with("//")).then_some(stmt);
    }
    None
}

/// Every Mata chunk of one Stata source file: `(first line, source)`.
fn mata_chunks(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut chunks = Vec::new();
    let mut i = 0;
    let mut in_comment = false;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        // Stata-level block comments outside Mata.
        if in_comment {
            if trimmed.contains("*/") {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if trimmed.starts_with("/*") && !trimmed.contains("*/") {
            in_comment = true;
            i += 1;
            continue;
        }
        if trimmed.starts_with('*') || trimmed.starts_with("//") {
            i += 1;
            continue;
        }
        if opens_block(line) {
            let first = i + 1;
            let mut body = String::new();
            i += 1;
            while i < lines.len() {
                let t = lines[i].trim();
                let word = t.split("//").next().unwrap_or("").trim();
                if word == "end" {
                    break;
                }
                body.push_str(lines[i]);
                body.push('\n');
                i += 1;
            }
            chunks.push((first + 1, body));
            i += 1;
            continue;
        }
        if let Some(stmt) = one_liner(line) {
            let first = i + 1;
            let mut stmt = stmt.to_string();
            // Stata `///` continuation.
            while let Some(pos) = stmt.find("///") {
                stmt.truncate(pos);
                i += 1;
                match lines.get(i) {
                    Some(next) => stmt.push_str(next.trim()),
                    None => break,
                }
            }
            chunks.push((first, stmt));
        }
        i += 1;
    }
    chunks
}

#[test]
fn every_census_package_mata_body_parses() {
    let Some(root) = census_root() else {
        eprintln!("skipping: census sources not found (set RUSTATA_CENSUS_SOURCES)");
        return;
    };
    let mut failures = Vec::new();
    let mut summary = Vec::new();
    let mut total_chunks = 0usize;
    for package in PACKAGES {
        let dir = root.join(package);
        assert!(
            dir.is_dir(),
            "census package {package} missing under {root:?}"
        );
        let mut files = Vec::new();
        source_files(&dir, &mut files);
        let texts: Vec<(PathBuf, String)> = files
            .into_iter()
            .map(|path| {
                let bytes = std::fs::read(&path).expect("read census source");
                (path, String::from_utf8_lossy(&bytes).into_owned())
            })
            .collect();
        // Only `.mata` include files define load-time locals (type aliases, argument lists);
        // `.ado` locals are run-time program state.
        let mut locals = BTreeMap::new();
        for (path, text) in &texts {
            if path.extension().and_then(|e| e.to_str()) == Some("mata") {
                collect_locals(text, &mut locals);
            }
        }
        let (mut chunks, mut lines, mut failed, mut concatenated) = (0usize, 0, 0, 0);
        for (path, text) in &texts {
            for (line, chunk) in mata_chunks(text) {
                let src = expand_macros(&chunk, &locals, false);
                chunks += 1;
                lines += src.lines().count();
                let Err(err) = parse_program(&src) else {
                    continue;
                };
                // A run-time macro holding optional trailing syntax (`sig `opts'`) reads
                // correctly only when it expands to nothing.
                if parse_program(expand_macros(&chunk, &locals, true)).is_ok() {
                    concatenated += 1;
                    continue;
                }
                {
                    failed += 1;
                    let rel = path.strip_prefix(&root).unwrap_or(path);
                    let offending = src
                        .lines()
                        .nth(err.line().saturating_sub(1) as usize)
                        .unwrap_or("")
                        .trim()
                        .chars()
                        .take(120)
                        .collect::<String>();
                    failures.push(format!(
                        "{}:{} (+{}): {err}\n    | {offending}",
                        rel.display(),
                        line,
                        err.line()
                    ));
                }
            }
        }
        total_chunks += chunks;
        summary.push(format!(
            "{package}: {chunks} chunks ({concatenated} with empty run-time macros), \
             {lines} lines, {failed} failed"
        ));
    }
    eprintln!("{}", summary.join("\n"));
    // `did_imputation` has no Mata of its own (it reaches Mata through reghdfe/ftools).
    assert!(total_chunks > 400, "only {total_chunks} Mata chunks found");
    assert!(
        failures.is_empty(),
        "{} Mata chunks failed to parse:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
