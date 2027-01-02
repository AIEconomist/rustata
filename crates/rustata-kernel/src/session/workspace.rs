//! Workspace-root filesystem confinement ([`WorkspaceRootPolicy`]).
//!
//! A workbench session (`rustata-cli serve`, the desktop app) confines every file path an
//! evaluated Stata command or a protocol file operation reaches to one canonical workspace root.
//! Ordinary CLI and differential-test sessions are [`WorkspaceRootPolicy::Unrestricted`], which
//! returns every path unchanged, so their behaviour is exactly what it was before confinement
//! existed.
//!
//! Under [`WorkspaceRootPolicy::Confined`] a path is authorised by checking the FINAL path (after
//! any extension inference such as `save foo` -> `foo.dta`):
//!
//! - an existing entry (file, directory, or symbolic link) is canonicalised, which resolves every
//!   `..` and every symbolic link, and must lie beneath the root; a dangling symbolic link is
//!   refused because its eventual target cannot be checked;
//! - a missing entry (a new output file or directory) is split into its nearest existing
//!   ancestor, which is canonicalised and must lie beneath the root, and the missing remainder,
//!   which must consist only of plain names (no `..`, no `.`);
//! - outside the root, only an exact file granted with [`WorkspaceRootPolicy::grant_file`] (a
//!   file the desktop user picked in a native dialog) is authorised: never its directory, never a
//!   sibling, never a directory access. The root itself never changes after the session starts,
//!   so root-relative paths handed out earlier keep their meaning;
//! - the user's ado directories, when the embedder pins them with
//!   [`WorkspaceRootPolicy::grant_ado_dirs`] (the desktop app does, `serve` does not), are
//!   READABLE by every command (autoload, `findfile`, `include`) and WRITABLE only by package
//!   commands (`ssc`, `net install`, `ado uninstall`), which authorise through
//!   [`WorkspaceRootPolicy::authorize_package`]. `save`, `erase`, `mkdir` and `cd` stay confined
//!   to the root.
//!
//! The authorised path returned under confinement is the canonical one (the canonical ancestor
//! joined with the plain-name remainder), so later file operations, including the atomic
//! temporary file a `.dta` save creates next to its target, act strictly inside the canonical
//! authorised directory without re-walking a `..` or a symbolic link.
//!
//! # Opening authorised files
//!
//! Checking a path and later opening it by name leaves a window in which a directory or the leaf
//! can be swapped for a symbolic link pointing outside the root.
//! [`WorkspaceRootPolicy::open_confined_read`], [`WorkspaceRootPolicy::open_confined_write`] and
//! [`WorkspaceRootPolicy::open_confined_parent`] close it: after authorising the canonical path
//! they open the trusted anchor (the root, or the filesystem root for a granted file) as a
//! directory descriptor and walk every remaining component with
//! `openat(dirfd, component, O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC)`, opening the leaf with
//! `O_NOFOLLOW` too. The canonical path contains no symbolic link, so a component that became one
//! after the check fails the open instead of redirecting it; the opened anchor must still be the
//! directory at its own canonical path. The opened leaf must `fstat` as a regular file and (on
//! Linux) its `/proc/self/fd` path must still lie beneath the root (or equal the granted file).
//! Callers then read and write through the returned descriptor and never reopen the path.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::runtime::ado_loader::is_stata_installation_dir;

/// The kind of access a path is authorised for. Every kind may use the workspace root; outside it
/// [`WorkspaceRootPolicy::authorize`] gives each a different reach, so ask for the access the
/// caller goes on to use: a path authorised for `Read` must never be written or removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathAccess {
    /// Reading an existing file (`use`, `merge using`, `do`, `import`, ...): also the granted
    /// files and everything in the user's ado directories.
    Read,
    /// Creating, replacing or removing a file (`save`, `export`, `erase`, `log using`, ...): also
    /// the granted files.
    Write,
    /// A directory (`cd`, `mkdir`): nothing outside the root. Commands that search or list one
    /// (`adopath +`, `sysdir set`, `: dir`) and package commands also reach the user's ado
    /// directories, through [`WorkspaceRootPolicy::authorize_package`].
    Dir,
}

impl PathAccess {
    fn verb(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Dir => "use directory",
        }
    }
}

/// A path refused by [`WorkspaceRootPolicy::authorize`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathDenied {
    /// The path as requested (absolute, not normalised).
    pub path: PathBuf,
    /// The canonical workspace root it had to stay beneath.
    pub root: PathBuf,
    /// Why it was refused.
    pub reason: String,
    /// The access that was requested.
    pub access: PathAccess,
}

impl std::fmt::Display for PathDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{WORKSPACE_DENIED_PREFIX} cannot {} {}: {}",
            self.access.verb(),
            self.path.display(),
            self.reason
        )
    }
}

impl std::error::Error for PathDenied {}

/// Stata return code reported for a confinement denial (`file could not be opened`).
pub const WORKSPACE_DENIED_RC: i32 = 603;

/// Prefix of every confinement-denial diagnostic, so callers and tests can tell a denial apart
/// from an ordinary `r(603)` I/O failure.
pub const WORKSPACE_DENIED_PREFIX: &str = "workspace root violation:";

/// Filesystem confinement of a session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum WorkspaceRootPolicy {
    /// No confinement: every path is returned unchanged (CLI, tests, differential harness).
    #[default]
    Unrestricted,
    /// Every path must resolve beneath `root`, a canonical (absolute, symlink-free) directory,
    /// be one of the exact `granted` files, or (reads and package commands only) lie beneath one
    /// of the `ado_dirs`.
    Confined {
        /// Canonical workspace root (immutable for the life of the session).
        root: PathBuf,
        /// Canonical paths of individually granted regular files outside the root (see
        /// [`WorkspaceRootPolicy::grant_file`]).
        granted: BTreeSet<PathBuf>,
        /// Canonical user ado directories (see [`WorkspaceRootPolicy::grant_ado_dirs`]), each
        /// with its trusted anchor: the part of it that existed when it was granted.
        ado_dirs: BTreeMap<PathBuf, PathBuf>,
    },
}

/// How [`WorkspaceRootPolicy::open_confined_write`] opens its leaf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    /// Create the file or truncate an existing one.
    Truncate,
    /// Create the file or append to an existing one.
    Append,
    /// Create a new file; an existing entry (even a symbolic link) fails with `AlreadyExists`.
    CreateNew,
}

/// Why a confined open failed.
#[derive(Debug)]
pub enum ConfinedOpenError {
    /// The path is not authorised (it escapes the root, or changed while it was being opened).
    Denied(PathDenied),
    /// The path is authorised but the operating system refused the open.
    Io {
        /// The authorised (canonical) path.
        path: PathBuf,
        error: io::Error,
    },
}

impl ConfinedOpenError {
    /// Whether this is a confinement denial (rather than an ordinary I/O failure).
    #[must_use]
    pub const fn is_denied(&self) -> bool {
        matches!(self, Self::Denied(_))
    }

    /// The I/O error kind (`None` for a denial).
    #[must_use]
    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        match self {
            Self::Denied(_) => None,
            Self::Io { error, .. } => Some(error.kind()),
        }
    }
}

impl std::fmt::Display for ConfinedOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Denied(denied) => denied.fmt(f),
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for ConfinedOpenError {}

/// A file opened under a [`WorkspaceRootPolicy`]: read and write through `file`, never by
/// reopening `path`.
#[derive(Debug)]
pub struct ConfinedFile {
    /// The opened descriptor.
    pub file: File,
    /// The canonical path it was authorised at (unchanged under `Unrestricted`).
    pub path: PathBuf,
}

/// A directory opened under a [`WorkspaceRootPolicy`] by a descriptor walk: entries are created,
/// renamed and removed relative to the descriptor, never by re-resolving the directory's path.
#[derive(Debug)]
pub struct ConfinedDir {
    dir: fd::Dir,
    path: PathBuf,
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

impl ConfinedDir {
    /// The canonical path the directory was authorised at.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Open the existing regular file `name` (one component) for reading without following a
    /// symbolic link.
    pub fn open_read(&self, name: &OsStr) -> io::Result<File> {
        let file = self.dir.open_leaf(check_name(name)?, fd::Leaf::Read)?;
        ensure_regular(&file, name)?;
        Ok(file)
    }

    /// Create the new file `name` (`O_CREAT | O_EXCL | O_NOFOLLOW`) for writing.
    pub fn create_new(&self, name: &OsStr) -> io::Result<File> {
        self.dir
            .open_leaf(check_name(name)?, fd::Leaf::Write(WriteMode::CreateNew))
    }

    /// Rename `from` to `to` within this directory (an existing `to` is replaced).
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        // It may be a folder with files.
        crate::outside::may_change()?;
        self.dir.rename(check_name(from)?, check_name(to)?)
    }

