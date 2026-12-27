//! The browser keeps a copy of the session after every command and asks only for the datasets it
//! does not hold yet. A copy that misses a change is worse than a slow one: these tests keep one
//! the way the page does and compare it with a complete export after each kind of change.

use std::collections::BTreeMap;

use rustata_kernel::StataSession;
use rustata_kernel::session::SessionCheckpoint;

/// The copy a page holds.
#[derive(Default)]
struct Page {
    state: String,
    parts: BTreeMap<String, Vec<u8>>,
}

impl Page {
    /// Update the copy and return how many datasets had to be sent.
    fn sync(&mut self, session: &StataSession) -> usize {
        self.state = serde_json::to_string(&session.export_checkpoint()).unwrap();
        let mut sent = 0;
        let mut parts = BTreeMap::new();
        for name in session.checkpoint_parts() {
            let bytes = self.parts.remove(&name).unwrap_or_else(|| {
                sent += 1;
                session.export_checkpoint_part(&name).unwrap()
            });
            parts.insert(name, bytes);
        }
        self.parts = parts;
        sent
    }

    fn restore(&self) -> StataSession {
        let state: SessionCheckpoint = serde_json::from_str(&self.state).unwrap();
        let mut session = StataSession::new(std::env::temp_dir());
        session
            .restore_checkpoint(state, |name| Ok(self.parts[name].clone()))
            .unwrap();
        session
    }
}

/// A checkpoint with the parts it refers to, for `restore_checkpoint`.
pub(super) fn save(session: &StataSession) -> (SessionCheckpoint, BTreeMap<String, Vec<u8>>) {
    let part = |name: String| {
        let bytes = session.export_checkpoint_part(&name).unwrap();
        (name, bytes)
    };
    let parts = session.checkpoint_parts().into_iter().map(part).collect();
    (session.export_checkpoint(), parts)
}

fn run(session: &mut StataSession, code: &str) -> String {
    match session.run_script(code) {
        Ok(outcome) => outcome.output,
        Err(err) => panic!("{code}\n{err}"),
    }
}

/// What a user can ask about the session. The data itself is compared as a whole. Not in a copy:
/// the name of the file it came from, which `describe` shows.
fn ask(session: &mut StataSession) -> String {
    [
        "return list",
        "ereturn list",
        "list",
        "label list",
        "notes",
        "display c(changed) \" \" c(frame) \" \" c(N) \" \" c(k) \" \" c(sortedby)",
        "frame dir",
        "count if e(sample)",
        "estimates dir",
        "matrix dir",
        "scalar list",
        "summarize, detail",
    ]
    .map(|question| match session.eval(question) {
        Ok(outcome) => outcome.output,
        Err(err) => format!("{question}: {err}\n"),
    })
    .concat()
}

/// Run `steps` one by one. After each, the copy must equal a complete export, and a session
/// restored from it must answer like the live one.
fn check_steps(steps: &[&str]) {
    let mut live = StataSession::new(std::env::temp_dir());
    let mut page = Page::default();
    page.sync(&live);
    for step in steps {
        run(&mut live, step);
        page.sync(&live);
        let mut complete = Page::default();
        complete.sync(&live);
        assert_eq!(page.state, complete.state, "after {step}");
        assert!(page.parts == complete.parts, "stale data after {step}");

        let mut restored = page.restore();
        assert_eq!(restored.dataset(), live.dataset(), "after {step}");
        assert_eq!(restored.dataset().is_dirty(), live.dataset().is_dirty());
        assert_eq!(ask(&mut restored), ask(&mut live), "after {step}");
    }
}

#[test]
fn a_kept_copy_follows_every_change_of_values_and_order() {
    check_steps(&[
        "set obs 6",
        "gen x = 7 - _n",
        "gen double y = x^2 + mod(_n, 2)",
        "gen str4 s = \"a\" + string(_n)",
        "gen strL text = \"b\" * 300 in 2",
        "replace x = 10 in 3",
        "replace x = .a in 4",
        "replace s = \"longer text\" in 1",
        "replace text = \"\" in 2",
        "sort x",
        "gsort -y",
        "order s, first",
        "rename y yy",
        "recast double x",
        "compress",
        "set obs 9",
        "drop in 9",
        "keep if yy < .",
        "drop s",
        "egen m = mean(yy)",
        "encode text, gen(code) label(codes)",
        "tostring x, gen(xs)",
        "destring xs, replace",
        "mata: st_store(1, \"x\", 99)",
        "mata: st_view(V=., ., \"x\"); V[2, 1] = 98",
        "mata: st_addvar(\"double\", \"made\")",
        "mata: st_dropvar(\"made\")",
        "expand 2",
        "collapse (mean) x yy, by(m)",
        "clear",
        "input a b\n1 2\n3 4\nend",
        "clear",
        "set obs 3",
        "drop _all",
    ]);
}

