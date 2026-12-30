//! `unzipfile`: write the files of a zip archive into the working directory.

use std::io::{Cursor, Read as _};
use std::path::Path;

use zip::unstable::read::ZipIterable;
use zip::{CompressionMethod, ZipArchive};

use crate::commands::{parse_options, split_options, split_quoted_tokens, unquote_stata_string};
use crate::session::{PathAccess, SessionError, StataScalar, StataSession};

/// The files of an archive may always have this many bytes together.
const ALWAYS_ALLOWED_BYTES: u64 = 1 << 30;
/// Larger ones may have this many bytes for each byte of the archive. Deflate reaches 1,032 on
/// nothing but zeros; data and text stay far below 200.
const MAX_RATIO: u64 = 200;

fn error(rc: i32, message: impl Into<String>) -> SessionError {
    SessionError::IoError {
        message: message.into(),
        rc,
    }
}

/// What became of the files so far; folders do not count.
#[derive(Default)]
struct Counts {
    total: u32,
    skipped: u32,
    extracted: u32,
}

/// `unzipfile zipfile [, replace]`.
///
/// Black-box Stata 19.5: `.zip` is added to a name without extension. Without `replace`, files that
/// exist are skipped and the return code stays 0. `r()` has `total`, `skipped` and `extracted`, also
/// when an archive cannot be read or a file cannot be written, which ends the command.
///
/// Deliberately stricter, with r(603): Stata follows `..` out of the working directory, writes
/// files whose checksum is wrong, and unpacks both of two files with one name.
pub(super) fn exec_unzipfile(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let mut replace = false;
    for opt in parse_options(opts_raw)? {
        match (opt.raw_name.as_str(), &opt.arg) {
            ("replace", None) if !replace => replace = true,
            (name @ ("ifilter" | "efilter"), Some(_)) => {
                return Err(SessionError::not_implemented(format!(
                    "unzipfile, {name}()"
                )));
            }
            (other, _) => return Err(SessionError::option_not_allowed(other)),
        }
    }
    let tokens = split_quoted_tokens(main)?;
    let name = match tokens.as_slice() {
        [] => return Err(SessionError::runtime(100, "zip file name required")),
        [name] => unquote_stata_string(name)?,
        _ => return Err(SessionError::syntax("only one zip file is allowed")),
    };
    let name = if Path::new(&name).extension().is_none() {
        format!("{name}.zip")
    } else {
        name
    };
    let path = session.resolve_read_path(&name)?;
    session.r_returns_mut().clear();
    let mut counts = Counts::default();
    let result = if session.fs_is_file(&path) {
        session
            .fs_read_bytes(&path)
            .map_err(|err| error(603, format!("{}: {err}", path.display())))
            .and_then(|bytes| extract(session, &name, &bytes, replace, &mut counts))
    } else if session.fs_is_dir(&path) {
        Err(error(601, format!("{} is a folder", path.display())))
    } else {
        return Err(error(601, format!("file {} not found", path.display())));
    };
    let r = session.r_returns_mut();
    for (name, n) in [
        ("extracted", counts.extracted),
        ("skipped", counts.skipped),
        ("total", counts.total),
    ] {
        r.set_scalar(name, StataScalar::from_f64(f64::from(n)));
    }
    result?;
    for line in [
        String::new(),
        format!("successfully unzipped {name} to current directory"),
        format!("total processed:  {}", counts.total),
        format!("        skipped:  {}", counts.skipped),
        format!("      extracted:  {}", counts.extracted),
    ] {
        session.write_output_line(&line);
    }
    Ok(())
}

/// Whether a name in an archive could lead out of the folder it is unpacked in. Both kinds of
/// slash count on every system.
fn leads_outside(name: &str) -> bool {
    name.starts_with(['/', '\\'])
        || name.contains('\0')
        || name.split(['/', '\\']).any(|part| part == "..")
        // A drive, or a stream of a file.
        || (cfg!(windows) && name.contains(':'))
}

/// Looks at all files before the first one is written: their names, how they are packed and how
/// large they claim to be.
fn open_checked(bytes: &[u8], max_bytes: u64) -> Result<ZipArchive<Cursor<&[u8]>>, String> {
    let unreadable = |err: zip::result::ZipError| err.to_string();
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(unreadable)?;
    // `ZipArchive` keeps the last of several files with one name.
    let listed = ZipIterable::try_new(Cursor::new(bytes), zip::read::Config::default())
        .map_err(unreadable)?
        .len();
    if listed != archive.len() {
        return Err("two of its files have the same name".to_string());
    }
    let mut unpacked = 0u64;
    for i in 0..archive.len() {
        let file = archive.by_index_raw(i).map_err(unreadable)?;
        let name = file.name().map_err(unreadable)?;
        if leads_outside(&name) {
            return Err(format!("{name} would be written outside the folder"));
        }
        if file.encrypted() {
            return Err(format!("{name} is encrypted"));
        }
        if !matches!(
            file.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(format!("{name} is packed with an unsupported method"));
        }
        unpacked = unpacked.saturating_add(file.size());
    }
    // Files that share their bytes are the way to more than `MAX_RATIO` in a small archive.
    if unpacked > max_bytes || archive.has_overlapping_files().map_err(unreadable)? {
        return Err(TOO_LARGE.to_string());
    }
    Ok(archive)
}

