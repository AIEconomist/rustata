//! Rustata in the terminal, from the same install as the app.
//!
//! The app's program is the command line too: `rustata-app --cli run analysis.do`. Nobody types
//! that. A small program called `rustata` lies beside it (`src/bin/rustata.rs`) and starts it that
//! way, so an update of the app updates both. How `rustata` gets on the PATH:
//!
//! | Install | |
//! |---|---|
//! | Windows | the installer adds the app's folder |
//! | Ubuntu and Debian package | `/usr/bin/rustata` |
//! | macOS | the menu item links `~/.local/bin/rustata`, or `/usr/local/bin/rustata` where that needs no password, to the one inside the app |
//! | AppImage | the menu item writes `~/.local/bin/rustata`, which starts the AppImage |

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogKind};

use crate::update::dialog;

const TITLE: &str = "Command Line";
const READY: &str = "The command line is ready. Open a new terminal window and run a do-file:\n\n\
                     rustata run analysis.do";
/// Instead of [`READY`] when terminals don't look in `~/.local/bin`: many systems add it when you
/// log in, and only if it is there by then.
const READY_AFTER_LOGIN: &str = "The command line is in ~/.local/bin, where your terminal doesn’t \
                                 look yet. Log out and in again, then run a do-file:\n\n\
                                 rustata run analysis.do\n\n\
                                 If it still isn’t found, add ~/.local/bin to your PATH.";
/// Instead of [`READY`] on a Mac with a shell whose files we don't know.
const READY_OUTSIDE_PATH: &str = "The command line is in ~/.local/bin. Add that folder to your \
                                  PATH, open a new terminal window and run a do-file:\n\n\
                                  rustata run analysis.do";
/// Where the command goes in the user's own folder.
const IN_HOME: &str = ".local/bin/rustata";
/// What makes zsh and bash look there. The file may not end with a new line.
#[cfg(unix)]
const PATH_LINES: &str = "\n# Added by Rustata, for the rustata command.\n\
                          export PATH=\"$HOME/.local/bin:$PATH\"\n";
/// The first lines of the script we write, and how we know it again.
const SCRIPT_HEAD: &str = "#!/bin/sh\n# Made by Rustata: runs the app as a command line.\n";

/// The arguments for the command line, its name first, when `args` ask for it.
#[must_use]
pub fn command_line<I>(args: I) -> Option<Vec<OsString>>
where
    I: IntoIterator<Item = OsString>,
{
    let mut args = args.into_iter().skip(1);
    if args.next()? != rustata_cli::APP_FLAG {
        return None;
    }
    Some(std::iter::once("rustata".into()).chain(args).collect())
}

/// Run the command line, and return its exit code. Only for the very start of the program.
#[must_use]
pub fn run(args: Vec<OsString>) -> i32 {
    #[cfg(windows)]
    attach_console();
    #[cfg(target_os = "linux")]
    leave_appimage();
    rustata_cli::run_in_app(args)
}

/// A program without a console window has none to print to: take the one of `rustata.exe`. Output
/// sent to a file or another program arrives there either way.
#[cfg(windows)]
fn attach_console() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(process: u32) -> i32;
    }
    const PARENT: u32 = u32::MAX;
    // SAFETY: takes no pointers; failing (there is no console) changes nothing.
    unsafe { AttachConsole(PARENT) };
}

/// The AppImage starts its program in another folder, and with variables for the libraries it
/// carries. Go back to the folder of the terminal, and keep those from the programs a do-file runs.
#[cfg(target_os = "linux")]
fn leave_appimage() {
    let Some(package) = std::env::var_os("APPDIR").filter(|dir| !dir.is_empty()) else {
        return;
    };
    // An AppImage that unpacks itself instead of being mounted sets no OWD. Its start script is a
    // shell, though, and leaves PWD.
    if let Some(folder) = std::env::var_os("OWD").or_else(|| std::env::var_os("PWD")) {
        let _ = std::env::set_current_dir(folder);
    }
    for (name, value) in outside_package(std::env::vars_os(), &package) {
        // SAFETY: `run` comes first in the program, which has a single thread then.
        unsafe {
            match value {
                Some(value) => std::env::set_var(&name, value),
                None => std::env::remove_var(&name),
            }
        }
    }
}