    /// Open the advisory lock file `name` (created when missing) without following a symbolic
    /// link.
    pub fn open_lock(&self, name: &OsStr) -> io::Result<File> {
        let leaf = check_name(name)?;
        let file = self.dir.open_leaf(leaf, fd::Leaf::Lock);
        // Concurrent O_CREAT opens of the same new lock can report ENOENT on
        // APFS. Repeat the same no-follow open against the pinned directory.
        #[cfg(target_os = "macos")]
        let file = match file {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                self.dir.open_leaf(leaf, fd::Leaf::Lock)
            }
            result => result,
        };
        let file = file?;
        ensure_regular(&file, name)?;
        Ok(file)
    }

    /// Hard-link `from` as the NEW entry `to` (`AlreadyExists` when `to` exists).
    pub fn hard_link(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        self.dir.link(check_name(from)?, check_name(to)?)
    }

    /// Remove the (non-directory) entry `name`.
    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        self.dir.unlink(check_name(name)?)
    }

    /// Commit `bytes` as `name` through an exclusive sibling temporary file: `O_CREAT | O_EXCL`
    /// (a planted entry at the temporary name is never followed), then `renameat` over `name`
    /// (`replace`) or `linkat` to the new name (`!replace`: an existing `name` fails atomically
    /// with `AlreadyExists`). The temporary file is removed on every failure.
    ///
    /// For files that a command writes and can write again. Like `save`, it does not wait until
    /// the disk has the bytes, which takes longer than all the rest for a small file. For what a
    /// person has typed: [`Self::write_durably`].
    pub fn write_atomically(&self, name: &OsStr, bytes: &[u8], replace: bool) -> io::Result<()> {
        self.commit_with(name, replace, Flush::Later, |file| file.write_all(bytes))
            .map_err(|err| match err {
                AtomicWriteError::Io(e) | AtomicWriteError::Writer(e) => e,
            })
    }

    /// [`Self::write_atomically`] with the bytes of `from`. A link called `name` goes away, not
    /// what it leads to.
    pub(super) fn write_from(
        &self,
        name: &OsStr,
        replace: bool,
        mut from: impl io::Read,
    ) -> io::Result<()> {
        self.commit_with(name, replace, Flush::Later, |file| {
            io::copy(&mut from, file).map(drop)
        })
        .map_err(|err| match err {
            AtomicWriteError::Io(e) | AtomicWriteError::Writer(e) => e,
        })
    }

    /// [`Self::write_atomically`], with `fsync` before the file gets its name.
    pub fn write_durably(&self, name: &OsStr, bytes: &[u8], replace: bool) -> io::Result<()> {
        self.write_atomically_with(name, replace, |file| file.write_all(bytes))
            .map_err(|err| match err {
                AtomicWriteError::Io(e) | AtomicWriteError::Writer(e) => e,
            })
    }

    /// Stream directly into an exclusive sibling temporary file (`O_CREAT | O_EXCL`) via `write_fn`,
    /// then `fsync` and commit atomically (`renameat` when `replace`, `linkat` + `unlink` when
    /// `!replace`). Removes the temporary file on any failure.
    pub fn write_atomically_with<T, E>(
        &self,
        name: &OsStr,
        replace: bool,
        write_fn: impl FnOnce(&mut File) -> Result<T, E>,
    ) -> Result<T, AtomicWriteError<E>> {
        self.commit_with(name, replace, Flush::Now, write_fn)
    }

    fn commit_with<T, E>(
        &self,
        name: &OsStr,
        replace: bool,
        flush: Flush,
        write_fn: impl FnOnce(&mut File) -> Result<T, E>,
    ) -> Result<T, AtomicWriteError<E>> {
        let name = check_name(name).map_err(AtomicWriteError::Io)?;
        let mut temp = OsString::from(".");
        // A long name has no room for the rest: most systems allow 255 bytes.
        if name.len() < 200 {
            temp.push(name);
        }
        temp.push(format!(
            ".rustata-{}-{}.tmp",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = self
            .dir
            .open_leaf(&temp, fd::Leaf::Write(WriteMode::CreateNew))
            .map_err(AtomicWriteError::Io)?;
        let written = match write_fn(&mut file) {
            Ok(val) => match flush {
                Flush::Now => file.sync_all().map(|()| val).map_err(AtomicWriteError::Io),
                Flush::Later => Ok(val),
            },
            Err(e) => Err(AtomicWriteError::Writer(e)),
        };
        drop(file);
        let committed = written.and_then(|val| {
            let link_res = if replace {
                self.dir.rename(&temp, name)
            } else {
                match self.dir.link(&temp, name) {
                    Ok(()) => self.dir.unlink(&temp),
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(err),
                    Err(_) => self.rename_to_new(&temp, name),
                }
            };
            link_res.map(|()| val).map_err(AtomicWriteError::Io)
        });
        if committed.is_err() {
            let _ = self.dir.unlink(&temp);
        }
        committed
    }

    /// For file systems without hard links (exFAT, some network drives): takes the name `to` with
    /// an empty file, which fails if there is one, and then puts `from` in the place of that.
    fn rename_to_new(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        drop(self.create_new(to)?);
        self.dir.rename(from, to).inspect_err(|_| {
            let _ = self.dir.unlink(to);
        })
    }
}

/// When the bytes of a new file must be on the disk.
#[derive(Clone, Copy)]
enum Flush {
    /// Before the file gets its name: a power failure leaves the old file or the new one.
    Now,
    /// When the system writes them.
    Later,
}

/// Error returned by [`ConfinedDir::write_atomically_with`].
pub enum AtomicWriteError<E> {
    Io(io::Error),
    Writer(E),
}

fn check_name(name: &OsStr) -> io::Result<&OsStr> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(part)), None) if part == name => Ok(name),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid file name {name:?}"),
        )),
    }
}

fn ensure_regular(file: &File, name: &OsStr) -> io::Result<()> {
    if file.metadata()?.file_type().is_file() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", Path::new(name).display()),
        ))
    }
}

