//! `StataSession::column_summaries` scans only the variables whose cells changed. After every kind
//! of command each summary must equal a fresh scan of the whole dataset.

use rustata_kernel::session::StataSession;
use rustata_kernel::session::column_summary::summarize_dataset;

use super::checkpoint_parts::save;

/// `Debug` text also tells `-0.0` from `0.0`.
fn assert_summaries_are_fresh(session: &mut StataSession, after: &str) {
    let cached = format!("{:#?}", session.column_summaries());
    let fresh = format!("{:#?}", summarize_dataset(session.dataset()));
    assert!(
        cached == fresh,
        "stale summary after {after:?}\ncached: {cached}\nfresh: {fresh}"
    );
}

#[test]
fn summaries_equal_a_fresh_scan_after_every_kind_of_command() {
    let folder = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(folder.path());
    let commands = [
        "set seed 5\nset obs 60\ngen long id = _n\ngen byte g = mod(_n, 4)\ngen double x = rnormal()",
        "gen float f = runiform()\ngen str6 s = \"k\" + string(mod(_n, 7))\ngen strL big = s + \"!\"",
        "save base.dta, replace",
        // cells
        "replace x = 5",
        "replace x = . in 3",
        "replace x = .b if g == 2",
        "replace x = id / 7 if x > 2 & g != 1",
        "replace x = sum(f)",
        "replace x = x",
        "replace g = 1000 in 2",
        "replace s = \"a longer text\" in 5",
        "replace big = \"\" in 1/4",
        "forvalues j = 1/3 {\nreplace f = `j' in `j'\n}",
        "recode g (1 = 2) (nonmissing = 0)",
        "mvencode x, mv(-9) override",
        "capture noisily replace x = \"text\"",
        // rows: the last bits of a mean depend on their order
        "sort x",
        "gsort -id",
        "sort s id, stable",
        "bysort g (id): replace f = _n",
        "drop in 7",
        "drop if g == 2 & id < 20",
        "keep if id < 58",
        "drop if 0",
        "set obs 70",
        "expand 2 in 3",
        "expand 3 if g == 0",
        "duplicates drop id, force",
        "sample 80",
        "append using base.dta",
        "merge m:1 id using base.dta, nogenerate",
        "fillin g s",
        "drop in 1\nset obs `=_N+1'",
        "drop in 1/2\nexpand 3 in 1",
        // storage, names, positions
        "recast double f",
        "recast float x, force",
        "compress",
        "rename x renamed",
        "rename (renamed f) (x f2)",
        "order f2, first",
        "drop f2\ngen f2 = 3",
        "encode s, generate(code)",
        "drop s\ndecode code, generate(s)",
        "tostring g, replace",
        "destring g, replace",
        "label variable x \"a label\"\nformat x %12.4f\nlabel define gl 0 \"zero\"\nlabel values g gl",
        "clonevar copy = x",
        "replace copy = 1 in 1",
        // Mata
        "mata: st_store(2, \"x\", 7)",
        "mata: st_view(V=., ., \"x\"); V[1,1] = 9",
        "mata: st_view(V=., ., \"x\"); V[.,.] = V :+ 1",
        "mata: st_sstore(1, \"s\", \"mm\")",
        "mata: (void) st_addvar(\"double\", \"added\"); st_store(., \"added\", (1::st_nobs()))",
        "mata: st_addobs(2)",
        "mata: st_keepobsif(st_data(., \"added\") :> 3)",
        "mata: st_varrename(\"added\", \"added2\")",
        "mata: st_dropvar(\"added2\")",
        // whole datasets
        "preserve\nreplace x = 1\ndrop in 1\nrestore",
        "preserve\nsort x\nreplace x = 2 in 1",
        "restore",
        "preserve\ncollapse (mean) x, by(g)",
        "restore",
        "frame copy default other, replace\nreplace x = 3 in 1",
        "frame other: replace x = 4 in 1",
        "frame change other",
        "drop in 1\nreplace x = 11 in 2",
        "frame change default",
        "frame drop other",
        "quietly regress x id",
        "predict double fit",
        "collapse (mean) x (count) n = id, by(g)",
        "use base.dta, clear",
        "clear",
        "set obs 3\ngen x = _n",
    ];
    for command in commands {
        let ran = session.run_script(command);
        assert!(ran.is_ok(), "{command:?}: {ran:?}");
        assert_summaries_are_fresh(&mut session, command);
    }
}

#[test]
fn a_restored_checkpoint_never_shows_the_summaries_of_other_data() {
    let mut session = StataSession::new(std::path::Path::new("."));
    session.run_script("set obs 4\ngen x = _n").unwrap();
    let (checkpoint, parts) = save(&session);
    let revision = session.dataset_revision();
    session.run_script("replace x = 5").unwrap();
    session.column_summaries();
    let cached_at = session.dataset_revision();
    session
        .restore_checkpoint(checkpoint, |name| Ok(parts[name].clone()))
        .unwrap();
    assert_eq!(session.dataset_revision(), revision);
    // The same revision number again, with other cells.
    while session.dataset_revision() < cached_at {
        session.run_script("replace x = x + 1 in 1").unwrap();
    }
    assert_eq!(session.dataset_revision(), cached_at);
    assert_summaries_are_fresh(&mut session, "restore_checkpoint");
}