/// Start `command` with the variables of the system, not of the AppImage: with the libraries that
/// Rustata carries, a browser may not start.
#[cfg(target_os = "linux")]
pub fn outside_appimage(command: &mut std::process::Command) {
    let Some(package) = std::env::var_os("APPDIR").filter(|dir| !dir.is_empty()) else {
        return;
    };
    for (name, value) in outside_package(std::env::vars_os(), &package) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
}

/// The variables that differ outside the AppImage at `package`, with `None` for one to remove.
#[cfg(target_os = "linux")]
fn outside_package(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    package: &OsStr,
) -> Vec<(OsString, Option<OsString>)> {
    let own = ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_THEME"];
    vars.into_iter()
        .filter_map(|(name, value)| {
            if own.iter().any(|own| name == *own) {
                return Some((name, None));
            }
            let kept = without_package(&value, package)?;
            Some((name, Some(kept).filter(|kept| !kept.is_empty())))
        })
        .collect()
}

/// `value` without the entries inside `package`, or `None` when it has none of those.
#[cfg(target_os = "linux")]
fn without_package(value: &OsStr, package: &OsStr) -> Option<OsString> {
    let inside = |entry: &PathBuf| in_package(entry, Path::new(package));
    let entries: Vec<PathBuf> = std::env::split_paths(value).collect();
    if !entries.iter().any(inside) {
        return None;
    }
    let outside = entries.into_iter().filter(|entry| !inside(entry));
    std::env::join_paths(outside).ok()
}

/// Whether `entry` lies in the AppImage at `package`, or in the one it replaced: after an update the
/// old AppImage starts the new one, stays mounted beside it, and leaves its folders in the variables.
#[cfg(target_os = "linux")]
fn in_package(entry: &Path, package: &Path) -> bool {
    if entry.starts_with(package) {
        return true;
    }
    // `/tmp/.mount_RustatAbCdEf`: the start of the file's name, then six characters by chance.
    let file = |mount: &Path| {
        let name = mount.file_name()?.to_str()?;
        let file = name.get(..name.len().checked_sub(6)?)?;
        file.starts_with(".mount_").then(|| file.to_owned())
    };
    let depth = package.components().count();
    let mount: PathBuf = entry.components().take(depth).collect();
    let same_file = file(package).is_some_and(|name| file(&mount) == Some(name));
    same_file && mount.parent() == package.parent()
}

/// What makes `rustata` work in a terminal.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// The installer has done it.
    Installed,
    /// Link `at` to `program`, inside the app.
    Link { at: PathBuf, program: PathBuf },
    /// Write a script at `at` that starts `appimage`.
    Script { at: PathBuf, appimage: PathBuf },
    /// The app runs from a disk image, or from a place macOS makes up for a fresh download.
    MoveAppFirst,
    /// Built from source, say.
    Unknown,
}

fn way(program: &Path, var: impl Fn(&str) -> Option<OsString>) -> Way {
    if cfg!(windows) {
        return Way::Installed;
    }
    let folder = program.parent().unwrap_or(Path::new("/"));
    if cfg!(target_os = "macos") {
        let text = program.to_string_lossy();
        if text.starts_with("/Volumes/") || text.contains("/AppTranslocation/") {
            return Way::MoveAppFirst;
        }
        let shared = Path::new("/usr/local/bin/rustata");
        return link(shared, var("HOME"), folder.join("rustata"));
    }
    if let (Some(appimage), Some(home)) = (var("APPIMAGE"), var("HOME")) {
        return Way::Script {
            at: Path::new(&home).join(IN_HOME),
            appimage: appimage.into(),
        };
    }
    if var("PATH").is_some_and(|path| std::env::split_paths(&path).any(|entry| entry == folder)) {
        Way::Installed
    } else {
        Way::Unknown
    }
}