const TOO_LARGE: &str = "its files are much larger than the archive";

fn extract(
    session: &mut StataSession,
    zip_name: &str,
    bytes: &[u8],
    replace: bool,
    counts: &mut Counts,
) -> Result<(), SessionError> {
    let refuse = |why: String| error(603, format!("{zip_name} cannot be unzipped: {why}"));
    let max_bytes = ALWAYS_ALLOWED_BYTES.max((bytes.len() as u64).saturating_mul(MAX_RATIO));
    let mut archive = open_checked(bytes, max_bytes).map_err(refuse)?;
    // The sizes in the archive may be wrong, so what comes out is counted too.
    let mut bytes_left = max_bytes;
    let cancel = session.cancel_token().clone();
    for i in 0..archive.len() {
        cancel.check()?;
        let mut file = archive.by_index(i).map_err(|err| refuse(err.to_string()))?;
        let name = file.name().map_err(|err| refuse(err.to_string()))?;
        let name = name.into_owned();
        // Not `resolve_write_path`, which gives `~` in a name a meaning.
        let target = session.resolve_os_path(&name);
        let target = session.authorize_path(&target, PathAccess::Write)?;
        if file.is_dir() {
            session
                .fs_create_dir_all(&target)
                .map_err(|err| error(601, format!("folder {name} cannot be created: {err}")))?;
            continue;
        }
        counts.total += 1;
        if session.fs_is_dir(&target) {
            return Err(error(601, format!("{name} is a folder")));
        }
        if !replace && session.fs_exists(&target) {
            counts.skipped += 1;
            session.write_output_line(&format!("    can't overwrite \"{name}\"; skipping"));
            continue;
        }
        let mut content = Vec::new();
        (&mut file)
            .take(bytes_left.saturating_add(1))
            .read_to_end(&mut content)
            .map_err(|err| refuse(format!("{name}: {err}")))?;
        bytes_left = bytes_left
            .checked_sub(content.len() as u64)
            .ok_or_else(|| refuse(TOO_LARGE.to_string()))?;
        session
            .fs_write_bytes(&target, &content, replace, true)
            .map_err(|err| error(601, format!("file {name} cannot be written: {err}")))?;
        counts.extracted += 1;
        session.write_output_line(&format!("    inflating: {name}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write as _;

    use super::*;
    use crate::session::WorkspaceRootPolicy;

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// Unpacks an archive in a new folder: the return code, and the files next to the archive and
    /// above it.
    fn unpack(bytes: &[u8], confined: bool) -> (i32, Vec<String>) {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("t.zip"), bytes).unwrap();
        let mut session = StataSession::new(&work);
        if confined {
            session.set_workspace_policy(WorkspaceRootPolicy::confined(&work).unwrap());
        }
        let rc = (session.eval("unzipfile t.zip, replace")).map_or_else(|err| err.rc(), |_| 0);
        let names = |dir: &Path| -> Vec<String> {
            let files = fs::read_dir(dir).unwrap();
            files
                .map(|file| file.unwrap().file_name().into_string().unwrap())
                .filter(|name| name != "work" && name != "t.zip")
                .collect()
        };
        let mut files = [names(&work), names(&base)].concat();
        files.sort();
        (rc, files)
    }

    #[test]
    fn nothing_is_written_from_an_unsafe_archive() {
        for confined in [false, true] {
            for name in [
                "../out.txt",
                "a/../../out.txt",
                "/out.txt",
                "..\\out.txt",
                "\\out.txt",
            ] {
                let bytes = archive(&[("first.txt", b"1"), (name, b"2")]);
                assert_eq!(unpack(&bytes, confined), (603, vec![]), "{name}");
            }
            let bytes = archive(&[("~", b"1"), ("a..b", b"2")]);
            let files = ["a..b", "~"].map(String::from).to_vec();
            assert_eq!(unpack(&bytes, confined), (0, files));
        }
    }

    /// The target of a link in an archive becomes the text of a plain file, as in Stata.
    #[test]
    fn links_are_not_followed() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.add_symlink("link", "..", options).unwrap();
        zip.start_file("link/out.txt", options).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        assert_eq!(unpack(&bytes, false), (601, vec!["link".to_string()]));
    }

    #[test]
    fn damaged_and_oversized_archives_are_refused() {
        let at = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).position(|w| w == what);
        let good = archive(&[("a.txt", b"some text")]);
        let listed = at(&good, b"PK\x01\x02").unwrap();
        let mut wrong_checksum = good.clone();
        wrong_checksum[listed + 16] ^= 1;
        assert_eq!(unpack(&wrong_checksum, false), (603, vec![]));
        let mut huge = good.clone();
        huge[listed + 24..listed + 28].copy_from_slice(&0x7fff_ffff_u32.to_le_bytes());
        assert_eq!(unpack(&huge, false), (603, vec![]));
        assert!(open_checked(&good, 9).is_ok());
        assert!(open_checked(&good, 8).is_err());
        // Two files with one name.
        let mut twice = archive(&[("a.txt", b"1"), ("b.txt", b"2")]);
        while let Some(i) = at(&twice, b"b.txt") {
            twice[i] = b'a';
        }
        assert_eq!(unpack(&twice, false), (603, vec![]));
    }
}
