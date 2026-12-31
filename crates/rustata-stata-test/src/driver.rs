use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tempfile::TempDir;

use crate::dta_snapshot::read_dta_snapshot;
use crate::golden::ExecutionMode;
use crate::schema::{
    CapturedObservation, CapturedRun, CheckpointPlan, ConfinementEvidence, DatasetSnapshot,
    DiffCase, ScalarValue, StripedMatrix, validate_capture_output_path,
    validate_relative_fixture_path,
};
use crate::{DifferentialEngine, DifferentialError};

/// Override for the bubblewrap binary used to confine both engines.
pub const ENV_BWRAP_BIN: &str = "RUSTATA_BWRAP_BIN";
/// Stage subdirectory used as Stata's `STATATMP` / `TMPDIR`.
pub const STAGE_STATATMP_DIR: &str = ".statatmp";
/// Stage subdirectory used as the Rustata CLI's `RUSTATA_STATE_ROOT`.
pub const STAGE_STATE_DIR: &str = ".rustata-state";
/// Stage subdirectory used as the private per-run `HOME` of both engines.
pub const STAGE_HOME_DIR: &str = ".home";
/// Placeholder replacing the absolute stage path in captured stdout (goldens stay host-free).
pub const STAGE_PATH_PLACEHOLDER: &str = "<STAGE>";
/// Environment tag carried by every confined process (used to prove nothing outlives a run).
pub const ENV_CONFINED_RUN_TAG: &str = "RUSTATA_CONFINED_RUN";
/// Upper bound on the EOF / checkpoint abort diagnostic extracted from an engine's output.
pub const MAX_DIAGNOSTIC_BYTES: usize = 2048;

/// Symlink-free, directory-handle-relative file operations (`openat` + `O_NOFOLLOW`).
///
/// Every helper walks a validated relative path one component at a time from an already open
/// directory handle, refusing any symlink component, so a planted symlink can never redirect a
/// read or a write outside the approved root.
pub mod safe_fs {
    use std::io::{self, Read};
    use std::path::Path;

    fn invalid(message: String) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }

    /// Split a relative path into safe components (no absolute path, `.`/`..`, empty, NUL or
    /// backslash components).
    pub fn components(rel: &str) -> io::Result<Vec<&str>> {
        if rel.is_empty() || rel.starts_with('/') || rel.contains('\0') || rel.contains('\\') {
            return Err(invalid(format!("unsafe relative path {rel:?}")));
        }
        let parts: Vec<&str> = rel.split('/').collect();
        if parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == "..")
        {
            return Err(invalid(format!("unsafe relative path {rel:?}")));
        }
        Ok(parts)
    }

    #[cfg(unix)]
    mod imp {
        use std::ffi::CString;
        use std::fs::File;
        use std::io::{self, Write};
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;
        use std::path::{Path, PathBuf};
        use std::sync::atomic::{AtomicU64, Ordering};

        static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

        fn cstr(name: &str) -> io::Result<CString> {
            CString::new(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL"))
        }

        fn check_name(name: &str) -> io::Result<()> {
            if name.is_empty() || name == "." || name == ".." || name.contains('/') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("invalid path component {name:?}"),
                ));
            }
            Ok(())
        }

        /// An open directory handle.
        #[derive(Debug)]
        pub struct Dir {
            fd: OwnedFd,
        }

        impl Dir {
            /// Open the trusted root directory `path` (its own ancestors are not re-checked).
            pub fn open_root(path: &Path) -> io::Result<Self> {
                let c = CString::new(path.as_os_str().as_bytes())
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))?;
                // Safety: valid NUL-terminated path; the returned fd is owned below.
                let fd = unsafe {
                    libc::open(
                        c.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                // Safety: `fd` is a freshly opened, owned descriptor.
                Ok(Self {
                    fd: unsafe { OwnedFd::from_raw_fd(fd) },
                })
            }

            /// Open directory `path` with the KERNEL's own resolution, `openat(AT_FDCWD, path,
            /// O_RDONLY | O_DIRECTORY | O_CLOEXEC)`: every `..` is resolved verbatim against the
            /// real directory reached so far and ancestor symlinks are followed, so the handle is
            /// exactly the directory a later `openat(handle, leaf)` reads from (never a
            /// lexically collapsed guess of it).
            pub fn open_resolving(path: &Path) -> io::Result<Self> {
                let c = CString::new(path.as_os_str().as_bytes())
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))?;
                // Safety: valid NUL-terminated path relative to the CWD; the fd is owned below.
                let fd = unsafe {
                    libc::openat(
                        libc::AT_FDCWD,
                        c.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                // Safety: freshly opened, owned descriptor.
                Ok(Self {
                    fd: unsafe { OwnedFd::from_raw_fd(fd) },
                })
            }

            /// The kernel's absolute path of THIS open directory (`/proc/self/fd/<fd>`).
            #[cfg(target_os = "linux")]
            pub fn resolved_path(&self) -> io::Result<PathBuf> {
                let link = std::fs::read_link(format!("/proc/self/fd/{}", self.fd.as_raw_fd()))?;
                if !link.is_absolute() || link.as_os_str().as_bytes().ends_with(b" (deleted)") {
                    return Err(io::Error::other(format!(
                        "open directory resolves to no live absolute path ({})",
                        link.display()
                    )));
                }
                Ok(link)
            }

            /// The kernel's absolute path of THIS open directory (`fcntl(F_GETPATH)`).
            #[cfg(target_os = "macos")]
            pub fn resolved_path(&self) -> io::Result<PathBuf> {
                use std::os::unix::ffi::OsStringExt;
                let mut buf = vec![0u8; libc::PATH_MAX as usize + 1];
                // Safety: `buf` holds at least PATH_MAX bytes, as F_GETPATH requires.
                if unsafe { libc::fcntl(self.fd.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) }
                    < 0
                {
                    return Err(io::Error::last_os_error());
                }
                let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                buf.truncate(len);
                Ok(PathBuf::from(std::ffi::OsString::from_vec(buf)))
            }

            /// No descriptor-to-path facility on this platform: callers fail closed.
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            pub fn resolved_path(&self) -> io::Result<PathBuf> {
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "cannot resolve an open directory descriptor to a path on this platform",
                ))
            }

            /// Whether entry `name` of this directory is (or links to) a regular file, by
            /// `fstatat` relative to this descriptor. `Ok(false)` ONLY when the entry is absent
            /// (`ENOENT` / `ENOTDIR`, see [`super::absent_entry`]) or exists but is not a
            /// regular file; EVERY other lookup failure (`EACCES`, `ELOOP`, `EIO`, ...) is an
            /// `Err`, so a caller deciding "no marker here" fails closed.
            pub fn entry_is_regular_file(&self, name: &str) -> io::Result<bool> {
                check_name(name)?;
                let c = cstr(name)?;
                // Safety: zeroed `stat` is a valid out-parameter for fstatat.
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                // Safety: valid dirfd + NUL-terminated single component + valid out-pointer.
                let rc = unsafe { libc::fstatat(self.fd.as_raw_fd(), c.as_ptr(), &mut st, 0) };
                if rc != 0 {
                    return super::absent_entry(io::Error::last_os_error());
                }
                Ok((st.st_mode & libc::S_IFMT) == libc::S_IFREG)
            }

            /// `(device, inode)` of this directory (`fstat`).
            pub fn identity(&self) -> io::Result<(u64, u64)> {
                // Safety: zeroed `stat` is a valid out-parameter for fstat.
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                // Safety: valid open descriptor + valid out-pointer.
                if unsafe { libc::fstat(self.fd.as_raw_fd(), &mut st) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                #[allow(clippy::unnecessary_cast)]
                Ok((st.st_dev as u64, st.st_ino as u64))
            }

            /// Open the parent (`..`) of this directory, relative to this descriptor.
            pub fn open_dotdot(&self) -> io::Result<Self> {
                let c = cstr("..")?;
                // Safety: valid dirfd + NUL-terminated `..`.
                let fd = unsafe {
                    libc::openat(
                        self.fd.as_raw_fd(),
                        c.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                // Safety: freshly opened, owned descriptor.
                Ok(Self {
                    fd: unsafe { OwnedFd::from_raw_fd(fd) },
                })
            }

            /// A second handle to the same directory.
            pub fn try_clone(&self) -> io::Result<Self> {
                Ok(Self {
                    fd: self.fd.try_clone()?,
                })
            }

            /// Open subdirectory `name`, refusing a symlink.
            pub fn open_subdir(&self, name: &str) -> io::Result<Self> {
                check_name(name)?;
                let c = cstr(name)?;
                // Safety: valid dirfd + NUL-terminated single component.
                let fd = unsafe {
                    libc::openat(
                        self.fd.as_raw_fd(),
                        c.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                // Safety: freshly opened, owned descriptor.
                Ok(Self {
                    fd: unsafe { OwnedFd::from_raw_fd(fd) },
                })
            }

            /// Create (if missing) and open subdirectory `name`, refusing a symlink.
            pub fn create_subdir(&self, name: &str, mode: u32) -> io::Result<Self> {
                check_name(name)?;
                let c = cstr(name)?;
                // Safety: valid dirfd + NUL-terminated single component.
                let rc =
                    unsafe { libc::mkdirat(self.fd.as_raw_fd(), c.as_ptr(), mode as libc::mode_t) };
                if rc != 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(libc::EEXIST) {
                        return Err(err);
                    }
                }
                self.open_subdir(name)
            }

            /// Open regular file `name` read-only, refusing a symlink / FIFO / device.
            pub fn open_file(&self, name: &str) -> io::Result<File> {
                check_name(name)?;
                let c = cstr(name)?;
                // Safety: valid dirfd + NUL-terminated single component.
                let fd = unsafe {
                    libc::openat(
                        self.fd.as_raw_fd(),
                        c.as_ptr(),
                        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                // Safety: freshly opened, owned descriptor.
                let file = unsafe { File::from_raw_fd(fd) };
                if !file.metadata()?.file_type().is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("{name:?} is not a regular file"),
                    ));
                }
                Ok(file)
            }

            /// Atomically write `bytes` as `name` (exclusive temp file in this directory, fsync,
            /// `fchmod`, `renameat`), never following a symlink.
            pub fn write_file_atomic(&self, name: &str, bytes: &[u8], mode: u32) -> io::Result<()> {
                check_name(name)?;
                let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
                let tmp_name = format!(".partial-{}-{seq}", std::process::id());
                let tmp = cstr(&tmp_name)?;
                // Safety: valid dirfd + NUL-terminated single component.
                let fd = unsafe {
                    libc::openat(
                        self.fd.as_raw_fd(),
                        tmp.as_ptr(),
                        libc::O_WRONLY
                            | libc::O_CREAT
                            | libc::O_EXCL
                            | libc::O_NOFOLLOW
                            | libc::O_CLOEXEC,
                        0o600 as libc::c_uint,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                // Safety: freshly opened, owned descriptor.
                let mut file = unsafe { File::from_raw_fd(fd) };
                let result = (|| {
                    file.write_all(bytes)?;
                    file.sync_all()?;
                    // Safety: valid open descriptor.
                    if unsafe { libc::fchmod(file.as_raw_fd(), mode as libc::mode_t) } != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    let target = cstr(name)?;
                    // Safety: both names are single components relative to the same dirfd.
                    if unsafe {
                        libc::renameat(
                            self.fd.as_raw_fd(),
                            tmp.as_ptr(),
                            self.fd.as_raw_fd(),
                            target.as_ptr(),
                        )
                    } != 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                })();
                if result.is_err() {
                    // Safety: best-effort removal of our own temp entry.
                    unsafe {
                        libc::unlinkat(self.fd.as_raw_fd(), tmp.as_ptr(), 0);
                    }
                }
                result
            }

            /// `fchmod` of entry `name` (a regular file reached without following symlinks).
            pub fn chmod_file(&self, name: &str, mode: u32) -> io::Result<()> {
                let file = self.open_file(name)?;
                // Safety: valid open descriptor.
                if unsafe { libc::fchmod(file.as_raw_fd(), mode as libc::mode_t) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            }
        }
    }

    #[cfg(not(unix))]
    mod imp {
        use std::fs::{self, File};
        use std::io;
        use std::path::{Path, PathBuf};

        #[derive(Debug)]
        pub struct Dir {
            path: PathBuf,
        }

        impl Dir {
            pub fn open_root(path: &Path) -> io::Result<Self> {
                if !path.is_dir() {
                    return Err(io::Error::new(io::ErrorKind::NotFound, "not a directory"));
                }
                Ok(Self {
                    path: path.to_path_buf(),
                })
            }
            pub fn try_clone(&self) -> io::Result<Self> {
                Ok(Self {
                    path: self.path.clone(),
                })
            }
            pub fn open_subdir(&self, name: &str) -> io::Result<Self> {
                let p = self.path.join(name);
                let meta = fs::symlink_metadata(&p)?;
                if !meta.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not a directory",
                    ));
                }
                Ok(Self { path: p })
            }
            pub fn create_subdir(&self, name: &str, _mode: u32) -> io::Result<Self> {
                let p = self.path.join(name);
                if fs::symlink_metadata(&p).is_err() {
                    fs::create_dir(&p)?;
                }
                self.open_subdir(name)
            }
            pub fn open_file(&self, name: &str) -> io::Result<File> {
                let p = self.path.join(name);
                if !fs::symlink_metadata(&p)?.is_file() {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
                }
                File::open(p)
            }
            pub fn write_file_atomic(
                &self,
                name: &str,
                bytes: &[u8],
                _mode: u32,
            ) -> io::Result<()> {
                fs::write(self.path.join(name), bytes)
            }
            pub fn chmod_file(&self, _name: &str, _mode: u32) -> io::Result<()> {
                Ok(())
            }
            pub fn open_resolving(path: &Path) -> io::Result<Self> {
                Self::open_root(path)
            }
            pub fn resolved_path(&self) -> io::Result<PathBuf> {
                fs::canonicalize(&self.path)
            }
            pub fn entry_is_regular_file(&self, name: &str) -> io::Result<bool> {
                match fs::metadata(self.path.join(name)) {
                    Ok(meta) => Ok(meta.is_file()),
                    Err(err) => super::absent_entry(err),
                }
            }
            pub fn identity(&self) -> io::Result<(u64, u64)> {
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "directory identity is unavailable on this platform",
                ))
            }
            pub fn open_dotdot(&self) -> io::Result<Self> {
                Self::open_root(&self.path.join(".."))
            }
        }
    }

    pub use imp::Dir;

    /// Classify a failed lookup of a directory entry (`stat` / `fstatat`): `Ok(false)` ("the
    /// entry is absent") ONLY for `ENOENT` and `ENOTDIR`; every other error (`EACCES`, `ELOOP`,
    /// `EIO`, `ENAMETOOLONG`, ...) is returned as `Err`, so a check that needs to know the entry
    /// is absent fails closed instead of treating an unreadable entry as missing.
    pub fn absent_entry(err: io::Error) -> io::Result<bool> {
        #[cfg(unix)]
        let absent = matches!(err.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR));
        #[cfg(not(unix))]
        let absent = err.kind() == io::ErrorKind::NotFound;
        if absent { Ok(false) } else { Err(err) }
    }

    /// Whether the entry at `path` is (or links to) a regular file, by `stat`: `Ok(false)` only
    /// when it is absent (see [`absent_entry`]) or not a regular file, `Err` on any other
    /// failure.
    pub fn path_is_regular_file(path: &Path) -> io::Result<bool> {
        match std::fs::metadata(path) {
            Ok(meta) => Ok(meta.is_file()),
            Err(err) => absent_entry(err),
        }
    }

    /// One directory of a `..` ancestry walk ([`walk_ancestry`]).
    pub trait AncestorDir: Sized {
        /// Whether this directory holds a marker; `Err` when that cannot be decided.
        fn holds_marker(&self) -> io::Result<bool>;
        /// The parent directory (`..`).
        fn parent_dir(&self) -> io::Result<Self>;
        /// `(device, inode)` identity of this directory.
        fn dir_identity(&self) -> io::Result<(u64, u64)>;
    }

    /// Walk `start` and every directory of its `..` chain up to the filesystem root (the first
    /// directory whose `..` has its own `(device, inode)`), returning `Ok(true)` as soon as one
    /// holds a marker and `Ok(false)` only when the COMPLETE chain, root included, was inspected
    /// without finding one. Every failure (a marker that cannot be checked, a `..` that cannot be
    /// opened, an identity that cannot be read) and a chain that does not reach the root within
    /// `max_depth` directories is an `Err`: an incomplete walk never reports "no marker".
    pub fn walk_ancestry<D: AncestorDir>(start: D, max_depth: usize) -> io::Result<bool> {
        let mut current = start;
        for _ in 0..max_depth {
            if current.holds_marker()? {
                return Ok(true);
            }
            let up = current.parent_dir()?;
            if current.dir_identity()? == up.dir_identity()? {
                return Ok(false);
            }
            current = up;
        }
        Err(io::Error::other(format!(
            "the `..` ancestry walk did not reach the filesystem root within {max_depth} directories"
        )))
    }

    /// Walk to the parent directory of `rel` beneath `root` (creating missing directories with
    /// `dir_mode` when `create`), refusing every symlink component.
    pub fn open_parent<'a>(
        root: &Dir,
        rel: &'a str,
        create: Option<u32>,
    ) -> io::Result<(Dir, &'a str)> {
        let parts = components(rel)?;
        let (last, dirs) = parts.split_last().expect("components are non-empty");
        let mut current: Option<Dir> = None;
        for part in dirs {
            let base = current.as_ref().unwrap_or(root);
            let next = match create {
                Some(mode) => base.create_subdir(part, mode)?,
                None => base.open_subdir(part)?,
            };
            current = Some(next);
        }
        let parent = match current {
            Some(dir) => dir,
            None => root.try_clone()?,
        };
        Ok((parent, last))
    }

    /// Read regular file `rel` beneath directory `root` without following any symlink.
    pub fn read_beneath(root: &Path, rel: &str) -> io::Result<Vec<u8>> {
        let dir = Dir::open_root(root)?;
        let (parent, name) = open_parent(&dir, rel, None)?;
        let mut file = parent.open_file(name)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Why [`read_regular_file_in_checked_parent`] did not return the file's bytes.
    #[derive(Debug)]
    pub enum CheckedReadError<E> {
        /// The parent-directory check refused the OPENED parent; the leaf was never opened.
        Refused(E),
        /// An I/O failure (missing parent, symlinked / non-regular leaf, unreadable file, ...).
        Io(io::Error),
    }

    /// Read the regular file at `path` through ONE parent-directory descriptor:
    ///
    /// 1. the parent directory is opened with the kernel's own resolution
    ///    ([`Dir::open_resolving`]: `..` handled verbatim, ancestor symlinks followed) and
    ///    resolved to the kernel's absolute path of THAT descriptor ([`Dir::resolved_path`],
    ///    `/proc/self/fd/<fd>` on Linux);
    /// 2. `check(&parent, resolved_parent, leaf)` runs on that exact opened directory BEFORE the
    ///    leaf is opened (a refusal means the leaf is never opened);
    /// 3. the leaf is opened from that same descriptor with
    ///    `openat(parent_fd, leaf, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)` and `fstat`-verified to be
    ///    a regular file before it is read.
    ///
    /// So the directory the check inspects is, by construction, the directory the bytes come
    /// from: a symlinked ancestor combined with `..` can never make them diverge.
    pub fn read_regular_file_in_checked_parent<E>(
        path: &Path,
        check: impl FnOnce(&Dir, &Path, &str) -> Result<(), E>,
    ) -> Result<Vec<u8>, CheckedReadError<E>> {
        let io = CheckedReadError::Io;
        let parent = path
            .parent()
            .ok_or_else(|| io(invalid(format!("{} has no parent", path.display()))))?;
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
            io(invalid(format!(
                "{} has no UTF-8 file name",
                path.display()
            )))
        })?;
        let dir = Dir::open_resolving(if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        })
        .map_err(io)?;
        let resolved = dir.resolved_path().map_err(io)?;
        check(&dir, &resolved, name).map_err(CheckedReadError::Refused)?;
        let mut file = dir.open_file(name).map_err(io)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(io)?;
        Ok(bytes)
    }

    /// Atomically write `bytes` as `rel` beneath `root`, creating parent directories
    /// (mode `0o755`) without following any symlink.
    pub fn write_beneath(root: &Path, rel: &str, bytes: &[u8], mode: u32) -> io::Result<()> {
        let dir = Dir::open_root(root)?;
        let (parent, name) = open_parent(&dir, rel, Some(0o755))?;
        parent.write_file_atomic(name, bytes, mode)
    }
}