impl WorkspaceRootPolicy {
    /// Confine to `root`, which must be an existing directory; it is canonicalised here.
    pub fn confined(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = fs::canonicalize(root.as_ref())?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("workspace root {} is not a directory", root.display()),
            ));
        }
        Ok(Self::Confined {
            root,
            granted: BTreeSet::new(),
            ado_dirs: BTreeMap::new(),
        })
    }

    /// The canonical workspace root, when confined.
    #[must_use]
    pub fn root(&self) -> Option<&Path> {
        match self {
            Self::Unrestricted => None,
            Self::Confined { root, .. } => Some(root),
        }
    }

    /// Whether paths are confined.
    #[must_use]
    pub const fn is_confined(&self) -> bool {
        matches!(self, Self::Confined { .. })
    }

    /// Whether the ado path may search the CANONICAL directory `canonical`: it lies beneath the
    /// root or a granted ado directory (always `true` when unrestricted). Granted files do not
    /// count. Callers must canonicalise first; see [`Self::authorize`].
    #[must_use]
    pub fn contains_canonical(&self, canonical: &Path) -> bool {
        match self {
            Self::Unrestricted => true,
            Self::Confined { root, .. } => {
                canonical.starts_with(root) || self.ado_anchor(canonical).is_some()
            }
        }
    }

    /// Pin the user's ado directories (`PERSONAL` / `PLUS` / `OLDPLACE`), which may lie outside
    /// the root and need not exist yet: [`Self::authorize`] lets commands read beneath them, and
    /// only [`Self::authorize_package`] lets package commands write there.
    ///
    /// Only the outermost directories are pinned (`~/.rustata/ado`, not `~/.rustata/ado/plus`
    /// again, unless that is a link to elsewhere), each at its canonical path when granted. Like
    /// the workspace root, a pinned directory may be reached through the user's own symbolic
    /// links, but nothing beneath it, and nothing created on the way to it later, may be one: such
    /// a path no longer resolves beneath the pinned one and is refused. A directory that cannot be
    /// pinned (relative, a dangling link, a filesystem root, not a directory, inside a StataCorp
    /// installation) is skipped, so it stays denied like any other path outside the root. No
    /// directory is created.
    pub fn grant_ado_dirs<'a>(&mut self, dirs: impl IntoIterator<Item = &'a Path>) {
        let Self::Confined { ado_dirs, .. } = self else {
            return;
        };
        for dir in dirs.into_iter().filter(|dir| dir.is_absolute()) {
            let Ok(canonical) = canonical_form(dir) else {
                continue;
            };
            let mut anchor = canonical.as_path();
            while fs::symlink_metadata(anchor).is_err() {
                let Some(parent) = anchor.parent() else {
                    break;
                };
                anchor = parent;
            }
            if canonical.parent().is_none()
                || !anchor.is_dir()
                || is_stata_installation_dir(&canonical)
            {
                continue;
            }
            ado_dirs.insert(canonical.clone(), anchor.to_path_buf());
        }
        // Compared by canonical path: a `PLUS` that is a link out of `~/.rustata/ado` is not
        // beneath it.
        let pinned: Vec<PathBuf> = ado_dirs.keys().cloned().collect();
        ado_dirs.retain(|dir, _| {
            !pinned
                .iter()
                .any(|outer| outer != dir && dir.starts_with(outer))
        });
    }

    /// The trusted anchor of the granted ado directory the canonical path `canonical` lies in.
    fn ado_anchor(&self, canonical: &Path) -> Option<&Path> {
        let Self::Confined { ado_dirs, .. } = self else {
            return None;
        };
        ado_dirs
            .iter()
            .find(|(dir, _)| canonical.starts_with(dir))
            .map(|(_, anchor)| anchor.as_path())
    }

    /// Grant access to exactly one regular file outside (or inside) the root — a file the user
    /// selected in a native open or save dialog. `path` must be absolute; an existing entry must
    /// resolve to a regular file, a missing one must name a plain file in an existing directory.
    /// Only that canonical file is granted: never its directory or a sibling, and the root is
    /// unchanged. Returns the canonical granted path. Unrestricted policies grant nothing and
    /// return `path` unchanged.
    pub fn grant_file(&mut self, path: &Path) -> io::Result<PathBuf> {
        let Self::Confined { granted, .. } = self else {
            return Ok(path.to_path_buf());
        };
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("cannot grant the relative path {}", path.display()),
            ));
        }
        let canonical = canonical_form(path)
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidInput, reason))?;
        if canonical.parent().is_none() || canonical.file_name().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("cannot grant {}", canonical.display()),
            ));
        }
        match fs::symlink_metadata(&canonical) {
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not a regular file", canonical.display()),
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        granted.insert(canonical.clone());
        Ok(canonical)
    }

    /// Whether the canonical path `canonical` is an individually granted file.
    #[must_use]
    pub fn is_granted(&self, canonical: &Path) -> bool {
        match self {
            Self::Unrestricted => false,
            Self::Confined { granted, .. } => granted.contains(canonical),
        }
    }

    /// Authorise `path` (absolute; a relative path is taken relative to the root) for `access`.
    ///
    /// Unrestricted: returns `path` unchanged. Confined: returns the canonical authorised path
    /// (see the module documentation) or the reason it escapes the root. The user's ado
    /// directories are readable, never writable, here.
    pub fn authorize(&self, path: &Path, access: PathAccess) -> Result<PathBuf, PathDenied> {
        self.authorize_as(path, access, access == PathAccess::Read)
    }

    /// [`Self::authorize`] without the user's ado directories, for a caller that cannot say
    /// whether it will read or write (Mata's file functions).
    pub fn authorize_workspace(
        &self,
        path: &Path,
        access: PathAccess,
    ) -> Result<PathBuf, PathDenied> {
        self.authorize_as(path, access, false)
    }

    /// [`Self::authorize`] for a package command (`ssc`, `net install`, `ado uninstall`), which
    /// may also create, replace and remove entries beneath the user's ado directories.
    pub fn authorize_package(
        &self,
        path: &Path,
        access: PathAccess,
    ) -> Result<PathBuf, PathDenied> {
        self.authorize_as(path, access, true)
    }

    fn authorize_as(
        &self,
        path: &Path,
        access: PathAccess,
        in_ado_dirs: bool,
    ) -> Result<PathBuf, PathDenied> {
        let Self::Confined { root, granted, .. } = self else {
            return Ok(path.to_path_buf());
        };
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };
        let canonical = canonical_form(&absolute);
        let outcome = match &canonical {
            Ok(canonical) if canonical.starts_with(root) => Ok(canonical.clone()),
            Ok(canonical) if access != PathAccess::Dir && granted.contains(canonical) => {
                match fs::symlink_metadata(canonical) {
                    Ok(metadata) if !metadata.file_type().is_file() => Err(format!(
                        "the granted file {} is no longer a regular file",
                        canonical.display()
                    )),
                    _ => Ok(canonical.clone()),
                }
            }
            Ok(canonical) if self.ado_anchor(canonical).is_some() => {
                if in_ado_dirs {
                    Ok(canonical.clone())
                } else {
                    Err(format!(
                        "{} is in an ado directory outside the workspace root, which only \
                         package commands (ssc, net, ado) may change",
                        canonical.display()
                    ))
                }
            }
            Ok(canonical) => Err(format!(
                "it resolves to {}, outside the workspace root {}",
                canonical.display(),
                root.display()
            )),
            Err(reason) => Err(reason.clone()),
        };
        outcome.map_err(|reason| PathDenied {
            path: absolute.clone(),
            root: root.clone(),
            reason,
            access,
        })
    }

    /// `path` relative to the root as a `/`-separated string (`"."` for the root itself), when
    /// it is the canonical form of a path beneath the root.
    #[must_use]
    pub fn display_relative(&self, canonical: &Path) -> Option<String> {
        let root = self.root()?;
        let rel = canonical.strip_prefix(root).ok()?;
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Some(if parts.is_empty() {
            ".".to_string()
        } else {
            parts.join("/")
        })
    }

    /// Authorise `path` for reading and open it as a regular file through a descriptor walk
    /// that never follows a symbolic link (see the module documentation). Unrestricted: a plain
    /// open of `path`.
    pub fn open_confined_read(&self, path: &Path) -> Result<ConfinedFile, ConfinedOpenError> {
        self.open_leaf(path, PathAccess::Read, fd::Leaf::Read)
    }

    /// Authorise `path` for writing and open it (creating it per `mode`) through a descriptor
    /// walk that never follows a symbolic link; the parent directory must exist. The leaf must
    /// be a regular file. Unrestricted: a plain open of `path`.
    pub fn open_confined_write(
        &self,
        path: &Path,
        mode: WriteMode,
    ) -> Result<ConfinedFile, ConfinedOpenError> {
        self.open_leaf(path, PathAccess::Write, fd::Leaf::Write(mode))
    }

    /// Authorise `path` for writing and open its PARENT directory by a descriptor walk; returns
    /// the directory and the leaf name (for [`ConfinedDir::write_atomically`] and friends).
    pub fn open_confined_parent(
        &self,
        path: &Path,
    ) -> Result<(ConfinedDir, OsString), ConfinedOpenError> {
        let canonical = self
            .authorize(path, PathAccess::Write)
            .map_err(ConfinedOpenError::Denied)?;
        // The folder that holds the root is outside.
        if self.root() == Some(&*canonical) {
            return Err(self.denied(path, PathAccess::Write, "it is the workspace root"));
        }
        let name = canonical
            .file_name()
            .map(OsStr::to_os_string)
            .ok_or_else(|| self.denied(path, PathAccess::Write, "invalid file name"))?;
        let parent = canonical
            .parent()
            .ok_or_else(|| self.denied(path, PathAccess::Write, "invalid file name"))?;
        let dir = if self.is_confined() {
            ConfinedDir {
                dir: self.walk_dir(path, PathAccess::Write, parent)?,
                path: parent.to_path_buf(),
            }
        } else {
            open_unconfined_dir(parent, false)?
        };
        Ok((dir, name))
    }

    /// Open the directory that holds `path` to create or replace the entry `name`, its last
    /// component, whatever that is: a link there is not followed. The directory must be the root or
    /// beneath it, or `path` a granted file.
    pub(super) fn open_folder_of(
        &self,
        path: &Path,
        name: &OsStr,
    ) -> Result<ConfinedDir, ConfinedOpenError> {
        let access = PathAccess::Write;
        let parent = path
            .parent()
            .ok_or_else(|| self.denied(path, access, "invalid file name"))?;
        let Some(root) = self.root() else {
            return open_unconfined_dir(parent, false);
        };
        let folder = canonical_form(parent).map_err(|reason| self.denied(path, access, &reason))?;
        if !folder.starts_with(root) && !self.is_granted(&folder.join(name)) {
            return Err(self.denied(path, access, "it is outside the workspace root"));
        }
        Ok(ConfinedDir {
            dir: self.walk_dir(path, access, &folder)?,
            path: folder,
        })
    }

    /// Open directory `dir` for a package command, which creates, renames and removes entries
    /// through the returned descriptor; with `create`, make it and its missing parents first.
    ///
    /// Confined: `dir` must be canonical (as [`Self::authorize_package`] returned it) and beneath
    /// the root or an ado directory. It is walked exactly as given, so a component that has become
    /// a symbolic link since then fails the walk wherever it leads. A granted file never opens
    /// its directory here.
    pub fn open_package_dir(
        &self,
        dir: &Path,
        create: bool,
    ) -> Result<ConfinedDir, ConfinedOpenError> {
        if !self.is_confined() {
            return open_unconfined_dir(dir, create);
        }
        let access = PathAccess::Write;
        let anchor = self.trusted_anchor(dir).ok_or_else(|| {
            let reason = "it is outside the workspace root and the ado directories";
            self.denied(dir, access, reason)
        })?;
        Ok(ConfinedDir {
            dir: self.walk_from(anchor, dir, access, dir, create)?,
            path: dir.to_path_buf(),
        })
    }

    /// Open the lock file `name` next to the package install directory `target` (canonical),
    /// where every Rustata process looks for it; its directory is created when missing. Next to a
    /// pinned ado directory that may be outside everything this policy grants, so only the lock
    /// file is handed out, never the directory it is in. `None` when this policy does not reach
    /// that place at all (`target` is the workspace root).
    pub fn open_package_lock(
        &self,
        target: &Path,
        name: &OsStr,
    ) -> Result<Option<File>, ConfinedOpenError> {
        let access = PathAccess::Write;
        let parent = target
            .parent()
            .ok_or_else(|| self.denied(target, access, "invalid directory name"))?;
        let dir = match self {
            Self::Confined { ado_dirs, .. } => {
                let anchor = match (self.trusted_anchor(parent), ado_dirs.get(target)) {
                    (Some(anchor), _) => anchor,
                    // Missing when it was pinned: the walk creates the way to it.
                    (None, Some(anchor)) if parent.starts_with(anchor) => anchor,
                    (None, Some(_)) => parent,
                    (None, None) => return Ok(None),
                };
                ConfinedDir {
                    dir: self.walk_from(anchor, target, access, parent, true)?,
                    path: parent.to_path_buf(),
                }
            }
            Self::Unrestricted => open_unconfined_dir(parent, true)?,
        };
        dir.open_lock(name)
            .map(Some)
            .map_err(|error| ConfinedOpenError::Io {
                path: parent.join(name),
                error,
            })
    }

    fn denied(&self, path: &Path, access: PathAccess, reason: &str) -> ConfinedOpenError {
        ConfinedOpenError::Denied(PathDenied {
            path: path.to_path_buf(),
            root: self.root().map(Path::to_path_buf).unwrap_or_default(),
            reason: reason.to_string(),
            access,
        })
    }

    /// The directory a walk to the canonical path `dir` may start from: the root when `dir` lies
    /// beneath it, else the anchor of its ado directory.
    fn trusted_anchor(&self, dir: &Path) -> Option<&Path> {
        self.root()
            .filter(|root| dir.starts_with(root))
            .or_else(|| self.ado_anchor(dir))
    }

    /// Open directory `dir` (canonical, authorised) by a walk from its trusted anchor, or for a
    /// granted file's directory from the filesystem root.
    fn walk_dir(
        &self,
        requested: &Path,
        access: PathAccess,
        dir: &Path,
    ) -> Result<fd::Dir, ConfinedOpenError> {
        let filesystem_root: PathBuf = dir
            .components()
            .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
            .collect();
        let anchor = self.trusted_anchor(dir).unwrap_or(&filesystem_root);
        self.walk_from(anchor, requested, access, dir, false)
    }

    /// Open directory `dir`, beneath `anchor`, one component at a time from `anchor`. With
    /// `create`, missing components are created on the way.
    fn walk_from(
        &self,
        anchor: &Path,
        requested: &Path,
        access: PathAccess,
        dir: &Path,
        create: bool,
    ) -> Result<fd::Dir, ConfinedOpenError> {
        let rel = dir.strip_prefix(anchor).unwrap_or(dir);
        let io_error = |error: io::Error| ConfinedOpenError::Io {
            path: dir.to_path_buf(),
            error,
        };
        // Checked first, so that nothing is created on the way to a path that is refused.
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(self.denied(requested, access, "it is not a canonical path"));
        }
        let mut current = fd::Dir::open_trusted(anchor).map_err(io_error)?;
        // A link that has taken the place of the anchor, or of a directory above it, since the
        // anchor was pinned would start the walk somewhere else.
        if anchor.parent().is_some() && !current.is_at(anchor) {
            let reason = format!("{} is no longer a real directory", anchor.display());
            return Err(self.denied(requested, access, &reason));
        }
        for name in rel {
            let opened = match current.open_subdir(name) {
                Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                    match current.create_subdir(name) {
                        // Another process may have just created it: the open below still
                        // refuses anything but a real directory.
                        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                            return Err(io_error(error));
                        }
                        _ => current.open_subdir(name),
                    }
                }
                opened => opened,
            };
            current = opened.map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    io_error(error)
                } else {
                    self.denied(
                        requested,
                        access,
                        &format!(
                            "{} changed while it was being opened (component {} is no longer a \
                             real directory: {error})",
                            dir.display(),
                            Path::new(name).display()
                        ),
                    )
                }
            })?;
        }
        Ok(current)
    }

    fn open_leaf(
        &self,
        path: &Path,
        access: PathAccess,
        leaf: fd::Leaf,
    ) -> Result<ConfinedFile, ConfinedOpenError> {
        if !self.is_confined() {
            let file = leaf
                .open_plain(path)
                .map_err(|error| ConfinedOpenError::Io {
                    path: path.to_path_buf(),
                    error,
                })?;
            return Ok(ConfinedFile {
                file,
                path: path.to_path_buf(),
            });
        }
        let canonical = self
            .authorize(path, access)
            .map_err(ConfinedOpenError::Denied)?;
        let (Some(parent), Some(name)) = (canonical.parent(), canonical.file_name()) else {
            return Err(self.denied(path, access, "invalid file name"));
        };
        let dir = self.walk_dir(path, access, parent)?;
        let file = dir.open_leaf(name, leaf).map_err(|error| {
            let kind = error.kind();
            if matches!(
                kind,
                io::ErrorKind::NotFound
                    | io::ErrorKind::AlreadyExists
                    | io::ErrorKind::PermissionDenied
            ) || (cfg!(not(unix)) && kind != io::ErrorKind::InvalidInput)
            {
                ConfinedOpenError::Io {
                    path: canonical.clone(),
                    error,
                }
            } else {
                // ELOOP (a symbolic link swapped in after the check), ENOTDIR, ...
                self.denied(
                    path,
                    access,
                    &format!(
                        "{} changed while it was being opened ({error})",
                        canonical.display()
                    ),
                )
            }
        })?;
        let metadata = file.metadata().map_err(|error| ConfinedOpenError::Io {
            path: canonical.clone(),
            error,
        })?;
        if !metadata.file_type().is_file() {
            return Err(ConfinedOpenError::Io {
                path: canonical.clone(),
                error: io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not a regular file", canonical.display()),
                ),
            });
        }
        if let Some(real) = fd::real_path(&file) {
            let root = self.root().unwrap_or_else(|| Path::new(""));
            let still_inside = (real.starts_with(root) && real != root) || real == canonical;
            if !still_inside {
                return Err(self.denied(
                    path,
                    access,
                    &format!(
                        "it was redirected to {} while it was being opened",
                        real.display()
                    ),
                ));
            }
        }
        Ok(ConfinedFile {
            file,
            path: canonical,
        })
    }
}

