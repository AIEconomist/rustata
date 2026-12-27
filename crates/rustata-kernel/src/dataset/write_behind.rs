//! Lets the kernel start writing a large new file to disk while its later parts are still being
//! encoded.
//!
//! A new file that is renamed over an existing one is written out by the `rename` (`auto_da_alloc`
//! of ext4), so that a power failure leaves the old file or the new one, never an empty one. That
//! stays as it is; begun early, on a thread of its own, there is little left for the `rename` to
//! wait for.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::sync::mpsc::{Sender, channel};
use std::thread::{Builder, Scope};

/// Bytes handed to the disk at a time. Smaller files are left to the `rename`.
const STEP: u64 = 8 * 1024 * 1024;

unsafe extern "C" {
    fn sync_file_range(fd: i32, offset: i64, nbytes: i64, flags: u32) -> i32;
}

/// Start writing `STEP` bytes from `offset` to disk, without waiting for the disk to finish.
fn begin_writing(file: &File, offset: u64) {
    const SYNC_FILE_RANGE_WRITE: u32 = 2;
    // SAFETY: the descriptor is open as long as `file` is borrowed, and the call takes no pointer.
    // It is a hint: whatever it does not write is written later.
    unsafe {
        sync_file_range(
            file.as_raw_fd(),
            offset as i64,
            STEP as i64,
            SYNC_FILE_RANGE_WRITE,
        );
    }
}

/// `file`, written from its start on; going back at the end to fill in a few bytes does no harm.
pub(super) struct WriteBehind<'scope, 'env> {
    file: &'scope File,
    scope: &'scope Scope<'scope, 'env>,
    written: u64,
    begun: u64,
    /// Takes the offset of each step that is complete, once there is one.
    steps: Option<Sender<u64>>,
}

impl<'scope, 'env> WriteBehind<'scope, 'env> {
    pub(super) fn new(file: &'scope File, scope: &'scope Scope<'scope, 'env>) -> Self {
        Self {
            file,
            scope,
            written: 0,
            begun: 0,
            steps: None,
        }
    }
}

impl Write for WriteBehind<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.write(buf)?;
        self.written += n as u64;
        while self.written - self.begun >= STEP {
            let steps = self.steps.get_or_insert_with(|| {
                let (steps, begin) = channel();
                let file = self.file;
                // Without a thread nobody receives the steps, and the `rename` does all the work.
                let _ = Builder::new().spawn_scoped(self.scope, move || {
                    for offset in begin {
                        begin_writing(file, offset);
                    }
                });
                steps
            });
            let _ = steps.send(self.begun);
            self.begun += STEP;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for WriteBehind<'_, '_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn the_file_holds_what_is_written() {
        let mut data: Vec<u8> = (0..20 * 1024 * 1024 + 7_u32)
            .map(|i| (i ^ (i >> 9)) as u8)
            .collect();
        let mut file = tempfile::tempfile().unwrap();
        std::thread::scope(|scope| {
            let mut writer = WriteBehind::new(&file, scope);
            for part in data.chunks(1_000_003) {
                writer.write_all(part).unwrap();
            }
            assert_eq!(writer.begun, 2 * STEP);
            writer.seek(SeekFrom::Start(100)).unwrap();
            writer.write_all(b"map").unwrap();
        });
        data[100..103].copy_from_slice(b"map");
        let mut read = Vec::new();
        file.rewind().unwrap();
        file.read_to_end(&mut read).unwrap();
        assert!(read == data);
    }
}