/// Replace every occurrence of the stage path (as created and canonicalized) in `text` with
/// [`STAGE_PATH_PLACEHOLDER`], so captured stdout / diagnostics never embed host temp paths.
#[must_use]
pub fn normalize_stage_paths(text: &str, stage: &Path) -> String {
    let mut forms: Vec<String> = vec![stage.to_string_lossy().replace('\\', "/")];
    if let Ok(canonical) = fs::canonicalize(stage) {
        let c = canonical.to_string_lossy().replace('\\', "/");
        if !forms.contains(&c) {
            forms.push(c);
        }
    }
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    let mut out = text.to_string();
    for form in forms {
        if form.len() > 1 {
            out = out.replace(&form, STAGE_PATH_PLACEHOLDER);
        }
    }
    // Engine temp files (`STATATMP` / `TMPDIR`) carry PIDs and random suffixes.
    let tmp_prefix = format!("{STAGE_PATH_PLACEHOLDER}/{STAGE_STATATMP_DIR}/");
    let mut normalized = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(pos) = rest.find(&tmp_prefix) {
        normalized.push_str(&rest[..pos + tmp_prefix.len()]);
        rest = &rest[pos + tmp_prefix.len()..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ')' | ','))
            .unwrap_or(rest.len());
        if end > 0 {
            normalized.push_str("<TMPFILE>");
        }
        rest = &rest[end..];
    }
    normalized.push_str(rest);
    normalized
}

/// Read an engine-produced artifact beneath the stage without following any symlink
/// (`Ok(None)` when absent; an error when it is a symlink, a non-regular file, or escapes).
pub fn read_stage_output(stage: &Path, rel: &str) -> std::io::Result<Option<Vec<u8>>> {
    match safe_fs::read_beneath(stage, rel) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Files listed for each package in a Stata `stata.trk` install manifest
/// (`N <pkg>.pkg` opens a package block, `f <relative path>` lists one installed file).
#[must_use]
pub fn parse_stata_trk(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("N ") {
            let name = rest.trim().trim_end_matches(".pkg").to_ascii_lowercase();
            out.entry(name.clone()).or_default();
            current = Some(name);
        } else if let Some(rest) = line.strip_prefix("f ") {
            if let Some(pkg) = &current {
                let file = rest.trim().to_string();
                let files = out.get_mut(pkg).expect("package opened above");
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        } else if line.trim() == "e" {
            current = None;
        }
    }
    out
}

/// Whether the `PLUS` tree `plus` holds a complete install of `package`: its `stata.trk`
/// tracks the package, lists at least one member file (`f <relative path>`), and every listed
/// member is a non-empty regular file inside `plus` (a relative path without `..`, never a
/// symlink) that the current user can actually read. Readability is proven by opening the
/// member (without following a symlink) and reading one byte, which is discarded: permission
/// bits alone are not enough (a mode `0o004` member owned by the test user has an "other" read
/// bit but no effective read access). Member contents are never inspected. `Err` names the first
/// problem.
pub fn verify_tracked_package(plus: &Path, package: &str) -> Result<(), String> {
    let trk = plus.join("stata.trk");
    let root = safe_fs::Dir::open_resolving(plus)
        .map_err(|err| format!("has no readable {} ({err})", trk.display()))?;
    let mut trk_file = root
        .open_file("stata.trk")
        .map_err(|err| format!("has no readable {} ({err})", trk.display()))?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut trk_file, &mut bytes)
        .map_err(|err| format!("has no readable {} ({err})", trk.display()))?;
    let packages = parse_stata_trk(&String::from_utf8_lossy(&bytes));
    let Some(members) = packages.get(&package.to_ascii_lowercase()) else {
        return Err(format!(
            "has a {} that does not track {package}",
            trk.display()
        ));
    };
    if members.is_empty() {
        return Err(format!(
            "has a {} that lists no member files for {package}",
            trk.display()
        ));
    }
    for member in members {
        let rel = Path::new(member);
        if member.is_empty()
            || rel.is_absolute()
            || rel
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!(
                "lists {package} member {member:?}, which is not a plain relative path"
            ));
        }
        let comps = safe_fs::components(member).map_err(|_| {
            format!("lists {package} member {member:?}, which is not a plain relative path")
        })?;
        let path = plus.join(rel);
        let (leaf, parents) = comps.split_last().ok_or_else(|| {
            format!("lists {package} member {member:?}, which is not a plain relative path")
        })?;
        // Walk every intermediate directory component descriptor-relative with `O_NOFOLLOW | O_DIRECTORY`
        // so neither an intermediate symlink nor a leaf symlink can bypass the PLUS boundary.
        let mut dir = root
            .try_clone()
            .map_err(|err| format!("cannot clone PLUS descriptor ({err})"))?;
        for seg in parents {
            dir = dir.open_subdir(seg).map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    format!(
                        "is missing {package} member {} listed in stata.trk ({err})",
                        path.display()
                    )
                } else {
                    format!(
                        "has {package} member {} with unsafe or unreadable parent directory ({err})",
                        path.display()
                    )
                }
            })?;
        }
        let mut file = dir.open_file(leaf).map_err(|err| {
            #[cfg(unix)]
            let not_regular = matches!(err.raw_os_error(), Some(libc::ELOOP | libc::EISDIR))
                || err.kind() == std::io::ErrorKind::InvalidInput;
            #[cfg(not(unix))]
            let not_regular = err.kind() == std::io::ErrorKind::InvalidInput;
            if err.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "is missing {package} member {} listed in stata.trk ({err})",
                    path.display()
                )
            } else if not_regular {
                format!(
                    "has {package} member {} that is not a regular file",
                    path.display()
                )
            } else {
                format!(
                    "has an unreadable {package} member {} ({err})",
                    path.display()
                )
            }
        })?;
        let meta = file.metadata().map_err(|err| {
            format!(
                "has an unreadable {package} member {} ({err})",
                path.display()
            )
        })?;
        if !meta.is_file() {
            return Err(format!(
                "has {package} member {} that is not a regular file",
                path.display()
            ));
        }
        if meta.len() == 0 {
            return Err(format!("has an empty {package} member {}", path.display()));
        }
        let mut byte = [0u8; 1];
        match std::io::Read::read(&mut file, &mut byte) {
            Ok(0) => return Err(format!("has an empty {package} member {}", path.display())),
            Ok(_) => {}
            Err(err) => {
                return Err(format!(
                    "has an unreadable {package} member {} ({err})",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

/// The canonical `stata.trk` blocks (`S` ... `e`) of exactly `packages`.
///
/// The output depends ONLY on the requested staged packages:
/// - canonical header reflecting only the staged block count (`* {:08}` + `*! version 1.0.0`);
/// - kept package blocks sorted deterministically by lowercase package name;
/// - sequential local `U 1..K` numbering (independent of unrelated host packages);
/// - each requested package's `S`, `N`, `D`, `d`, `f`, and `e` lines preserved verbatim.
pub fn filter_stata_trk(text: &str, packages: &BTreeSet<String>) -> String {
    let mut kept: Vec<(String, Vec<&str>)> = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let mut pkg_name: Option<String> = None;
    let mut in_block = false;
    for line in text.lines() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.starts_with("S ") {
            block.clear();
            pkg_name = None;
            in_block = true;
        }
        if !in_block {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("N ") {
            pkg_name = Some(rest.trim().trim_end_matches(".pkg").to_ascii_lowercase());
        }
        block.push(trimmed);
        if trimmed == "e" {
            if let Some(name) = pkg_name.take()
                && packages.contains(&name)
            {
                kept.push((name, std::mem::take(&mut block)));
            } else {
                block.clear();
            }
            in_block = false;
        }
    }
    kept.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = format!("* {:08}\n*! version 1.0.0\n", kept.len());
    for (idx, (_, lines)) in kept.into_iter().enumerate() {
        let seq = idx + 1;
        let has_u = lines.iter().any(|l| *l == "U" || l.starts_with("U "));
        let has_d = lines.iter().any(|l| l.starts_with("D "));
        let mut emitted_u = false;
        for l in lines {
            if l == "U" || l.starts_with("U ") {
                if !emitted_u {
                    out.push_str(&format!("U {seq}\n"));
                    emitted_u = true;
                }
                continue;
            }
            if !has_u && !emitted_u && l == "e" {
                out.push_str(&format!("U {seq}\n"));
                emitted_u = true;
            }
            out.push_str(l);
            out.push('\n');
            if !has_u
                && !emitted_u
                && ((has_d && l.starts_with("D ")) || (!has_d && l.starts_with("N ")))
            {
                out.push_str(&format!("U {seq}\n"));
                emitted_u = true;
            }
        }
    }
    out
}

/// Host home directories whose Stata state (`~/ado`, `~/.stata*`, `~/profile.do`) must be
/// masked from both engines: `$HOME` and the passwd home of the current user.
#[must_use]
pub fn host_home_dirs() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = Vec::new();
    if let Some(home) = env::var_os("HOME").filter(|h| !h.is_empty()) {
        homes.push(PathBuf::from(home));
    }
    #[cfg(unix)]
    {
        if let Some(home) = passwd_home() {
            homes.push(home);
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for home in homes {
        let canonical = fs::canonicalize(&home).unwrap_or(home);
        if canonical != Path::new("/") && !out.contains(&canonical) {
            out.push(canonical);
        }
    }
    out
}

#[cfg(unix)]
fn passwd_home() -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0_u8; 16 * 1024];
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // Safety: getpwuid_r with a caller-owned buffer; `result` points into `pwd` on success.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
        return None;
    }
    // Safety: `pw_dir` is a NUL-terminated string inside `buf`.
    let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes()));
    (!path.as_os_str().is_empty()).then_some(path)
}

/// Host paths masked inside the sandbox: `(directories masked with an empty tmpfs, files masked
/// with /dev/null)`. Covers `~/ado` (PERSONAL / PLUS / OLDPLACE), every `~/.stata*` entry
/// (profile directories AND regular files such as `~/.stata19rc` / `~/.stata_profile`, symlinks
/// masked at their resolved target), and `~/profile.do` for `$HOME` and the passwd home.
///
/// Fails closed: a home directory that exists but cannot be enumerated (permission / I/O
/// error) is an error, never an unmasked home. Only a missing home (`NotFound`) is skipped.
pub fn host_stata_masks() -> Result<(Vec<PathBuf>, Vec<PathBuf>), DifferentialError> {
    stata_masks_for_homes(&host_home_dirs())
}

/// [`host_stata_masks`] for explicit home directories (exposed for self-tests).
pub fn stata_masks_for_homes(
    homes: &[PathBuf],
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), DifferentialError> {
    fn push_unique(list: &mut Vec<PathBuf>, path: PathBuf) {
        if !list.contains(&path) {
            list.push(path);
        }
    }
    let mask_err = |path: &Path, err: std::io::Error| DifferentialError::EngineFailure {
        engine: "sandbox".to_string(),
        message: format!(
            "cannot enumerate {} to mask host Stata state (refusing to run unmasked): {err}",
            path.display()
        ),
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for home in homes {
        let entries = match fs::read_dir(home) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(mask_err(home, err)),
        };
        for entry in entries {
            let entry = entry.map_err(|err| mask_err(home, err))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            let is_stata_state =
                lower == "ado" || lower.starts_with(".stata") || lower == "profile.do";
            if !is_stata_state {
                continue;
            }
            let path = entry.path();
            let file_type = entry.file_type().map_err(|err| mask_err(&path, err))?;
            // Resolve symlinks: the mount point is the target (bwrap follows the destination).
            let (target, target_is_dir) = if file_type.is_symlink() {
                match fs::metadata(&path) {
                    Ok(meta) => (
                        fs::canonicalize(&path).map_err(|err| mask_err(&path, err))?,
                        meta.is_dir(),
                    ),
                    // Dangling link: nothing readable behind it (and the host root is
                    // read-only inside the sandbox, so it cannot be created).
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(err) => return Err(mask_err(&path, err)),
                }
            } else {
                (path, file_type.is_dir())
            };
            if lower == "ado" && !target_is_dir {
                continue;
            }
            if target_is_dir {
                push_unique(&mut dirs, target);
            } else {
                push_unique(&mut files, target);
            }
        }
    }
    Ok((dirs, files))
}

/// `~/ado/plus` of the host reference Stata installation (the only source of reference SSC
/// packages; never exposed wholesale).
#[must_use]
pub fn host_reference_plus_dir() -> Option<PathBuf> {
    host_home_dirs()
        .into_iter()
        .map(|home| home.join("ado").join("plus"))
        .find(|plus| plus.join("stata.trk").is_file())
}

/// Effective reference `PLUS` directory for `case`: explicit `case.reference_plus_dir` override
/// first, then the host reference `~/ado/plus`. Shared between staging and cache-key hashing.
#[must_use]
pub fn effective_reference_plus_dir(case: &DiffCase) -> Option<PathBuf> {
    case.reference_plus_dir
        .clone()
        .or_else(host_reference_plus_dir)
}

/// Per-run staging directory (`$STAGE`): the only writable host path for a confined engine.
///
/// Contains `.statatmp` (Stata `STATATMP`/`TMPDIR`), `.rustata-state` (`RUSTATA_STATE_ROOT`) and
/// `.home` (the private per-run `HOME` of both engines). Staged inputs are written once from
/// verified bytes, made read-only (`0444`) and bind-mounted read-only under bwrap. Every process
/// spawned into the stage is killed and reaped before the stage is dropped (see
/// [`run_confined`]).
#[derive(Debug)]
pub struct Stage {
    dir: TempDir,
    /// Read-only reference `PLUS` tree for stata-se (outside the writable stage).
    reference_plus: Option<TempDir>,
    reference_packages: Vec<String>,
    /// Staged inputs: relative path -> SHA-256 of the exact staged bytes.
    staged_inputs: BTreeMap<String, String>,
}

