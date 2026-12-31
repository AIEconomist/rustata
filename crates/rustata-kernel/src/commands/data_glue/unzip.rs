//! `unzipfile`: write the files of a zip archive into the working directory.

use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use zip::unstable::read::ZipIterable;
use zip::{CompressionMethod, ZipArchive};

use crate::commands::{parse_options, split_options, split_quoted_tokens, unquote_stata_string};
use crate::session::{CancelToken, PathAccess, SessionError, StataScalar, StataSession};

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
        let unreadable = |err| error(603, format!("{}: {err}", path.display()));
        if session.memory_fs().is_some() {
            let bytes = session.fs_read_bytes(&path).map_err(unreadable)?;
            extract(session, &name, Cursor::new(bytes), replace, &mut counts)
        } else {
            let zip = session.open_read_confined(&path);
            let zip = zip.map_err(|err| error(603, format!("{}: {err}", path.display())))?;
            let zip = BufReader::new(zip.file);
            extract(session, &name, zip, replace, &mut counts)
        }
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
fn open_checked<R: Read + Seek>(mut zip: R, max_bytes: u64) -> Result<ZipArchive<R>, String> {
    let unreadable = |err: zip::result::ZipError| err.to_string();
    // `ZipArchive` keeps the last of several files with one name.
    let listed = ZipIterable::try_new(&mut zip, zip::read::Config::default())
        .map_err(unreadable)?
        .len();
    let mut archive = ZipArchive::new(zip).map_err(unreadable)?;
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

/// A file of an archive while it is unpacked. Its errors are [`SessionError`]s: a cancelled command, a
/// damaged archive, or more than `bytes_left`.
struct Unpacked<'a, R, F> {
    file: R,
    bytes_left: u64,
    cancel: &'a CancelToken,
    refuse: F,
}

impl<R: Read, F: Fn(String) -> SessionError> Read for Unpacked<'_, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let refuse = |why| io::Error::other((self.refuse)(why));
        self.cancel.check().map_err(io::Error::other)?;
        let n = (self.file.read(buf)).map_err(|err| refuse(err.to_string()))?;
        let left = self.bytes_left.checked_sub(n as u64);
        self.bytes_left = left.ok_or_else(|| refuse(TOO_LARGE.to_string()))?;
        Ok(n)
    }
}