/// Every terminal finds `shared`, but on most Macs its folder belongs to the administrator. Asking
/// for that password needs a script, which macOS presents as possible malware, and many people at
/// universities don't have it. So the link goes there only when it can without one.
fn link(shared: &Path, home: Option<OsString>, program: PathBuf) -> Way {
    let there = std::fs::read_link(shared).is_ok_and(|to| to == program);
    let at = match home {
        Some(home) if !there && !can_write_beside(shared) => Path::new(&home).join(IN_HOME),
        _ => shared.to_path_buf(),
    };
    Way::Link { at, program }
}

fn can_write_beside(at: &Path) -> bool {
    let probe = at.with_file_name(format!(".rustata-{}", std::process::id()));
    std::fs::write(&probe, "").is_ok() && std::fs::remove_file(&probe).is_ok()
}

/// What a new terminal window on a Mac needs to find a command in `~/.local/bin`.
#[derive(Debug, PartialEq, Eq)]
enum Search {
    Nothing,
    /// A line in this file, which its shell reads.
    Line(PathBuf),
    /// Something we don't know, for a shell we don't know.
    Unknown,
}

fn search(home: &Path, shell: &OsStr) -> Search {
    let shell = Path::new(shell).file_name().unwrap_or_default();
    let (read, own) = if shell == "zsh" {
        let read = [".zshenv", ".zprofile", ".zshrc"].map(|name| home.join(name));
        (read.to_vec(), home.join(".zprofile"))
    } else if shell == "bash" {
        // It reads only the first that exists.
        let mut read = [".bash_profile", ".bash_login", ".profile"].map(|name| home.join(name));
        let first = read.iter().position(|file| file.exists()).unwrap_or(0);
        read.swap(0, first);
        (vec![read[0].clone()], read[0].clone())
    } else {
        return Search::Unknown;
    };
    let looks_there = |file: &PathBuf| {
        let text = std::fs::read(file).unwrap_or_default();
        String::from_utf8_lossy(&text)
            .lines()
            .any(|line| !line.trim_start().starts_with('#') && line.contains(".local/bin"))
    };
    if read.iter().any(looks_there) {
        Search::Nothing
    } else {
        Search::Line(own)
    }
}

/// Whether something that isn't ours has the name.
fn is_taken(at: &Path) -> bool {
    if let Ok(target) = std::fs::read_link(at) {
        // Ours, whichever copy of the app it was made by, also one that has gone.
        return !target.ends_with("Contents/MacOS/rustata");
    }
    match std::fs::read(at) {
        Ok(text) => !text.starts_with(SCRIPT_HEAD.as_bytes()),
        Err(err) => err.kind() != io::ErrorKind::NotFound,
    }
}

#[cfg(unix)]
fn script(appimage: &Path) -> String {
    let quoted = appimage.to_string_lossy().replace('\'', r"'\''");
    format!(
        "{SCRIPT_HEAD}exec '{quoted}' {} \"$@\"\n",
        rustata_cli::APP_FLAG
    )
}

/// Put something at `at`. `make` gets a name beside it, and the result is renamed: a link that had
/// the name is replaced, not written through.
#[cfg(unix)]
fn place(at: &Path, make: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    std::fs::create_dir_all(at.parent().unwrap_or(Path::new("/")))?;
    let new = at.with_file_name(format!(".rustata-{}", std::process::id()));
    make(&new)?;
    std::fs::rename(&new, at)
}