/// True only for an unpinned binary data fixture (`.xlsx`/`.dta`) that the case explicitly
/// declares in `capture_output_files` to test in-place modification (e.g. `export excel, modify`).
/// Such files are staged writable (`0644`) and excluded from `staged_inputs`, so they are never
/// admitted as executable scripts or `.ado` files.
fn is_mutable_data_fixture(case: &DiffCase, rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    (lower.ends_with(".xlsx") || lower.ends_with(".dta"))
        && !case.pinned_sources.contains_key(rel_path)
        && case.capture_output_files.iter().any(|p| p == rel_path)
}

/// Every declared input of ONE differential comparison, read ONCE from host disk (refusing a
/// symlinked final component), clean-room verified ONCE on those exact bytes, and hashed once.
///
/// Both engines are staged from [`VerifiedInputSnapshot::case`], whose host inputs have been
/// folded into in-memory `input_files`, so the two engines of one comparison can never see two
/// different versions of a host file (a host file mutated after materialization is not reread).
#[derive(Debug, Clone)]
pub struct VerifiedInputSnapshot {
    case: DiffCase,
    digests: BTreeMap<String, String>,
}

impl VerifiedInputSnapshot {
    /// Validate `case`, read every host input once, clean-room verify all inputs once, and
    /// return the snapshot (a case without host inputs is verified and cloned).
    pub fn materialize(case: &DiffCase) -> Result<Self, DifferentialError> {
        case.validate().map_err(DifferentialError::InvalidCase)?;
        let inputs = crate::clean_room::load_case_inputs(case)?;
        crate::clean_room::validate_case_inputs(case, &inputs)?;
        let digests: BTreeMap<String, String> = inputs
            .iter()
            .map(|(rel, bytes)| (rel.clone(), crate::clean_room::sha256_hex(bytes)))
            .collect();
        let mut materialized = case.clone();
        for rel in case.host_input_files.keys() {
            materialized
                .input_files
                .insert(rel.clone(), inputs[rel].to_vec());
        }
        materialized.host_input_files.clear();
        Ok(Self {
            case: materialized,
            digests,
        })
    }

    /// The verified case (every input in memory; no host path is ever reread).
    #[must_use]
    pub fn case(&self) -> &DiffCase {
        &self.case
    }

    /// SHA-256 of every verified input (relative staging path -> digest).
    #[must_use]
    pub fn digests(&self) -> &BTreeMap<String, String> {
        &self.digests
    }

    #[must_use]
    pub fn into_case(self) -> DiffCase {
        self.case
    }
}

impl DiffCase {
    /// Materialize this case's inputs once for a differential comparison (see
    /// [`VerifiedInputSnapshot`]).
    pub fn materialize_host_inputs(&self) -> Result<VerifiedInputSnapshot, DifferentialError> {
        VerifiedInputSnapshot::materialize(self)
    }
}

impl Stage {
    pub fn new() -> Result<Self, DifferentialError> {
        let dir = tempfile::Builder::new()
            .prefix("rustata-stage-")
            .tempdir()?;
        fs::create_dir_all(dir.path().join(STAGE_STATATMP_DIR))?;
        fs::create_dir_all(dir.path().join(STAGE_STATE_DIR))?;
        fs::create_dir_all(dir.path().join(STAGE_HOME_DIR))?;
        Ok(Self {
            dir,
            reference_plus: None,
            reference_packages: Vec::new(),
            staged_inputs: BTreeMap::new(),
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    #[must_use]
    pub fn statatmp(&self) -> PathBuf {
        self.path().join(STAGE_STATATMP_DIR)
    }

    #[must_use]
    pub fn state_root(&self) -> PathBuf {
        self.path().join(STAGE_STATE_DIR)
    }

    /// Private per-run `HOME` (empty unless reference SSC packages are bound into it).
    #[must_use]
    pub fn home(&self) -> PathBuf {
        self.path().join(STAGE_HOME_DIR)
    }

    /// Staged inputs (relative path -> SHA-256 of the exact staged bytes).
    #[must_use]
    pub fn staged_inputs(&self) -> &BTreeMap<String, String> {
        &self.staged_inputs
    }

    /// Reference SSC packages staged for stata-se.
    #[must_use]
    pub fn reference_packages(&self) -> &[String] {
        &self.reference_packages
    }

    /// The staged reference `PLUS` directory (bound read-only as `$HOME/ado/plus`).
    #[must_use]
    pub fn reference_plus_dir(&self) -> Option<PathBuf> {
        self.reference_plus.as_ref().map(|d| d.path().join("plus"))
    }

    /// Confinement evidence for a run in this stage.
    #[must_use]
    pub fn evidence(
        &self,
        sandbox: &Sandbox,
        state_root: Option<PathBuf>,
        transcript_path: Option<PathBuf>,
    ) -> ConfinementEvidence {
        ConfinementEvidence {
            sandbox: sandbox.label().to_string(),
            stage_dir: self.path().to_path_buf(),
            state_root,
            transcript_path,
            private_home: Some(self.home()),
            network_isolated: sandbox.isolates_namespaces(),
            pid_isolated: sandbox.isolates_namespaces(),
            reference_ssc_packages: self.reference_packages.clone(),
        }
    }

    /// Stage the case's effective reference SSC packages (stata-se only) from the host
    /// reference `PLUS` manifest. A host without a reference `PLUS` stages nothing (the
    /// driver preflight then reports the missing package).
    pub fn stage_case_reference_ssc(&mut self, case: &DiffCase) -> Result<(), DifferentialError> {
        let packages = case.effective_reference_ssc_packages();
        if packages.is_empty() {
            return Ok(());
        }
        if let Some(host_plus) = effective_reference_plus_dir(case) {
            self.stage_reference_ssc(&packages, &host_plus)?;
        }
        Ok(())
    }

    /// Stage inline (`input_files`) and host (`host_input_files`) fixtures exactly once.
    ///
    /// Every input is loaded once (host bytes refusing a symlink), the WHOLE case is clean-room
    /// verified on those exact bytes, and the same bytes are written atomically beneath the
    /// stage without following any symlink; every admitted source and read-only fixture is made
    /// read-only (`0444`) and bind-mounted read-only. Pass a [`VerifiedInputSnapshot::case`] so
    /// both engines of one comparison stage identical bytes (no host file is reread).
    /// An unpinned binary data fixture (`.xlsx`/`.dta`) that the case explicitly captures as an
    /// in-place modified output is staged writable (`0644`) and never added to `staged_inputs`
    /// (so it cannot be executed as a script or `.ado`).
    pub fn stage_inputs(&mut self, case: &DiffCase) -> Result<(), DifferentialError> {
        for rel_path in case.input_files.keys().chain(case.host_input_files.keys()) {
            validate_relative_fixture_path(rel_path).map_err(DifferentialError::InvalidCase)?;
        }
        let inputs = crate::clean_room::load_case_inputs(case)?;
        crate::clean_room::validate_case_inputs(case, &inputs)?;
        for (rel_path, bytes) in &inputs {
            self.write_input(rel_path, bytes, is_mutable_data_fixture(case, rel_path))?;
        }
        Ok(())
    }

    fn write_input(
        &mut self,
        rel_path: &str,
        bytes: &[u8],
        mutable_data_fixture: bool,
    ) -> Result<(), DifferentialError> {
        let mode = if mutable_data_fixture { 0o644 } else { 0o444 };
        safe_fs::write_beneath(self.path(), rel_path, bytes, mode).map_err(|err| {
            DifferentialError::InvalidCase(format!("cannot stage input {rel_path:?}: {err}"))
        })?;
        if !mutable_data_fixture {
            self.staged_inputs
                .insert(rel_path.to_string(), crate::clean_room::sha256_hex(bytes));
        }
        Ok(())
    }

    /// Stage ONLY the files `host_plus/stata.trk` lists for `packages` into a private read-only
    /// reference `PLUS` tree (bound as `$HOME/ado/plus` for stata-se), together with a
    /// `stata.trk` filtered to those packages. Packages absent from the host manifest are
    /// skipped (stata-se then reports them missing). Returns the staged package names.
    pub fn stage_reference_ssc(
        &mut self,
        packages: &[String],
        host_plus: &Path,
    ) -> Result<Vec<String>, DifferentialError> {
        if packages.is_empty() {
            return Ok(Vec::new());
        }
        let fail = |message: String| DifferentialError::EngineFailure {
            engine: "local-stata".to_string(),
            message,
        };
        let trk_bytes = safe_fs::read_beneath(host_plus, "stata.trk")
            .map_err(|err| fail(format!("cannot read reference stata.trk: {err}")))?;
        let trk_text = String::from_utf8_lossy(&trk_bytes);
        let listed = parse_stata_trk(&trk_text);
        let wanted: BTreeSet<String> = packages.iter().map(|p| p.to_ascii_lowercase()).collect();
        let staged: BTreeSet<String> = wanted
            .iter()
            .filter(|p| listed.contains_key(*p))
            .cloned()
            .collect();
        let root = tempfile::Builder::new()
            .prefix("rustata-refado-")
            .tempdir()?;
        let plus = root.path().join("plus");
        fs::create_dir_all(&plus)?;
        for pkg in &staged {
            for rel in &listed[pkg] {
                safe_fs::components(rel)
                    .map_err(|err| fail(format!("unsafe stata.trk entry {rel:?}: {err}")))?;
                let bytes = safe_fs::read_beneath(host_plus, rel).map_err(|err| {
                    fail(format!(
                        "cannot stage reference SSC file {rel} of {pkg}: {err}"
                    ))
                })?;
                safe_fs::write_beneath(&plus, rel, &bytes, 0o444)
                    .map_err(|err| fail(format!("cannot stage reference SSC file {rel}: {err}")))?;
            }
        }
        safe_fs::write_beneath(
            &plus,
            "stata.trk",
            filter_stata_trk(&trk_text, &staged).as_bytes(),
            0o444,
        )
        .map_err(|err| fail(format!("cannot write filtered stata.trk: {err}")))?;
        fs::create_dir_all(self.home().join("ado").join("plus"))?;
        self.reference_plus = Some(root);
        self.reference_packages = staged.iter().cloned().collect();
        Ok(self.reference_packages.clone())
    }
}

/// OS-level confinement used for an engine process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sandbox {
    /// `bwrap --ro-bind / / --bind $STAGE $STAGE --tmpfs ~/ado ... --ro-bind <input> <input> ...
    /// --dev /dev --proc /proc --unshare-net --unshare-pid --die-with-parent --chdir $STAGE`.
    Bwrap(PathBuf),
    /// No OS confinement (offline golden-only Rustata runs on hosts without bubblewrap).
    Unconfined,
}

impl Sandbox {
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Bwrap(_) => "bwrap",
            Self::Unconfined => "none",
        }
    }

    /// Resolve the sandbox. With `require` (always for Stata; for Rustata in live mode) a
    /// missing or non-functional bubblewrap fails closed.
    pub fn resolve(engine: &str, require: bool) -> Result<Self, DifferentialError> {
        Self::from_probe(probe_bwrap(), engine, require)
    }

    /// Policy behind [`Sandbox::resolve`] for an explicit probe outcome: fail closed when
    /// `require` is set and bubblewrap is unavailable, otherwise fall back to `Unconfined`.
    pub fn from_probe(
        probe: Result<PathBuf, String>,
        engine: &str,
        require: bool,
    ) -> Result<Self, DifferentialError> {
        match probe {
            Ok(bin) => Ok(Self::Bwrap(bin)),
            Err(reason) if require => Err(DifferentialError::EngineFailure {
                engine: engine.to_string(),
                message: format!(
                    "bubblewrap confinement is required for live differential runs but unavailable: {reason}"
                ),
            }),
            Err(_) => Ok(Self::Unconfined),
        }
    }

    /// Resolve for an engine that must be confined whenever `RUSTATA_STATA_MODE=live`.
    pub fn resolve_for_mode(engine: &str) -> Result<Self, DifferentialError> {
        let live = ExecutionMode::from_env()? == ExecutionMode::Live;
        Self::resolve(engine, live)
    }

    /// Network / PID namespace isolation applies.
    #[must_use]
    pub const fn isolates_namespaces(&self) -> bool {
        matches!(self, Self::Bwrap(_))
    }
}

static BWRAP_PROBE: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// Locate bubblewrap (`RUSTATA_BWRAP_BIN` or `bwrap` on `PATH`) and verify it can create the
/// harness mount layout and namespaces (cached per process).
pub fn probe_bwrap() -> Result<PathBuf, String> {
    BWRAP_PROBE
        .get_or_init(|| {
            let bin = env::var_os(ENV_BWRAP_BIN)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| find_in_path("bwrap"))
                .ok_or_else(|| "`bwrap` not found on PATH".to_string())?;
            probe_bwrap_binary(&bin).map(|()| bin)
        })
        .clone()
}

/// Bubblewrap namespace flags used for every confined run (and the functional probe).
pub const BWRAP_NAMESPACE_ARGS: [&str; 3] = ["--unshare-net", "--unshare-pid", "--die-with-parent"];

/// Uncached functional probe of one bubblewrap binary (the mount layout and the network + PID
/// namespaces the harness uses).
pub fn probe_bwrap_binary(bin: &Path) -> Result<(), String> {
    let out = Command::new(bin)
        .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
        .args(BWRAP_NAMESPACE_ARGS)
        .arg("true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("cannot run {}: {err}", bin.display()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} probe failed ({}): {}",
            bin.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// A process to run inside a [`Stage`].
#[derive(Debug, Clone)]
pub struct ConfinedCommand {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(OsString, OsString)>,
    /// File receiving stdout (`None` discards it).
    pub stdout: Option<PathBuf>,
    /// File receiving stderr (never a pipe, so lingering descendants cannot block collection).
    pub stderr: PathBuf,
}

/// Full bubblewrap argument vector for `command` in `stage` (exposed for self-tests). Fails when
/// the host Stata state cannot be enumerated for masking.
pub fn bwrap_args(
    stage: &Stage,
    command: &ConfinedCommand,
) -> Result<Vec<OsString>, DifferentialError> {
    let stage_os = stage.path().as_os_str().to_os_string();
    let mut args: Vec<OsString> = vec!["--ro-bind".into(), "/".into(), "/".into()];
    // Masks first, so the stage bind below stays visible even when it lives beneath a masked
    // directory.
    let (mask_dirs, mask_files) = host_stata_masks()?;
    for dir in mask_dirs {
        if dir.starts_with(stage.path()) {
            continue;
        }
        args.extend(["--tmpfs".into(), dir.into_os_string()]);
    }
    for file in mask_files {
        if file.starts_with(stage.path()) {
            continue;
        }
        args.extend([
            "--ro-bind".into(),
            "/dev/null".into(),
            file.into_os_string(),
        ]);
    }
    args.extend(["--bind".into(), stage_os.clone(), stage_os.clone()]);
    for rel in stage.staged_inputs().keys() {
        let path = stage.path().join(rel).into_os_string();
        args.extend(["--ro-bind".into(), path.clone(), path]);
    }
    if let Some(plus) = stage.reference_plus_dir() {
        args.extend([
            "--ro-bind".into(),
            plus.into_os_string(),
            stage.home().join("ado").join("plus").into_os_string(),
        ]);
    }
    args.extend([
        "--dev".into(),
        "/dev".into(),
        "--proc".into(),
        "/proc".into(),
    ]);
    args.extend(BWRAP_NAMESPACE_ARGS.iter().map(OsString::from));
    args.extend(["--chdir".into(), stage_os]);
    args.push(command.program.clone().into_os_string());
    args.extend(command.args.iter().cloned());
    Ok(args)
}

/// Run `command` in `stage` (cwd = stage, optionally under bubblewrap with private network and
/// PID namespaces) in its own process group, with a private `HOME` (`$STAGE/.home`) and every
/// host Stata user directory masked. On `timeout_secs` expiry the whole group is `SIGKILL`ed
/// and reaped. On every exit the call verifies that no process of the run survives (process
/// group drained AND no process carrying the run's [`ENV_CONFINED_RUN_TAG`]) and FAILS when a
/// descendant outlived the run, so nothing can outlive (or write into) the stage.
pub fn run_confined(
    sandbox: &Sandbox,
    stage: &Stage,
    command: &ConfinedCommand,
    timeout_secs: u64,
    engine: &str,
) -> Result<ExitStatus, DifferentialError> {
    run_confined_with_hook(
        sandbox,
        stage,
        command,
        timeout_secs,
        engine,
        &mut || Ok(()),
    )
}

/// [`run_confined`] calling `poll_hook` on every poll while the process runs (used by the
/// reference engine to capture checkpoint outputs from the host side, descriptor-relative and
/// symlink-free, while Stata waits for the acknowledgement).
pub fn run_confined_with_hook(
    sandbox: &Sandbox,
    stage: &Stage,
    command: &ConfinedCommand,
    timeout_secs: u64,
    engine: &str,
    poll_hook: &mut dyn FnMut() -> Result<(), DifferentialError>,
) -> Result<ExitStatus, DifferentialError> {
    let mut cmd = match sandbox {
        Sandbox::Bwrap(bwrap) => {
            let mut cmd = Command::new(bwrap);
            cmd.args(bwrap_args(stage, command)?);
            cmd
        }
        Sandbox::Unconfined => {
            let mut cmd = Command::new(&command.program);
            cmd.args(&command.args);
            cmd
        }
    };
    let stdout = match &command.stdout {
        Some(path) => Stdio::from(File::create(path)?),
        None => Stdio::null(),
    };
    let run_tag = format!("{}-{}", std::process::id(), next_short_nonce());
    cmd.current_dir(stage.path())
        .env_remove("S_ADO")
        .env_remove("XDG_DATA_HOME")
        .env_remove("RUSTATA_ADO_HOME")
        .envs(command.envs.iter().map(|(k, v)| (k, v)))
        .env("HOME", stage.home())
        .env(ENV_CONFINED_RUN_TAG, &run_tag)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::from(File::create(&command.stderr)?));

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let child = cmd
        .spawn()
        .map_err(|err| DifferentialError::EngineFailure {
            engine: engine.to_string(),
            message: format!("failed to spawn {}: {err}", command.program.display()),
        })?;
    let mut guard = ChildGuard::new(child);
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let mut poll_ms = 10u64;
    loop {
        if let Some(status) = guard.try_wait()? {
            guard.finish_after_exit();
            let drained = wait_for_group_exit(guard.pgid, Duration::from_secs(5));
            let survivors = reap_tagged_survivors(&run_tag, Duration::from_secs(5));
            if !drained || !survivors.is_empty() {
                return Err(DifferentialError::EngineFailure {
                    engine: engine.to_string(),
                    message: format!(
                        "{engine} left descendants running after exit (process group {} drained: {drained}; detached survivors killed: {survivors:?}; stage {})",
                        guard.pgid,
                        stage.path().display()
                    ),
                });
            }
            return Ok(status);
        }
        if let Err(err) = poll_hook() {
            guard.kill_process_group();
            wait_for_group_exit(guard.pgid, Duration::from_secs(10));
            reap_tagged_survivors(&run_tag, Duration::from_secs(10));
            return Err(err);
        }
        if Instant::now() >= deadline {
            guard.kill_process_group();
            let reaped = wait_for_group_exit(guard.pgid, Duration::from_secs(10));
            let survivors = reap_tagged_survivors(&run_tag, Duration::from_secs(10));
            return Err(DifferentialError::EngineFailure {
                engine: engine.to_string(),
                message: format!(
                    "{engine} run timed out after {timeout_secs}s (process group {} killed{}; stage {})",
                    guard.pgid,
                    if reaped && survivors.is_empty() {
                        " and reaped before stage cleanup".to_string()
                    } else {
                        format!(
                            ", but members were still present after 10s (detached survivors {survivors:?})"
                        )
                    },
                    stage.path().display()
                ),
            });
        }
        thread::sleep(Duration::from_millis(poll_ms));
        poll_ms = (poll_ms + 5).min(50);
    }
}

/// PIDs of live processes whose environment carries `ENV_CONFINED_RUN_TAG=<tag>`.
#[must_use]
pub fn tagged_processes(tag: &str) -> Vec<u32> {
    RunTagScanner::new(tag).scan().tagged
}

/// What `/proc` says about one process and a run tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagLook {
    Tagged,
    Untagged,
    /// The environment reads as empty, which is what `/proc` shows while a process is inside
    /// `exec`.
    Undecided,
    /// The process exited, or it belongs to another user.
    Gone,
}