fn extract(
    session: &mut StataSession,
    zip_name: &str,
    mut zip: impl Read + Seek,
    replace: bool,
    counts: &mut Counts,
) -> Result<(), SessionError> {
    let refuse = |why: String| error(603, format!("{zip_name} cannot be unzipped: {why}"));
    let size = zip
        .seek(SeekFrom::End(0))
        .map_err(|err| refuse(err.to_string()))?;
    let max_bytes = ALWAYS_ALLOWED_BYTES.max(size.saturating_mul(MAX_RATIO));
    let mut archive = open_checked(zip, max_bytes).map_err(refuse)?;
    // A link in the folder may lead out of the workspace, which must show before the first write.
    for name in archive.file_names() {
        let name = name.map_err(|err| refuse(err.to_string()))?;
        session.authorize_path(&session.resolve_os_path(&*name), PathAccess::Write)?;
    }
    // The sizes in the archive may be wrong, so what comes out is counted too.
    let mut bytes_left = max_bytes;
    let cancel = session.cancel_token().clone();
    for i in 0..archive.len() {
        cancel.check()?;
        let file = archive.by_index(i).map_err(|err| refuse(err.to_string()))?;
        let name = file.name().map_err(|err| refuse(err.to_string()))?;
        let name = name.into_owned();
        // Not `resolve_write_path`, which gives `~` in a name a meaning.
        let target = session.resolve_os_path(&name);
        let failed = |err: io::Error| {
            err.downcast::<SessionError>()
                .unwrap_or_else(|err| error(601, format!("{name} cannot be written: {err}")))
        };
        let create_folder = |folder: &Path| {
            let folder = session.authorize_path(folder, PathAccess::Write)?;
            session.fs_create_dir_all(&folder).map_err(failed)
        };
        if file.is_dir() {
            create_folder(&target)?;
            continue;
        }
        counts.total += 1;
        if session.fs_is_dir(&target) {
            return Err(error(601, format!("{name} is a folder")));
        }
        let is_new = !session.fs_exists(&target);
        if !replace && !is_new {
            counts.skipped += 1;
            session.write_output_line(&format!("    can't overwrite \"{name}\"; skipping"));
            continue;
        }
        let refuse_file = |why| refuse(format!("{name}: {why}"));
        if is_new {
            drop(file);
            if let Some(folder) = target.parent() {
                create_folder(folder)?;
            }
        } else {
            // An old file is only touched when the new one is known to be complete.
            let mut file = Unpacked {
                file,
                bytes_left,
                cancel: &cancel,
                refuse: refuse_file,
            };
            io::copy(&mut file, &mut io::sink()).map_err(failed)?;
        }
        let mut file = Unpacked {
            file: (archive.by_index(i)).map_err(|err| refuse(err.to_string()))?,
            bytes_left,
            cancel: &cancel,
            refuse: refuse_file,
        };
        (session.fs_write_from(&target, replace, true, &mut file)).map_err(failed)?;
        bytes_left = file.bytes_left;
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
    fn a_large_file_can_be_cancelled() {
        let cancel = CancelToken::new();
        let mut file = Unpacked {
            file: io::repeat(0),
            bytes_left: 10,
            cancel: &cancel,
            refuse: |why| error(603, why),
        };
        let mut read = |n: usize| {
            let read = file.read(&mut vec![0; n]);
            read.map_err(|err| err.downcast::<SessionError>().unwrap().rc())
        };
        assert_eq!((read(4), read(6), read(1)), (Ok(4), Ok(6), Err(603)));
        cancel.cancel();
        assert_eq!(read(1), Err(1));
    }

    /// Neither a damaged file nor a link out of the workspace costs an old file.
    #[cfg(unix)]
    #[test]
    fn old_files_stay_when_an_archive_is_refused() {
        let mut damaged = archive(&[("old.txt", b"new")]);
        let listed = damaged.windows(4).position(|w| w == b"PK\x01\x02");
        damaged[listed.unwrap() + 16] ^= 1;
        let outward = archive(&[("old.txt", b"new"), ("out/evil.txt", b"new")]);
        let no_file_name = archive(&[("old.txt/.", b"new")]);
        for (bytes, rc) in [(damaged, 603), (outward, 603), (no_file_name, 601)] {
            let tmp = tempfile::tempdir().unwrap();
            let base = fs::canonicalize(tmp.path()).unwrap();
            let work = base.join("work");
            fs::create_dir(&work).unwrap();
            std::os::unix::fs::symlink("..", work.join("out")).unwrap();
            fs::write(work.join("t.zip"), bytes).unwrap();
            fs::write(work.join("old.txt"), "old").unwrap();
            let mut session = StataSession::new(&work);
            session.set_workspace_policy(WorkspaceRootPolicy::confined(&work).unwrap());
            let stopped = session.eval("unzipfile t.zip, replace").unwrap_err();
            assert_eq!(stopped.rc(), rc);
            assert_eq!(fs::read(work.join("old.txt")).unwrap(), b"old");
            assert!(!base.join("evil.txt").exists());
        }
    }

    /// A folder that becomes a link after it was checked does not lead out of the workspace.
    #[cfg(unix)]
    #[test]
    fn folders_are_not_made_through_a_swapped_link() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let work = base.join("work");
        fs::create_dir_all(work.join("sub")).unwrap();
        let mut session = StataSession::new(&work);
        session.set_workspace_policy(WorkspaceRootPolicy::confined(&work).unwrap());
        let checked = |name: &str| session.authorize_path(&work.join(name), PathAccess::Write);
        let (new, below_file) = (checked("sub/a/b").unwrap(), checked("file/a").unwrap());
        session.fs_create_dir_all(&new).unwrap();
        session.fs_create_dir_all(&new).unwrap();
        assert!(new.is_dir());
        fs::write(work.join("file"), "").unwrap();
        let in_the_way = session.fs_create_dir_all(&below_file).unwrap_err();
        assert_eq!(in_the_way.kind(), io::ErrorKind::NotADirectory);
        fs::remove_dir_all(work.join("sub")).unwrap();
        std::os::unix::fs::symlink("..", work.join("sub")).unwrap();
        assert!(session.fs_create_dir_all(&new).is_err());
        assert!(!base.join("a").exists());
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
        assert!(open_checked(Cursor::new(&good), 9).is_ok());
        assert!(open_checked(Cursor::new(&good), 8).is_err());
        // Two files with one name.
        let mut twice = archive(&[("a.txt", b"1"), ("b.txt", b"2")]);
        while let Some(i) = at(&twice, b"b.txt") {
            twice[i] = b'a';
        }
        assert_eq!(unpack(&twice, false), (603, vec![]));
    }
}
