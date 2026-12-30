//! Path names of a session that may open every file
//! ([`FileAccess::Everywhere`](crate::FileAccess::Everywhere)): where a path in a request leads
//! and how the session writes it.

use std::fs;
use std::path::{Component, Path, PathBuf};

/// The absolute path that `raw` names, taken from `root` when it is relative.
///
/// The names stay as given: a link, or a drive letter that stands for a server, is not replaced
/// by what is behind it, and a drive whose real path Windows does not tell works too. Only a path
/// with `..` needs the real one, because behind a link `..` is the folder above its target.
#[must_use]
pub fn locate(root: &Path, raw: impl AsRef<Path>) -> PathBuf {
    let path = plain(&root.join(raw));
    if !path.components().any(|part| part == Component::ParentDir) {
        return path;
    }
    let real = fs::canonicalize(&path).or_else(|err| {
        // A new file has no real path, its folder has.
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(err);
        };
        fs::canonicalize(dir).map(|dir| dir.join(name))
    });
    real.map_or(path, |real| plain(&real))
}

/// `path` for results: relative to `root` when it lies beneath it (`.` for the root itself), else
/// absolute; always with `/`, as Stata takes it on every system.
#[must_use]
pub fn display(root: &Path, path: &Path) -> String {
    let path = plain(path);
    let Ok(rest) = path.strip_prefix(root) else {
        return with_slashes(&path.to_string_lossy(), cfg!(windows));
    };
    let names: Vec<_> = rest
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    if names.is_empty() {
        ".".to_string()
    } else {
        names.join("/")
    }
}

/// `path` made absolute, without `.`, a `/` at its end and the `\\?\` that Windows puts before
/// the real path of a file.
#[must_use]
pub fn plain(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let short = path
        .to_str()
        .filter(|_| cfg!(windows))
        .and_then(without_verbatim_prefix);
    let path = short.map_or(path, PathBuf::from);
    path.components().collect()
}

/// `C:\paper` for `\\?\C:\paper` and `\\server\share` for `\\?\UNC\server\share`.
fn without_verbatim_prefix(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}"));
    }
    // Others, such as `\\?\Volume{...}\`, have no short form.
    let drive = rest.as_bytes();
    (drive.len() > 2 && drive[0].is_ascii_alphabetic() && &drive[1..3] == br":\")
        .then(|| rest.to_string())
}

fn with_slashes(path: &str, windows: bool) -> String {
    if windows && !path.starts_with(r"\\?\") {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_lose_the_verbatim_prefix_and_get_slashes() {
        for (real, shown) in [
            (r"\\?\C:\Users\Ann Lee\paper", "C:/Users/Ann Lee/paper"),
            (r"\\?\D:\", "D:/"),
            (r"\\?\UNC\server\share\data", "//server/share/data"),
        ] {
            let short = without_verbatim_prefix(real).unwrap();
            assert_eq!(with_slashes(&short, true), shown);
        }
        for kept in [
            r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\paper",
            r"\\?\C:",
            r"C:\paper",
            r"\\server\share",
            "/home/ann",
        ] {
            assert_eq!(without_verbatim_prefix(kept), None, "{kept}");
        }
        let volume = r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\paper";
        assert_eq!(with_slashes(volume, true), volume);
        // On other systems a backslash is a character of a name.
        assert_eq!(with_slashes(r"/data/a\b", false), r"/data/a\b");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_keeps_its_names_and_is_relative_to_the_root_only_beneath_it() {
        let base = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(base.path()).unwrap();
        let root = base.join("home");
        for dir in ["home/proj", "drive/paper"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        std::os::unix::fs::symlink(base.join("drive/paper"), root.join("link")).unwrap();
        let shown = |raw: &str| display(&root, &locate(&root, raw));
        let below = |rest: &str| base.join(rest).to_str().unwrap().to_string();

        assert_eq!(shown("."), ".");
        assert_eq!(shown("proj/a.do"), "proj/a.do");
        assert_eq!(shown("./proj//a.do/"), "proj/a.do");
        assert_eq!(shown(&below("home/proj/a.do")), "proj/a.do");
        assert_eq!(shown(&below("drive/x.do")), below("drive/x.do"));
        assert_eq!(shown("link/a.do"), "link/a.do");
        assert_eq!(shown("/"), "/");
        // `..` leads to the folder above, behind a link to the one above its target.
        assert_eq!(shown(".."), base.to_str().unwrap());
        assert_eq!(shown("proj/.."), ".");
        assert_eq!(shown("proj/../proj/new.do"), "proj/new.do");
        assert_eq!(shown("link/.."), below("drive"));
        assert_eq!(shown("link/../new.do"), below("drive/new.do"));
        // A folder that starts with the same letters is another one.
        assert_eq!(shown(&below("home2/a.do")), below("home2/a.do"));
    }
}
