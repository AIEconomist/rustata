//! Open `log using` files.
//!
//! Logged text reaches its file while the commands still run, so a do-file that stops with an
//! error, ends without `log close` or is killed keeps its log. A background thread per open log
//! appends whatever has gathered, at most once every [`FLUSH_DELAY`]: a line costs no system call.
//! The session also writes the rest itself before a command touches the log or lists a folder (a
//! do-file may read its own open log), before a shell command, and when a run ends.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{ConfinedOpenError, MemoryFs, SessionError, WorkspaceRootPolicy, WriteMode};

/// How long logged text may wait in memory while commands run.
const FLUSH_DELAY: Duration = Duration::from_millis(150);

/// One open `log using` file. Clones share the log; when the last one is dropped, the text that
/// is still in memory is written.
#[derive(Debug, Clone)]
pub struct OpenLog {
    /// Log name (`name()`), or `<unnamed>` for the default log.
    pub name: String,
    pub path: PathBuf,
    /// SMCL (`true`) or plain-text log, as reported in `r(type)`.
    pub smcl: bool,
    /// Logging is on (`log on`) or suspended (`log off`).
    pub on: bool,
    writer: Arc<LogWriter>,
}

/// Where a log file lives.
#[derive(Debug)]
pub(super) enum LogPlace {
    Disk(WorkspaceRootPolicy),
    Memory(MemoryFs),
}

#[derive(Debug)]
struct LogWriter(Arc<Shared>);

/// What a log shares with its background thread.
#[derive(Debug)]
struct Shared {
    path: PathBuf,
    place: LogPlace,
    gathered: Mutex<Gathered>,
    /// Signals the thread: the first text after a pause, or `closed`.
    changed: Condvar,
    /// Held for a whole write, so that text reaches the file in order.
    file: Mutex<FileState>,
}

#[derive(Debug, Default)]
struct Gathered {
    /// Everything logged since `log using`. It stays in memory until the log is closed: a log
    /// whose file was erased meanwhile is written again in full.
    text: Vec<u8>,
    /// The thread waits for the next text.
    idle: bool,
    closed: bool,
}