#[derive(Default)]
struct TagScan {
    tagged: Vec<u32>,
    undecided: Vec<u32>,
}

struct RunTagScanner {
    needle: String,
    my_start: Option<u64>,
    buffer: Vec<u8>,
}

impl RunTagScanner {
    fn new(tag: &str) -> Self {
        Self {
            needle: format!("{ENV_CONFINED_RUN_TAG}={tag}"),
            my_start: ProcessStat::read("self").map(|stat| stat.start),
            buffer: vec![0; 128 * 1024],
        }
    }

    fn scan(&mut self) -> TagScan {
        let mut scan = TagScan::default();
        #[cfg(not(target_os = "macos"))]
        let pids = {
            let Ok(entries) = fs::read_dir("/proc") else {
                return scan;
            };
            entries
                .flatten()
                .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        };
        #[cfg(target_os = "macos")]
        let pids = mac_pids();
        let me = std::process::id();
        for pid in pids {
            if pid == me {
                continue;
            }
            match self.look(pid) {
                TagLook::Tagged => scan.tagged.push(pid),
                TagLook::Undecided => scan.undecided.push(pid),
                TagLook::Untagged | TagLook::Gone => {}
            }
        }
        scan
    }

    fn look(&mut self, pid: u32) -> TagLook {
        #[cfg(target_os = "macos")]
        if ProcessStat::read(&pid.to_string())
            .is_none_or(|p| p.exiting || Some(p.start) < self.my_start)
        {
            return TagLook::Gone;
        }
        let Ok(len) = read_environ(pid, &mut self.buffer) else {
            return TagLook::Gone;
        };
        let tagged = self.buffer[..len]
            .split(|b| *b == 0)
            .any(|var| var == self.needle.as_bytes());
        if !tagged && len > 0 {
            return TagLook::Untagged;
        }
        // Zombies already exited; only count processes that can still run.
        match ProcessStat::read(&pid.to_string()) {
            Some(stat) if stat.state != 'Z' && tagged => TagLook::Tagged,
            Some(stat) if stat.state != 'Z' && !stat.exiting => {
                // A process older than this one cannot belong to a run it started.
                if Some(stat.start) < self.my_start {
                    TagLook::Untagged
                } else {
                    TagLook::Undecided
                }
            }
            _ => TagLook::Gone,
        }
    }

    /// Look again at the undecided processes until one turns out to be tagged or none is left;
    /// `true` if one of them exited meanwhile, because it may have left a child behind.
    fn settle(&mut self, scan: &mut TagScan) -> bool {
        // An `exec` takes well under a millisecond. The limit is for a process that really has no
        // environment. It counts looks, not time: on a busy machine a single full scan can take
        // more than a second.
        const LOOKS: usize = 100;
        let mut one_exited = false;
        for _ in 0..LOOKS {
            if scan.undecided.is_empty() || !scan.tagged.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(1));
            scan.undecided.retain(|&pid| {
                let look = self.look(pid);
                if look == TagLook::Tagged {
                    scan.tagged.push(pid);
                }
                one_exited |= look == TagLook::Gone;
                look == TagLook::Undecided
            });
        }
        one_exited
    }
}

#[cfg(target_os = "macos")]
fn mac_pids() -> Vec<u32> {
    let mut pids = vec![0u32; 1024];
    loop {
        // SAFETY: proc_listallpids takes the capacity in bytes and returns a PID count.
        let count = unsafe {
            libc::proc_listallpids(
                pids.as_mut_ptr().cast(),
                std::mem::size_of_val(&pids[..]) as i32,
            )
        }
        .max(0) as usize;
        if count < pids.len() {
            pids.truncate(count);
            return pids;
        }
        pids.resize(pids.len() * 2, 0);
    }
}

/// KERN_PROCARGS2 returns argc, the padded executable path, argv, then envp.
/// Only environment entries can identify a run. Never match a command argument.
#[cfg(target_os = "macos")]
fn read_environ(pid: u32, buffer: &mut Vec<u8>) -> std::io::Result<usize> {
    use std::io::{Error, ErrorKind};
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    buffer.resize(256 * 1024, 0); // Darwin ARG_MAX
    let mut len = buffer.len();
    // SAFETY: The writable buffer has len bytes and this is a read-only sysctl.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(Error::last_os_error());
    }
    let data = &buffer[..len];
    let invalid = || Error::from(ErrorKind::InvalidData);
    let argc = u32::from_ne_bytes(data.get(..4).ok_or_else(invalid)?.try_into().unwrap());
    let mut offset = 4 + data[4..].iter().position(|&v| v == 0).ok_or_else(invalid)?;
    while data.get(offset) == Some(&0) {
        offset += 1;
    }
    for _ in 0..argc {
        offset += data[offset..]
            .iter()
            .position(|&v| v == 0)
            .ok_or_else(invalid)?
            + 1;
    }
    // Darwin withholds the environment of protected executables. Do not
    // mistake that for a process in the middle of exec and retry 100 times.
    if offset == len {
        return Err(Error::from(ErrorKind::PermissionDenied));
    }
    buffer.copy_within(offset..len, 0);
    Ok(len - offset)
}

#[cfg(not(target_os = "macos"))]
/// Read `/proc/<pid>/environ` into `buffer` with one call and return its length. When the process
/// calls `exec` between two reads, the second one reports the end of the file, so reading in
/// pieces (`fs::read` starts with 32 bytes) can lose the tag without any error.
fn read_environ(pid: u32, buffer: &mut Vec<u8>) -> std::io::Result<usize> {
    let mut environ = File::open(format!("/proc/{pid}/environ"))?;
    let mut len = 0;
    loop {
        len += std::io::Read::read(&mut environ, &mut buffer[len..])?;
        if len < buffer.len() {
            return Ok(len);
        }
        buffer.resize(len * 2, 0);
    }
}

/// The fields of `/proc/<pid>/stat` that the scan needs.
struct ProcessStat {
    state: char,
    /// On the way out: it has given up its memory and cannot start another process.
    exiting: bool,
    /// Clock ticks since boot.
    start: u64,
}