/// Open directory `dir` for an unrestricted session, which trusts every path; with `create`, make
/// it and its missing parents first.
fn open_unconfined_dir(dir: &Path, create: bool) -> Result<ConfinedDir, ConfinedOpenError> {
    let path = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let made = if create {
        crate::outside::create_folders(path)
    } else {
        Ok(())
    };
    let opened = made
        .and_then(|()| fd::Dir::open_trusted(path))
        .map_err(|error| ConfinedOpenError::Io {
            path: path.to_path_buf(),
            error,
        })?;
    Ok(ConfinedDir {
        dir: opened,
        path: dir.to_path_buf(),
    })
}

/// The canonical form of absolute `path`: an existing entry is canonicalised (every `..` and
/// symbolic link resolved; a dangling link is refused); a missing one is its nearest existing
/// ancestor, canonicalised, joined with the missing remainder, which may only consist of plain
/// names (no `..`, no `.`).
pub(crate) fn canonical_form(path: &Path) -> Result<PathBuf, String> {
    // The nearest entry that exists decides, `path` itself first. It is looked up by its
    // components, without a trailing `/` or `/.`: with one the system follows a link in the last
    // place, and a link to a file or to nothing would pass for a missing entry.
    let components: Vec<Component<'_>> = path.components().collect();
    let mut split = components.len();
    let prefix = loop {
        let prefix: PathBuf = components[..split].iter().collect();
        if prefix.as_os_str().is_empty() {
            return Err("no part of it exists".to_string());
        }
        match fs::symlink_metadata(&prefix) {
            Ok(_) => break prefix,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                split -= 1;
            }
            Err(err) => return Err(format!("cannot inspect {}: {err}", prefix.display())),
        }
    };
    // The missing remainder may only name new entries (plain names, no `..`).
    let tail = &components[split..];
    if let Some(bad) = tail.iter().find(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!(
            "the missing part of the path contains `{}`",
            bad.as_os_str().to_string_lossy()
        ));
    }
    let mut resolved = fs::canonicalize(&prefix).map_err(|err| {
        format!(
            "cannot resolve {} ({err}); a dangling symbolic link is never followed",
            prefix.display()
        )
    })?;
    for component in tail {
        resolved.push(component.as_os_str());
    }
    Ok(resolved)
}

/// Descriptor primitives (no `libc` dependency: the few syscalls are declared directly, like
/// `runtime::ado_loader::safe_open`).
mod fd {
    use super::WriteMode;

    /// How a leaf is opened.
    #[derive(Debug, Clone, Copy)]
    pub(super) enum Leaf {
        Read,
        Write(WriteMode),
        /// An advisory lock file: created when missing, never truncated.
        Lock,
    }

    impl Leaf {
        /// An error if it would be opened for changes that must not be made now.
        fn may_open(self, path: &std::path::Path) -> std::io::Result<()> {
            match self {
                Self::Read => Ok(()),
                Self::Write(_) | Self::Lock => crate::outside::may_change_file(path),
            }
        }

        /// A plain (path-following) open, for unrestricted sessions.
        pub(super) fn open_plain(self, path: &std::path::Path) -> std::io::Result<std::fs::File> {
            self.may_open(path)?;
            let mut options = std::fs::OpenOptions::new();
            match self {
                Self::Read => options.read(true),
                Self::Write(WriteMode::Truncate) => options.write(true).create(true).truncate(true),
                Self::Write(WriteMode::Append) => options.append(true).create(true),
                Self::Write(WriteMode::CreateNew) => options.write(true).create_new(true),
                Self::Lock => options.read(true).write(true).create(true).truncate(false),
            };
            options.open(path)
        }
    }

