use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const STATE_ENV_VAR: &str = "RUSTATA_STATE_ROOT";
const APP_NAME: &str = "rustata";
const SESSIONS_DIR: &str = "sessions";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateRoot {
    path: PathBuf,
}

impl StateRoot {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The state folder of this process, from the first of these that is set and not empty:
    ///
    /// 1. `RUSTATA_STATE_ROOT`, as it is;
    /// 2. macOS: `$HOME/Library/Application Support/rustata`;
    /// 3. `$XDG_STATE_HOME/rustata`;
    /// 4. Windows: `%LOCALAPPDATA%\rustata`, before `HOME`, which only some shells set there;
    /// 5. `$HOME/.local/state/rustata`;
    /// 6. `%LOCALAPPDATA%\rustata`, then `%USERPROFILE%\.local\state\rustata`, on any system.
    ///
    /// Only without all of them is it `.rustata` in the current folder.
    pub fn detect_default() -> Self {
        Self::detect_with(env::consts::OS, |var| env::var_os(var)).unwrap_or_else(|| {
            let current = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            Self::new(current.join(".rustata"))
        })
    }

    /// Testable form of [`Self::detect_default`]: `os` as in [`env::consts::OS`] and a lookup of
    /// environment variables. `None` when no variable names a folder.
    fn detect_with(os: &str, get: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
        let folder = |var: &str| get(var).filter(|v| !v.is_empty()).map(PathBuf::from);
        let below_home = |home: PathBuf| home.join(".local").join("state").join(APP_NAME);
        let path = if let Some(path) = folder(STATE_ENV_VAR) {
            path
        } else if os == "macos"
            && let Some(home) = folder("HOME")
        {
            home.join("Library")
                .join("Application Support")
                .join(APP_NAME)
        } else if let Some(xdg_state_home) = folder("XDG_STATE_HOME") {
            xdg_state_home.join(APP_NAME)
        } else if os == "windows"
            && let Some(local) = folder("LOCALAPPDATA")
        {
            local.join(APP_NAME)
        } else if let Some(home) = folder("HOME") {
            below_home(home)
        } else if let Some(local) = folder("LOCALAPPDATA") {
            local.join(APP_NAME)
        } else {
            below_home(folder("USERPROFILE")?)
        };
        Some(Self::new(path))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn into_path_buf(self) -> PathBuf {
        self.path
    }

    pub fn sessions_root(&self) -> PathBuf {
        self.path.join(SESSIONS_DIR)
    }
}

/// The user's home folder: `HOME`, else `USERPROFILE` (Windows normally sets only that one). An
/// empty value counts as not set.
pub(crate) fn user_home() -> Option<OsString> {
    user_home_with(|var| env::var_os(var))
}

/// Testable form of [`user_home`] with a lookup of environment variables.
fn user_home_with(get: impl Fn(&str) -> Option<OsString>) -> Option<OsString> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .find_map(|var| get(var).filter(|v| !v.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::{StateRoot, user_home_with};
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use tempfile::tempdir;

    /// A lookup in `vars` instead of the environment of the test process.
    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| {
            let (_, value) = vars.iter().find(|(var, _)| *var == name)?;
            Some(OsString::from(value))
        }
    }

    #[test]
    fn each_system_takes_the_first_state_folder_that_is_set() {
        let all = [
            ("RUSTATA_STATE_ROOT", "/state"),
            ("XDG_STATE_HOME", "/xdg"),
            ("HOME", "/home/u"),
            ("LOCALAPPDATA", "/local"),
            ("USERPROFILE", "/profile"),
        ];
        // The variable that decides, then the folder; each step drops the variable before it.
        let (state, xdg) = (
            ("RUSTATA_STATE_ROOT", "/state"),
            ("XDG_STATE_HOME", "/xdg/rustata"),
        );
        let home = ("HOME", "/home/u/.local/state/rustata");
        let library = ("HOME", "/home/u/Library/Application Support/rustata");
        let local = ("LOCALAPPDATA", "/local/rustata");
        let profile = ("USERPROFILE", "/profile/.local/state/rustata");
        for (os, order) in [
            ("linux", [state, xdg, home, local, profile]),
            ("macos", [state, library, xdg, local, profile]),
            ("windows", [state, xdg, local, home, profile]),
        ] {
            let (mut unset, mut empty) = (all.to_vec(), all);
            for (var, folder) in order {
                let expected = Some(Path::new(folder));
                for vars in [&unset[..], &empty[..]] {
                    let found = StateRoot::detect_with(os, lookup(vars));
                    assert_eq!(
                        found.as_ref().map(StateRoot::path),
                        expected,
                        "{os} {vars:?}"
                    );
                }
                unset.retain(|(name, _)| *name != var);
                empty.iter_mut().find(|(name, _)| *name == var).unwrap().1 = "";
            }
            // Nothing is left: the caller falls back to the current folder.
            assert_eq!(StateRoot::detect_with(os, lookup(&unset)), None);
            assert_eq!(StateRoot::detect_with(os, lookup(&empty)), None);
        }
    }

    #[test]
    fn user_home_is_home_then_userprofile() {
        let home = |vars: &[(&str, &str)]| user_home_with(lookup(vars)).map(PathBuf::from);
        let (h, u) = (("HOME", "/home/u"), ("USERPROFILE", "/profile"));
        assert_eq!(home(&[u, h]), Some("/home/u".into()));
        assert_eq!(home(&[h, ("USERPROFILE", "")]), Some("/home/u".into()));
        assert_eq!(home(&[u]), Some("/profile".into()));
        assert_eq!(home(&[("HOME", ""), u]), Some("/profile".into()));
        assert_eq!(home(&[("HOME", ""), ("USERPROFILE", "")]), None);
        assert_eq!(home(&[]), None);
    }

    #[test]
    fn detects_state_root_from_explicit_environment_override() {
        let tempdir = tempdir().expect("tempdir");
        unsafe {
            std::env::set_var("RUSTATA_STATE_ROOT", tempdir.path());
        }

        let detected = StateRoot::detect_default();

        assert_eq!(detected.path(), tempdir.path());

        unsafe {
            std::env::remove_var("RUSTATA_STATE_ROOT");
        }
    }

    #[test]
    fn exposes_the_sessions_subdirectory() {
        let root = StateRoot::new("/tmp/rustata-state");

        assert_eq!(root.sessions_root(), root.path().join("sessions"));
    }
}