impl ProcessStat {
    #[cfg(target_os = "macos")]
    fn read(pid: &str) -> Option<Self> {
        let pid = if pid == "self" {
            std::process::id() as i32
        } else {
            pid.parse().ok()?
        };
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let size = std::mem::size_of_val(&info) as i32;
        // SAFETY: The kernel fills a proc_bsdinfo. Inspect it only after a complete read.
        let info = unsafe {
            if libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            ) != size
            {
                return None;
            }
            info.assume_init()
        };
        // SAFETY: geteuid has no preconditions.
        if info.pbi_uid != unsafe { libc::geteuid() } {
            return None;
        }
        let zombie = info.pbi_status == 5; // Darwin SZOMB
        Some(Self {
            state: if zombie { 'Z' } else { 'R' },
            exiting: zombie,
            start: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn read(pid: &str) -> Option<Self> {
        const PF_EXITING: u64 = 0x4;
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The command name may contain spaces and parentheses; the other fields follow the last one.
        let fields: Vec<&str> = stat.rsplit(')').next()?.split_whitespace().collect();
        Some(Self {
            state: fields.first()?.chars().next()?,
            exiting: fields.get(6)?.parse::<u64>().ok()? & PF_EXITING != 0,
            start: fields.get(19)?.parse().ok()?,
        })
    }
}

/// Kill every live process tagged with `tag` (detached from the process group via
/// `setsid`/`setpgid`) and wait until none remains; returns the PIDs that were found.
fn reap_tagged_survivors(tag: &str, max_wait: Duration) -> Vec<u32> {
    let mut seen: Vec<u32> = Vec::new();
    let deadline = Instant::now() + max_wait;
    let mut scanner = RunTagScanner::new(tag);
    loop {
        let mut scan = scanner.scan();
        let one_exited = scanner.settle(&mut scan);
        if scan.tagged.is_empty() {
            if one_exited && Instant::now() < deadline {
                continue;
            }
            return seen;
        }
        for pid in &scan.tagged {
            if !seen.contains(pid) {
                seen.push(*pid);
            }
            #[cfg(unix)]
            if let Ok(raw) = libc::pid_t::try_from(*pid) {
                // Safety: SIGKILL to a process carrying this run's private tag.
                unsafe {
                    let _ = libc::kill(raw, libc::SIGKILL);
                }
            }
        }
        if Instant::now() >= deadline {
            return seen;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Poll until process group `pgid` has no members (re-sending `SIGKILL`); `true` on success.
fn wait_for_group_exit(pgid: u32, max_wait: Duration) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pgid) else {
            return true;
        };
        if pid <= 0 {
            return true;
        }
        let deadline = Instant::now() + max_wait;
        loop {
            // Safety: signal 0 / SIGKILL addressed to the isolated group created with
            // `process_group(0)` for this run only.
            let rc = unsafe { libc::kill(-pid, 0) };
            if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            unsafe {
                let _ = libc::kill(-pid, libc::SIGKILL);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pgid, max_wait);
        true
    }
}

/// Bounded tail of an aborted window, for `eof_diagnostic` / checkpoint diagnostics.
#[must_use]
pub fn bounded_diagnostic(lines: &[&str]) -> Option<String> {
    let kept: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !l.trim().is_empty())
        .collect();
    if kept.is_empty() {
        return None;
    }
    let start = kept.len().saturating_sub(12);
    let mut text = kept[start..].join("\n");
    if text.len() > MAX_DIAGNOSTIC_BYTES {
        let mut cut = text.len() - MAX_DIAGNOSTIC_BYTES;
        while cut < text.len() && !text.is_char_boundary(cut) {
            cut += 1;
        }
        text = format!("[...]{}", &text[cut..]);
    }
    Some(text)
}

pub const ENV_STATA_BIN: &str = "RUSTATA_STATA_BIN";
pub const DEFAULT_STATA_BIN: &str = "/usr/local/stata19/stata-se";
const MAX_STDOUT_BYTES: usize = 256 * 1024;
/// Minimum legal Stata `set linesize` is 40; command lines shorter than 40 chars never wrap.
const STATA_MIN_LINESIZE: usize = 40;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

const FILE_DRIVER_DO: &str = "__rustata_driver.do";
const FILE_DRIVER_LOG: &str = "__rustata_driver.log";
const FILE_STDERR_LOG: &str = "__rustata_stderr.txt";
const FILE_CASE_DO: &str = "__rustata_case.do";
const FILE_EXPORT_DO: &str = "__rustata_export.do";
const FILE_OBS_JSON: &str = "__rustata_obs.json";
const FILE_OBS_DTA: &str = "__rustata_obs_dataset.dta";
const FILE_OUTER_RC: &str = "__rustata_outer_rc.txt";
const FILE_PREFLIGHT_ERR: &str = "__rustata_preflight_err.txt";

/// Live differential engine backed by a local Stata batch installation (`stata-se -q -b`).
#[derive(Debug, Clone)]
pub struct LocalStataEngine {
    binary: PathBuf,
    label: String,
}

impl LocalStataEngine {
    /// Resolve the local Stata binary from `RUSTATA_STATA_BIN`, `/usr/local/stata19/stata-se`,
    /// or `stata-se` on `PATH`. Fails closed if no executable binary is found.
    pub fn from_env() -> Result<Self, DifferentialError> {
        let binary = Self::resolve_binary()?;
        Self::with_binary(binary)
    }

    /// Construct a `LocalStataEngine` pinned to an explicit Stata binary path.
    /// Fails closed if the binary does not exist or is not a file.
    pub fn with_binary(binary: impl Into<PathBuf>) -> Result<Self, DifferentialError> {
        let binary = binary.into();
        if !binary.is_file() {
            return Err(DifferentialError::EngineFailure {
                engine: "local-stata".to_string(),
                message: format!("Stata binary not found at {}", binary.display()),
            });
        }
        let label = binary
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("stata-se")
            .to_string();
        Ok(Self { binary, label })
    }

    /// Resolve the local Stata binary path according to the precedence contract.
    pub fn resolve_binary() -> Result<PathBuf, DifferentialError> {
        match env::var(ENV_STATA_BIN) {
            Ok(raw) if !raw.trim().is_empty() => {
                let candidate = PathBuf::from(raw.trim());
                if candidate.is_file() {
                    return Ok(candidate);
                }
                return Err(DifferentialError::EngineFailure {
                    engine: "local-stata".to_string(),
                    message: format!(
                        "{ENV_STATA_BIN} points to missing Stata binary {}",
                        candidate.display()
                    ),
                });
            }
            Err(env::VarError::NotUnicode(_)) => {
                return Err(DifferentialError::InvalidEnv {
                    var: ENV_STATA_BIN.to_string(),
                    value: "<non-utf8>".to_string(),
                    expected: "path to local Stata binary".to_string(),
                });
            }
            _ => {}
        }

        let default_path = PathBuf::from(DEFAULT_STATA_BIN);
        if default_path.is_file() {
            return Ok(default_path);
        }

        if let Some(found) = find_in_path("stata-se") {
            return Ok(found);
        }

        Err(DifferentialError::EngineFailure {
            engine: "local-stata".to_string(),
            message: format!(
                "no local Stata binary found (checked {ENV_STATA_BIN}, {DEFAULT_STATA_BIN}, and `stata-se` on PATH)"
            ),
        })
    }

    #[must_use]
    pub fn binary(&self) -> &Path {
        &self.binary
    }
}

impl DifferentialEngine for LocalStataEngine {
    fn name(&self) -> &str {
        &self.label
    }

    fn execute(&self, case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        crate::reject_multi_checkpoint_legacy(case)?;
        let snapshot = VerifiedInputSnapshot::materialize(case)?;
        self.execute_legacy(snapshot.case()).map(|(obs, _)| obs)
    }

    fn execute_run(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        let snapshot = VerifiedInputSnapshot::materialize(case)?;
        let case = snapshot.case();
        if case.multi_checkpoint {
            return self.execute_multi(case);
        }
        let (obs, evidence) = self.execute_legacy(case)?;
        let mut run = CapturedRun::from_single(obs);
        run.confinement = Some(evidence);
        Ok(run)
    }
}

impl LocalStataEngine {
    fn execute_legacy(
        &self,
        case: &DiffCase,
    ) -> Result<(CapturedObservation, ConfinementEvidence), DifferentialError> {
        case.validate().map_err(DifferentialError::InvalidCase)?;
        validate_driver_identifiers(case)?;

        let (before_obs, _after_obs) = case
            .split_at_observation_point()
            .map_err(DifferentialError::InvalidCase)?;

        let sandbox = Sandbox::resolve(&self.label, true)?;
        let mut workdir = Stage::new()?;
        workdir.stage_inputs(case)?;
        workdir.stage_case_reference_ssc(case)?;

        let nonce = next_short_nonce();
        let injected_delimit_cr = script_uses_delimit(&before_obs);

        let export_script = render_export_script(workdir.path(), &nonce, case, 0, false);
        let case_script =
            render_case_script(workdir.path(), &nonce, &before_obs, injected_delimit_cr);
        let driver_script = render_driver_script(workdir.path(), case);

        fs::write(workdir.path().join(FILE_EXPORT_DO), export_script)?;
        fs::write(workdir.path().join(FILE_CASE_DO), case_script)?;
        fs::write(workdir.path().join(FILE_DRIVER_DO), driver_script)?;

        let (exit_status, stderr_text) = run_stata_batch(
            &self.binary,
            &workdir,
            &sandbox,
            case.timeout_secs,
            &self.label,
        )?;
        let evidence = workdir.evidence(&sandbox, None, None);

        let log_path = workdir.path().join(FILE_DRIVER_LOG);
        let log_bytes = read_stage_file(workdir.path(), FILE_DRIVER_LOG, &self.label)?;
        let log_text = log_bytes
            .as_deref()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();

        // Check preflight add-on error first so missing add-on diagnostics are explicit.
        if let Some(reason) = read_stage_file(workdir.path(), FILE_PREFLIGHT_ERR, &self.label)? {
            let reason = String::from_utf8_lossy(&reason);
            return Err(DifferentialError::EngineFailure {
                engine: self.label.clone(),
                message: format!("preflight failed: {}", reason.trim()),
            });
        }

        if !exit_status.success() {
            return Err(DifferentialError::EngineFailure {
                engine: self.label.clone(),
                message: format!(
                    "Stata batch process exited with status {exit_status} (stderr_bytes={}, log_bytes={}, log_lines={})",
                    stderr_text.len(),
                    log_text.len(),
                    log_text.lines().count()
                ),
            });
        }

        if case.compare_stdout && log_bytes.is_none() {
            return Err(DifferentialError::EngineFailure {
                engine: self.label.clone(),
                message: format!(
                    "compare_stdout enabled but Stata batch log {} is missing",
                    log_path.display()
                ),
            });
        }

        let obs = parse_captured_artifacts(
            workdir.path(),
            &nonce,
            case,
            &log_text,
            injected_delimit_cr,
            &self.label,
        )?;
        Ok((obs, evidence))
    }

    /// Multi-checkpoint run: every checkpoint exports its own sidecar/`.dta`/output copies with
    /// a per-checkpoint nonce, `_rc` and `#delimit` state are restored between segments, the EOF
    /// suffix runs, and a final EOF marker proves end-of-file completion.
    fn execute_multi(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        case.validate().map_err(DifferentialError::InvalidCase)?;
        validate_driver_identifiers(case)?;
        let plan = case
            .checkpoint_segments()
            .map_err(DifferentialError::InvalidCase)?;

        let sandbox = Sandbox::resolve(&self.label, true)?;
        let mut stage = Stage::new()?;
        stage.stage_inputs(case)?;
        stage.stage_case_reference_ssc(case)?;
        let workdir = stage.path();

        let layouts = analyze_segments(&plan);
        let nonces: Vec<String> = (0..plan.segments.len())
            .map(|_| next_short_nonce())
            .collect();
        let eof_nonce = next_short_nonce();

        for (k, nonce) in nonces.iter().enumerate() {
            fs::write(
                workdir.join(export_do_filename(k)),
                render_export_script(workdir, nonce, case, k, true),
            )?;
        }
        fs::write(
            workdir.join(FILE_CASE_DO),
            render_multi_case_script(workdir, &plan, &layouts, &nonces, &eof_nonce),
        )?;
        fs::write(
            workdir.join(FILE_DRIVER_DO),
            render_driver_script(workdir, case),
        )?;

        // Checkpoint outputs are captured HOST-side while Stata waits at each checkpoint (see
        // `render_export_script`): read descriptor-relative from the stage with `O_NOFOLLOW`,
        // never copied by Stata through a possibly symlinked path.
        let mut capture = CheckpointOutputCapture::new(&nonces, &case.capture_output_files);
        let (exit_status, stderr_text) = run_stata_batch_with_hook(
            &self.binary,
            &stage,
            &sandbox,
            case.timeout_secs,
            &self.label,
            &mut || capture.poll(workdir),
        )?;
        let log_text = read_stage_file(workdir, FILE_DRIVER_LOG, &self.label)?
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();

        if let Some(reason) = read_stage_file(workdir, FILE_PREFLIGHT_ERR, &self.label)? {
            let reason = String::from_utf8_lossy(&reason);
            return Err(DifferentialError::EngineFailure {
                engine: self.label.clone(),
                message: format!("preflight failed: {}", reason.trim()),
            });
        }
        if !exit_status.success() {
            return Err(DifferentialError::EngineFailure {
                engine: self.label.clone(),
                message: format!(
                    "Stata batch process exited with status {exit_status} (stderr_bytes={}, log_lines={})",
                    stderr_text.len(),
                    log_text.lines().count()
                ),
            });
        }
        let outer_rc = read_stage_file(workdir, FILE_OUTER_RC, &self.label)?
            .and_then(|b| String::from_utf8_lossy(&b).trim().parse::<i32>().ok())
            .ok_or_else(|| DifferentialError::EngineFailure {
                engine: self.label.clone(),
                message: "missing or unparseable outer rc file".to_string(),
            })?;

        let log_lines: Vec<&str> = log_text
            .split('\n')
            .map(|l| l.trim_end_matches('\r'))
            .collect();
        let mut checkpoints = Vec::with_capacity(nonces.len());
        for (k, nonce) in nonces.iter().enumerate() {
            if read_stage_file(workdir, &done_marker_filename(nonce), &self.label)?.is_some() {
                checkpoints.push(parse_multi_checkpoint(
                    workdir,
                    k,
                    nonce,
                    case,
                    &plan.segments[k],
                    &layouts[k],
                    &log_text,
                    capture.outputs(k),
                    &self.label,
                )?);
                continue;
            }
            let end_marker = format!("__RSE_{nonce}__");
            if log_lines.iter().any(|line| *line == end_marker) {
                return Err(DifferentialError::EngineFailure {
                    engine: self.label.clone(),
                    message: format!(
                        "checkpoint {k} reached its end marker but its export did not complete (outer_rc={outer_rc})"
                    ),
                });
            }
            let mut unreached = CapturedObservation::empty_completed(outer_rc);
            unreached.completed = false;
            checkpoints.push(unreached);
        }

        let eof_marker_ok =
            read_stage_file(workdir, &eof_marker_filename(&eof_nonce), &self.label)?
                .is_some_and(|content| String::from_utf8_lossy(&content).trim() == eof_nonce);
        let eof_completed = eof_marker_ok && outer_rc == 0;
        // The diagnostic is persisted into `CapturedRun` (and run goldens): never a host path.
        let eof_diagnostic = if eof_completed {
            None
        } else {
            eof_window_diagnostic(&log_lines, &nonces, &eof_nonce, workdir)
        };

        Ok(CapturedRun {
            checkpoints,
            eof_rc: outer_rc,
            eof_completed,
            eof_diagnostic,
            execution_trace: Vec::new(),
            confinement: Some(stage.evidence(&sandbox, None, None)),
        })
    }
}

/// `#delimit` / `capture` layout of one segment of a [`CheckpointPlan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SegmentLayout {
    /// `#delimit ;` carries over into this segment from earlier ones.
    pub starts_semicolon: bool,
    /// `#delimit ;` is still in effect at the end of this segment.
    pub ends_semicolon: bool,
    /// The harness injects `#delimit cr` after this segment (legacy rule + carried state).
    pub inject_delimit_cr: bool,
    /// The segment's final logical statement has a `capture` prefix.
    pub capture_terminal: bool,
}

/// Layouts for every checkpoint segment followed by the EOF suffix.
pub(crate) fn analyze_segments(plan: &CheckpointPlan) -> Vec<SegmentLayout> {
    let mut semi = false;
    plan.segments
        .iter()
        .chain(std::iter::once(&plan.suffix))
        .map(|segment| {
            let starts_semicolon = semi;
            let ends_semicolon = delimit_state_after(segment, starts_semicolon);
            semi = ends_semicolon;
            let analyzed = if starts_semicolon {
                format!("#delimit ;\n{segment}")
            } else {
                segment.clone()
            };
            SegmentLayout {
                starts_semicolon,
                ends_semicolon,
                inject_delimit_cr: starts_semicolon || script_uses_delimit(segment),
                capture_terminal: last_statement_uses_capture(&analyzed),
            }
        })
        .collect()
}

fn delimit_state_after(script: &str, start_semicolon: bool) -> bool {
    let mut semi = start_semicolon;
    for line in script.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix('#') else {
            continue;
        };
        let rest = rest.trim_start();
        let word_len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let word = rest[..word_len].to_ascii_lowercase();
        if word.is_empty() || !"delimit".starts_with(word.as_str()) {
            continue;
        }
        let arg = rest[word_len..].trim().to_ascii_lowercase();
        if arg.starts_with(';') {
            semi = true;
        } else if arg.starts_with("cr") {
            semi = false;
        }
    }
    semi
}

fn export_do_filename(k: usize) -> String {
    if k == 0 {
        FILE_EXPORT_DO.to_string()
    } else {
        format!("__rustata_export_{k}.do")
    }
}

fn obs_json_filename(k: usize) -> String {
    if k == 0 {
        FILE_OBS_JSON.to_string()
    } else {
        format!("__rustata_obs_{k}.json")
    }
}

fn obs_dta_filename(k: usize) -> String {
    if k == 0 {
        FILE_OBS_DTA.to_string()
    } else {
        format!("__rustata_obs_dataset_{k}.dta")
    }
}

/// Request marker written by Stata at a checkpoint (it then waits for the acknowledgement).
#[must_use]
pub fn capture_request_filename(nonce: &str) -> String {
    format!("__rustata_capreq_{nonce}.req")
}

/// Acknowledgement written by the harness after it captured a checkpoint's outputs.
#[must_use]
pub fn capture_ack_filename(nonce: &str) -> String {
    format!("__rustata_capack_{nonce}.ok")
}

/// Host-side captured outputs of one checkpoint: relative path -> bytes (`None` when absent;
/// `Err` when refused: a symlink, a non-regular file or an escaping path).
pub type CapturedOutputs = BTreeMap<String, Result<Option<Vec<u8>>, String>>;

/// Capture every declared output file of `case` from the stage HOST-side: each path is walked
/// from the trusted stage directory descriptor with `openat` + `O_NOFOLLOW` (a symlink, a
/// non-regular file or an escaping path is an error; an absent file is `None`).
pub fn capture_stage_outputs(stage: &Path, capture_output_files: &[String]) -> CapturedOutputs {
    capture_output_files
        .iter()
        .map(|rel| {
            let read = validate_relative_fixture_path(rel)
                .and_then(|()| validate_capture_output_path(rel))
                .and_then(|()| read_stage_output(stage, rel).map_err(|err| err.to_string()));
            (rel.clone(), read)
        })
        .collect()
}

/// Host-side capture of multi-checkpoint outputs (driven from the run's poll loop).
struct CheckpointOutputCapture<'a> {
    nonces: &'a [String],
    files: &'a [String],
    captured: BTreeMap<usize, CapturedOutputs>,
    empty: CapturedOutputs,
}

impl<'a> CheckpointOutputCapture<'a> {
    fn new(nonces: &'a [String], files: &'a [String]) -> Self {
        Self {
            nonces,
            files,
            captured: BTreeMap::new(),
            empty: BTreeMap::new(),
        }
    }

    /// Serve every pending capture request: capture the outputs, then acknowledge.
    fn poll(&mut self, stage: &Path) -> Result<(), DifferentialError> {
        if self.files.is_empty() {
            return Ok(());
        }
        for (k, nonce) in self.nonces.iter().enumerate() {
            if self.captured.contains_key(&k) {
                continue;
            }
            let request = match read_stage_output(stage, &capture_request_filename(nonce)) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(err) => {
                    return Err(DifferentialError::EngineFailure {
                        engine: "local-stata".to_string(),
                        message: format!("unsafe checkpoint {k} capture request: {err}"),
                    });
                }
            };
            if String::from_utf8_lossy(&request).trim() != nonce {
                // Partially written request: retry on the next poll.
                continue;
            }
            self.captured
                .insert(k, capture_stage_outputs(stage, self.files));
            safe_fs::write_beneath(stage, &capture_ack_filename(nonce), b"ok\n", 0o644)?;
        }
        Ok(())
    }

    /// Outputs captured at checkpoint `k` (`None` when its request was never served; a case
    /// without declared outputs never issues a request).
    fn outputs(&self, k: usize) -> Option<&CapturedOutputs> {
        if self.files.is_empty() {
            return Some(&self.empty);
        }
        self.captured.get(&k)
    }
}

#[must_use]
pub fn eof_marker_filename(nonce: &str) -> String {
    format!("__rustata_eof_{nonce}.ok")
}

fn render_multi_case_script(
    workdir: &Path,
    plan: &CheckpointPlan,
    layouts: &[SegmentLayout],
    nonces: &[String],
    eof_nonce: &str,
) -> String {
    let mut s = String::new();
    let open_segment = |s: &mut String, layout: &SegmentLayout, nonce: &str, body: &str| {
        if layout.starts_semicolon {
            s.push_str("#delimit ;\n");
            s.push_str(&format!("qui noi di \"__RSB_{nonce}__\";\n"));
        } else {
            s.push_str(&format!("qui noi di \"__RSB_{nonce}__\"\n"));
        }
        s.push_str(body);
        if !body.is_empty() && !body.ends_with('\n') {
            s.push('\n');
        }
        if layout.inject_delimit_cr {
            s.push_str("#delimit cr\n");
        }
    };
    for (k, (segment, nonce)) in plan.segments.iter().zip(nonces).enumerate() {
        let layout = &layouts[k];
        open_segment(&mut s, layout, nonce, segment);
        if layout.capture_terminal {
            s.push_str("local __rustata_obs_rc = _rc\n");
        } else {
            s.push_str("local __rustata_obs_rc = 0\n");
        }
        s.push_str("local __rustata_true_rc = _rc\n");
        s.push_str(&format!("qui noi di \"__RSE_{nonce}__\"\n"));
        let export_path = stata_path_str(&workdir.join(export_do_filename(k)));
        s.push_str(&format!(
            "quietly do \"{export_path}\" `__rustata_obs_rc'\n"
        ));
        // Restore the segment's `_rc` so the next segment observes the same state as Stata
        // running the script without checkpoints.
        s.push_str("capture error `__rustata_true_rc'\n");
    }
    let suffix_layout = &layouts[plan.segments.len()];
    open_segment(&mut s, suffix_layout, eof_nonce, &plan.suffix);
    let eof_path = stata_path_str(&workdir.join(eof_marker_filename(eof_nonce)));
    s.push_str(&format!(
        "quietly mata: __eof_fh = fopen({}, \"w\"); fwrite(__eof_fh, {} + char(10)); fclose(__eof_fh)\n",
        mata_string_literal(&eof_path),
        mata_string_literal(eof_nonce)
    ));
    s
}

/// Diagnostic for an aborted run: the bounded tail of the last segment window that began.
/// The `eof_diagnostic` of an aborted run: the bounded abort window with every stage path
/// (host stage directory, canonical or not) normalized to [`STAGE_PATH_PLACEHOLDER`], so the
/// persisted diagnostic never carries a host path.
fn eof_window_diagnostic(
    log_lines: &[&str],
    nonces: &[String],
    eof_nonce: &str,
    workdir: &Path,
) -> Option<String> {
    abort_window_diagnostic(log_lines, nonces, eof_nonce)
        .map(|diagnostic| normalize_stage_paths(&diagnostic, workdir))
}