#[test]
fn a_kept_copy_follows_every_change_of_metadata() {
    check_steps(&[
        "set obs 8",
        "gen id = ceil(_n/2)",
        "gen t = 1 + mod(_n, 2)",
        "gen y = id*t",
        "label data \"first\"",
        "label data \"second\"",
        "label variable y \"outcome\"",
        "label define yn 1 \"one\" 2 \"two\"",
        "label values t yn",
        "label define yn 2 \"changed\", modify",
        "format y %9.3f",
        "note: a note",
        "note y: about y",
        "char y[unit] dollars",
        "char _dta[made] here",
        "char _dta[made] there",
        "char _dta[made]",
        "xtset id t",
        "xtset, clear",
        "notes drop _all",
        "label drop yn",
        "sort t id",
        "drop _all",
        "char _dta[alone] without variables",
        "label define alone 1 \"one\"",
        "note: still a note",
        "set obs 5",
        "label data \"\"",
    ]);
}

#[test]
fn a_kept_copy_follows_results_and_samples() {
    check_steps(&[
        "set obs 12\ngen x = _n\ngen y = 2*x + mod(_n, 3)\ngen byte d = mod(_n, 2)",
        "regress y x if d",
        "estimates store first",
        "regress y x d",
        "estimates store second",
        "estimates restore first",
        "gen byte used = e(sample)",
        "drop in 1",
        "estimates drop first",
        "predict fit",
        "ereturn clear",
        "summarize y",
        "matrix A = (1, 2 \\ 3, .b)",
        "matrix rownames A = u v",
        "scalar k = 1/3",
        "scalar text = \"words\"",
        "global G some words",
        "estimates clear",
        "matrix drop _all",
    ]);
}

#[test]
fn a_kept_copy_follows_frames_preserve_and_files() {
    let file = std::env::temp_dir().join(format!("checkpoint_parts_{}.dta", std::process::id()));
    let save = format!("save \"{}\", replace", file.display());
    let open = format!("use \"{}\", clear", file.display());
    check_steps(&[
        "set obs 4\ngen x = _n",
        "frame create other",
        "frame other: set obs 2",
        "frame other: gen z = 5",
        "frame other: replace z = 6 in 2",
        "frame copy default third",
        "frame change other",
        "frame rename third fourth",
        "frame change default",
        "replace x = 0 in 1",
        "frame drop fourth",
        &save,
        "replace x = 3 in 1",
        &open,
        "label variable x \"unsaved\"",
        &save,
    ]);
    std::fs::remove_file(&file).unwrap();

    let mut live = StataSession::new(std::env::temp_dir());
    live.eval("set obs 4").unwrap();
    live.eval("gen x = _n").unwrap();
    let mut page = Page::default();
    page.sync(&live);
    live.eval("preserve").unwrap();
    assert_eq!(
        page.sync(&live),
        0,
        "the preserved data is the current data"
    );
    live.eval("replace x = 100").unwrap();
    assert_eq!(page.sync(&live), 1);
    live.eval("drop in 1/3").unwrap();
    page.sync(&live);
    let mut restored = page.restore();
    assert_eq!(restored.dataset(), live.dataset());
    live.eval("restore").unwrap();
    assert_eq!(live.dataset().n_obs(), 4);
    restored.eval("restore").unwrap();
    assert_eq!(restored.dataset(), live.dataset());
}