    #[cfg(any(
        all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "riscv64",
                target_arch = "powerpc64",
                target_arch = "s390x",
                target_arch = "loongarch64"
            )
        ),
        target_os = "macos",
        target_os = "freebsd"
    ))]
    mod imp {
        use std::ffi::{CString, OsStr, c_char, c_int, c_uint};
        use std::fs::File;
        use std::io;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        use std::path::{Path, PathBuf};

        use super::Leaf;
        use crate::session::workspace::WriteMode;

        unsafe extern "C" {
            fn open(path: *const c_char, flags: c_int, ...) -> c_int;
            fn openat(dirfd: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
            fn renameat(
                olddirfd: c_int,
                oldpath: *const c_char,
                newdirfd: c_int,
                newpath: *const c_char,
            ) -> c_int;
            fn linkat(
                olddirfd: c_int,
                oldpath: *const c_char,
                newdirfd: c_int,
                newpath: *const c_char,
                flags: c_int,
            ) -> c_int;
            fn unlinkat(dirfd: c_int, path: *const c_char, flags: c_int) -> c_int;
            fn mkdirat(dirfd: c_int, path: *const c_char, mode: ModeT) -> c_int;
        }

        /// `mode_t`.
        #[cfg(target_os = "linux")]
        type ModeT = c_uint;
        #[cfg(not(target_os = "linux"))]
        type ModeT = u16;

        const O_RDONLY: c_int = 0;
        const O_WRONLY: c_int = 1;
        const O_RDWR: c_int = 2;
        #[cfg(target_os = "linux")]
        const O_CREAT: c_int = 0o100;
        #[cfg(target_os = "linux")]
        const O_EXCL: c_int = 0o200;
        #[cfg(target_os = "linux")]
        const O_TRUNC: c_int = 0o1_000;
        #[cfg(target_os = "linux")]
        const O_APPEND: c_int = 0o2_000;
        #[cfg(target_os = "linux")]
        const O_NONBLOCK: c_int = 0o4_000;
        #[cfg(target_os = "linux")]
        const O_CLOEXEC: c_int = 0o2_000_000;
        #[cfg(all(
            target_os = "linux",
            any(
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "powerpc64"
            )
        ))]
        const O_DIRECTORY: c_int = 0o40_000;
        #[cfg(all(
            target_os = "linux",
            any(
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "powerpc64"
            )
        ))]
        const O_NOFOLLOW: c_int = 0o100_000;
        #[cfg(all(
            target_os = "linux",
            not(any(
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "powerpc64"
            ))
        ))]
        const O_DIRECTORY: c_int = 0o200_000;
        #[cfg(all(
            target_os = "linux",
            not(any(
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "powerpc64"
            ))
        ))]
        const O_NOFOLLOW: c_int = 0o400_000;
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        const O_NONBLOCK: c_int = 0x0004;
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        const O_APPEND: c_int = 0x0008;
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        const O_NOFOLLOW: c_int = 0x0100;
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        const O_CREAT: c_int = 0x0200;
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        const O_TRUNC: c_int = 0x0400;
        #[cfg(any(target_os = "macos", target_os = "freebsd"))]
        const O_EXCL: c_int = 0x0800;
        #[cfg(target_os = "macos")]
        const O_DIRECTORY: c_int = 0x0010_0000;
        #[cfg(target_os = "macos")]
        const O_CLOEXEC: c_int = 0x0100_0000;
        #[cfg(target_os = "freebsd")]
        const O_DIRECTORY: c_int = 0x0002_0000;
        #[cfg(target_os = "freebsd")]
        const O_CLOEXEC: c_int = 0x0010_0000;
        const MODE_FILE: c_uint = 0o666;
        const MODE_DIR: ModeT = 0o777;

        fn cstring(bytes: &[u8]) -> io::Result<CString> {
            CString::new(bytes)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))
        }

        fn check(rc: c_int) -> io::Result<c_int> {
            if rc < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(rc)
            }
        }

        /// An owned directory descriptor.
        #[derive(Debug)]
        pub struct Dir(OwnedFd);

        impl Dir {
            /// Open a trusted directory by path (its own ancestors are trusted).
            pub fn open_trusted(path: &Path) -> io::Result<Self> {
                let c = cstring(path.as_os_str().as_bytes())?;
                // Safety: valid NUL-terminated path; the returned descriptor is owned below.
                let fd = check(unsafe { open(c.as_ptr(), O_RDONLY | O_DIRECTORY | O_CLOEXEC) })?;
                // Safety: `fd` is a freshly opened descriptor nobody else owns.
                Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
            }

            /// Whether this is the directory at the canonical path `path`, with no symbolic link
            /// on the way.
            pub fn is_at(&self, path: &Path) -> bool {
                match real_path(&self.0) {
                    Some(real) => real == path,
                    None => self.is_found_at(path).unwrap_or(false),
                }
            }

            /// [`Self::is_at`] where the system does not tell the path of a descriptor.
            pub fn is_found_at(&self, path: &Path) -> io::Result<bool> {
                let opened = File::from(self.0.try_clone()?).metadata()?;
                let found = std::fs::symlink_metadata(path)?;
                Ok(std::fs::canonicalize(path)? == path
                    && (opened.dev(), opened.ino()) == (found.dev(), found.ino()))
            }

            /// Open subdirectory `name` (one component) without following a symbolic link.
            pub fn open_subdir(&self, name: &OsStr) -> io::Result<Self> {
                let c = cstring(name.as_bytes())?;
                // Safety: valid directory descriptor + NUL-terminated single component.
                let fd = check(unsafe {
                    openat(
                        self.0.as_raw_fd(),
                        c.as_ptr(),
                        O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_DIRECTORY,
                    )
                })?;
                // Safety: freshly opened, owned descriptor.
                Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
            }

            /// Create subdirectory `name` (one component); an existing entry, even a symbolic
            /// link, fails with `AlreadyExists`.
            pub fn create_subdir(&self, name: &OsStr) -> io::Result<()> {
                crate::outside::may_change()?;
                let c = cstring(name.as_bytes())?;
                // Safety: valid directory descriptor + NUL-terminated single component.
                check(unsafe { mkdirat(self.0.as_raw_fd(), c.as_ptr(), MODE_DIR) }).map(|_| ())
            }

            /// Open leaf `name` (one component) without following a symbolic link (and without
            /// blocking on a FIFO); the caller `fstat`s it.
            pub fn open_leaf(&self, name: &OsStr, leaf: Leaf) -> io::Result<File> {
                leaf.may_open(Path::new(name))?;
                let flags = match leaf {
                    Leaf::Read => O_RDONLY,
                    Leaf::Write(WriteMode::Truncate) => O_WRONLY | O_CREAT | O_TRUNC,
                    Leaf::Write(WriteMode::Append) => O_WRONLY | O_CREAT | O_APPEND,
                    Leaf::Write(WriteMode::CreateNew) => O_WRONLY | O_CREAT | O_EXCL,
                    Leaf::Lock => O_RDWR | O_CREAT,
                } | O_NOFOLLOW
                    | O_CLOEXEC
                    | O_NONBLOCK;
                let c = cstring(name.as_bytes())?;
                // Safety: valid directory descriptor + NUL-terminated single component; the mode
                // argument is passed as the promoted `unsigned int` `openat` reads with `O_CREAT`.
                let fd =
                    check(unsafe { openat(self.0.as_raw_fd(), c.as_ptr(), flags, MODE_FILE) })?;
                // Safety: freshly opened, owned descriptor.
                Ok(unsafe { File::from_raw_fd(fd) })
            }

            /// Of a file: see [`super::super::ConfinedDir::rename`] for others.
            pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
                crate::outside::may_change_file(Path::new(to))?;
                let (a, b) = (cstring(from.as_bytes())?, cstring(to.as_bytes())?);
                let fd = self.0.as_raw_fd();
                // Safety: valid descriptors + NUL-terminated single components.
                check(unsafe { renameat(fd, a.as_ptr(), fd, b.as_ptr()) }).map(|_| ())
            }

            pub fn link(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
                crate::outside::may_change_file(Path::new(to))?;
                let (a, b) = (cstring(from.as_bytes())?, cstring(to.as_bytes())?);
                let fd = self.0.as_raw_fd();
                // Safety: valid descriptors + NUL-terminated single components; flags 0 never
                // follows a symbolic link `from`.
                check(unsafe { linkat(fd, a.as_ptr(), fd, b.as_ptr(), 0) }).map(|_| ())
            }

            pub fn unlink(&self, name: &OsStr) -> io::Result<()> {
                crate::outside::may_change_file(Path::new(name))?;
                let c = cstring(name.as_bytes())?;
                // Safety: valid descriptor + NUL-terminated single component.
                check(unsafe { unlinkat(self.0.as_raw_fd(), c.as_ptr(), 0) }).map(|_| ())
            }
        }

        /// Real path of an open file (`/proc/self/fd` on Linux; `None` elsewhere).
        #[cfg(target_os = "linux")]
        pub fn real_path(file: &impl AsRawFd) -> Option<PathBuf> {
            std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
        }

        #[cfg(not(target_os = "linux"))]
        pub fn real_path(_file: &impl AsRawFd) -> Option<PathBuf> {
            None
        }
    }

    #[cfg(not(any(
        all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "riscv64",
                target_arch = "powerpc64",
                target_arch = "s390x",
                target_arch = "loongarch64"
            )
        ),
        target_os = "macos",
        target_os = "freebsd"
    )))]
    mod imp {
        //! Path-based fallback (platforms without the descriptor walk, e.g. Windows): every
        //! component is `lstat`ed and symbolic links / reparse points are refused; not
        //! race-free.
        use std::ffi::OsStr;
        use std::fs::{self, File};
        use std::io;
        use std::path::{Path, PathBuf};

        use super::Leaf;

        #[derive(Debug)]
        pub struct Dir(PathBuf);

        fn refuse(path: &Path) -> io::Error {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing symlink or non-directory {}", path.display()),
            )
        }

        impl Dir {
            pub fn open_trusted(path: &Path) -> io::Result<Self> {
                if !fs::metadata(path)?.is_dir() {
                    return Err(refuse(path));
                }
                Ok(Self(path.to_path_buf()))
            }

            pub fn is_at(&self, path: &Path) -> bool {
                fs::canonicalize(path).is_ok_and(|real| real == path)
            }

            pub fn open_subdir(&self, name: &OsStr) -> io::Result<Self> {
                let path = self.0.join(name);
                let meta = fs::symlink_metadata(&path)?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(refuse(&path));
                }
                Ok(Self(path))
            }

            pub fn create_subdir(&self, name: &OsStr) -> io::Result<()> {
                crate::outside::may_change()?;
                fs::create_dir(self.0.join(name))
            }

            pub fn open_leaf(&self, name: &OsStr, leaf: Leaf) -> io::Result<File> {
                leaf.may_open(Path::new(name))?;
                let path = self.0.join(name);
                if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
                    return Err(refuse(&path));
                }
                leaf.open_plain(&path)
            }

            /// Of a file: see [`super::super::ConfinedDir::rename`] for others.
            pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
                crate::outside::may_change_file(Path::new(to))?;
                fs::rename(self.0.join(from), self.0.join(to))
            }

            pub fn link(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
                crate::outside::may_change_file(Path::new(to))?;
                fs::hard_link(self.0.join(from), self.0.join(to))
            }

            pub fn unlink(&self, name: &OsStr) -> io::Result<()> {
                crate::outside::may_change_file(Path::new(name))?;
                fs::remove_file(self.0.join(name))
            }
        }

        pub fn real_path(_file: &File) -> Option<PathBuf> {
            None
        }
    }

    pub(super) use imp::{Dir, real_path};
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    fn setup() -> (tempfile::TempDir, tempfile::TempDir, WorkspaceRootPolicy) {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("sub")).unwrap();
        fs::write(root.path().join("sub/data.dta"), b"x").unwrap();
        fs::write(outside.path().join("secret.dta"), b"s").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), root.path().join("link_out")).unwrap();
            std::os::unix::fs::symlink(root.path().join("sub"), root.path().join("link_in"))
                .unwrap();
            std::os::unix::fs::symlink(
                outside.path().join("missing.dta"),
                root.path().join("dangling.dta"),
            )
            .unwrap();
        }
        let policy = WorkspaceRootPolicy::confined(root.path()).unwrap();
        (root, outside, policy)
    }

    #[test]
    fn unrestricted_returns_every_path_unchanged() {
        let policy = WorkspaceRootPolicy::Unrestricted;
        let p = Path::new("/definitely/../not/checked");
        assert_eq!(policy.authorize(p, PathAccess::Read).unwrap(), p);
        assert!(policy.root().is_none());
        assert!(!policy.is_confined());
    }

    #[test]
    fn confined_allows_existing_and_new_entries_beneath_the_root() {
        let (root, _outside, policy) = setup();
        let canonical_root = fs::canonicalize(root.path()).unwrap();
        let read = policy
            .authorize(&root.path().join("sub/data.dta"), PathAccess::Read)
            .unwrap();
        assert_eq!(read, canonical_root.join("sub/data.dta"));
        let new = policy
            .authorize(&root.path().join("sub/new/out.dta"), PathAccess::Write)
            .unwrap();
        assert_eq!(new, canonical_root.join("sub/new/out.dta"));
        let via_inner_link = policy
            .authorize(&root.path().join("link_in/out.dta"), PathAccess::Write)
            .unwrap();
        assert_eq!(via_inner_link, canonical_root.join("sub/out.dta"));
        assert_eq!(
            policy.display_relative(&via_inner_link).as_deref(),
            Some("sub/out.dta")
        );
        assert_eq!(
            policy.display_relative(&canonical_root).as_deref(),
            Some(".")
        );
        // `..` that stays inside is fine when every component exists.
        let back_in = policy
            .authorize(&root.path().join("sub/../sub/data.dta"), PathAccess::Read)
            .unwrap();
        assert_eq!(back_in, canonical_root.join("sub/data.dta"));
    }

    #[test]
    fn confined_rejects_traversal_outside_symlinks_and_dangling_links() {
        let (root, outside, policy) = setup();
        for (path, access) in [
            (root.path().join("../escape.dta"), PathAccess::Write),
            (root.path().join("sub/../../escape.dta"), PathAccess::Write),
            (
                root.path().join("missing/../../escape.dta"),
                PathAccess::Write,
            ),
            (root.path().join("link_out/secret.dta"), PathAccess::Read),
            (root.path().join("link_out/new.dta"), PathAccess::Write),
            (root.path().join("link_out"), PathAccess::Dir),
            (root.path().join("dangling.dta"), PathAccess::Write),
            (root.path().join("dangling.dta/x.dta"), PathAccess::Write),
            (outside.path().join("secret.dta"), PathAccess::Read),
            (PathBuf::from("/tmp"), PathAccess::Dir),
        ] {
            let err = policy.authorize(&path, access).unwrap_err();
            assert!(
                err.to_string().starts_with(WORKSPACE_DENIED_PREFIX),
                "{}: {err}",
                path.display()
            );
        }
    }

    /// The system follows a link that a `/` or `/.` comes after; the policy sees it all the same.
    #[cfg(unix)]
    #[test]
    fn a_trailing_slash_does_not_hide_a_link() {
        use std::os::unix::fs::symlink;
        let (root, outside, policy) = setup();
        let root = fs::canonicalize(root.path()).unwrap();
        symlink(outside.path().join("secret.dta"), root.join("file")).unwrap();
        symlink(root.join("loop"), root.join("loop")).unwrap();
        symlink(root.join("sub/data.dta"), root.join("inside")).unwrap();
        for end in ["", "/", "/.", "//./"] {
            for link in ["file", "dangling.dta", "loop", "link_out"] {
                let path = root.join(format!("{link}{end}"));
                for access in [PathAccess::Read, PathAccess::Write, PathAccess::Dir] {
                    assert!(policy.authorize(&path, access).is_err(), "{link}{end}");
                    assert!(policy.authorize_workspace(&path, access).is_err());
                    assert!(policy.authorize_package(&path, access).is_err());
                }
            }
            for (name, real) in [
                ("inside", "sub/data.dta"),
                ("link_in", "sub"),
                ("new", "new"),
                ("sub/new", "sub/new"),
            ] {
                let path = root.join(format!("{name}{end}"));
                let authorized = policy.authorize(&path, PathAccess::Read).unwrap();
                assert_eq!(authorized, root.join(real), "{name}{end}");
            }
        }
    }

    #[test]
    fn confined_requires_an_existing_directory_root() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        fs::write(&file, b"").unwrap();
        assert!(WorkspaceRootPolicy::confined(&file).is_err());
        assert!(WorkspaceRootPolicy::confined(dir.path().join("missing")).is_err());
    }

    #[test]
    fn granted_files_are_exact_and_never_widen_the_root() {
        let (root, outside, mut policy) = setup();
        let canonical_root = fs::canonicalize(root.path()).unwrap();
        let canonical_outside = fs::canonicalize(outside.path()).unwrap();
        fs::write(outside.path().join("sibling.dta"), b"t").unwrap();
        fs::create_dir(outside.path().join("dir.dta")).unwrap();
        let secret = outside.path().join("secret.dta");

        // Directories, relative paths and filesystem roots are never granted.
        assert!(policy.grant_file(&outside.path().join("dir.dta")).is_err());
        assert!(policy.grant_file(Path::new("relative.dta")).is_err());
        assert!(policy.grant_file(Path::new("/")).is_err());

        let granted = policy.grant_file(&secret).unwrap();
        assert_eq!(granted, canonical_outside.join("secret.dta"));
        assert_eq!(policy.root(), Some(canonical_root.as_path()));
        assert!(policy.is_granted(&granted));
        assert_eq!(
            policy.authorize(&secret, PathAccess::Read).unwrap(),
            granted
        );
        assert_eq!(
            policy.authorize(&secret, PathAccess::Write).unwrap(),
            granted
        );
        // A not-yet-existing save target can be granted too.
        let save_as = policy.grant_file(&outside.path().join("new.dta")).unwrap();
        assert_eq!(
            policy
                .authorize(&outside.path().join("new.dta"), PathAccess::Write)
                .unwrap(),
            save_as
        );
        // Siblings, the directory itself, `/` and directory access stay denied.
        for (path, access) in [
            (outside.path().join("sibling.dta"), PathAccess::Read),
            (outside.path().join("other.dta"), PathAccess::Write),
            (outside.path().to_path_buf(), PathAccess::Dir),
            (outside.path().to_path_buf(), PathAccess::Read),
            (secret.clone(), PathAccess::Dir),
            (PathBuf::from("/"), PathAccess::Dir),
        ] {
            assert!(
                policy.authorize(&path, access).is_err(),
                "{} ({access:?})",
                path.display()
            );
        }
        // Root-relative paths still resolve beneath the unchanged root.
        assert_eq!(
            policy
                .authorize(Path::new("sub/data.dta"), PathAccess::Read)
                .unwrap(),
            canonical_root.join("sub/data.dta")
        );
        let mut read = String::new();
        policy
            .open_confined_read(&secret)
            .unwrap()
            .file
            .read_to_string(&mut read)
            .unwrap();
        assert_eq!(read, "s");
        assert!(
            policy
                .open_confined_read(&outside.path().join("sibling.dta"))
                .unwrap_err()
                .is_denied()
        );
    }

    /// Whether an ordinary and a package command may use `path`: `(read, write, dir, package)`.
    fn access_of(policy: &WorkspaceRootPolicy, path: &Path) -> (bool, bool, bool, bool) {
        (
            policy.authorize(path, PathAccess::Read).is_ok(),
            policy.authorize(path, PathAccess::Write).is_ok(),
            policy.authorize(path, PathAccess::Dir).is_ok(),
            policy.authorize_package(path, PathAccess::Write).is_ok(),
        )
    }

    const ADO: (bool, bool, bool, bool) = (true, false, false, true);
    const DENIED: (bool, bool, bool, bool) = (false, false, false, false);

    #[test]
    fn granted_ado_dirs_are_read_only_except_for_package_commands() {
        let (root, home, mut policy) = setup();
        let ado = home.path().join(".rustata/ado");
        let plus = ado.join("plus");
        // Without a grant the ado directories are outside the root like anything else.
        assert_eq!(access_of(&policy, &plus), DENIED);
        // Nothing exists yet, and granting creates nothing.
        policy.grant_ado_dirs(
            [ado.join("personal"), plus.clone(), ado.clone()]
                .iter()
                .map(PathBuf::as_path),
        );
        assert!(!home.path().join(".rustata").exists());
        let canonical_ado = fs::canonicalize(home.path()).unwrap().join(".rustata/ado");
        let member = plus.join("d/demo.ado");
        for path in [&ado, &plus, &member] {
            assert_eq!(access_of(&policy, path), ADO, "{}", path.display());
        }
        assert!(policy.contains_canonical(&canonical_ado.join("plus")));
        // The way to it, its siblings and `..` out of it stay denied.
        for path in [
            home.path().to_path_buf(),
            home.path().join(".rustata"),
            home.path().join(".rustata/other/x.ado"),
            home.path().join("secret.dta"),
            home.path().join(".rustata/ado2/x.ado"),
            ado.join("../../secret.dta"),
        ] {
            assert_eq!(access_of(&policy, &path), DENIED, "{}", path.display());
        }
        // A package command creates the missing directories, then `..` resolves and is refused.
        let letter = canonical_ado.join("plus/d");
        assert!(policy.open_package_dir(&letter, false).is_err());
        let dir = policy.open_package_dir(&letter, true).unwrap();
        let mut demo = dir.create_new(OsStr::new("demo.ado")).unwrap();
        demo.write_all(b"ado").unwrap();
        assert_eq!(access_of(&policy, &ado.join("../../secret.dta")), DENIED);
        let mut text = String::new();
        let mut opened = policy.open_confined_read(&member).unwrap();
        opened.file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "ado");
        // No other command can open the same file for writing, or its directory.
        for denied in [
            policy
                .open_confined_write(&member, WriteMode::Truncate)
                .err(),
            policy.open_confined_parent(&member).err(),
        ] {
            let text = denied.expect("denied").to_string();
            assert!(text.starts_with(WORKSPACE_DENIED_PREFIX), "{text}");
            assert!(text.contains("only package commands"), "{text}");
        }
        assert_eq!(fs::read_to_string(&member).unwrap(), "ado");
        // Nor may a caller that has not said it only reads.
        assert!(
            policy
                .authorize_workspace(&member, PathAccess::Read)
                .is_err()
        );
        // The workspace itself is unaffected.
        let inside = root.path().join("sub/new.dta");
        assert_eq!(access_of(&policy, &inside), (true, true, true, true));
    }

    #[test]
    fn ado_dirs_that_cannot_be_pinned_stay_denied() {
        let (_root, home, mut policy) = setup();
        let file = home.path().join("file");
        fs::write(&file, b"").unwrap();
        let installed = home.path().join("stata19/ado/base");
        fs::create_dir_all(&installed).unwrap();
        // Granted together with a good directory beneath one of them, which is still pinned.
        let plus = home.path().join("plus");
        policy.grant_ado_dirs([
            Path::new("/"),
            Path::new("relative/ado"),
            &file,
            &installed,
            &plus,
        ]);
        assert_eq!(access_of(&policy, &plus.join("d/x.ado")), ADO);
        assert_eq!(access_of(&policy, &home.path().join("secret.dta")), DENIED);
        for path in [&file, &installed.join("x.ado")] {
            assert_eq!(access_of(&policy, path), DENIED, "{}", path.display());
        }
        // An unrestricted policy has nothing to grant.
        let mut unrestricted = WorkspaceRootPolicy::Unrestricted;
        unrestricted.grant_ado_dirs([home.path()]);
        assert_eq!(unrestricted, WorkspaceRootPolicy::Unrestricted);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_never_lead_out_of_a_granted_ado_dir() {
        use std::os::unix::fs::symlink;

        // The user's own link to the ado directory is followed when it is granted ...
        let (_root, home, mut policy) = setup();
        let secrets = tempfile::tempdir().unwrap();
        fs::write(secrets.path().join("secret.ado"), b"s").unwrap();
        let real = home.path().join("dotfiles");
        fs::create_dir_all(real.join("ado/plus")).unwrap();
        symlink(&real, home.path().join(".rustata")).unwrap();
        let ado = home.path().join(".rustata/ado");
        policy.grant_ado_dirs([ado.as_path()]);
        assert_eq!(access_of(&policy, &ado.join("plus/x.ado")), ADO);
        assert_eq!(access_of(&policy, &real.join("other")), DENIED);
        // ... but a link, live or dangling, beneath it is not.
        symlink(secrets.path(), ado.join("plus/s")).unwrap();
        symlink(secrets.path().join("secret.ado"), ado.join("plus/leaf.ado")).unwrap();
        symlink(secrets.path().join("missing"), ado.join("plus/m")).unwrap();
        for path in [
            "plus/s",
            "plus/s/secret.ado",
            "plus/s/new.ado",
            "plus/leaf.ado",
        ] {
            assert_eq!(access_of(&policy, &ado.join(path)), DENIED, "{path}");
        }
        assert_eq!(access_of(&policy, &ado.join("plus/m")), DENIED);
        let canonical_plus = fs::canonicalize(ado.join("plus")).unwrap();
        for linked in ["s", "m", "m/new"] {
            let opened = policy.open_package_dir(&canonical_plus.join(linked), true);
            assert!(opened.unwrap_err().is_denied(), "{linked}");
        }
        // Re-pointing the user's link after the grant grants nothing new.
        fs::remove_file(home.path().join(".rustata")).unwrap();
        symlink(secrets.path(), home.path().join(".rustata")).unwrap();
        assert_eq!(access_of(&policy, &ado.join("secret.ado")), DENIED);

        // A directory missing when granted cannot be replaced by a link, live or dangling.
        for target in [secrets.path().to_path_buf(), secrets.path().join("missing")] {
            let (_root, home, mut policy) = setup();
            let ado = home.path().join(".rustata/ado");
            policy.grant_ado_dirs([ado.as_path()]);
            let canonical = policy.authorize_package(&ado, PathAccess::Write).unwrap();
            symlink(&target, home.path().join(".rustata")).unwrap();
            assert_eq!(access_of(&policy, &ado.join("plus")), DENIED);
            // Even a link planted between the check and the walk is refused, not followed.
            let raced = policy.open_package_dir(&canonical, true);
            assert!(raced.unwrap_err().is_denied());
            let lock = policy.open_package_lock(&canonical.join("plus"), OsStr::new("lock"));
            assert!(lock.unwrap_err().is_denied());
            assert_eq!(fs::read_dir(secrets.path()).unwrap().count(), 1);
        }

        // A dangling link in place of the ado directory is not granted at all.
        let (_root, home, mut policy) = setup();
        symlink(home.path().join("gone"), home.path().join("ado")).unwrap();
        policy.grant_ado_dirs([home.path().join("ado").as_path()]);
        assert_eq!(access_of(&policy, &home.path().join("ado/plus")), DENIED);
        assert_eq!(access_of(&policy, &home.path().join("gone/plus")), DENIED);

        // The user's own link from inside one ado directory to another place grants both.
        let (_root, home, mut policy) = setup();
        let (ado, disk) = (home.path().join("ado"), home.path().join("disk/plus"));
        fs::create_dir(&ado).unwrap();
        fs::create_dir_all(&disk).unwrap();
        symlink(&disk, ado.join("plus")).unwrap();
        policy.grant_ado_dirs([ado.join("plus").as_path(), ado.as_path()]);
        for path in [ado.join("plus/d/x.ado"), ado.join("personal/x.ado")] {
            assert_eq!(access_of(&policy, &path), ADO, "{}", path.display());
        }
        assert_eq!(access_of(&policy, &home.path().join("disk/other")), DENIED);
    }

    #[test]
    fn package_directories_and_locks_open_nothing_beside_them() {
        let (_root, home, mut policy) = setup();
        let home = fs::canonicalize(home.path()).unwrap();
        policy.grant_file(&home.join("secret.dta")).unwrap();
        policy.grant_ado_dirs([home.join("ado").as_path()]);
        // A granted file is granted alone: its directory stays closed to package commands.
        assert!(
            policy
                .open_package_dir(&home, false)
                .unwrap_err()
                .is_denied()
        );
        // The lock file next to a pinned directory opens, for that directory only.
        let name = OsStr::new(".ado.lock");
        policy.open_package_lock(&home.join("ado"), name).unwrap();
        assert!(home.join(".ado.lock").is_file());
        for other in [home.join("other"), home.clone()] {
            let lock = policy.open_package_lock(&other, OsStr::new("lock"));
            assert!(lock.unwrap().is_none(), "{}", other.display());
        }
        #[cfg(unix)]
        {
            fs::remove_file(home.join(".ado.lock")).unwrap();
            std::os::unix::fs::symlink(home.join("planted"), home.join(".ado.lock")).unwrap();
            assert!(policy.open_package_lock(&home.join("ado"), name).is_err());
            assert!(!home.join("planted").exists());
        }
    }

    /// Nothing is opened or created through a link that has taken the place of a pinned directory,
    /// or of the one holding it, since it was pinned.
    #[cfg(unix)]
    #[test]
    fn pinned_directories_replaced_by_links_are_refused() {
        let name = OsStr::new(".ado.lock");
        for (exists, swapped) in [(true, "data"), (false, "data"), (true, "data/ado")] {
            let case = format!("{swapped}, pinned when {exists}");
            let (_root, home, mut policy) = setup();
            let home = fs::canonicalize(home.path()).unwrap();
            let (ado, elsewhere) = (home.join("data/ado"), home.join("elsewhere"));
            fs::create_dir_all(if exists { &ado } else { ado.parent().unwrap() }).unwrap();
            fs::create_dir_all(elsewhere.join("ado")).unwrap();
            policy.grant_ado_dirs([ado.as_path()]);
            assert!(policy.open_package_dir(&ado, true).is_ok(), "{case}");
            fs::rename(home.join(swapped), home.join("moved")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, home.join(swapped)).unwrap();
            if swapped == "data" {
                let lock = policy.open_package_lock(&ado, name);
                assert!(lock.unwrap_err().is_denied(), "{case}");
            }
            for create in [true, false] {
                let dir = policy.open_package_dir(&ado, create);
                assert!(dir.unwrap_err().is_denied(), "{case}");
            }
            let left = |dir: &Path| fs::read_dir(dir).unwrap().count();
            assert_eq!(
                (left(&elsewhere), left(&elsewhere.join("ado"))),
                (1, 0),
                "{case}"
            );
        }
    }

    /// The check used where the system does not tell the path of a descriptor agrees with the one
    /// used on Linux.
    #[cfg(unix)]
    #[test]
    fn a_directory_is_only_at_its_own_path_without_links() {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let (real, other) = (base.join("real"), base.join("other"));
        fs::create_dir_all(real.join("sub")).unwrap();
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&real, base.join("link")).unwrap();
        for (opened, path, expected) in [
            (real.join("sub"), real.join("sub"), true),
            (base.join("link/sub"), base.join("link/sub"), false),
            (base.join("link"), base.join("link"), false),
            (base.join("link"), real.clone(), true),
            (real, other, false),
        ] {
            let dir = fd::Dir::open_trusted(&opened).unwrap();
            assert_eq!(dir.is_at(&path), expected, "{}", path.display());
            assert_eq!(
                dir.is_found_at(&path).unwrap(),
                expected,
                "{}",
                path.display()
            );
        }
    }

    /// The lock is beside a pinned directory even where a directory further up may be entered but
    /// not listed (`/home` with mode 0711), as for the command line.
    #[cfg(unix)]
    #[test]
    fn package_lock_needs_no_access_above_the_directory_it_is_in() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_root, base, mut policy) = setup();
        let homes = fs::canonicalize(base.path()).unwrap().join("homes");
        let ado = homes.join("alice/myado");
        fs::create_dir_all(&ado).unwrap();
        policy.grant_ado_dirs([ado.as_path()]);
        fs::set_permissions(&homes, fs::Permissions::from_mode(0o311)).unwrap();
        let lock = policy.open_package_lock(&ado, OsStr::new(".myado.lock"));
        fs::set_permissions(&homes, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(lock.unwrap().is_some());
        assert!(homes.join("alice/.myado.lock").is_file());
    }

    #[test]
    fn confined_opens_read_write_and_commit_through_descriptors() {
        let (root, _outside, policy) = setup();
        let mut text = String::new();
        policy
            .open_confined_read(&root.path().join("link_in/data.dta"))
            .unwrap()
            .file
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "x");
        let mut out = policy
            .open_confined_write(&root.path().join("sub/out.txt"), WriteMode::CreateNew)
            .unwrap();
        out.file.write_all(b"one").unwrap();
        assert_eq!(
            policy
                .open_confined_write(&root.path().join("sub/out.txt"), WriteMode::CreateNew)
                .unwrap_err()
                .io_kind(),
            Some(io::ErrorKind::AlreadyExists)
        );
        policy
            .open_confined_write(&root.path().join("sub/out.txt"), WriteMode::Append)
            .unwrap()
            .file
            .write_all(b"two")
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("sub/out.txt")).unwrap(),
            "onetwo"
        );
        assert_eq!(
            policy
                .open_confined_read(&root.path().join("sub/missing.txt"))
                .unwrap_err()
                .io_kind(),
            Some(io::ErrorKind::NotFound)
        );
        assert!(
            policy
                .open_confined_read(&root.path().join("link_out/secret.dta"))
                .unwrap_err()
                .is_denied()
        );
        let (dir, name) = policy
            .open_confined_parent(&root.path().join("sub/atomic.do"))
            .unwrap();
        dir.write_atomically(&name, b"first", false).unwrap();
        assert_eq!(
            dir.write_atomically(&name, b"second", false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        dir.write_atomically(&name, b"third", true).unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("sub/atomic.do")).unwrap(),
            "third"
        );
        // As on a file system without hard links.
        let taken = dir.rename_to_new(OsStr::new("missing"), &name).unwrap_err();
        assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists);
        dir.rename(&name, OsStr::new("ready")).unwrap();
        assert!(dir.rename_to_new(OsStr::new("missing"), &name).is_err());
        assert!(dir.open_read(&name).is_err());
        dir.rename_to_new(OsStr::new("ready"), &name).unwrap();
        // Opening the root as a file would give the folder it is in.
        let above = policy.open_confined_parent(root.path()).unwrap_err();
        assert!(above.is_denied());
        let leftovers: Vec<_> = fs::read_dir(root.path().join("sub"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    /// A directory swapped for a symbolic link AFTER the path was authorised cannot redirect
    /// the open (the descriptor walk refuses the link instead of following it).
    #[cfg(unix)]
    #[test]
    fn a_directory_swapped_for_a_symlink_after_authorisation_cannot_redirect_a_write() {
        let (root, outside, policy) = setup();
        fs::create_dir(root.path().join("swap")).unwrap();
        let target = root.path().join("swap/out.txt");
        let authorised = policy.authorize(&target, PathAccess::Write).unwrap();
        // The attacker swaps the authorised directory for a link to the outside directory.
        fs::remove_dir(root.path().join("swap")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("swap")).unwrap();
        // The walk of the CANONICAL authorised path refuses the swapped component.
        let walked = policy.walk_dir(&target, PathAccess::Write, authorised.parent().unwrap());
        assert!(matches!(walked, Err(ConfinedOpenError::Denied(_))));
        // And a fresh open re-authorises and refuses too.
        assert!(
            policy
                .open_confined_write(&target, WriteMode::Truncate)
                .unwrap_err()
                .is_denied()
        );
        assert!(!outside.path().join("out.txt").exists());
        // A leaf swapped for a symbolic link is never followed either.
        fs::remove_file(root.path().join("swap")).unwrap();
        fs::create_dir(root.path().join("swap")).unwrap();
        let dir = policy
            .walk_dir(&target, PathAccess::Write, authorised.parent().unwrap())
            .unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.dta"),
            root.path().join("swap/out.txt"),
        )
        .unwrap();
        assert!(
            dir.open_leaf(OsStr::new("out.txt"), fd::Leaf::Write(WriteMode::Truncate))
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(outside.path().join("secret.dta")).unwrap(),
            "s"
        );
    }
}