fn abort_window_diagnostic(
    log_lines: &[&str],
    nonces: &[String],
    eof_nonce: &str,
) -> Option<String> {
    let begin_markers: Vec<String> = nonces
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(eof_nonce))
        .map(|n| format!("__RSB_{n}__"))
        .collect();
    let start = log_lines
        .iter()
        .rposition(|line| begin_markers.iter().any(|m| m == line))?;
    let window = &log_lines[start + 1..];
    let end = window
        .iter()
        .position(|line| line.starts_with(". local __rustata_outer_rc"))
        .unwrap_or(window.len());
    bounded_diagnostic(&window[..end])
}

#[allow(clippy::too_many_arguments)]
fn parse_multi_checkpoint(
    workdir: &Path,
    k: usize,
    nonce: &str,
    case: &DiffCase,
    segment: &str,
    layout: &SegmentLayout,
    log_text: &str,
    captured_outputs: Option<&CapturedOutputs>,
    engine_name: &str,
) -> Result<CapturedObservation, DifferentialError> {
    let fail = |message: String| DifferentialError::EngineFailure {
        engine: engine_name.to_string(),
        message: format!("checkpoint {k}: {message}"),
    };
    let marker = read_stage_file(workdir, &done_marker_filename(nonce), engine_name)?
        .ok_or_else(|| fail("missing completion marker".to_string()))?;
    let marker = String::from_utf8_lossy(&marker);
    if marker.trim() != nonce {
        return Err(fail(format!(
            "corrupt completion marker (expected nonce {nonce:?}, found {:?})",
            marker.trim()
        )));
    }
    let raw = read_stage_file(workdir, &obs_json_filename(k), engine_name)?
        .ok_or_else(|| fail("missing observation JSON sidecar".to_string()))?;
    let sidecar: RawSidecarObservation = serde_json::from_slice(&raw)
        .map_err(|err| fail(format!("malformed observation JSON: {err}")))?;
    for (name, matrix) in &sidecar.matrices {
        matrix
            .validate_shape()
            .map_err(|msg| fail(format!("invalid captured matrix {name:?}: {msg}")))?;
    }
    let dataset = if case.compare_dataset {
        let bytes = read_stage_file(workdir, &obs_dta_filename(k), engine_name)?
            .ok_or_else(|| fail("compare_dataset enabled but .dta export missing".to_string()))?;
        Some(decode_dta_bytes(&bytes)?)
    } else {
        None
    };
    let captured = captured_outputs
        .ok_or_else(|| fail("checkpoint outputs were never captured host-side".to_string()))?;
    let mut output_files = BTreeMap::new();
    for rel_path in &case.capture_output_files {
        match captured.get(rel_path) {
            Some(Ok(Some(bytes))) => {
                output_files.insert(rel_path.clone(), bytes.clone());
            }
            Some(Ok(None)) => {}
            Some(Err(err)) => {
                return Err(fail(format!("unsafe output artifact {rel_path:?}: {err}")));
            }
            None => {
                return Err(fail(format!(
                    "output artifact {rel_path:?} was never captured host-side"
                )));
            }
        }
    }
    let matching_source = if layout.starts_semicolon {
        format!("#delimit ;\n{segment}")
    } else {
        segment.to_string()
    };
    let stdout = extract_stdout_from_log(
        log_text,
        nonce,
        &matching_source,
        &case.input_files,
        layout.inject_delimit_cr,
        case.compare_stdout,
        engine_name,
    )?;
    let stdout = normalize_stage_paths(&stdout, workdir);
    Ok(CapturedObservation {
        observed_rc: sidecar.observed_rc,
        scalars: sidecar.scalars,
        matrices: sidecar.matrices,
        sample: if case.require_sample {
            sidecar.sample
        } else {
            None
        },
        dataset,
        stdout,
        output_files,
        completed: true,
    })
}

/// Fail-closed parser for the artifacts produced by `LocalStataEngine`.
///
/// Exposed publicly so integration tests can verify fail-closed rejection on missing or
/// corrupt completion markers, missing JSON sidecars, missing `.dta` exports, missing
/// stdout capture markers, or missing declared output files.
///
/// This is a SINGLE-observation parser: the case must pass `DiffCase::validate` and declare
/// exactly one checkpoint (a multi-checkpoint case, or any script with more than one
/// observation marker, is rejected). Every artifact is read descriptor-relative from `workdir`
/// with `O_NOFOLLOW` (a symlinked sidecar / marker / export is an error).
pub fn parse_captured_artifacts(
    workdir: &Path,
    nonce: &str,
    case: &DiffCase,
    log_text: &str,
    injected_delimit_cr: bool,
    engine_name: &str,
) -> Result<CapturedObservation, DifferentialError> {
    case.validate().map_err(DifferentialError::InvalidCase)?;
    crate::reject_multi_checkpoint_legacy(case)?;
    let checkpoints = case
        .expected_checkpoint_count()
        .map_err(DifferentialError::InvalidCase)?;
    if checkpoints != 1 {
        return Err(DifferentialError::InvalidCase(format!(
            "case {:?} declares {checkpoints} observation markers; the single-observation artifact parser requires exactly one",
            case.case_id
        )));
    }
    let outer_rc_path = workdir.join(FILE_OUTER_RC);
    let outer_rc: Option<i32> = read_stage_file(workdir, FILE_OUTER_RC, engine_name)?
        .and_then(|b| String::from_utf8_lossy(&b).trim().parse::<i32>().ok());

    let done_name = done_marker_filename(nonce);
    let done_path = workdir.join(&done_name);
    let Some(marker_bytes) = read_stage_file(workdir, &done_name, engine_name)? else {
        return Err(DifferentialError::EngineFailure {
            engine: engine_name.to_string(),
            message: format!(
                "missing terminal completion marker {} (outer_rc={outer_rc:?}, log_bytes={}, log_lines={})",
                done_path.display(),
                log_text.len(),
                log_text.lines().count()
            ),
        });
    };

    let marker_content = String::from_utf8_lossy(&marker_bytes);
    if marker_content.trim() != nonce {
        return Err(DifferentialError::EngineFailure {
            engine: engine_name.to_string(),
            message: format!(
                "corrupt terminal completion marker {}: expected nonce {nonce:?}, found {:?}",
                done_path.display(),
                marker_content.trim()
            ),
        });
    }

    match outer_rc {
        Some(0) => {}
        Some(code) => {
            return Err(DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!(
                    "outer do-file exited with non-zero rc={code} (log_bytes={}, log_lines={})",
                    log_text.len(),
                    log_text.lines().count()
                ),
            });
        }
        None => {
            return Err(DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!(
                    "missing or unparseable outer rc file {}",
                    outer_rc_path.display()
                ),
            });
        }
    }

    let obs_json_path = workdir.join(FILE_OBS_JSON);
    let Some(obs_json_raw) = read_stage_file(workdir, FILE_OBS_JSON, engine_name)? else {
        return Err(DifferentialError::EngineFailure {
            engine: engine_name.to_string(),
            message: format!(
                "missing observation JSON sidecar {}",
                obs_json_path.display()
            ),
        });
    };
    let raw_sidecar: RawSidecarObservation =
        serde_json::from_slice(&obs_json_raw).map_err(|err| DifferentialError::EngineFailure {
            engine: engine_name.to_string(),
            message: format!(
                "malformed observation JSON in {}: {err}",
                obs_json_path.display()
            ),
        })?;

    for (name, matrix) in &raw_sidecar.matrices {
        matrix
            .validate_shape()
            .map_err(|msg| DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!("invalid captured matrix {name:?}: {msg}"),
            })?;
    }

    let dataset = if case.compare_dataset {
        let dta_path = workdir.join(FILE_OBS_DTA);
        let Some(bytes) = read_stage_file(workdir, FILE_OBS_DTA, engine_name)? else {
            return Err(DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!(
                    "compare_dataset enabled but missing .dta artifact {}",
                    dta_path.display()
                ),
            });
        };
        Some(decode_dta_bytes(&bytes)?)
    } else {
        None
    };

    let mut output_files = BTreeMap::new();
    for rel_path in &case.capture_output_files {
        validate_relative_fixture_path(rel_path).map_err(DifferentialError::InvalidCase)?;
        validate_capture_output_path(rel_path).map_err(DifferentialError::InvalidCase)?;
        let read = read_stage_output(workdir, rel_path).map_err(|err| {
            DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!("unsafe output artifact {rel_path:?}: {err}"),
            }
        })?;
        if let Some(bytes) = read {
            output_files.insert(rel_path.clone(), bytes);
        } else if case.expected_rc == 0 {
            return Err(DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!(
                    "expected output artifact {rel_path:?} missing from {}",
                    workdir.display()
                ),
            });
        }
    }

    let (before_obs, _) = case
        .split_at_observation_point()
        .map_err(DifferentialError::InvalidCase)?;
    let stdout = extract_stdout_from_log(
        log_text,
        nonce,
        &before_obs,
        &case.input_files,
        injected_delimit_cr,
        case.compare_stdout,
        engine_name,
    )?;
    let stdout = normalize_stage_paths(&stdout, workdir);

    Ok(CapturedObservation {
        observed_rc: raw_sidecar.observed_rc,
        scalars: raw_sidecar.scalars,
        matrices: raw_sidecar.matrices,
        sample: if case.require_sample {
            raw_sidecar.sample
        } else {
            None
        },
        dataset,
        stdout,
        output_files,
        completed: true,
    })
}

/// Read engine artifact `name` beneath `stage` descriptor-relative with `O_NOFOLLOW`
/// (`Ok(None)` when absent; a symlink / non-regular file / escape is an engine failure).
fn read_stage_file(
    stage: &Path,
    name: &str,
    engine_name: &str,
) -> Result<Option<Vec<u8>>, DifferentialError> {
    read_stage_output(stage, name).map_err(|err| DifferentialError::EngineFailure {
        engine: engine_name.to_string(),
        message: format!("unsafe engine artifact {name:?}: {err}"),
    })
}

/// Decode `.dta` bytes (already read symlink-free) through a private temporary file.
fn decode_dta_bytes(bytes: &[u8]) -> Result<DatasetSnapshot, DifferentialError> {
    let tmp = tempfile::Builder::new()
        .prefix("rustata-obs-")
        .suffix(".dta")
        .tempfile()?;
    fs::write(tmp.path(), bytes)?;
    read_dta_snapshot(tmp.path())
}

#[derive(Debug, Deserialize)]
struct RawSidecarObservation {
    observed_rc: i32,
    scalars: BTreeMap<String, ScalarValue>,
    matrices: BTreeMap<String, StripedMatrix>,
    sample: Option<Vec<bool>>,
}

#[must_use]
pub fn done_marker_filename(nonce: &str) -> String {
    format!("__rustata_done_{nonce}.ok")
}

/// Short 8-hex-char unique nonce so stdout markers (`__RSB_<8hex>__` / `__RSE_<8hex>__`, 16 chars)
/// and `qui noi di "__RSB_<8hex>__"` (29 chars) can never wrap even at Stata's minimum
/// `set linesize 40`.
fn next_short_nonce() -> String {
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mixed = (u64::from(std::process::id()).wrapping_mul(0x9E37_79B9))
        ^ nanos.rotate_left(17)
        ^ seq.wrapping_mul(0x517C_C1B7);
    format!("{:08x}", (mixed ^ (mixed >> 32)) as u32)
}

fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn validate_driver_identifiers(case: &DiffCase) -> Result<(), DifferentialError> {
    for addon in &case.required_addons {
        if addon.is_empty()
            || !addon
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Err(DifferentialError::InvalidCase(format!(
                "invalid required_addon name {addon:?}"
            )));
        }
    }
    for key in &case.captured_scalars() {
        let inner = extract_scalar_inner(key).ok_or_else(|| {
            DifferentialError::InvalidCase(format!(
                "required scalar {key:?} must be r(...), e(...), s(...), or scalar(...)"
            ))
        })?;
        if !is_safe_stata_ident(inner) {
            return Err(DifferentialError::InvalidCase(format!(
                "required scalar {key:?} contains unsafe identifier {inner:?}"
            )));
        }
    }
    for name in &case.captured_matrices() {
        let inner = name
            .strip_prefix("e(")
            .or_else(|| name.strip_prefix("r("))
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(name.as_str());
        if !is_safe_stata_ident(inner) {
            return Err(DifferentialError::InvalidCase(format!(
                "required matrix {name:?} contains unsafe identifier {inner:?}"
            )));
        }
    }
    Ok(())
}

fn extract_scalar_inner(key: &str) -> Option<&str> {
    key.strip_prefix("r(")
        .or_else(|| key.strip_prefix("e("))
        .or_else(|| key.strip_prefix("s("))
        .or_else(|| key.strip_prefix("scalar("))
        .and_then(|s| s.strip_suffix(')'))
}