/// The cost of a copy must not depend on the data when the command left it alone.
#[test]
fn commands_that_leave_the_data_alone_send_none() {
    let mut live = StataSession::new(std::env::temp_dir());
    let mut page = Page::default();
    run(
        &mut live,
        "set obs 500\nset seed 1\ngen x = rnormal()\ngen y = x + rnormal()\ngen g = mod(_n, 5)\n\
         frame create other\nregress y x",
    );
    assert_eq!(page.sync(&live), 2);
    for code in [
        "display 1",
        "summarize x y, detail",
        "list in 1/3",
        "tabulate g",
        "tabstat y, by(g) statistics(mean sd)",
        "correlate x y",
        "count if x > 0",
        "describe",
        "test x = 1",
        "local a 1",
        "global a 1",
        "scalar a = 1",
        "matrix a = (1, 2)",
        "mata: M = st_data(., \"x\")",
        "preserve",
        "restore",
        "frame change other",
        "frame change default",
        "capture replace nothing = 1",
        "estimates table",
        "scatter y x",
        "histogram x",
    ] {
        run(&mut live, code);
        assert_eq!(page.sync(&live), 0, "{code} sent data");
        assert!(page.state.len() < 200_000, "{}: {code}", page.state.len());
    }
    run(&mut live, "replace x = 0 in 1");
    assert_eq!(page.sync(&live), 1, "only the frame that changed");
}

/// Names start again in a new engine: its data must not pass for the data of the one before it.
#[test]
fn two_sessions_never_share_a_name() {
    let mut names = Vec::new();
    for value in 0..20 {
        let mut session = StataSession::new(std::env::temp_dir());
        run(&mut session, &format!("set obs 1\ngen x = {value}"));
        let mut page = Page::default();
        page.sync(&session);
        names.extend(page.parts.keys().cloned());
        names.extend(page.restore().checkpoint_parts());
    }
    let all = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), all);
}

/// A copy that cannot be loaded leaves the session as it was.
#[test]
fn a_failed_restore_changes_nothing() {
    let mut saved = StataSession::new(std::env::temp_dir());
    run(&mut saved, "set obs 3\ngen x = _n\nframe create other");
    let mut page = Page::default();
    page.sync(&saved);

    let mut session = StataSession::new(std::env::temp_dir());
    run(&mut session, "set obs 5\ngen mine = 1");
    let before = session.dataset().clone();
    for cut in 0..2 {
        let state: SessionCheckpoint = serde_json::from_str(&page.state).unwrap();
        let mut asked = 0;
        let failed = session.restore_checkpoint(state, |name| {
            asked += 1;
            let mut bytes = page.parts[name].clone();
            if asked > cut {
                bytes.truncate(bytes.len() / 2);
            }
            Ok(bytes)
        });
        assert!(failed.is_err());
        assert_eq!(session.dataset(), &before);
        assert_eq!(
            session.eval("display c(frame)").unwrap().output.trim(),
            "default"
        );
    }
}

/// A session that comes back after `estimate` must know the model as the live one does: its
/// results, and every number `predict` makes of it.
#[track_caller]
fn check_model(setup: &str, estimate: &str, predicts: &[&str]) {
    let mut live = StataSession::new(std::env::temp_dir());
    run(&mut live, setup);
    run(&mut live, estimate);
    let mut page = Page::default();
    page.sync(&live);
    let mut restored = page.restore();
    let answers = |session: &mut StataSession| {
        let mut out = ask(session);
        let predict = |(i, options): (usize, &&str)| format!("predict double p{i}{options}");
        let questions = predicts.iter().enumerate().map(predict).chain(
            [
                "matrix list e(b), format(%21x)",
                "matrix list e(V), format(%21x)",
                "test _b[x] = 0.25",
                "lincom 2*x",
                "estimates store later",
                "estimates table later, b(%21x) se(%21x) stats(N ll r2)",
                "estimates replay later",
                "margins, dydx(x)",
            ]
            .map(String::from),
        );
        for question in questions {
            out += &match session.eval(&question) {
                Ok(outcome) => format!(". {question}\n{}", outcome.output),
                Err(err) => format!(". {question}\n{err}\n"),
            };
        }
        out
    };
    let (kept, lived) = (answers(&mut restored), answers(&mut live));
    assert_eq!(kept, lived, "after {estimate}");
    assert_eq!(restored.dataset(), live.dataset(), "after {estimate}");
    for (i, options) in predicts.iter().enumerate() {
        assert!(
            live.dataset().variable(&format!("p{i}")).is_some(),
            "no predict{options} after {estimate}"
        );
    }
}

