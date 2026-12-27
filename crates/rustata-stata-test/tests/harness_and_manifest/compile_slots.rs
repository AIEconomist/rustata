//! `scripts/rustc-compile-slots.sh` stands between cargo and rustc on a shared build machine, so a
//! mistake in it breaks or stalls every build there.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Logs when it starts and ends, and exits with 7. It runs until the file `finish` exists, or until
/// a failed test has removed its folder.
const FAKE_COMPILER: &str = r#"#!/bin/sh
echo start >> "$LOG"
while [ ! -e "$FINISH" ] && [ -e "$LOG" ]; do sleep 0.02; done
echo end >> "$LOG"
exit 7
"#;

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let compiler = dir.path().join("compiler");
        fs::write(&compiler, FAKE_COMPILER).unwrap();
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Start a compile of `krate` the way cargo does, on a machine with two slots.
    fn compile(&self, krate: &str, longest_wait: u32) -> Child {
        self.command(krate, longest_wait).spawn().unwrap()
    }

    fn command(&self, krate: &str, longest_wait: u32) -> Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/rustc-compile-slots.sh")
            .canonicalize()
            .unwrap();
        let mut command = Command::new(script);
        command
            .arg(self.path("compiler"))
            .args(["--crate-name", krate, "--edition=2024"])
            .env("LOG", self.path("log"))
            .env("FINISH", self.path("finish"))
            .env("RUSTC_COMPILE_SLOTS", "2")
            .env("RUSTC_COMPILE_SLOTS_WAIT", longest_wait.to_string())
            .env("RUSTC_COMPILE_SLOTS_DIR", self.path("slots"))
            .env("RUSTC_COMPILE_SLOTS_NEXT", "")
            .stdin(Stdio::null());
        command
    }

    fn started(&self) -> usize {
        let log = fs::read_to_string(self.path("log")).unwrap_or_default();
        log.lines().filter(|line| *line == "start").count()
    }

    fn wait_until_started(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.started() < count {
            assert!(
                Instant::now() < deadline,
                "{} of {count} started",
                self.started()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn compile_slots_limit_kernel_compiles_and_nothing_else() {
    let machine = Machine::new();
    let mut compiles = vec![
        machine.compile("rustata_kernel", 600),
        machine.compile("rustata_kernel", 600),
    ];
    machine.wait_until_started(2);

    // Both slots are taken: a third kernel compile waits, another crate does not.
    compiles.push(machine.compile("rustata_kernel", 600));
    compiles.push(machine.compile("rustata_mata", 600));
    machine.wait_until_started(3);
    // The third one looks for a slot every second.
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(machine.started(), 3, "the third kernel compile must wait");

    // It goes ahead when a slot is free, and every caller gets the compiler's own exit code.
    fs::write(machine.path("finish"), "").unwrap();
    for mut compile in compiles {
        assert_eq!(compile.wait().unwrap().code(), Some(7));
    }
    assert_eq!(machine.started(), 4);
}

#[test]
fn compile_slots_never_block_a_build_for_good() {
    let machine = Machine::new();
    let mut compiles = vec![
        machine.compile("rustata_kernel", 600),
        machine.compile("rustata_kernel", 600),
    ];
    machine.wait_until_started(2);

    // Past its longest wait, a compile runs without a slot.
    compiles.push(machine.compile("rustata_kernel", 0));
    machine.wait_until_started(3);

    // So does one with a setting it cannot read.
    for (count, slots, wait) in [(4, "08", "600"), (5, "2", "10s")] {
        let mut command = machine.command("rustata_kernel", 600);
        command.env("RUSTC_COMPILE_SLOTS", slots);
        command.env("RUSTC_COMPILE_SLOTS_WAIT", wait);
        compiles.push(command.spawn().unwrap());
        machine.wait_until_started(count);
    }

    // So does one that cannot use the lock files.
    fs::remove_dir_all(machine.path("slots")).unwrap();
    fs::write(machine.path("slots"), "").unwrap();
    compiles.push(machine.compile("rustata_kernel", 600));
    machine.wait_until_started(6);

    fs::write(machine.path("finish"), "").unwrap();
    for mut compile in compiles {
        assert_eq!(compile.wait().unwrap().code(), Some(7));
    }
}

#[test]
fn compile_slots_are_held_exactly_as_long_as_the_compiler_runs() {
    let machine = Machine::new();
    let mut first = machine.compile("rustata_kernel", 600);
    let mut second = machine.compile("rustata_kernel", 600);
    machine.wait_until_started(2);
    let mut third = machine.compile("rustata_kernel", 600);

    // Cancelling a build reaches the compiler itself, and only then is its slot free.
    let pid = libc::pid_t::try_from(first.id()).unwrap();
    // Safety: a signal to a child that has not been waited for.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    assert_eq!(first.wait().unwrap().signal(), Some(libc::SIGTERM));
    machine.wait_until_started(3);

    fs::write(machine.path("finish"), "").unwrap();
    assert_eq!(second.wait().unwrap().code(), Some(7));
    assert_eq!(third.wait().unwrap().code(), Some(7));
    let log = fs::read_to_string(machine.path("log")).unwrap();
    assert_eq!(
        log.lines().filter(|line| *line == "end").count(),
        2,
        "the cancelled compiler must not run on: {log}"
    );
}