fn is_safe_stata_ident(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn script_uses_delimit(script: &str) -> bool {
    script.lines().any(|line| {
        let trimmed = line.trim_start().to_ascii_lowercase();
        trimmed.starts_with("#d")
    })
}

fn stata_path_str(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn mata_string_literal(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\" + char(34) + \""),
            '\\' => out.push_str("\" + char(92) + \""),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn render_driver_script(workdir: &Path, case: &DiffCase) -> String {
    let mut s = String::new();
    s.push_str("set more off\n");
    s.push_str("set linesize 255\n");

    let preflight_err = stata_path_str(&workdir.join(FILE_PREFLIGHT_ERR));
    for addon in &case.required_addons {
        s.push_str("quietly {\n");
        s.push_str(&format!("    capture require {addon}\n"));
        s.push_str("    if _rc != 0 {\n");
        s.push_str("        local __rustata_pf_rc = _rc\n");
        s.push_str(&format!(
            "        mata: __pf_fh = fopen({}, \"w\"); fwrite(__pf_fh, {} + sprintf(\" (rc=%g)\\n\", strtoreal(st_local(\"__rustata_pf_rc\")))); fclose(__pf_fh)\n",
            mata_string_literal(&preflight_err),
            mata_string_literal(&format!("missing required Stata dependency package `{addon}`"))
        ));
        s.push_str("        exit 601\n");
        s.push_str("    }\n");
        s.push_str("}\n");
    }

    // Reset _rc to 0 before running the case script.
    s.push_str("capture version\n");
    let case_path = stata_path_str(&workdir.join(FILE_CASE_DO));
    s.push_str(&format!("capture noisily do \"{case_path}\"\n"));
    s.push_str("local __rustata_outer_rc = _rc\n");
    let outer_rc_path = stata_path_str(&workdir.join(FILE_OUTER_RC));
    s.push_str(&format!(
        "quietly mata: __orc_fh = fopen({}, \"w\"); fwrite(__orc_fh, sprintf(\"%g\\n\", strtoreal(st_local(\"__rustata_outer_rc\")))); fclose(__orc_fh)\n",
        mata_string_literal(&outer_rc_path)
    ));
    s
}

fn render_case_script(
    workdir: &Path,
    nonce: &str,
    before_obs: &str,
    injected_delimit_cr: bool,
) -> String {
    let mut s = String::new();
    // Both `qui noi di "__RSB_<8hex>__"` and `qui noi di "__RSE_<8hex>__"` are 29 chars (< 40),
    // so neither command nor output wraps even under `set linesize 40`.
    s.push_str(&format!("qui noi di \"__RSB_{nonce}__\"\n"));
    s.push_str(before_obs);
    if !before_obs.is_empty() && !before_obs.ends_with('\n') {
        s.push('\n');
    }
    if injected_delimit_cr {
        s.push_str("#delimit cr\n");
    }
    // Capture _rc immediately when the script ends with an explicit `capture` statement;
    // otherwise a normal completion reaching the observation marker succeeded with rc=0
    // (avoiding Stata .ado commands like `reghdfe`/`areg_p` leaking private internal `capture` _rc).
    if last_statement_uses_capture(before_obs) {
        s.push_str("local __rustata_obs_rc = _rc\n");
    } else {
        s.push_str("local __rustata_obs_rc = 0\n");
    }
    s.push_str(&format!("qui noi di \"__RSE_{nonce}__\"\n"));
    let export_path = stata_path_str(&workdir.join(FILE_EXPORT_DO));
    s.push_str(&format!(
        "quietly do \"{export_path}\" `__rustata_obs_rc'\n"
    ));
    s
}

/// Returns `true` if the final non-empty, non-comment logical statement in `script` has a
/// `capture` prefix (joining `///` continuations and respecting `#delimit ;` / `#delimit cr`
/// and block/line comments so multi-line `capture ... ///` statements are recognized).
pub(crate) fn last_statement_uses_capture(script: &str) -> bool {
    let Some(stmt) = extract_last_logical_statement(script) else {
        return false;
    };
    let cleaned = stmt.trim_end_matches(';').trim();
    for tok in cleaned.split_whitespace().take(4) {
        let lower = tok.trim_end_matches(':').to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "cap" | "capt" | "captu" | "captur" | "capture"
        ) {
            return true;
        }
        if !matches!(
            lower.as_str(),
            "qui"
                | "quie"
                | "quiet"
                | "quietl"
                | "quietly"
                | "n"
                | "no"
                | "noi"
                | "nois"
                | "noisi"
                | "noisil"
                | "noisily"
        ) {
            break;
        }
    }
    false
}

fn extract_last_logical_statement(script: &str) -> Option<String> {
    let mut delimit_semi = false;
    let mut in_block_comment = false;
    let mut current = String::new();
    let mut last_stmt: Option<String> = None;

    for raw_line in script.lines() {
        // Strip block comments, `//` line comments, and detect `///` line continuation outside quotes.
        let mut line_buf = String::with_capacity(raw_line.len());
        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        let mut in_double = false;
        let mut continued = false;

        while i < bytes.len() {
            if in_block_comment {
                if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if !in_double {
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    in_block_comment = true;
                    i += 2;
                    continue;
                }
                if i + 2 < bytes.len()
                    && bytes[i] == b'/'
                    && bytes[i + 1] == b'/'
                    && bytes[i + 2] == b'/'
                    && (i == 0 || bytes[i - 1].is_ascii_whitespace())
                {
                    continued = true;
                    break;
                }
                if i + 1 < bytes.len()
                    && bytes[i] == b'/'
                    && bytes[i + 1] == b'/'
                    && (i == 0 || bytes[i - 1].is_ascii_whitespace())
                {
                    break;
                }
            }
            if bytes[i] == b'"' {
                in_double = !in_double;
            }
            let ch = raw_line[i..].chars().next().unwrap();
            line_buf.push(ch);
            i += ch.len_utf8();
        }

        let trimmed = line_buf.trim();
        if current.trim().is_empty() {
            if trimmed.is_empty() || trimmed.starts_with('*') {
                if !continued {
                    current.clear();
                }
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix('#') {
                let lower = rest.trim().to_ascii_lowercase();
                if let Some(after) = lower.strip_prefix("delimit") {
                    let arg = after.trim();
                    if arg == ";" {
                        delimit_semi = true;
                    } else if arg == "cr" {
                        delimit_semi = false;
                    }
                }
                current.clear();
                continue;
            }
        }

        if !trimmed.is_empty() {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(trimmed);
        }

        if continued {
            continue;
        }

        if delimit_semi {
            // Split completed semicolon-delimited statements outside quotes.
            let mut stmt_start = 0usize;
            let mut in_q = false;
            let buf_bytes = current.as_bytes();
            let mut last_semi = None;
            for (idx, &b) in buf_bytes.iter().enumerate() {
                if b == b'"' {
                    in_q = !in_q;
                } else if b == b';' && !in_q {
                    let piece = current[stmt_start..idx].trim();
                    if !piece.is_empty() && !piece.starts_with('*') && !piece.starts_with('#') {
                        last_stmt = Some(piece.to_string());
                    }
                    stmt_start = idx + 1;
                    last_semi = Some(idx);
                }
            }
            if let Some(ls) = last_semi {
                current = current[ls + 1..].trim_start().to_string();
            }
        } else {
            let piece = current.trim();
            if !piece.is_empty() && !piece.starts_with('*') && !piece.starts_with('#') {
                last_stmt = Some(piece.to_string());
            }
            current.clear();
        }
    }

    let rem = current.trim();
    if !rem.is_empty() && !rem.starts_with('*') && !rem.starts_with('#') {
        last_stmt = Some(rem.to_string());
    }
    last_stmt
}

/// Render checkpoint `k`'s export do-file. Checkpoint 0 keeps the legacy artifact names; later
/// checkpoints use `_k`-suffixed artifacts and `__r{k}_`-prefixed Mata functions (Mata functions
/// cannot be redefined within one Stata session). With `copy_outputs`, declared output files are
/// snapshotted at the checkpoint (`__rustata_ckpt{k}_out{i}`).
fn render_export_script(
    workdir: &Path,
    nonce: &str,
    case: &DiffCase,
    k: usize,
    copy_outputs: bool,
) -> String {
    let obs_json_path = stata_path_str(&workdir.join(obs_json_filename(k)));
    let obs_dta_path = stata_path_str(&workdir.join(obs_dta_filename(k)));
    let done_path = stata_path_str(&workdir.join(done_marker_filename(nonce)));

    let mut s = String::new();
    s.push_str("args __rustata_obs_rc_arg\n");
    s.push_str("mata:\n");
    s.push_str(
        r#"
string scalar __r_jstr(string scalar s)
{
    real rowvector bytes
    real scalar i, n, b
    string scalar out
    bytes = ascii(s)
    n = cols(bytes)
    out = char(34)
    for (i = 1; i <= n; i++) {
        b = bytes[i]
        if (b == 34) out = out + char(92) + char(34)
        else if (b == 92) out = out + char(92) + char(92)
        else if (b == 8) out = out + char(92) + "b"
        else if (b == 12) out = out + char(92) + "f"
        else if (b == 10) out = out + char(92) + "n"
        else if (b == 13) out = out + char(92) + "r"
        else if (b == 9) out = out + char(92) + "t"
        else if (b < 32) out = out + sprintf("%su%04x", char(92), b)
        else out = out + char(b)
    }
    return(out + char(34))
}

string scalar __r_mtag(real scalar v)
{
    if (v == .) return(".")
    if (v == .a) return(".a")
    if (v == .b) return(".b")
    if (v == .c) return(".c")
    if (v == .d) return(".d")
    if (v == .e) return(".e")
    if (v == .f) return(".f")
    if (v == .g) return(".g")
    if (v == .h) return(".h")
    if (v == .i) return(".i")
    if (v == .j) return(".j")
    if (v == .k) return(".k")
    if (v == .l) return(".l")
    if (v == .m) return(".m")
    if (v == .n) return(".n")
    if (v == .o) return(".o")
    if (v == .p) return(".p")
    if (v == .q) return(".q")
    if (v == .r) return(".r")
    if (v == .s) return(".s")
    if (v == .t) return(".t")
    if (v == .u) return(".u")
    if (v == .v) return(".v")
    if (v == .w) return(".w")
    if (v == .x) return(".x")
    if (v == .y) return(".y")
    if (v == .z) return(".z")
    return(".")
}

string scalar __r_jnum(real scalar v)
{
    string scalar txt
    txt = strtrim(sprintf("%24.17g", v))
    if (substr(txt, 1, 1) == ".") txt = "0" + txt
    else if (substr(txt, 1, 2) == "-.") txt = "-0." + substr(txt, 3, .)
    return(txt)
}

string scalar __r_jncell(real scalar v)
{
    string scalar q
    q = char(34)
    if (missing(v)) {
        return("{" + q + "kind" + q + ":" + q + "missing" + q + "," + q + "value" + q + ":" + __r_jstr(__r_mtag(v)) + "}")
    }
    return("{" + q + "kind" + q + ":" + q + "finite" + q + "," + q + "value" + q + ":" + __r_jnum(v) + "}")
}

string scalar __r_jscalar_num(real scalar v)
{
    string scalar q
    q = char(34)
    if (missing(v)) {
        return("{" + q + "kind" + q + ":" + q + "missing" + q + "," + q + "value" + q + ":" + __r_jstr(__r_mtag(v)) + "}")
    }
    return("{" + q + "kind" + q + ":" + q + "float" + q + "," + q + "value" + q + ":" + __r_jnum(v) + "}")
}

string scalar __r_jscalar_str(string scalar s)
{
    string scalar q
    q = char(34)
    return("{" + q + "kind" + q + ":" + q + "string" + q + "," + q + "value" + q + ":" + __r_jstr(s) + "}")
}

string scalar __r_jstripes(string matrix st)
{
    real scalar i, n
    string scalar out
    n = rows(st)
    out = "["
    for (i = 1; i <= n; i++) {
        if (i > 1) out = out + ","
        out = out + "[" + __r_jstr(st[i, 1]) + "," + __r_jstr(st[i, 2]) + "]"
    }
    return(out + "]")
}

string scalar __r_jmatrix(string scalar fullname)
{
    real matrix m
    string matrix rs, cs
    real scalar r, c, nr, nc, first
    string scalar q, out
    q = char(34)
    m = st_matrix(fullname)
    rs = st_matrixrowstripe(fullname)
    cs = st_matrixcolstripe(fullname)
    nr = rows(m)
    nc = cols(m)
    out = "{" + q + "rows" + q + ":" + sprintf("%g", nr)
    out = out + "," + q + "cols" + q + ":" + sprintf("%g", nc)
    out = out + "," + q + "row_stripes" + q + ":" + __r_jstripes(rs)
    out = out + "," + q + "col_stripes" + q + ":" + __r_jstripes(cs)
    out = out + "," + q + "values" + q + ":["
    first = 1
    for (r = 1; r <= nr; r++) {
        for (c = 1; c <= nc; c++) {
            if (!first) out = out + ","
            first = 0
            out = out + __r_jncell(m[r, c])
        }
    }
    return(out + "]}")
}

void __r_freeze_and_export()
{
    string scalar q, scalars_json, mats_json, sample_json, full_json, tmpvar
    real scalar obs_rc, first_s, first_m, has_est, rc, nobs, i, fh
    real colvector samp
    q = char(34)
    obs_rc = strtoreal(st_local("__rustata_obs_rc_arg"))
    if (missing(obs_rc)) _error(3300)

    // Phase 1: Freeze all requested r(), e(), s(), user scalars, and matrices
    // BEFORE running any command that could mutate dataset or return stores.
    scalars_json = "{"
    first_s = 1
"#,
    );

    for key in &case.captured_scalars() {
        let key_lit = mata_string_literal(key);
        if let Some(inner) = key.strip_prefix("r(").and_then(|v| v.strip_suffix(')')) {
            let inner_lit = mata_string_literal(inner);
            s.push_str(&format!(
                "    if (anyof(st_dir(\"r()\", \"numscalar\", \"*\"), {inner_lit})) {{\n"
            ));
            s.push_str("        if (!first_s) scalars_json = scalars_json + \",\"\n");
            s.push_str("        first_s = 0\n");
            s.push_str(&format!(
                "        scalars_json = scalars_json + __r_jstr({key_lit}) + \":\" + __r_jscalar_num(st_numscalar({key_lit}))\n"
            ));
            s.push_str(&format!(
                "    }} else if (anyof(st_dir(\"r()\", \"macro\", \"*\"), {inner_lit})) {{\n"
            ));
            s.push_str("        if (!first_s) scalars_json = scalars_json + \",\"\n");
            s.push_str("        first_s = 0\n");
            s.push_str(&format!(
                "        scalars_json = scalars_json + __r_jstr({key_lit}) + \":\" + __r_jscalar_str(st_global({key_lit}))\n"
            ));
            s.push_str("    }\n");
        } else if let Some(inner) = key.strip_prefix("e(").and_then(|v| v.strip_suffix(')')) {
            let inner_lit = mata_string_literal(inner);
            s.push_str(&format!(
                "    if (anyof(st_dir(\"e()\", \"numscalar\", \"*\"), {inner_lit})) {{\n"
            ));
            s.push_str("        if (!first_s) scalars_json = scalars_json + \",\"\n");
            s.push_str("        first_s = 0\n");
            s.push_str(&format!(
                "        scalars_json = scalars_json + __r_jstr({key_lit}) + \":\" + __r_jscalar_num(st_numscalar({key_lit}))\n"
            ));
            s.push_str(&format!(
                "    }} else if (anyof(st_dir(\"e()\", \"macro\", \"*\"), {inner_lit})) {{\n"
            ));
            s.push_str("        if (!first_s) scalars_json = scalars_json + \",\"\n");
            s.push_str("        first_s = 0\n");
            s.push_str(&format!(
                "        scalars_json = scalars_json + __r_jstr({key_lit}) + \":\" + __r_jscalar_str(st_global({key_lit}))\n"
            ));
            s.push_str("    }\n");
        } else if let Some(inner) = key.strip_prefix("s(").and_then(|v| v.strip_suffix(')')) {
            let inner_lit = mata_string_literal(inner);
            s.push_str(&format!(
                "    if (anyof(st_dir(\"s()\", \"macro\", \"*\"), {inner_lit})) {{\n"
            ));
            s.push_str("        if (!first_s) scalars_json = scalars_json + \",\"\n");
            s.push_str("        first_s = 0\n");
            s.push_str(&format!(
                "        scalars_json = scalars_json + __r_jstr({key_lit}) + \":\" + __r_jscalar_str(st_global({key_lit}))\n"
            ));
            s.push_str("    }\n");
        } else if let Some(inner) = key
            .strip_prefix("scalar(")
            .and_then(|v| v.strip_suffix(')'))
        {
            let inner_lit = mata_string_literal(inner);
            s.push_str(&format!(
                "    if (rows(st_numscalar({inner_lit})) > 0) {{\n"
            ));
            s.push_str("        if (!first_s) scalars_json = scalars_json + \",\"\n");
            s.push_str("        first_s = 0\n");
            s.push_str(&format!(
                "        scalars_json = scalars_json + __r_jstr({key_lit}) + \":\" + __r_jscalar_num(st_numscalar({inner_lit}))\n"
            ));
            s.push_str(&format!(
                "    }} else if (rows(st_strscalar({inner_lit})) > 0) {{\n"
            ));
            s.push_str("        if (!first_s) scalars_json = scalars_json + \",\"\n");
            s.push_str("        first_s = 0\n");
            s.push_str(&format!(
                "        scalars_json = scalars_json + __r_jstr({key_lit}) + \":\" + __r_jscalar_str(st_strscalar({inner_lit}))\n"
            ));
            s.push_str("    }\n");
        }
    }
    s.push_str("    scalars_json = scalars_json + \"}\"\n\n");

    s.push_str("    mats_json = \"{\"\n");
    s.push_str("    first_m = 1\n");
    for name in &case.captured_matrices() {
        let name_lit = mata_string_literal(name);
        if let Some(inner) = name.strip_prefix("e(").and_then(|v| v.strip_suffix(')')) {
            let inner_lit = mata_string_literal(inner);
            s.push_str(&format!(
                "    if (anyof(st_dir(\"e()\", \"matrix\", \"*\"), {inner_lit})) {{\n"
            ));
        } else if let Some(inner) = name.strip_prefix("r(").and_then(|v| v.strip_suffix(')')) {
            let inner_lit = mata_string_literal(inner);
            s.push_str(&format!(
                "    if (anyof(st_dir(\"r()\", \"matrix\", \"*\"), {inner_lit})) {{\n"
            ));
        } else {
            s.push_str(&format!("    if (rows(st_matrix({name_lit})) > 0) {{\n"));
        }
        s.push_str("        if (!first_m) mats_json = mats_json + \",\"\n");
        s.push_str("        first_m = 0\n");
        s.push_str(&format!(
            "        mats_json = mats_json + __r_jstr({name_lit}) + \":\" + __r_jmatrix({name_lit})\n"
        ));
        s.push_str("    }\n");
    }
    s.push_str("    mats_json = mats_json + \"}\"\n\n");

    // Phase 2: Capture e(sample) (using a unique temp variable, dropped before .dta export).
    if case.require_sample {
        s.push_str(
            r#"    has_est = (rows(st_dir("e()", "matrix", "b")) > 0) | (st_global("e(cmd)") != "")
    if (has_est) {
        nobs = st_nobs()
        if (nobs == 0) {
            sample_json = "[]"
        } else {
            tmpvar = st_tempname()
            rc = _stata("quietly generate byte " + tmpvar + " = e(sample)")
            if (rc != 0) _error(rc)
            samp = st_data(., tmpvar)
            rc = _stata("quietly drop " + tmpvar)
            if (rc != 0) _error(rc)
            sample_json = "["
            for (i = 1; i <= nobs; i++) {
                if (i > 1) sample_json = sample_json + ","
                sample_json = sample_json + (samp[i] == 1 ? "true" : "false")
            }
            sample_json = sample_json + "]"
        }
    } else {
        sample_json = "null"
    }
"#,
        );
    } else {
        s.push_str("    sample_json = \"null\"\n");
    }

    // Phase 3: Export dataset to .dta if requested (after dropping any temp e(sample) var).
    // Include `orphans` so unattached value-label tables are preserved alongside attached ones.
    if case.compare_dataset {
        s.push_str(&format!(
            "    rc = _stata(\"quietly save \" + char(34) + {} + char(34) + \", replace emptyok orphans\")\n",
            mata_string_literal(&obs_dta_path)
        ));
        s.push_str("    if (rc != 0) _error(rc)\n");
    }

    // Phase 4: Write JSON sidecar, then write terminal completion marker LAST.
    s.push_str(
        r#"
    full_json = "{" + q + "observed_rc" + q + ":" + sprintf("%g", obs_rc)
    full_json = full_json + "," + q + "scalars" + q + ":" + scalars_json
    full_json = full_json + "," + q + "matrices" + q + ":" + mats_json
    full_json = full_json + "," + q + "sample" + q + ":" + sample_json + "}"
"#,
    );
    s.push_str(&format!(
        "    fh = fopen({}, \"w\")\n    fwrite(fh, full_json + char(10))\n    fclose(fh)\n",
        mata_string_literal(&obs_json_path)
    ));
    if copy_outputs && !case.capture_output_files.is_empty() {
        // Ask the harness to capture this checkpoint's outputs HOST-side (descriptor-relative,
        // `O_NOFOLLOW`) and wait for its acknowledgement: Stata never copies an output through a
        // path it cannot check for symlinks.
        let req_path = stata_path_str(&workdir.join(capture_request_filename(nonce)));
        let ack_path = stata_path_str(&workdir.join(capture_ack_filename(nonce)));
        s.push_str(&format!(
            "    fh = fopen({}, \"w\")\n    fwrite(fh, {} + char(10))\n    fclose(fh)\n",
            mata_string_literal(&req_path),
            mata_string_literal(nonce)
        ));
        s.push_str(&format!(
            "    while (!fileexists({})) {{\n        rc = _stata(\"sleep 5\")\n    }}\n",
            mata_string_literal(&ack_path)
        ));
    }
    s.push_str(&format!(
        "    fh = fopen({}, \"w\")\n    fwrite(fh, {} + char(10))\n    fclose(fh)\n",
        mata_string_literal(&done_path),
        mata_string_literal(nonce)
    ));
    s.push_str("}\n");
    s.push_str("__r_freeze_and_export()\n");
    s.push_str("end\n");
    if k == 0 {
        s
    } else {
        s.replace("__r_", &format!("__r{k}_"))
    }
}

struct ChildGuard {
    child: Option<Child>,
    pgid: u32,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        let pgid = child.id();
        Self {
            child: Some(child),
            pgid,
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.child.as_mut().expect("child already taken").try_wait()
    }

    /// Kill the entire process group (including any lingering descendants holding files open)
    /// and reap the leader if still active.
    fn kill_process_group(&mut self) {
        #[cfg(unix)]
        {
            let pid = self.pgid as libc::pid_t;
            if pid > 0 {
                // Safety: leader was spawned with `process_group(0)` so `-pid` targets only
                // this isolated process group.
                unsafe {
                    let _ = libc::kill(-pid, libc::SIGKILL);
                }
            }
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.child = None;
    }

    /// Leader already exited (`try_wait` returned `Some(status)`): still terminate any
    /// stray descendants in the process group so nothing outlives the invocation.
    fn finish_after_exit(&mut self) {
        self.child = None;
        #[cfg(unix)]
        {
            let pid = self.pgid as libc::pid_t;
            if pid > 0 {
                unsafe {
                    let _ = libc::kill(-pid, libc::SIGKILL);
                }
            }
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.child.is_some() {
            self.kill_process_group();
        }
    }
}

fn run_stata_batch(
    binary: &Path,
    stage: &Stage,
    sandbox: &Sandbox,
    timeout_secs: u64,
    engine_name: &str,
) -> Result<(ExitStatus, String), DifferentialError> {
    run_stata_batch_with_hook(
        binary,
        stage,
        sandbox,
        timeout_secs,
        engine_name,
        &mut || Ok(()),
    )
}

fn run_stata_batch_with_hook(
    binary: &Path,
    stage: &Stage,
    sandbox: &Sandbox,
    timeout_secs: u64,
    engine_name: &str,
    poll_hook: &mut dyn FnMut() -> Result<(), DifferentialError>,
) -> Result<(ExitStatus, String), DifferentialError> {
    // stderr goes to a file inside the stage instead of a pipe so a lingering descendant holding
    // stderr open can never block output collection past the deadline.
    let stderr_path = stage.path().join(FILE_STDERR_LOG);
    let statatmp = stage.statatmp().into_os_string();
    let command = ConfinedCommand {
        program: binary.to_path_buf(),
        args: ["-q", "-b", "do", FILE_DRIVER_DO]
            .into_iter()
            .map(OsString::from)
            .collect(),
        envs: vec![
            (OsString::from("STATATMP"), statatmp.clone()),
            (OsString::from("TMPDIR"), statatmp),
        ],
        stdout: None,
        stderr: stderr_path.clone(),
    };
    let status = run_confined_with_hook(
        sandbox,
        stage,
        &command,
        timeout_secs,
        engine_name,
        poll_hook,
    )?;
    let stderr_text = read_stage_output(stage.path(), FILE_STDERR_LOG)
        .ok()
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    Ok((status, stderr_text))
}

/// Extract clean bounded stdout produced by `before_obs` from Stata's batch `.log`.
///
/// Uses short 16-char unique begin/end markers (`__RSB_<8hex>__` / `__RSE_<8hex>__`, safe at all
/// legal `set linesize 40..=255`), fails closed if markers are missing when `require_markers` is
/// set, and cross-checks candidate `. `/`> `/`  N. ` echo lines against the case's source lines
/// so genuine displayed output starting with `. `, `> `, or `  1. ` is preserved verbatim.
fn extract_stdout_from_log(
    log_text: &str,
    nonce: &str,
    before_obs: &str,
    input_files: &BTreeMap<String, Vec<u8>>,
    injected_delimit_cr: bool,
    require_markers: bool,
    engine_name: &str,
) -> Result<String, DifferentialError> {
    let begin_marker = format!("__RSB_{nonce}__");
    let end_marker = format!("__RSE_{nonce}__");

    let normalized = log_text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();

    let Some(begin_idx) = lines.iter().position(|line| *line == begin_marker) else {
        if require_markers {
            return Err(DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!(
                    "compare_stdout enabled but begin marker {begin_marker:?} missing from Stata log"
                ),
            });
        }
        return Ok(String::new());
    };
    let Some(rel_end_idx) = lines[begin_idx + 1..]
        .iter()
        .position(|line| *line == end_marker)
    else {
        if require_markers {
            return Err(DifferentialError::EngineFailure {
                engine: engine_name.to_string(),
                message: format!(
                    "compare_stdout enabled but end marker {end_marker:?} missing from Stata log"
                ),
            });
        }
        return Ok(String::new());
    };
    let end_idx = begin_idx + 1 + rel_end_idx;

    let mut window = &lines[begin_idx + 1..end_idx];

    // Trim our injected epilogue lines before the end marker:
    //   [. #delimit cr / delimiter now cr]
    //   . local __rustata_obs_rc = _rc
    //   . qui noi di "__RSE_<nonce>__"
    if let Some(obs_rc_idx) = window.iter().rposition(|line| {
        *line == ". local __rustata_obs_rc = _rc" || *line == ". local __rustata_obs_rc = 0"
    }) {
        let mut cutoff = obs_rc_idx;
        if injected_delimit_cr
            && let Some(delim_idx) = window[..cutoff]
                .iter()
                .rposition(|line| *line == ". #delimit cr")
        {
            cutoff = delim_idx;
        }
        window = &window[..cutoff];
    }

    let source_lines = collect_known_source_lines(before_obs, input_files);

    let mut out_lines: Vec<&str> = Vec::new();
    let mut can_start_echo = true;
    let mut expect_wrap_cont = false;
    let mut in_block_echo = false;

    for &line in window {
        if let Some(cmd_part) = line.strip_prefix(". ") {
            let matches_source =
                cmd_part.is_empty() || matches_source_prefix(&source_lines, cmd_part);
            if can_start_echo && matches_source {
                // Stata emits a single blank separator line before every `. <cmd>` echo.
                if out_lines.last().is_some_and(|prev| prev.is_empty()) {
                    out_lines.pop();
                }
                expect_wrap_cont = line.len() >= STATA_MIN_LINESIZE;
                in_block_echo = opens_stata_block(cmd_part);
                // After an echoed blank source line (`. `), Stata echoes the next command directly
                // without an intervening blank line.
                can_start_echo = cmd_part.is_empty();
                continue;
            }
        }

        if let Some(cont_part) = line.strip_prefix("> ")
            && expect_wrap_cont
            && matches_source_substring(&source_lines, cont_part)
        {
            expect_wrap_cont = line.len() >= STATA_MIN_LINESIZE;
            can_start_echo = false;
            continue;
        }

        if in_block_echo
            && let Some(body_part) = strip_numbered_echo_prefix(line)
            && (body_part.is_empty() || matches_source_prefix(&source_lines, body_part))
        {
            expect_wrap_cont = line.len() >= STATA_MIN_LINESIZE;
            can_start_echo = false;
            continue;
        }

        expect_wrap_cont = false;
        in_block_echo = false;
        can_start_echo = line.is_empty();
        out_lines.push(line);
    }

    // Pop the single trailing blank separator immediately before our epilogue's first `. ` echo.
    if window.last().is_some_and(|last| last.is_empty())
        && out_lines.last().is_some_and(|prev| prev.is_empty())
    {
        out_lines.pop();
    }

    if out_lines.is_empty() {
        return Ok(String::new());
    }

    let mut out = out_lines.join("\n");
    out.push('\n');
    if out.len() > MAX_STDOUT_BYTES {
        let mut cut = MAX_STDOUT_BYTES;
        while cut > 0 && !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("\n[stdout truncated]\n");
    }
    Ok(out)
}

fn collect_known_source_lines(
    before_obs: &str,
    input_files: &BTreeMap<String, Vec<u8>>,
) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut add_script = |script: &str| {
        for raw in script.lines() {
            set.insert(raw.to_string());
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                set.insert(trimmed.to_string());
            }
        }
    };
    add_script(before_obs);
    for (path, bytes) in input_files {
        if path.to_ascii_lowercase().ends_with(".do")
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            add_script(text);
        }
    }
    set
}

fn matches_source_prefix(source_lines: &HashSet<String>, candidate: &str) -> bool {
    let trimmed = candidate.trim();
    if source_lines.contains(candidate) || source_lines.contains(trimmed) {
        return true;
    }
    if trimmed.is_empty() {
        return true;
    }
    // Wrapped lines in Stata `.log` echo a prefix of the source line (possibly split at whitespace).
    source_lines
        .iter()
        .any(|src| src.starts_with(candidate) || src.trim_start().starts_with(trimmed))
}

fn matches_source_substring(source_lines: &HashSet<String>, fragment: &str) -> bool {
    let trimmed = fragment.trim();
    if trimmed.is_empty() {
        return false;
    }
    source_lines
        .iter()
        .any(|src| src.contains(fragment) || src.contains(trimmed))
}

fn opens_stata_block(cmd_part: &str) -> bool {
    let trimmed = cmd_part.trim();
    if trimmed.ends_with('{') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut words = lower.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    let is_program = matches!(
        first,
        "pr" | "pro" | "prog" | "progr" | "progra" | "program"
    );
    if is_program {
        let second = words.next().unwrap_or("");
        return !matches!(second, "drop" | "dir" | "list" | "l");
    }
    false
}

fn strip_numbered_echo_prefix(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    if trimmed.len() == line.len() {
        return None;
    }
    let digits_len = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    trimmed[digits_len..].strip_prefix(". ")
}

#[cfg(test)]
mod eof_diagnostic_tests {
    use super::*;

    /// W2-A follow-up P2 #1: the persisted `eof_diagnostic` never carries the host stage path
    /// (raw or canonical form); it is normalized to the stage placeholder.
    #[test]
    fn eof_diagnostic_normalizes_stage_paths() {
        let stage = tempfile::tempdir().unwrap();
        let workdir = stage.path();
        let canonical = fs::canonicalize(workdir).unwrap();
        let raw_line = format!(
            "file {}/out/table.csv could not be opened",
            workdir.display()
        );
        let canonical_line = format!("(note: {}/data.dta not found)", canonical.display());
        let log = [
            "__RSB_eofnonce__",
            ". use data.dta",
            canonical_line.as_str(),
            raw_line.as_str(),
            "r(603);",
            ". local __rustata_outer_rc = _rc",
        ];
        let diagnostic =
            eof_window_diagnostic(&log, &[], "eofnonce", workdir).expect("abort window");
        assert!(diagnostic.contains("r(603);"), "{diagnostic}");
        assert!(
            diagnostic.contains(&format!("{STAGE_PATH_PLACEHOLDER}/out/table.csv")),
            "{diagnostic}"
        );
        assert!(
            diagnostic.contains(&format!("{STAGE_PATH_PLACEHOLDER}/data.dta")),
            "{diagnostic}"
        );
        assert!(
            !diagnostic.contains(&workdir.display().to_string())
                && !diagnostic.contains(&canonical.display().to_string()),
            "{diagnostic}"
        );
    }
}

#[cfg(test)]
mod sidecar_symlink_tests {
    use super::*;

    /// W2-A follow-up P0 #3: every engine artifact (outer rc, done marker, observation JSON
    /// sidecar) is read descriptor-relative with `O_NOFOLLOW`: a symlinked sidecar is refused
    /// even when the marker and rc files are genuine.
    #[cfg(unix)]
    #[test]
    fn symlinked_sidecars_are_refused() {
        use std::os::unix::fs::symlink;
        let case = DiffCase::new("sidecar_symlink", "display 1\n* @OBSERVE\n");
        let stage = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let nonce = "abc123";
        fs::write(stage.path().join(FILE_OUTER_RC), b"0\n").unwrap();
        fs::write(stage.path().join(done_marker_filename(nonce)), nonce).unwrap();
        fs::write(outside.path().join("obs.json"), b"{}").unwrap();
        symlink(
            outside.path().join("obs.json"),
            stage.path().join(FILE_OBS_JSON),
        )
        .unwrap();
        let err = parse_captured_artifacts(stage.path(), nonce, &case, "", false, "test")
            .expect_err("symlinked sidecar");
        let text = err.to_string();
        assert!(
            text.contains(FILE_OBS_JSON) || text.contains("symlink") || text.contains("refusing"),
            "{text}"
        );
        // A symlinked done marker is refused the same way.
        fs::remove_file(stage.path().join(done_marker_filename(nonce))).unwrap();
        fs::write(outside.path().join("marker"), nonce).unwrap();
        symlink(
            outside.path().join("marker"),
            stage.path().join(done_marker_filename(nonce)),
        )
        .unwrap();
        assert!(parse_captured_artifacts(stage.path(), nonce, &case, "", false, "test").is_err());
        // read_stage_file itself: symlink -> error, missing -> None, regular -> bytes.
        assert!(read_stage_file(stage.path(), FILE_OBS_JSON, "test").is_err());
        assert!(
            read_stage_file(stage.path(), "nope.txt", "test")
                .unwrap()
                .is_none()
        );
        assert_eq!(
            read_stage_file(stage.path(), FILE_OUTER_RC, "test").unwrap(),
            Some(b"0\n".to_vec())
        );
    }

    /// AIE-133: `verify_tracked_package` uses descriptor-relative `O_NOFOLLOW` on `stata.trk`
    /// and every intermediate directory component and leaf of every member.
    #[cfg(unix)]
    #[test]
    fn verify_tracked_package_refuses_symlinked_trk_and_parent_dirs() {
        use std::os::unix::fs::symlink;
        let outside = tempfile::tempdir().unwrap();
        let trk_body = "S https://example.invalid\nN pkg.pkg\nf p/pkg.ado\ne\n";
        fs::write(outside.path().join("stata.trk"), trk_body).unwrap();
        fs::create_dir_all(outside.path().join("p")).unwrap();
        fs::write(outside.path().join("p/pkg.ado"), b"program pkg\nend\n").unwrap();

        // 1. Symlinked stata.trk is refused.
        let plus1 = tempfile::tempdir().unwrap();
        fs::create_dir_all(plus1.path().join("p")).unwrap();
        fs::write(plus1.path().join("p/pkg.ado"), b"program pkg\nend\n").unwrap();
        symlink(
            outside.path().join("stata.trk"),
            plus1.path().join("stata.trk"),
        )
        .unwrap();
        assert!(verify_tracked_package(plus1.path(), "pkg").is_err());

        // 2. Symlinked intermediate directory `p/` is refused.
        let plus2 = tempfile::tempdir().unwrap();
        fs::write(plus2.path().join("stata.trk"), trk_body).unwrap();
        symlink(outside.path().join("p"), plus2.path().join("p")).unwrap();
        assert!(verify_tracked_package(plus2.path(), "pkg").is_err());

        // 3. Genuine regular tree succeeds.
        assert!(verify_tracked_package(outside.path(), "pkg").is_ok());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod run_tag_tests {
    use super::*;

    /// While a process is inside `exec`, `/proc` shows an empty environment, and a read in pieces
    /// stops short. Neither may count as "no survivor".
    #[test]
    fn reap_finds_a_survivor_that_is_inside_exec() {
        // A shell that keeps replacing itself with the same shell.
        let again = r#"exec /bin/sh -c "$AGAIN""#;
        for round in 0..20 {
            let tag = format!("exec-{}-{round}", std::process::id());
            let mut survivor = Command::new("/bin/sh")
                .args(["-c", again])
                .env("AGAIN", again)
                .env(ENV_CONFINED_RUN_TAG, &tag)
                .spawn()
                .unwrap();
            // For an instant after `spawn`, the child still shows this process's environment.
            let mut scanner = RunTagScanner::new(&tag);
            while scanner.look(survivor.id()) != TagLook::Tagged {}
            let found = reap_tagged_survivors(&tag, Duration::from_secs(5));
            let _ = survivor.kill();
            survivor.wait().unwrap();
            assert_eq!(found, [survivor.id()], "round {round}");
        }
    }
}