#[derive(Debug, Default)]
struct FileState {
    /// How much of [`Gathered::text`] is in the file.
    written: usize,
    /// Length of the file after the last write.
    len: u64,
    /// The last write failed, and [`OpenLog::end_run`] said so.
    reported: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl OpenLog {
    /// A log whose file `log using` has just created, emptied or found.
    pub(super) fn new(name: String, path: PathBuf, smcl: bool, place: LogPlace) -> Self {
        // A browser session has no threads, and nobody reads its files while a command runs.
        let threaded = matches!(place, LogPlace::Disk(_));
        let shared = Arc::new(Shared {
            path: path.clone(),
            place,
            gathered: Mutex::default(),
            changed: Condvar::new(),
            file: Mutex::default(),
        });
        if threaded {
            let shared = Arc::clone(&shared);
            // Without a thread the text is written when the run ends.
            let _ = std::thread::Builder::new()
                .name("rustata-log".to_string())
                .stack_size(256 * 1024)
                .spawn(move || shared.write_while_open());
        }
        Self {
            name,
            path,
            smcl,
            on: true,
            writer: Arc::new(LogWriter(shared)),
        }
    }

    /// Log `text`, followed by a line end when `newline`.
    pub(super) fn append(&self, text: &str, newline: bool) {
        let shared = &self.writer.0;
        let mut gathered = lock(&shared.gathered);
        gathered.text.extend_from_slice(text.as_bytes());
        if newline {
            gathered.text.push(b'\n');
        }
        if std::mem::take(&mut gathered.idle) {
            shared.changed.notify_all();
        }
    }

    /// Whether `path` could be this log: it has the same file name, in any case.
    pub(super) fn has_name_of(&self, path: &Path) -> bool {
        let name = |path: &Path| path.file_name().map(|name| name.to_ascii_lowercase());
        name(path) == name(&self.path)
    }

    /// Bring the file up to date. A failed write is tried again with the next one.
    pub(super) fn sync(&self) {
        let _ = self.writer.0.write(false);
    }

    /// [`Self::sync`] at the end of a run, whose caller must hear that the log is not on disk
    /// (a full disk). Later runs are not failed again for it until a write has worked.
    pub(super) fn end_run(&self) -> Result<(), SessionError> {
        let shared = &self.writer.0;
        let result = shared.write(false);
        let known = std::mem::replace(&mut lock(&shared.file).reported, result.is_err());
        match result {
            Err(err) if !known => Err(self.write_error(&err)),
            _ => Ok(()),
        }
    }

    /// `log close`: write the rest, and the whole log if its file was erased meanwhile.
    pub(crate) fn close(&self) -> io::Result<()> {
        self.writer.0.write(true)
    }

    /// `r(603)` for a log that cannot be written.
    pub(crate) fn write_error(&self, err: &io::Error) -> SessionError {
        SessionError::runtime(
            603,
            format!("file {} could not be written: {err}", self.path.display()),
        )
    }
}

impl Drop for LogWriter {
    fn drop(&mut self) {
        let _ = self.0.write(false);
        lock(&self.0.gathered).closed = true;
        self.0.changed.notify_all();
    }
}

impl Shared {
    /// The background thread: append the text of each [`FLUSH_DELAY`] until the log is closed.
    fn write_while_open(&self) {
        let mut seen = 0;
        loop {
            let mut gathered = lock(&self.gathered);
            gathered.idle = gathered.text.len() == seen;
            gathered = self
                .changed
                .wait_while(gathered, |g| g.idle && !g.closed)
                .unwrap_or_else(PoisonError::into_inner);
            gathered = self
                .changed
                .wait_timeout_while(gathered, FLUSH_DELAY, |g| !g.closed)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            if gathered.closed {
                return;
            }
            seen = gathered.text.len();
            drop(gathered);
            // An error is kept for `log close` or the end of the run, which try again.
            let _ = self.write(false);
        }
    }

    /// Append the text that is not in the file yet. A file erased while its log is open stays
    /// away until `closing`, which writes the whole log again.
    fn write(&self, closing: bool) -> io::Result<()> {
        let mut file = lock(&self.file);
        if !closing && lock(&self.gathered).text.len() == file.written {
            return Ok(());
        }
        match &self.place {
            LogPlace::Disk(policy) => {
                if !closing && !self.path.exists() {
                    return Ok(());
                }
                let mut out = policy
                    .open_confined_write(&self.path, WriteMode::Append)
                    .map_err(|err| match err {
                        ConfinedOpenError::Io { error, .. } => error,
                        ConfinedOpenError::Denied(denied) => io::Error::other(denied.to_string()),
                    })?
                    .file;
                let found = out.metadata()?;
                let text = self.missing(&mut file, found.is_file().then_some(found.len()));
                let mut rest = text.as_slice();
                while !rest.is_empty() {
                    match out.write(rest) {
                        Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                        Ok(n) => {
                            file.written += n;
                            file.len += n as u64;
                            rest = &rest[n..];
                        }
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                        Err(err) => return Err(err),
                    }
                }
            }
            LogPlace::Memory(fs) => {
                let found = fs.file_len(&self.path);
                if !closing && found.is_none() {
                    return Ok(());
                }
                let text = self.missing(&mut file, Some(found.unwrap_or(0)));
                fs.append_bytes(&self.path, &text)?;
                file.written += text.len();
                file.len += text.len() as u64;
            }
        }
        Ok(())
    }

    /// The text a file of `len` bytes lacks (`None`: a device). A file shorter than this log left
    /// it was erased or replaced, so it lacks the whole log.
    fn missing(&self, file: &mut FileState, len: Option<u64>) -> Vec<u8> {
        if let Some(len) = len {
            if len < file.len {
                file.written = 0;
            }
            file.len = len;
        }
        lock(&self.gathered).text[file.written..].to_vec()
    }
}