/// Do it.
#[cfg(unix)]
fn set_up(way: &Way, search: &Search) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{PermissionsExt, symlink};

    match way {
        Way::Link { at, program } if std::fs::read_link(at).is_ok_and(|to| to == *program) => {}
        Way::Link { at, program } => place(at, |new| symlink(program, new))?,
        Way::Script { at, appimage } => place(at, |new| {
            std::fs::write(new, script(appimage))?;
            std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))
        })?,
        Way::Installed | Way::MoveAppFirst | Way::Unknown => {}
    }
    if let Search::Line(file) = search {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)?;
        file.write_all(PATH_LINES.as_bytes())?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_up(_way: &Way, _search: &Search) -> io::Result<()> {
    Ok(())
}

/// "Install Command Line Tool…" in the menu.
pub fn install_from_menu<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    // The dialogs wait for an answer, which the main thread must be free to bring.
    std::thread::spawn(move || {
        let program = std::env::current_exe().and_then(std::fs::canonicalize);
        let way = match program {
            Ok(program) => way(&program, |name| std::env::var_os(name)),
            Err(_) => Way::Unknown,
        };
        let (message, kind) = match &way {
            Way::MoveAppFirst => (
                "Move Rustata to your Applications folder and open it there. Then try this again."
                    .to_string(),
                MessageDialogKind::Info,
            ),
            Way::Unknown => (
                "This copy of Rustata has no command line. Get it from \
                 https://rustata.org/downloads."
                    .to_string(),
                MessageDialogKind::Info,
            ),
            Way::Link { at, .. } | Way::Script { at, .. }
                if is_taken(at) && !may_replace(&app, at) =>
            {
                return;
            }
            way => {
                let search = match (way, std::env::var_os("HOME")) {
                    (Way::Link { at, .. }, Some(home)) if at.starts_with(&home) => {
                        let shell = std::env::var_os("SHELL").unwrap_or("/bin/zsh".into());
                        search(Path::new(&home), &shell)
                    }
                    _ => Search::Nothing,
                };
                if let Search::Line(file) = &search
                    && !may_change(&app, file)
                {
                    return;
                }
                match set_up(way, &search) {
                    Ok(()) => {
                        let path = std::env::var_os("PATH").unwrap_or_default();
                        let message = ready(way, &search, &path);
                        (message.to_string(), MessageDialogKind::Info)
                    }
                    Err(err) => (
                        format!("Couldn’t install the command line: {err}"),
                        MessageDialogKind::Error,
                    ),
                }
            }
        };
        dialog(&app, message, kind).title(TITLE).blocking_show();
    });
}

/// What to say once `rustata` is there, with `path` as the PATH of the terminal on Linux.
fn ready(way: &Way, search: &Search, path: &OsStr) -> &'static str {
    match way {
        Way::Script { at, .. }
            if !std::env::split_paths(path).any(|entry| Some(&*entry) == at.parent()) =>
        {
            READY_AFTER_LOGIN
        }
        _ if *search == Search::Unknown => READY_OUTSIDE_PATH,
        _ => READY,
    }
}

fn may_change<R: Runtime>(app: &AppHandle<R>, file: &Path) -> bool {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let question = format!(
        "Rustata puts the rustata command in ~/.local/bin. Your terminal doesn’t look there yet. \
         Add that folder to your PATH, in ~/{name}?"
    );
    let buttons = MessageDialogButtons::OkCancelCustom("Add".into(), "Cancel".into());
    dialog(app, question, MessageDialogKind::Info)
        .title(TITLE)
        .buttons(buttons)
        .blocking_show()
}

