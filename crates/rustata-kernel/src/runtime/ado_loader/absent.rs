//! Commands for which the ado path had no file a moment ago.
//!
//! `esttab`, `reghdfe` and other native commands give way to a file of the user with the same name.
//! So every call looks for one, and so does every call of a command that nobody knows. That takes
//! 50 to 90 requests to the file system: most of the time of a small command, and nearly all of it
//! on a network drive.
//!
//! That there is no file is kept for at most [`LIFE`], only while the same text runs (a do-file, or
//! what was entered at once), and only until this process changes a file that can be one of a
//! command, a folder, the working directory or the ado path, or Mata or another program may have.
//! That there is one is never kept: a program that was loaded is not looked for.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::AdoSearchScope;
use crate::outside;
use crate::session::{AdoPathEntry, AdoSysdirs, StataSession, WorkspaceRootPolicy};

/// Another program may put a file there while a do-file runs.
const LIFE: Duration = Duration::from_secs(1);

const MAX_NAMES: usize = 1000;

/// All that decides which folders are searched.
struct Place {
    working_directory: PathBuf,
    ado_path: Vec<AdoPathEntry>,
    sysdirs: AdoSysdirs,
    site: Option<PathBuf>,
    policy: WorkspaceRootPolicy,
}

impl Place {
    fn of(session: &StataSession) -> Self {
        Self {
            working_directory: session.working_directory().to_path_buf(),
            ado_path: session.ado_path().to_vec(),
            sysdirs: session.ado_sysdirs().clone(),
            site: session.site_ado_dir().cloned(),
            policy: session.workspace_policy().clone(),
        }
    }

    fn is_of(&self, session: &StataSession) -> bool {
        self.working_directory == session.working_directory()
            && self.ado_path == session.ado_path()
            && self.sysdirs == *session.ado_sysdirs()
            && self.site.as_ref() == session.site_ado_dir()
            && self.policy == *session.workspace_policy()
    }
}

#[derive(Default)]
struct Absent {
    /// How many texts run on this thread, one inside the other.
    runs: usize,
    place: Option<Place>,
    /// [`outside::changes`] when the names were looked for.
    changes: u64,
    /// When the search began, by its scope and by whether it passed over stubs.
    names: HashMap<String, [Option<Instant>; 4]>,
}

thread_local! {
    static ABSENT: RefCell<Absent> = RefCell::default();
}

/// The time in which answers may be kept on this thread.
pub(crate) struct Run(());

impl Run {
    pub(crate) fn begin() -> Self {
        ABSENT.with_borrow_mut(|absent| absent.runs += 1);
        Self(())
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        ABSENT.with_borrow_mut(|absent| {
            absent.runs -= 1;
            if absent.runs == 0 {
                *absent = Absent::default();
            }
        });
    }
}

/// One search for the file of a command.
pub(super) struct Search<'a> {
    command: &'a str,
    kind: usize,
    began: Instant,
    changes: u64,
}

impl<'a> Search<'a> {
    /// `None`: answers cannot be kept.
    pub(super) fn begin(
        session: &StataSession,
        command: &'a str,
        scope: AdoSearchScope,
        skips_stubs: bool,
    ) -> Option<Self> {
        let is_kept = session.memory_fs().is_none()
            && session.execution_policy().is_none()
            && ABSENT.with_borrow(|absent| absent.runs > 0);
        is_kept.then(|| Self {
            command,
            kind: 2 * usize::from(scope == AdoSearchScope::All) + usize::from(skips_stubs),
            began: Instant::now(),
            changes: outside::changes(),
        })
    }

    /// Whether the same search has just found nothing.
    pub(super) fn is_known(&self, session: &StataSession) -> bool {
        ABSENT.with_borrow(|absent| {
            absent.changes == self.changes
                && absent.names.get(self.command).is_some_and(|began| {
                    began[self.kind].is_some_and(|began| self.began - began < LIFE)
                })
                && absent
                    .place
                    .as_ref()
                    .is_some_and(|place| place.is_of(session))
        })
    }