const PANEL: &str = "set obs 240
set seed 7
gen id = ceil(_n/12)
gen t = 1 + mod(_n - 1, 12)
gen top = ceil(_n/60)
gen third = id/3
gen str name = \"firm \" + string(id)
gen x = rnormal()
gen z = rnormal()
gen w = 1 + runiform()
gen y = x + id/10 + rnormal()
gen byte d = x + rnormal() > 0
gen byte g = mod(_n, 3)
gen n = floor(4*runiform()*exp(x/4))
replace x = . in 5
xtset id t";

#[test]
fn a_copy_keeps_models_with_effects_per_group() {
    for (estimate, predicts) in [
        (
            "areg y x i.g, absorb(id)",
            &["", ", d", ", xbd", ", residuals", ", stdp"][..],
        ),
        ("areg y x, absorb(name)", &[", d", ", residuals"]),
        ("areg y x, absorb(third)", &[", d", ", residuals"]),
        ("xtreg y x, fe", &["", ", u", ", e", ", ue", ", xbu"]),
        ("xtreg y x i.g, re", &["", ", u", ", e", ", stdp"]),
        ("xtreg y x, be", &["", ", u"]),
        (
            "mixed y x || id:",
            &["", ", fitted", ", residuals", ", reffects"],
        ),
        ("mixed y x || top: || id: z", &[", fitted", ", residuals"]),
        ("melogit d x || id:", &["", ", xb", ", reffects"]),
        ("xtivreg y (x = z w), fe", &["", ", u", ", e"]),
        (
            "reghdfe y x, absorb(id t, savefe) residuals(r1)",
            &["", ", d", ", xbd", ", residuals"],
        ),
        (
            "reghdfe y x, absorb(id##c.w) residuals(r2)",
            &["", ", residuals"],
        ),
        ("ivreghdfe y (x = z w), absorb(id)", &[""]),
        ("ppmlhdfe n x, absorb(id) d(effects)", &["", ", mu"]),
        (
            "areg y x, absorb(id)\nestimates store one\nxtreg y x, re\nestimates store two\nregress y x",
            &[""],
        ),
        (
            "areg y x, absorb(id)\nestimates store one\nregress y x\nestimates restore one",
            &[", d", ", xbd"],
        ),
        (
            "areg y x, absorb(id)\ndrop if id == 2\nsort x",
            &["", ", xb"],
        ),
    ] {
        check_model(PANEL, estimate, predicts);
    }
}

#[test]
fn a_copy_keeps_other_models() {
    for (estimate, predicts) in [
        (
            "regress y x i.g##c.z, vce(cluster id)",
            &["", ", residuals", ", stdp"][..],
        ),
        ("logit d x i.g", &["", ", xb", ", stdp"]),
        ("poisson n x, exposure(w)", &["", ", ir"]),
        ("ologit g x", &[", xb"]),
        ("mlogit g x", &[", outcome(1)"]),
        (
            "ivregress 2sls y z (x = w), vce(robust)",
            &["", ", residuals"],
        ),
        ("ivreg2 y z (x = w)", &["", ", residuals"]),
        ("qreg y x", &["", ", residuals"]),
        ("anova y g c.x", &["", ", residuals"]),
        ("svyset id [pw=w], strata(top)\nsvy: regress y x", &[""]),
        (
            "svyset id [pw=w], strata(top)\nsvy: logit d x",
            &["", ", xb"],
        ),
        ("stset w, failure(d)\nstcox x", &["", ", xb"]),
        ("logit d x z\nmargins, dydx(*) post", &[]),
    ] {
        check_model(PANEL, estimate, predicts);
    }
}

/// Missing standard errors and sums that overflow: JSON has no number for them.
#[test]
fn a_copy_keeps_models_with_missing_numbers() {
    for (estimate, predicts) in [
        (
            "regress y x\nmatrix half = e(b)*0.5\nereturn post half, noclear",
            &[""][..],
        ),
        (
            "gen double tiny = cond(_n == 1, 0, z*1e-156)\nregress y tiny x, vce(hc2) noconstant",
            &[""],
        ),
        ("gen double huge = 8e307\nanova huge g", &[""]),
        (
            "gen m1 = z + w\ngen m2 = z + rnormal()\ngen m3 = z - rnormal()\nsem (F -> m1@a m2@a m3)",
            &[],
        ),
    ] {
        check_model(PANEL, estimate, predicts);
    }
}