fn may_replace<R: Runtime>(app: &AppHandle<R>, at: &Path) -> bool {
    let question = format!(
        "There is already a program called rustata at {}. Replace it with the one from this app?",
        at.display()
    );
    let buttons = MessageDialogButtons::OkCancelCustom("Replace".into(), "Cancel".into());
    dialog(app, question, MessageDialogKind::Warning)
        .title(TITLE)
        .buttons(buttons)
        .blocking_show()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_the_flag_in_first_place_starts_the_command_line() {
        assert_eq!(
            command_line(words(&["/x/rustata-app", "--cli", "run", "a.do", "--cli"])),
            Some(words(&["rustata", "run", "a.do", "--cli"]))
        );
        assert_eq!(
            command_line(words(&["rustata-app", "--cli"])),
            Some(words(&["rustata"]))
        );
        assert_eq!(command_line(words(&["rustata-app"])), None);
        assert_eq!(command_line(words(&["rustata-app", "a.do", "--cli"])), None);
        assert_eq!(command_line(words(&[])), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_appimages_own_folders_leave_the_variables() {
        let clean = |value: &str| {
            without_package(OsStr::new(value), OsStr::new("/tmp/.mount_R"))
                .map(|kept| kept.into_string().unwrap())
        };
        assert_eq!(clean("/usr/bin:/bin"), None);
        assert_eq!(clean("/tmp/.mount_R/usr/lib"), Some(String::new()));
        assert_eq!(
            clean("/tmp/.mount_R/usr/share:/usr/share:/tmp/.mount_Rx"),
            Some("/usr/share:/tmp/.mount_Rx".into())
        );
        assert_eq!(clean("/home/me/.mount_R"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_folders_of_the_appimage_before_an_update_leave_too() {
        let clean = |value: &str| {
            without_package(OsStr::new(value), OsStr::new("/tmp/.mount_RustatkLIcEI"))
                .map(|kept| kept.into_string().unwrap())
        };
        assert_eq!(
            clean("/tmp/.mount_RustatkLIcEI/usr/bin/:/tmp/.mount_RustatmHhAJA/usr/bin/:/usr/bin"),
            Some("/usr/bin".into())
        );
        assert_eq!(
            clean("/tmp/.mount_RustatmHhAJA/usr/lib/:"),
            Some(String::new())
        );
        // Another program's AppImage, another folder, and names that only look alike.
        assert_eq!(clean("/tmp/.mount_OtheraBcDeF/usr/bin:/usr/bin"), None);
        assert_eq!(clean("/home/.mount_RustatmHhAJA/usr/bin"), None);
        assert_eq!(clean("/tmp/.mount_RustatmHhAJA2/usr/bin"), None);
        assert_eq!(clean("/tmp"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_browser_gets_none_of_the_libraries_of_the_appimage() {
        let vars = [
            ("APPDIR", "/tmp/.mount_R"),
            ("HOME", "/home/me"),
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_R/usr/lib/:/tmp/.mount_R/lib/",
            ),
            ("PATH", "/tmp/.mount_R/usr/bin/:/usr/bin:/bin"),
        ];
        let vars = vars.map(|(name, value)| (name.into(), value.into()));
        let changed = outside_package(vars, OsStr::new("/tmp/.mount_R"));
        assert_eq!(
            changed,
            [
                ("APPDIR".into(), None),
                ("LD_LIBRARY_PATH".into(), None),
                ("PATH".into(), Some("/usr/bin:/bin".into())),
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn each_install_has_its_own_way() {
        let find = |program: &str, vars: &[(&str, &str)]| {
            way(Path::new(program), |name| {
                let found = vars.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| value.into())
            })
        };
        let path = ("PATH", "/usr/local/bin:/usr/bin");
        assert_eq!(find("/usr/bin/rustata-app", &[path]), Way::Installed);
        assert_eq!(
            find("/src/target/release/rustata-app", &[path]),
            Way::Unknown
        );
        assert_eq!(
            find(
                "/tmp/.mount_R/usr/bin/rustata-app",
                &[
                    path,
                    ("HOME", "/home/me"),
                    ("APPIMAGE", "/home/me/Rustata.AppImage")
                ]
            ),
            Way::Script {
                at: "/home/me/.local/bin/rustata".into(),
                appimage: "/home/me/Rustata.AppImage".into(),
            }
        );
    }

    #[test]
    fn a_folder_terminals_dont_look_in_is_mentioned() {
        let script = Way::Script {
            at: "/home/me/.local/bin/rustata".into(),
            appimage: "/home/me/Rustata.AppImage".into(),
        };
        let with = std::env::join_paths(["/usr/bin", "/home/me/.local/bin"]).unwrap();
        let nothing = Search::Nothing;
        assert_eq!(ready(&script, &nothing, &with), READY);
        assert_eq!(
            ready(&script, &nothing, OsStr::new("/usr/bin")),
            READY_AFTER_LOGIN
        );
        assert_eq!(
            ready(&Way::Installed, &nothing, OsStr::new("/usr/bin")),
            READY
        );
    }

    #[cfg(unix)]
    #[test]
    fn on_a_mac_the_link_needs_no_password() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let app = |name: &str| PathBuf::from(format!("/{name}/Rustata.app/Contents/MacOS/rustata"));
        let to = |shared: &Path, program: PathBuf| {
            let Way::Link { at, program: kept } =
                link(shared, Some(home.clone().into()), program.clone())
            else {
                panic!("not a link");
            };
            assert_eq!(kept, program);
            at
        };
        let in_home = home.join(".local/bin/rustata");

        // Homebrew on an Intel Mac gives this folder to the user.
        let shared = dir.path().join("bin/rustata");
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        assert_eq!(to(&shared, app("Applications")), shared);
        assert!(
            std::fs::read_dir(dir.path().join("bin"))
                .unwrap()
                .next()
                .is_none()
        );
        // Nobody can write to a folder that isn't there: a stand-in for the administrator's.
        assert_eq!(
            to(&dir.path().join("admin/rustata"), app("Applications")),
            in_home
        );

        let way = link(
            &dir.path().join("admin/rustata"),
            Some(home.clone().into()),
            app("Applications"),
        );
        std::fs::create_dir(&home).unwrap();
        let line = search(&home, OsStr::new("/bin/zsh"));
        assert_eq!(line, Search::Line(home.join(".zprofile")));
        std::fs::write(home.join(".zprofile"), "alias ll='ls -l'").unwrap();
        set_up(&way, &line).unwrap();
        assert_eq!(std::fs::read_link(&in_home).unwrap(), app("Applications"));
        assert!(!is_taken(&in_home));

        // Once is enough, and the user's own line stays.
        let again = search(&home, OsStr::new("/bin/zsh"));
        assert_eq!(again, Search::Nothing);
        set_up(&way, &again).unwrap();
        assert_eq!(
            std::fs::read_to_string(home.join(".zprofile")).unwrap(),
            format!("alias ll='ls -l'{PATH_LINES}")
        );
        // Another copy of the app takes the link over.
        let moved = link(
            &dir.path().join("admin/rustata"),
            Some(home.clone().into()),
            app("Users/me/Applications"),
        );
        set_up(&moved, &again).unwrap();
        assert_eq!(
            std::fs::read_link(&in_home).unwrap(),
            app("Users/me/Applications")
        );
    }

    #[test]
    fn each_shell_gets_the_line_in_the_file_it_reads() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let write = |name: &str, text: &str| std::fs::write(home.join(name), text).unwrap();
        let bash = || search(home, OsStr::new("/opt/homebrew/bin/bash"));
        let zsh = || search(home, OsStr::new("/bin/zsh"));

        assert_eq!(bash(), Search::Line(home.join(".bash_profile")));
        // A new .bash_profile would hide an existing .profile.
        write(".profile", "# not ~/.local/bin\n");
        assert_eq!(bash(), Search::Line(home.join(".profile")));
        write(".profile", "PATH=~/.local/bin:$PATH\n");
        assert_eq!(bash(), Search::Nothing);
        write(".bash_profile", "");
        assert_eq!(bash(), Search::Line(home.join(".bash_profile")));

        write(".zshrc", "  # export PATH=~/.local/bin:$PATH\n");
        assert_eq!(zsh(), Search::Line(home.join(".zprofile")));
        write(
            ".zshrc",
            "alias x=y\nexport PATH=\"$HOME/.local/bin:$PATH\"\n",
        );
        assert_eq!(zsh(), Search::Nothing);

        let fish = search(home, OsStr::new("/opt/homebrew/bin/fish"));
        assert_eq!(fish, Search::Unknown);
        let link = Way::Link {
            at: home.join(IN_HOME),
            program: "/Applications/Rustata.app/Contents/MacOS/rustata".into(),
        };
        assert_eq!(ready(&link, &fish, OsStr::new("")), READY_OUTSIDE_PATH);
        assert_eq!(ready(&link, &zsh(), OsStr::new("")), READY);
    }

    /// Runs a program the test has just written. Linux refuses that ("Text file busy") while a
    /// program that another test starts at the same moment still holds the open file; a shell says
    /// it with code 126.
    #[cfg(unix)]
    fn output(command: &mut std::process::Command) -> std::process::Output {
        for _ in 0..200 {
            match command.output() {
                Err(err) if err.kind() == io::ErrorKind::ExecutableFileBusy => {}
                Ok(ran) if ran.status.code() == Some(126) => {}
                ran => return ran.unwrap(),
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        command.output().unwrap()
    }

    /// The line itself, in the shells that are here.
    #[cfg(unix)]
    #[test]
    fn a_new_terminal_finds_the_command_after_the_line_is_added() {
        let home = tempfile::tempdir().unwrap();
        let at = home.path().join(IN_HOME);
        place(&at, |new| std::fs::write(new, "#!/bin/sh\necho found\n")).unwrap();
        std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        for (shell, name) in [("/bin/bash", ".bash_profile"), ("/bin/zsh", ".zprofile")] {
            if !Path::new(shell).exists() {
                continue;
            }
            std::fs::write(home.path().join(name), PATH_LINES).unwrap();
            let mut command = std::process::Command::new(shell);
            command.args(["-lc", "rustata"]).env("HOME", home.path());
            let ran = output(&mut command);
            assert_eq!(ran.stdout, b"found\n", "{shell}: {ran:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_script_starts_the_appimage_and_replaces_only_its_own_kind() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("bin/rustata");
        assert!(!is_taken(&at));

        // A stand-in for the AppImage, in a folder that needs quoting.
        let appimage = dir.path().join("it's $HOME/Rustata.AppImage");
        std::fs::create_dir_all(appimage.parent().unwrap()).unwrap();
        std::fs::write(&appimage, "#!/bin/sh\nprintf '%s|' \"$@\"; exit 7\n").unwrap();
        std::fs::set_permissions(
            &appimage,
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        let write = |at: &Path| {
            let way = Way::Script {
                at: at.into(),
                appimage: appimage.clone(),
            };
            set_up(&way, &Search::Nothing).unwrap();
        };
        write(&at);
        assert!(!is_taken(&at));
        let mut command = std::process::Command::new(&at);
        let ran = output(command.args(["run", "my analysis.do"]));
        assert_eq!(ran.stdout, b"--cli|run|my analysis.do|");
        assert_eq!(ran.status.code(), Some(7));

        // Someone else's program, and a link to one, are asked about.
        std::fs::write(&at, "#!/bin/sh\necho mine\n").unwrap();
        assert!(is_taken(&at));
        let link = dir.path().join("bin/link");
        std::os::unix::fs::symlink(&at, &link).unwrap();
        assert!(is_taken(&link));
        // Replacing the link leaves what it led to alone.
        write(&link);
        assert_eq!(std::fs::read(&at).unwrap(), b"#!/bin/sh\necho mine\n");
        assert!(!is_taken(&link));
        // A link into an app that has moved is ours.
        let gone = dir.path().join("bin/gone");
        std::os::unix::fs::symlink("/Old/Rustata.app/Contents/MacOS/rustata", &gone).unwrap();
        assert!(!is_taken(&gone));
    }
}