    /// Keep that no folder had a file for the command, or only a stub that was passed over.
    pub(super) fn found_nothing(self, session: &StataSession) {
        ABSENT.with_borrow_mut(|absent| {
            let is_here = absent
                .place
                .as_ref()
                .is_some_and(|place| place.is_of(session));
            if absent.changes != self.changes || !is_here || absent.names.len() >= MAX_NAMES {
                absent.names.clear();
                absent.changes = self.changes;
                absent.place = Some(Place::of(session));
            }
            absent.names.entry(self.command.to_string()).or_default()[self.kind] = Some(self.began);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::Path;

    use super::{Run, Search};
    use crate::StataSession;
    use crate::runtime::ado_loader::AdoSearchScope;

    fn output_of(session: &mut StataSession, text: &str) -> String {
        session.run_script(text).unwrap().output
    }

    /// Other tests in this process change files too, so an answer may be lost now and then.
    fn is_kept(session: &StataSession, between: impl Fn()) -> bool {
        let _run = Run::begin();
        let search = || Search::begin(session, "zz_none", AdoSearchScope::All, false).unwrap();
        (0..1000).any(|_| {
            search().found_nothing(session);
            between();
            search().is_known(session)
        })
    }

    #[test]
    fn an_answer_is_kept_until_a_program_can_appear() {
        let folder = tempfile::tempdir().unwrap();
        let session = StataSession::new(folder.path());
        assert!(is_kept(&session, || ()));
        for other in ["table.tex", "data.dta", "a.ado.txt"] {
            let path = folder.path().join(other);
            assert!(is_kept(&session, || session
                .fs_write_bytes(&path, b"", true, false)
                .unwrap()));
        }
        for program in ["zz_none.ado", "ZZ.ADO", "folder", "zz.ado.", "zz.ado "] {
            let path = Path::new(program);
            assert!(!is_kept(&session, || session
                .fs_may_change_file(path)
                .unwrap()));
        }
        assert!(!is_kept(&session, || session.fs_may_change().unwrap()));
        let new = Cell::new(0);
        assert!(!is_kept(&session, || {
            new.set(new.get() + 1);
            let path = folder.path().join(format!("{}/data.dta", new.get()));
            session.fs_write_bytes(&path, b"", true, true).unwrap();
        }));
        // Outside of a text nothing is kept.
        assert!(Search::begin(&session, "zz_none", AdoSearchScope::All, false).is_none());
    }

    #[test]
    fn a_program_is_found_as_soon_as_it_is_there() {
        let program = "file open f using `there', write replace\n\
            file write f `\"program zz_new\"' _n `\"display \"own\"\"' _n \"end\" _n\nfile close f\n";
        let ways = [
            format!("local there zz_new.ado\n{program}"),
            format!("mkdir z\nlocal there z/zz_new.ado\n{program}"),
            format!("local there other.txt\n{program}copy other.txt zz_new.ado\n"),
            format!("mkdir sub\nlocal there sub/zz_new.ado\n{program}cap zz_new\ncd sub\n"),
            format!("mkdir sub\nlocal there sub/zz_new.ado\n{program}cap zz_new\nadopath + sub\n"),
            format!(
                "mkdir sub\nlocal there sub/zz_new.ado\n{program}cap zz_new\nsysdir set PLUS sub\n"
            ),
            "mata: fh = fopen(\"zz_new.ado\", \"w\")\n\
             mata: fput(fh, \"program zz_new\")\n\
             mata: fput(fh, `\"display \"own\"\"')\n\
             mata: fput(fh, \"end\")\n\
             mata: fclose(fh)\n"
                .to_string(),
        ];
        // The first are looked for from Mata as well.
        let of_mata = "fh = fopen(\"zz_new.ado\", \"w\")\nfput(fh, \"program zz_new\")\n\
            fput(fh, `\"display \"own\"\"')\nfput(fh, \"end\")\nfclose(fh)\n";
        let one_line = of_mata.trim_end().replace('\n', "; ");
        let ways = ways.into_iter().chain([
            format!("mata: rc = _stata(\"zz_new\"); {one_line}\n"),
            format!(
                "mata:\nvoid f() {{\nreal scalar fh, rc\nrc = _stata(\"zz_new\")\n{of_mata}\
                rc = _stata(\"zz_new\")\nrc\n}}\nf()\nend\n"
            ),
            // The ado path leads through a folder that is not there yet.
            format!(
                "mkdir ado\nlocal there ado/zz_new.ado\n{program}adopath + new/../ado\n\
                capture zz_new\nset obs 1\ngenerate x = 1\nsave new/data\n"
            ),
            format!(
                "mkdir ado\nlocal there ado/zz_new.ado\n{program}adopath + new/../ado\n\
                capture zz_new\nset obs 1\ngenerate x = 1\nexport delimited using new/data.csv\n"
            ),
        ]);
        // A link to the file, which has another name.
        #[cfg(unix)]
        let ways = ways.chain([program.replace("`there'", "link.txt")]);
        for way in ways {
            let folder = tempfile::tempdir().unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink("zz_new.ado", folder.path().join("link.txt")).unwrap();
            let mut session = StataSession::new(folder.path());
            let text = format!("capture zz_new\ncapture zz_new\ndisplay _rc\n{way}zz_new\n");
            let output = output_of(&mut session, &text);
            assert!(
                output.contains("199") && output.contains("own"),
                "{way}\n{output}"
            );
        }
    }

    /// A native command gives way to a file of the user, also when it has run before.
    #[test]
    fn a_native_command_gives_way_to_a_new_file() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = StataSession::new(folder.path());
        let output = output_of(
            &mut session,
            "set obs 3\ngen x = _n\ndistinct x\ndistinct x\n\
             file open f using distinct.ado, write\n\
             file write f \"program distinct\" _n `\"display \"own\"\"' _n \"end\" _n\n\
             file close f\ndistinct x\n",
        );
        assert!(output.trim_end().ends_with("own"), "{output}");
    }

    #[test]
    fn what_another_program_writes_is_found_by_the_next_text() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = StataSession::new(folder.path());
        assert!(output_of(&mut session, "capture zz_new\ndisplay _rc\n").contains("199"));
        let text = "program zz_new\ndisplay \"own\"\nend\n";
        fs::write(folder.path().join("zz_new.ado"), text).unwrap();
        assert!(output_of(&mut session, "zz_new\n").contains("own"));
    }
}
