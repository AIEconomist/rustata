//! Clean-room synthetic differential parity tests:
//!
//! 1. `esttab` / `estout` multi-equation (`mlogit`) `_cons` trailing order across TXT/CSV/TeX/RTF.
//! 2. `esttab` / `estout` factor-level stem grouping (`i.d` in m1, bare `d` in m2 -> `d` after
//!    `1.d`, while reverse `d` then `i.d` and `1.d#c.x2` then `c.d#c.x2` stay at the end).
//! 3. `estout matrix(M), style(tex)` ignoring `cells(...)` suboptions, preserving unescaped `_`
//!    under `estout` (vs escaped `\_` under `esttab`), and width-20 label column under `label`.
//! 4. `esttab` / `estout, label` on time-series operated dependent variable (`L.y` -> `L.<label>`).
//! 5. `outreg2, sideway` (standalone `ci`/`p`/`se`/`tstat`, explicit `stats(coef ...)`,
//!    `ctitle()`, `ologit` blank `cttop`, `mlogit` repeated eq headers, `append`) across
//!    `.txt`, `.xml` (`excel`), `.rtf` (`word`), and `.tex`.
//! 6. `outreg2` standalone `p`/`pval`, standalone `coef`/`coefastr`, `alpha(.05)` leading-zero
//!    normalization, and `e(all)` on clustered `regress` (`N_clust` trailing after `sum_w`).
//! 7. More parity items: `#2` (`eform stats(coef se) bracket` -> `"in brackets"`,
//!    `eform stats(coef ci) noparen` -> `"-"`), `#3` (`mlogit` + `label` with omitted factor
//!    level `2o.g` -> `omitted`), `#4` (partly labelled factor level -> `Label = 2, 2`), and
//!    `#5` (`stats(coef tstat|pval|ci)` depvar row, `stats(coef)` dropping blank sub-rows across
//!    formats & `append`, `dec()` vs `sdec()`/`tdec()`/`cdec()` order invariance, `< 1e-10`
//!    p-value underflow to `(0)`, and omitted `0/0` t-stat rendering `(.)` instead of `(NaN)`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rustata_kernel::session::StataSession;

fn stage_temp_plus(dest: &Path, rel_files: &[&str]) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let native_root = home.join(".cache/rustata-crater-v2/stata-native-plus");
    let ssc_root = home.join(".cache/rustata-crater-v2/ssc-plus");
    let ado_root = dest.join("ado");
    for rel in rel_files {
        let src = if native_root.join(rel).is_file() {
            native_root.join(rel)
        } else if ssc_root.join(rel).is_file() {
            ssc_root.join(rel)
        } else {
            return None;
        };
        let dst = ado_root.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        std::fs::copy(&src, &dst).ok()?;
    }
    Some(ado_root)
}

fn norm_table_bytes(name: &str, raw: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(raw).replace("\r\n", "\n");
    let s = if name.ends_with(".rtf") {
        if let Some(pos) = s.find(r"\creatim\") {
            if let Some(end) = s[pos..].find('}') {
                format!("{}\\creatim<TS>{}", &s[..pos], &s[pos + end..])
            } else {
                s
            }
        } else {
            s
        }
    } else if name.ends_with(".tex") && s.starts_with("% ") {
        if let Some(nl) = s.find('\n') {
            let first = &s[2..nl];
            let parts: Vec<&str> = first.split_whitespace().collect();
            if parts.len() == 4
                && parts[0].bytes().all(|b| b.is_ascii_digit())
                && parts[2].len() == 4
                && parts[2].bytes().all(|b| b.is_ascii_digit())
                && parts[3].contains(':')
            {
                format!("% <TS>{}", &s[nl..])
            } else {
                s
            }
        } else {
            s
        }
    } else {
        s
    };
    s.into_bytes()
}

/// Runs `script` in Rustata and compares `files`, byte for byte, with `wave2j_<tag>_refs.json`,
/// and with live `stata-se` too when `RUSTATA_STATA_MODE=live`. Returns the folder Rustata wrote.
fn assert_exact_files(tag: &str, script: &str, files: &[&str]) -> tempfile::TempDir {
    assert_exact_files_and(tag, script, files, |_| BTreeMap::new()).0
}

/// [`assert_exact_files`] for a golden that also holds `extra` entries, taken from Stata's output
/// folder when it is recorded. Returns those entries for the caller to compare.
fn assert_exact_files_and(
    tag: &str,
    script: &str,
    files: &[&str],
    extra: impl Fn(&Path) -> BTreeMap<String, String>,
) -> (tempfile::TempDir, BTreeMap<String, String>) {
    let done = format!("w2j_{tag}_done.ok");
    let read_files = |dir: &Path| -> BTreeMap<String, String> {
        files
            .iter()
            .map(|&f| {
                let raw = std::fs::read(dir.join(f))
                    .unwrap_or_else(|e| panic!("wave2j {tag}: missing output {f}: {e}"));
                let text = String::from_utf8_lossy(&norm_table_bytes(f, &raw)).into_owned();
                (f.to_string(), text)
            })
            .collect()
    };

    let rdir = tempfile::tempdir().unwrap();
    let res = StataSession::new(rdir.path())
        .run_script(script)
        .unwrap_or_else(|e| panic!("wave2j {tag} parity script: {e}"));
    assert_eq!(res.rc, 0, "wave2j {tag} script failed:\n{}", res.output);
    assert!(
        rdir.path().join(&done).is_file(),
        "Rustata wave2j {tag} script did not reach {done}"
    );
    let actual = read_files(rdir.path());

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../tests/differential/golden/wave2j_{tag}_refs.json"
    ));
    if std::env::var("RUSTATA_STATA_MODE").ok().as_deref() == Some("live") {
        let sdir = tempfile::tempdir().unwrap();
        let ado_root = stage_temp_plus(
            sdir.path(),
            &[
                "e/eststo.ado",
                "_/_eststo.ado",
                "e/estout.ado",
                "e/esttab.ado",
                "e/estpost.ado",
                "o/outreg2.ado",
                "o/outreg.ado",
                "f/frmttable.ado",
                "l/l_cfrmt.mlib",
            ],
        )
        .expect("RUSTATA_STATA_MODE=live requires staged SSC/native ado files");
        let plus = ado_root.display();
        std::fs::write(
            sdir.path().join("run.do"),
            format!(
                "sysdir set PLUS \"{plus}\"\nadopath ++ \"{plus}\"\n\
                 capture mata: mata mlib index\n{script}"
            ),
        )
        .unwrap();
        let status = std::process::Command::new("stata-se")
            .args(["-b", "do", "run.do"])
            .current_dir(sdir.path())
            .status()
            .expect("launch stata-se");
        let _ = std::fs::remove_file(sdir.path().join("run.log"));
        assert!(
            status.success() && sdir.path().join(&done).is_file(),
            "live stata-se wave2j {tag} parity failed (exit={status})"
        );
        let live = read_files(sdir.path());
        if rustata_stata_test::should_update_golden() {
            let mut golden = live.clone();
            golden.extend(extra(sdir.path()));
            std::fs::write(
                &golden_path,
                serde_json::to_string_pretty(&golden).unwrap() + "\n",
            )
            .expect("write golden");
        }
        assert_same_files(&format!("wave2j {tag} (live Stata 19.5)"), &actual, &live);
    }

    let refs: BTreeMap<String, String> = serde_json::from_str(
        &std::fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", golden_path.display())),
    )
    .unwrap();
    let (extras, tables) = refs
        .into_iter()
        .partition(|(name, _)| name.starts_with("__"));
    assert_same_files(&format!("wave2j {tag}"), &actual, &tables);
    (rdir, extras)
}

#[test]
fn wave2j_m1_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 120
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen double x3 = sin(_n * 1.1) + 0.2 * cos(_n * 2.3)
gen byte d = mod(_n, 2)
gen byte g = mod(_n, 3)
label define glbl 0 "Zero" 1 "One" 2 "Two"
label values g glbl
gen byte g_part = mod(_n, 3)
label define gplbl 0 "Low" 1 "Mid"
label values g_part gplbl
gen double y = 2.0 + 4.5*x1 - 0.4*x2 + 0.3*x3 + 0.5*d + 0.3*sin(_n * 2.9)
gen byte mcat = cond(0.6*x1 - 0.3*x2 + sin(_n * 1.7) < -0.5, 1, cond(0.6*x1 - 0.3*x2 + sin(_n * 1.7) < 0.5, 2, 3))
gen byte ocat = cond(0.5*x1 + 0.4*x2 + cos(_n * 2.1) < -0.4, 1, cond(0.5*x1 + 0.4*x2 + cos(_n * 2.1) < 0.4, 2, 3))
gen byte bcat = (0.7*x1 - 0.4*x2 + 0.4*sin(_n * 1.3) > 0)
gen double y_huge = 20.0 + 50.0*x1 + 0.01*sin(_n * 2.9)
gen double dup_x1 = x1
label var x1 "Alpha"
label var x2 "Beta"
label var x3 "Gamma"
label var y "Outcome"
label var d "Treat"
label var g "Group"
label var g_part "PartGroup"

* 1. esttab / estout multi-equation mlogit _cons ordering across TXT/CSV/TeX/RTF
eststo clear
eststo ml1: quietly mlogit mcat x1 x2, baseoutcome(1)
eststo ml2: quietly mlogit mcat x1 x2 x3, baseoutcome(1)
esttab ml1 ml2 using w2j_ml_cons.txt, replace
esttab ml1 ml2 using w2j_ml_cons.csv, replace
esttab ml1 ml2 using w2j_ml_cons.tex, replace
esttab ml1 ml2 using w2j_ml_cons.rtf, replace
estout ml1 ml2 using w2j_ml_cons_eo.txt, replace

* 2. esttab / estout factor-level stem grouping (forward, reverse, interaction)
eststo clear
eststo f1: quietly reg y i.d x1
eststo f2: quietly reg y d x1 x2
esttab f1 f2 using w2j_fv_fwd.txt, replace
esttab f1 f2 using w2j_fv_fwd.csv, replace
esttab f1 f2 using w2j_fv_fwd.tex, replace
esttab f1 f2 using w2j_fv_fwd.rtf, replace
esttab f2 f1 using w2j_fv_rev.txt, replace
esttab f2 f1 using w2j_fv_rev.tex, replace
eststo fi1: quietly reg y i.d#c.x2 x1
eststo fi2: quietly reg y c.d#c.x2 x1
esttab fi1 fi2 using w2j_fv_int.txt, replace
esttab fi1 fi2 using w2j_fv_int.tex, replace

* 3. estout / esttab matrix(M) style(tex): ignore cells(), unescaped _ vs escaped \_, label width 20
matrix M = (1.234, 5.678 \ 9.012, 3.456)
matrix rownames M = row_one row_two
matrix colnames M = Mean_Group0 Mean_Group1
estout matrix(M) using w2j_mat_eo.tex, style(tex) replace cells(Mean_Group0(%9.2fc))
estout matrix(M) using w2j_mat_eo_lbl.tex, style(tex) label replace
esttab matrix(M) using w2j_mat_et.tex, replace

* 4. esttab / estout label on TS-operated depvar (L.y -> L.Outcome)
eststo clear
eststo tsd1: quietly reg L.y x1 x2
eststo tsd2: quietly reg L.y x1 x2 x3
esttab tsd1 tsd2 using w2j_ts_dv.txt, replace label
esttab tsd1 tsd2 using w2j_ts_dv.csv, replace label
esttab tsd1 tsd2 using w2j_ts_dv.tex, replace label
esttab tsd1 tsd2 using w2j_ts_dv.rtf, replace label
esttab tsd1 tsd2 using w2j_ts_dv_pm.txt, replace label mtitles("Spec 1")
esttab tsd1 tsd2 using w2j_ts_dv_pm.tex, replace label mtitles("Spec 1")

* 5. outreg2 sideway across .txt, .xml, .rtf, .tex (se/ci/p/tstat, stats, ctitle, ologit, mlogit, append)
quietly reg y x1 x2
outreg2 using w2j_sw_ci, replace sideway ci dec(3)
outreg2 using w2j_sw_ci_xl, replace excel sideway ci dec(3)
outreg2 using w2j_sw_ci_wd, replace word sideway ci dec(3)
outreg2 using w2j_sw_ci_tx, replace tex sideway ci dec(3)
quietly reg y x1 x2 x3
outreg2 using w2j_sw_ci, append sideway ci dec(3)
outreg2 using w2j_sw_ci_xl, append excel sideway ci dec(3)
outreg2 using w2j_sw_ci_wd, append word sideway ci dec(3)
outreg2 using w2j_sw_ci_tx, append tex sideway ci dec(3)

quietly reg y x1 x2
outreg2 using w2j_sw_se, replace sideway se dec(3)
outreg2 using w2j_sw_p, replace sideway p dec(3)
outreg2 using w2j_sw_t, replace sideway tstat dec(3)
outreg2 using w2j_sw_ct, replace sideway stats(coef pval) ctitle(Model A) dec(3)
quietly ologit ocat x1 x2
outreg2 using w2j_sw_ol, replace sideway se dec(3)
quietly mlogit mcat x1 x2, baseoutcome(1)
outreg2 using w2j_sw_ml, replace sideway p dec(3)

* 6. outreg2 standalone p/coef/coefastr, alpha(.05), e(all) on clustered regress
quietly reg y x1 x2, vce(cluster id)
outreg2 using w2j_or_p, replace p dec(3)
outreg2 using w2j_or_coef, replace coef dec(3)
outreg2 using w2j_or_coef_xl, replace excel coef dec(3)
outreg2 using w2j_or_coef_wd, replace word coef dec(3)
outreg2 using w2j_or_coef_tx, replace tex coef dec(3)
outreg2 using w2j_or_coefastr, replace coefastr dec(3)
outreg2 using w2j_or_alpha, replace alpha(0.01, .05, 0.10) dec(3)
quietly reg y x1 x2, vce(cluster id)
outreg2 using w2j_or_eall, replace e(all) dec(3)
quietly reg y x1 x2 x3, vce(cluster id)
outreg2 using w2j_or_coef, append coef dec(3)

* 7. AIE-230 items #2, #3 (mlogit label), #4 (partly labelled factor), #5 (stats/dec/underflow/NaN)
quietly logit bcat x1 x2
outreg2 using w2j_230_ef_br, replace eform stats(coef se) bracket dec(3)
outreg2 using w2j_230_ef_ci_np, replace eform stats(coef ci) noparen
quietly mlogit mcat i.g x1 if g != 2, baseoutcome(1)
outreg2 using w2j_230_ml_lbl, replace label dec(3)
quietly reg y i.g_part x1
outreg2 using w2j_230_part_lbl, replace label dec(3)
quietly reg y_huge x1 dup_x1
outreg2 using w2j_230_st_t, replace stats(coef tstat) dec(3)
outreg2 using w2j_230_st_p, replace stats(coef pval)
outreg2 using w2j_230_st_c, replace stats(coef ci) dec(3)
outreg2 using w2j_230_st_b, replace stats(coef) dec(3)
quietly reg y x1 x2
outreg2 using w2j_230_dec1, replace dec(2) sdec(4)
outreg2 using w2j_230_dec2, replace sdec(4) dec(2)
outreg2 using w2j_230_cdec, replace stats(coef ci) cdec(4) dec(2)
outreg2 using w2j_230_tdec, replace stats(coef tstat) tdec(4) dec(2)
outreg2 using w2j_230_pdec, replace stats(coef pval) pdec(4) dec(2)
outreg2 using w2j_230_bdec, replace bdec(4) dec(2)
outreg2 using w2j_230_rdec, replace rdec(4) dec(2)

* 8. R1 review fixes: underflow boundary 5e-11, per-row sub-rows across append,
*    positive sum(log) detection, stats(coef blank), bracket notes, sideway eform/xtreg,
*    and option abbreviations / r(198) rejections
gen double xs9 = x1 * 1e9
gen double xs10 = x1 * 1e10
quietly reg y xs9 x2
outreg2 using w2j_r1_uf_above, replace
quietly reg y xs10 x2
outreg2 using w2j_r1_uf_below, replace

quietly logit bcat x1 x2
outreg2 using w2j_r1_nofoot, replace stats(coef) noobs nonotes nodepvar
outreg2 using w2j_r1_nofoot, append

quietly reg y x1 x2
outreg2 using w2j_r1_coef_app, replace stats(coef)
outreg2 using w2j_r1_coef_app, append

outreg2 using w2j_r1_sum_reg, replace sum(log) keep(x1 x2 y bcat)
quietly reg y x1 x2
outreg2 using w2j_r1_sum_reg, append
quietly reg y x1
outreg2 using w2j_r1_sum_reg, append

quietly reg y x1 x2
outreg2 using w2j_r1_reg_sum, replace
outreg2 using w2j_r1_reg_sum, append sum(log) keep(x1 x2 y bcat)
quietly reg y x1
outreg2 using w2j_r1_reg_sum, append

quietly reg y x1 x2
outreg2 using w2j_r1_sw_app, replace sideway se
outreg2 using w2j_r1_sw_app, append
outreg2 using w2j_r1_blank, replace stats(coef blank)
outreg2 using w2j_r1_blank, append
quietly reg y x1 x2, robust
outreg2 using w2j_r1_blank_rob, replace stats(coef blank)

quietly reg y x1 x2
outreg2 using w2j_r1_st_br_se, replace stats(coef se) bracket
outreg2 using w2j_r1_st_br_t, replace stats(coef tstat) bracket
outreg2 using w2j_r1_sw_st_br_t, replace sideway stats(coef tstat) bracket
quietly logit bcat x1 x2
outreg2 using w2j_r1_ef_coef, replace eform stats(coef)
outreg2 using w2j_r1_ef_sw_se, replace sideway eform se
outreg2 using w2j_r1_ef_sw_ci, replace sideway eform ci
quietly xtreg y x1 x2, fe
outreg2 using w2j_r1_sw_xt, replace sideway se

quietly reg y x1 x2
outreg2 using w2j_r1_pv, replace pv dec(3)
outreg2 using w2j_r1_coe, replace coe dec(3)
outreg2 using w2j_r1_ast1, replace aster(se) coefastr dec(3)
outreg2 using w2j_r1_ast2, replace coefastr aster(se) dec(3)
capture outreg2 using w2j_r1_bad1, replace pvalues
assert _rc == 198
capture outreg2 using w2j_r1_bad2, replace sideways
assert _rc == 198

* 9. R2 review fixes: trailing empty addnote("") + append across modes, and sideway/append adjr2
quietly reg y x1 x2
outreg2 using w2j_r2_addn1, replace addnote("")
outreg2 using w2j_r2_addn2, replace addnote("Note A", "")
outreg2 using w2j_r2_addn3, replace stats(coef) noobs nor2 nonotes addnote("")
outreg2 using w2j_r2_addn4, replace stats(coef blank) addnote("")
quietly reg y x1 x2 x3
outreg2 using w2j_r2_addn1, append
outreg2 using w2j_r2_addn2, append
outreg2 using w2j_r2_addn3, append
outreg2 using w2j_r2_addn4, append
quietly xtreg y x1 x2, fe
outreg2 using w2j_r2_sw_xt_adj, replace sideway se adjr2
outreg2 using w2j_r2_xt_adj_app, replace adjr2
quietly xtreg y x1 x2 x3, fe
outreg2 using w2j_r2_xt_adj_app, append adjr2

* 10. R3 review fixes: 3-step mixed append chains (stats(coef blank) / stats(coef) / sideway)
quietly reg y x1 x2
outreg2 using w2j_r3_chain1, replace stats(coef blank)
outreg2 using w2j_r3_chain2, replace stats(coef blank) noobs nor2
outreg2 using w2j_r3_chain3, replace sideway se
quietly reg y x1 x2 x3
outreg2 using w2j_r3_chain1, append stats(coef)
outreg2 using w2j_r3_chain2, append stats(coef) noobs nor2
outreg2 using w2j_r3_chain3, append stats(coef blank)
quietly reg y x3 d
outreg2 using w2j_r3_chain1, append
outreg2 using w2j_r3_chain2, append
outreg2 using w2j_r3_chain3, append

file open _w2jdone using "w2j_done.ok", write replace
file write _w2jdone "ok" _n
file close _w2jdone
"#;

    let exact_files: &[&str] = &[
        // 1. mlogit _cons ordering
        "w2j_ml_cons.txt",
        "w2j_ml_cons.csv",
        "w2j_ml_cons.tex",
        "w2j_ml_cons.rtf",
        "w2j_ml_cons_eo.txt",
        // 2. factor-level stem grouping
        "w2j_fv_fwd.txt",
        "w2j_fv_fwd.csv",
        "w2j_fv_fwd.tex",
        "w2j_fv_fwd.rtf",
        "w2j_fv_rev.txt",
        "w2j_fv_rev.tex",
        "w2j_fv_int.txt",
        "w2j_fv_int.tex",
        // 3. matrix(M) TeX
        "w2j_mat_eo.tex",
        "w2j_mat_eo_lbl.tex",
        "w2j_mat_et.tex",
        // 4. TS depvar label
        "w2j_ts_dv.txt",
        "w2j_ts_dv.csv",
        "w2j_ts_dv.tex",
        "w2j_ts_dv.rtf",
        "w2j_ts_dv_pm.txt",
        "w2j_ts_dv_pm.tex",
        // 5. outreg2 sideway
        "w2j_sw_ci.txt",
        "w2j_sw_ci_xl.xml",
        "w2j_sw_ci_wd.rtf",
        "w2j_sw_ci_tx.tex",
        "w2j_sw_se.txt",
        "w2j_sw_p.txt",
        "w2j_sw_t.txt",
        "w2j_sw_ct.txt",
        "w2j_sw_ol.txt",
        "w2j_sw_ml.txt",
        // 6. outreg2 standalone p/coef/coefastr, alpha(.05), e(all)
        "w2j_or_p.txt",
        "w2j_or_coef.txt",
        "w2j_or_coef_xl.xml",
        "w2j_or_coef_wd.rtf",
        "w2j_or_coef_tx.tex",
        "w2j_or_coefastr.txt",
        "w2j_or_alpha.txt",
        "w2j_or_eall.txt",
        // 7. More parity items
        "w2j_230_ef_br.txt",
        "w2j_230_ef_ci_np.txt",
        "w2j_230_ml_lbl.txt",
        "w2j_230_part_lbl.txt",
        "w2j_230_st_t.txt",
        "w2j_230_st_p.txt",
        "w2j_230_st_c.txt",
        "w2j_230_st_b.txt",
        "w2j_230_dec1.txt",
        "w2j_230_dec2.txt",
        "w2j_230_cdec.txt",
        "w2j_230_tdec.txt",
        "w2j_230_pdec.txt",
        "w2j_230_bdec.txt",
        "w2j_230_rdec.txt",
        // 8. R1 review fixes
        "w2j_r1_uf_above.txt",
        "w2j_r1_uf_below.txt",
        "w2j_r1_nofoot.txt",
        "w2j_r1_coef_app.txt",
        "w2j_r1_sum_reg.txt",
        "w2j_r1_reg_sum.txt",
        "w2j_r1_sw_app.txt",
        "w2j_r1_blank.txt",
        "w2j_r1_blank_rob.txt",
        "w2j_r1_st_br_se.txt",
        "w2j_r1_st_br_t.txt",
        "w2j_r1_sw_st_br_t.txt",
        "w2j_r1_ef_coef.txt",
        "w2j_r1_ef_sw_se.txt",
        "w2j_r1_ef_sw_ci.txt",
        "w2j_r1_sw_xt.txt",
        "w2j_r1_pv.txt",
        "w2j_r1_coe.txt",
        "w2j_r1_ast1.txt",
        "w2j_r1_ast2.txt",
        // 9. R2 review fixes
        "w2j_r2_addn1.txt",
        "w2j_r2_addn2.txt",
        "w2j_r2_addn3.txt",
        "w2j_r2_addn4.txt",
        "w2j_r2_sw_xt_adj.txt",
        "w2j_r2_xt_adj_app.txt",
        // 10. R3 review fixes (3-step mixed chains)
        "w2j_r3_chain1.txt",
        "w2j_r3_chain2.txt",
        "w2j_r3_chain3.txt",
    ];

    let rdir = tempfile::tempdir().unwrap();
    let mut sess = StataSession::new(rdir.path());
    let res = sess.run_script(script).expect("wave2j m1 parity script");
    assert_eq!(res.rc, 0, "wave2j m1 parity script failed:\n{}", res.output);
    assert!(
        rdir.path().join("w2j_done.ok").is_file(),
        "Rustata wave2j m1 script did not reach w2j_done.ok"
    );

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/differential/golden/wave2j_m1_refs.json");
    let live_dir: Option<tempfile::TempDir> = if std::env::var("RUSTATA_STATA_MODE").ok().as_deref()
        == Some("live")
    {
        let sdir = tempfile::tempdir().unwrap();
        if let Some(ado_root) = stage_temp_plus(
            sdir.path(),
            &[
                "e/eststo.ado",
                "_/_eststo.ado",
                "e/estout.ado",
                "e/esttab.ado",
                "e/estpost.ado",
                "o/outreg2.ado",
            ],
        ) {
            std::fs::write(
                sdir.path().join("run.do"),
                format!(
                    "sysdir set PLUS \"{}\"\nadopath ++ \"{}\"\n{script}",
                    ado_root.display(),
                    ado_root.display()
                ),
            )
            .unwrap();
            let status = std::process::Command::new("stata-se")
                .args(["-b", "do", "run.do"])
                .current_dir(sdir.path())
                .status()
                .expect("launch stata-se");
            let log_text = std::fs::read_to_string(sdir.path().join("run.log")).unwrap_or_default();
            assert!(
                status.success()
                    && sdir.path().join("w2j_done.ok").is_file()
                    && !log_text.contains("\nend of do-file\nr(")
                    && !log_text.contains("\nend of do-file\n\nr("),
                "live stata-se wave2j m1 parity failed:\n{log_text}"
            );
            if rustata_stata_test::should_update_golden() {
                let mut str_map: BTreeMap<String, String> = BTreeMap::new();
                for &f in exact_files {
                    let raw = norm_table_bytes(
                        f,
                        &std::fs::read(sdir.path().join(f)).unwrap_or_else(|e| {
                            panic!("missing Stata output {f}: {e}\nlog:\n{log_text}")
                        }),
                    );
                    str_map.insert(f.to_string(), String::from_utf8_lossy(&raw).into_owned());
                }
                std::fs::write(
                    &golden_path,
                    serde_json::to_string_pretty(&str_map).unwrap() + "\n",
                )
                .expect("write wave2j_m1_refs.json");
            }
            Some(sdir)
        } else {
            panic!("RUSTATA_STATA_MODE=live requires staged SSC ado files");
        }
    } else {
        None
    };

    let refs: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(&golden_path).expect("read wave2j golden"))
            .expect("parse wave2j golden");
    let mut failures = Vec::new();
    for &file in exact_files {
        let actual = norm_table_bytes(file, &std::fs::read(rdir.path().join(file)).expect(file));
        let actual_s = String::from_utf8_lossy(&actual);
        let expected = refs.get(file).unwrap_or_else(|| panic!("missing {file}"));
        if actual_s.as_ref() != expected.as_str() {
            let al: Vec<&str> = actual_s.lines().collect();
            let el: Vec<&str> = expected.lines().collect();
            let first = (0..al.len().max(el.len()))
                .find(|&i| al.get(i) != el.get(i))
                .map(|i| {
                    format!(
                        "L{}:\n  actual:   {:?}\n  expected: {:?}",
                        i + 1,
                        al.get(i),
                        el.get(i)
                    )
                })
                .unwrap_or_else(|| "trailing newline diff".to_string());
            failures.push(format!("{file} golden mismatch ({first})"));
        }
        if let Some(ref sdir) = live_dir {
            let live_expected =
                norm_table_bytes(file, &std::fs::read(sdir.path().join(file)).expect(file));
            let live_s = String::from_utf8_lossy(&live_expected);
            if actual_s.as_ref() != live_s.as_ref() {
                failures.push(format!("{file} live Stata 19.5 mismatch"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} parity mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// R3 regression lock: empty-label `addtext("", ...)` and `addstat("", ...)` footer rows under
/// `stats(coef)` / `sideway` (with or without `noobs nor2 nonotes addnote("")`) must never abort
/// `parse_txt` with `r(198)` or misclassify footer rows as variable sub-rows on `append`.
#[test]
fn wave2j_r3_empty_label_footer_roundtrip() {
    let script = r#"
clear all
set obs 60
gen double x1 = sin(_n * 0.7)
gen double x2 = cos(_n * 0.5)
gen double x3 = sin(_n * 1.1)
gen double y = 2 + 4.5*x1 - 0.4*x2 + 0.3*x3 + 0.3*sin(_n * 2.9)

quietly reg y x1 x2
outreg2 using f1, replace stats(coef) addtext("", YES)
outreg2 using f2, replace stats(coef) addtext(FE, YES, "", NO)
outreg2 using f3, replace sideway se addtext("", YES)
outreg2 using f4, replace stats(coef) addstat("", 1.25)
outreg2 using f5, replace stats(coef) noobs nor2 addtext("", YES) nonotes addnote("")

quietly reg y x1 x2 x3
outreg2 using f1, append
outreg2 using f2, append
outreg2 using f3, append
outreg2 using f4, append
outreg2 using f5, append
"#;
    let rdir = tempfile::tempdir().unwrap();
    let mut sess = StataSession::new(rdir.path());
    let res = sess
        .run_script(script)
        .expect("empty-label footer roundtrip script");
    assert_eq!(res.rc, 0, "script failed:\n{}", res.output);

    // Verified against Stata 19.5: `outreg2` reads `addtext("", YES)` as the items `,` and `)`.
    for (file, expected_footer_line) in [
        ("f1.txt", ",\t)\t"),
        ("f2.txt", ",\t)\t"),
        ("f3.txt", ",\t)\t\t"),
        ("f4.txt", "\t1.250\t"),
        ("f5.txt", ",\t)\t"),
    ] {
        let text = std::fs::read_to_string(rdir.path().join(file)).expect(file);
        assert_eq!(
            text.lines()
                .filter(|l| l.starts_with("Observations\t"))
                .count(),
            1,
            "{file} should have exactly 1 merged Observations row:\n{text}"
        );
        assert!(
            text.lines().any(|l| l == expected_footer_line),
            "{file} missing expected footer row {expected_footer_line:?}:\n{text}"
        );
        assert!(
            text.lines().any(|l| l.starts_with("x1\t")),
            "{file} missing x1 row:\n{text}"
        );
    }
}

/// Clean-room synthetic differential parity tests:
/// 1. `outreg2` comma-separated `e(r2_a, F)` / `e(r2_a,F)` parsing (while `keep(x1, x2)` /
///    `drop(x1, x2)` continue returning `r(198)`).
/// 2. `outreg2` `sideway` remaining shapes: `cttop()` without `ctitle()`, `sideway stats(coef)`
///    (1-col, plain & `eform`, with/without `cttop()`), `sideway stats(coef blank)` (2-col
///    `coef | blank`, plain & `eform`), and `sideway se onecol` (`ologit`, `mlogit`, `mixed`).
/// 3. `outreg2` `parse_txt` omitted last row under `stats(coef)` / `sideway` / plain with
///    `noobs nor2 nonotes addnote("")` followed by `append`.
/// 4. `esttab` scalar format inheritance (`aic`/`bic` inheriting `b(fmt)` and `plain`;
///    `r2`/`ar2`/`pr2` inheriting `b(fmt)`/`%9.0g` under `plain` while staying `3` in non-plain)
///    across TXT, CSV, TeX, and RTF.
/// 5. `esttab` / `estout` general operator-bearing term ordering (`L.x1` then `x1`, `i.g` then
///    `L.g`, `c.x1#c.x2` then `x1 x2`, `L2.x1 L.x1` then `D.x1 x1`, `L.x1` then `x1 D.x1`,
///    and negative controls `L.g` then `i.g` / `x1` then `L.x1`) across TXT, CSV, TeX, and RTF.
/// 6. `estout matrix(M)` ignoring `cells(...)` suboptions across `style(tab)`, `style(fixed)`,
///    and `style(smcl)`.
#[test]
fn wave2j_m2_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 120
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen double x3 = sin(_n * 1.1) + 0.2 * cos(_n * 2.3)
gen double dup_x1 = x1
gen double zero = 0
gen byte g = mod(_n, 3)
gen double y = 200.0 + 4.5*x1 - 0.4*x2 + 0.3*x3 + 100.0*sin(_n * 2.9)
gen double y_mx = 10.0 + 2.0*x1 - 0.5*x2 + 5.0*sin(id * 1.7) + 0.5*sin(_n * 2.9)
gen byte bcat = (0.7*x1 - 0.4*x2 + 0.4*sin(_n * 1.3) > 0)
gen byte mcat = cond(0.6*x1 - 0.3*x2 + sin(_n * 1.7) < -0.5, 1, cond(0.6*x1 - 0.3*x2 + sin(_n * 1.7) < 0.5, 2, 3))
gen byte ocat = cond(0.5*x1 + 0.4*x2 + cos(_n * 2.1) < -0.4, 1, cond(0.5*x1 + 0.4*x2 + cos(_n * 2.1) < 0.4, 2, 3))

* 1. outreg2 e(...) comma-separated lists & keep/drop comma r(198)
quietly reg y x1 x2
outreg2 using m2_e_c1, replace e(r2_a, F)
outreg2 using m2_e_c2, replace e(r2_a,F)
capture outreg2 using m2_bad_k, replace keep(x1, x2)
assert _rc == 198
capture outreg2 using m2_bad_d, replace drop(x1, x2)
assert _rc == 198

* 2. outreg2 sideway remaining shapes
quietly reg y x1 x2
outreg2 using m2_sw_ct1, replace sideway se cttop(Top)
outreg2 using m2_sw_ct2, replace sideway se cttop(Top1, Top2)
outreg2 using m2_sw_ct0, replace sideway se cttop("")
outreg2 using m2_sw_oc_ct1, replace sideway se onecol cttop(Top)
outreg2 using m2_sw_oc_ct2, replace sideway se onecol cttop(Top1, Top2)
outreg2 using m2_sw_coef, replace sideway stats(coef)
outreg2 using m2_sw_coef_ct, replace sideway stats(coef) cttop(Top1)
outreg2 using m2_sw_blank, replace sideway stats(coef blank)
quietly logit bcat x1 x2
outreg2 using m2_sw_ef_c, replace sideway eform stats(coef)
outreg2 using m2_sw_ef_b, replace sideway eform stats(coef blank)
quietly ologit ocat x1 x2
outreg2 using m2_sw_ol_oc, replace sideway se onecol
outreg2 using m2_sw_ol_ct, replace sideway se cttop(Top)
outreg2 using m2_sw_ol_oc_ct, replace sideway se onecol cttop(Top)
outreg2 using m2_sw_ol_c, replace sideway stats(coef)
quietly mlogit mcat x1 x2, baseoutcome(1)
outreg2 using m2_sw_ml_oc, replace sideway se onecol
outreg2 using m2_sw_ml_oc_ct, replace sideway se onecol cttop(Top)
outreg2 using m2_sw_ml_c_oc, replace sideway stats(coef) onecol
quietly mixed y_mx x1 x2 || id:
outreg2 using m2_sw_mx_oc, replace sideway se onecol

* 3. outreg2 parse_txt omitted last row with noobs nor2 nonotes addnote("") & all-omitted chains
quietly reg y x1 dup_x1, nocons
outreg2 using m2_om_sc, replace stats(coef) noobs nor2 nonotes addnote("")
outreg2 using m2_om_sc, append
outreg2 using m2_om_sw, replace sideway se noobs nor2 nonotes addnote("")
outreg2 using m2_om_sw, append
outreg2 using m2_om_pl, replace noobs nor2 nonotes addnote("")
outreg2 using m2_om_pl, append
quietly reg y zero, nocons
outreg2 using m2_om_z, replace stats(coef) noobs nor2
outreg2 using m2_om_z, append noobs nor2
quietly reg y x1 x2 x3
outreg2 using m2_om_z, append

* 4. esttab scalar format inheritance (r2/ar2/pr2/aic/bic with b(fmt) & plain) across TXT/CSV/TeX/RTF
eststo clear
eststo m1: quietly reg y x1 x2
eststo m2: quietly logit bcat x1 x2
esttab m1 m2 using m2_sc_def.txt, replace r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_b3.txt, replace b(3) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_b2.txt, replace b(2) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_bf3.txt, replace b(%9.3f) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_ba3.txt, replace b(a3) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_pl.txt, replace plain r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_pb2.txt, replace plain b(2) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_exp.txt, replace b(3) r2(4) ar2(4) pr2(4) aic(1) bic(2)
esttab m1 m2 using m2_sc_sfmt.txt, replace b(3) r2 ar2 pr2 aic bic sfmt(4)
esttab m1 m2 using m2_sc_se4.txt, replace se(4) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_b3.csv, replace b(3) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_b3.tex, replace b(3) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_b3.rtf, replace b(3) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_pl.csv, replace plain r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_pl.tex, replace plain r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_pl.rtf, replace plain r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_pb2.tex, replace plain b(2) r2 ar2 pr2 aic bic
esttab m1 m2 using m2_sc_pb2.rtf, replace plain b(2) r2 ar2 pr2 aic bic

* 5. esttab / estout general operator-bearing term ordering across TXT/CSV/TeX/RTF
eststo clear
eststo t1: quietly reg y L.x1 x2
eststo t2: quietly reg y x1 x2
esttab t1 t2 using m2_ord_ll.txt, replace not noobs
esttab t1 t2 using m2_ord_ll.csv, replace not noobs
esttab t1 t2 using m2_ord_ll.tex, replace not noobs
esttab t1 t2 using m2_ord_ll.rtf, replace not noobs
eststo clear
eststo t1: quietly reg y i.g x2
eststo t2: quietly reg y L.g x2
esttab t1 t2 using m2_ord_fvl.txt, replace not noobs
esttab t1 t2 using m2_ord_fvl.tex, replace not noobs
eststo clear
eststo t1: quietly reg y c.x1#c.x2 x3
eststo t2: quietly reg y x1 x2
esttab t1 t2 using m2_ord_int.txt, replace not noobs
esttab t1 t2 using m2_ord_int.tex, replace not noobs
eststo clear
eststo t1: quietly reg y L2.x1 L.x1 x2
eststo t2: quietly reg y D.x1 x1
esttab t1 t2 using m2_ord_tsm.txt, replace not noobs
esttab t1 t2 using m2_ord_tsm.tex, replace not noobs
eststo clear
eststo t1: quietly reg y L.x1 x2
eststo t2: quietly reg y x1 D.x1 x2
esttab t1 t2 using m2_ord_bt.txt, replace not noobs
esttab t1 t2 using m2_ord_bt.tex, replace not noobs
eststo clear
eststo t1: quietly reg y L.g x2
eststo t2: quietly reg y i.g x2
esttab t1 t2 using m2_ord_neg1.txt, replace not noobs
eststo clear
eststo t1: quietly reg y x1 x2
eststo t2: quietly reg y L.x1 x2
esttab t1 t2 using m2_ord_neg2.txt, replace not noobs
eststo clear
eststo s1: quietly sureg (y L.x1 x3) (y_mx x2 x3)
eststo r1: quietly reg y x1 x3
esttab s1 r1 using m2_ord_unstk.txt, replace unstack not noobs
esttab s1 r1 using m2_ord_unstk.tex, replace unstack not noobs
esttab s1 r1 using m2_ord_stk.txt, replace not noobs
esttab s1 r1 using m2_ord_stk.tex, replace not noobs
eststo clear
eststo su1: quietly sureg (y i.g x3) (y_mx x2 x3)
eststo su2: quietly sureg (y g x3) (y_mx x2)
esttab su1 su2 using m2_ord_u_sg.txt, replace unstack b(3) not nostar noobs
esttab su1 su2 using m2_ord_u_sg.csv, replace unstack b(3) not nostar noobs
esttab su1 su2 using m2_ord_u_sg.tex, replace unstack b(3) not nostar noobs
esttab su1 su2 using m2_ord_u_sg.rtf, replace unstack b(3) not nostar noobs
eststo clear
eststo sl1: quietly sureg (y L.x1 x3) (y_mx x2 x3)
eststo sl2: quietly sureg (y x1 x3) (y_mx x2 x3)
esttab sl1 sl2 using m2_ord_u_sl.txt, replace unstack b(3) not nostar noobs
esttab sl1 sl2 using m2_ord_u_sl.tex, replace unstack b(3) not nostar noobs
eststo clear
eststo ou1: quietly ologit ocat i.g x2
eststo ou2: quietly ologit ocat g x2
esttab ou1 ou2 using m2_ord_u_ol.txt, replace unstack b(3) not nostar noobs
esttab ou1 ou2 using m2_ord_u_ol.tex, replace unstack b(3) not nostar noobs
eststo clear
eststo mu1: quietly mlogit mcat i.g x2, baseoutcome(1)
eststo mu2: quietly mlogit mcat g x2, baseoutcome(1)
esttab mu1 mu2 using m2_ord_u_ml.txt, replace unstack b(3) not nostar noobs
esttab mu1 mu2 using m2_ord_u_ml.tex, replace unstack b(3) not nostar noobs
eststo clear
eststo ru1: quietly reg y i.g x2
eststo ru2: quietly reg y g x2
eststo ru3: quietly sureg (y x1) (y_mx x2)
esttab ru1 ru2 ru3 using m2_ord_u_mix.txt, replace unstack b(3) not nostar noobs
esttab ru1 ru2 ru3 using m2_ord_u_mix.tex, replace unstack b(3) not nostar noobs

* 6. estout matrix(M) ignoring cells() across default/.txt, style(tab), style(fixed), style(smcl)
matrix M2 = (1.234, 5.678 \ 9.012, 3.456)
matrix rownames M2 = row_one row_two
matrix colnames M2 = Mean_Group0 Mean_Group1
estout matrix(M2) using m2_mat_def.txt, replace cells(Mean_Group0(%9.2fc))
estout matrix(M2) using m2_mat_tab.txt, replace style(tab) cells(Mean_Group0(%9.2fc))
estout matrix(M2) using m2_mat_fix.txt, replace style(fixed) cells(Mean_Group0(%9.2fc))
capture estout matrix(M2) using m2_mat_smcl.txt, replace style(smcl) cells(Mean_Group0(%9.2fc))
assert _rc == 0

file open _w2jm2done using "w2j_m2_done.ok", write replace
file write _w2jm2done "ok" _n
file close _w2jm2done
"#;

    let exact_files: &[&str] = &[
        // 1. outreg2 e(...) commas
        "m2_e_c1.txt",
        "m2_e_c2.txt",
        // 2. outreg2 sideway shapes
        "m2_sw_ct1.txt",
        "m2_sw_ct2.txt",
        "m2_sw_ct0.txt",
        "m2_sw_oc_ct1.txt",
        "m2_sw_oc_ct2.txt",
        "m2_sw_coef.txt",
        "m2_sw_coef_ct.txt",
        "m2_sw_blank.txt",
        "m2_sw_ef_c.txt",
        "m2_sw_ef_b.txt",
        "m2_sw_ol_oc.txt",
        "m2_sw_ol_ct.txt",
        "m2_sw_ol_oc_ct.txt",
        "m2_sw_ol_c.txt",
        "m2_sw_ml_oc.txt",
        "m2_sw_ml_oc_ct.txt",
        "m2_sw_ml_c_oc.txt",
        "m2_sw_mx_oc.txt",
        // 3. outreg2 omitted last row & all-omitted chains
        "m2_om_sc.txt",
        "m2_om_sw.txt",
        "m2_om_pl.txt",
        "m2_om_z.txt",
        // 4. esttab scalar format inheritance
        "m2_sc_def.txt",
        "m2_sc_b3.txt",
        "m2_sc_b2.txt",
        "m2_sc_bf3.txt",
        "m2_sc_ba3.txt",
        "m2_sc_pl.txt",
        "m2_sc_pb2.txt",
        "m2_sc_exp.txt",
        "m2_sc_sfmt.txt",
        "m2_sc_se4.txt",
        "m2_sc_b3.csv",
        "m2_sc_b3.tex",
        "m2_sc_b3.rtf",
        "m2_sc_pl.csv",
        "m2_sc_pl.tex",
        "m2_sc_pl.rtf",
        "m2_sc_pb2.tex",
        "m2_sc_pb2.rtf",
        // 5. general operator-bearing term order
        "m2_ord_ll.txt",
        "m2_ord_ll.csv",
        "m2_ord_ll.tex",
        "m2_ord_ll.rtf",
        "m2_ord_fvl.txt",
        "m2_ord_fvl.tex",
        "m2_ord_int.txt",
        "m2_ord_int.tex",
        "m2_ord_tsm.txt",
        "m2_ord_tsm.tex",
        "m2_ord_bt.txt",
        "m2_ord_bt.tex",
        "m2_ord_neg1.txt",
        "m2_ord_neg2.txt",
        "m2_ord_unstk.txt",
        "m2_ord_unstk.tex",
        "m2_ord_stk.txt",
        "m2_ord_stk.tex",
        "m2_ord_u_sg.txt",
        "m2_ord_u_sg.csv",
        "m2_ord_u_sg.tex",
        "m2_ord_u_sg.rtf",
        "m2_ord_u_sl.txt",
        "m2_ord_u_sl.tex",
        "m2_ord_u_ol.txt",
        "m2_ord_u_ol.tex",
        "m2_ord_u_ml.txt",
        "m2_ord_u_ml.tex",
        "m2_ord_u_mix.txt",
        "m2_ord_u_mix.tex",
        // 6. estout matrix(M) cells() across styles
        "m2_mat_def.txt",
        "m2_mat_tab.txt",
        "m2_mat_fix.txt",
    ];

    let rdir = tempfile::tempdir().unwrap();
    let mut sess = StataSession::new(rdir.path());
    let res = sess.run_script(script).expect("wave2j m2 parity script");
    assert_eq!(res.rc, 0, "wave2j m2 parity script failed:\n{}", res.output);
    assert!(
        rdir.path().join("w2j_m2_done.ok").is_file(),
        "Rustata wave2j m2 script did not reach w2j_m2_done.ok"
    );

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/differential/golden/wave2j_m2_refs.json");
    let live_dir: Option<tempfile::TempDir> = if std::env::var("RUSTATA_STATA_MODE").ok().as_deref()
        == Some("live")
    {
        let sdir = tempfile::tempdir().unwrap();
        if let Some(ado_root) = stage_temp_plus(
            sdir.path(),
            &[
                "e/eststo.ado",
                "_/_eststo.ado",
                "e/estout.ado",
                "e/esttab.ado",
                "e/estpost.ado",
                "o/outreg2.ado",
            ],
        ) {
            std::fs::write(
                sdir.path().join("run.do"),
                format!(
                    "sysdir set PLUS \"{}\"\nadopath ++ \"{}\"\n{script}",
                    ado_root.display(),
                    ado_root.display()
                ),
            )
            .unwrap();
            let status = std::process::Command::new("stata-se")
                .args(["-b", "do", "run.do"])
                .current_dir(sdir.path())
                .status()
                .expect("launch stata-se");
            let log_text = std::fs::read_to_string(sdir.path().join("run.log")).unwrap_or_default();
            assert!(
                status.success()
                    && sdir.path().join("w2j_m2_done.ok").is_file()
                    && !log_text.contains("\nend of do-file\nr(")
                    && !log_text.contains("\nend of do-file\n\nr("),
                "live stata-se wave2j m2 parity failed:\n{log_text}"
            );
            if rustata_stata_test::should_update_golden() {
                let mut str_map: BTreeMap<String, String> = BTreeMap::new();
                for &f in exact_files {
                    let raw = norm_table_bytes(
                        f,
                        &std::fs::read(sdir.path().join(f)).unwrap_or_else(|e| {
                            panic!("missing Stata output {f}: {e}\nlog:\n{log_text}")
                        }),
                    );
                    str_map.insert(f.to_string(), String::from_utf8_lossy(&raw).into_owned());
                }
                std::fs::write(
                    &golden_path,
                    serde_json::to_string_pretty(&str_map).unwrap() + "\n",
                )
                .expect("write wave2j_m2_refs.json");
            }
            Some(sdir)
        } else {
            panic!("RUSTATA_STATA_MODE=live requires staged SSC ado files");
        }
    } else {
        None
    };

    let refs: BTreeMap<String, String> = serde_json::from_str(
        &std::fs::read_to_string(&golden_path).expect("read wave2j m2 golden"),
    )
    .expect("parse wave2j m2 golden");
    let mut failures = Vec::new();
    for &file in exact_files {
        let actual = norm_table_bytes(file, &std::fs::read(rdir.path().join(file)).expect(file));
        let actual_s = String::from_utf8_lossy(&actual);
        let expected = refs.get(file).unwrap_or_else(|| panic!("missing {file}"));
        if actual_s.as_ref() != expected.as_str() {
            let al: Vec<&str> = actual_s.lines().collect();
            let el: Vec<&str> = expected.lines().collect();
            let first = (0..al.len().max(el.len()))
                .find(|&i| al.get(i) != el.get(i))
                .map(|i| {
                    format!(
                        "L{}:\n  actual:   {:?}\n  expected: {:?}",
                        i + 1,
                        al.get(i),
                        el.get(i)
                    )
                })
                .unwrap_or_else(|| "trailing newline diff".to_string());
            failures.push(format!("{file} golden mismatch ({first})"));
        }
        if let Some(ref sdir) = live_dir {
            let live_expected =
                norm_table_bytes(file, &std::fs::read(sdir.path().join(file)).expect(file));
            let live_s = String::from_utf8_lossy(&live_expected);
            if actual_s.as_ref() != live_s.as_ref() {
                failures.push(format!("{file} live Stata 19.5 mismatch"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} parity mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Clean-room synthetic differential parity tests:
/// 1. `outreg2, tex` LaTeX escaping: `%` -> `\%`, `#` -> `\#`, `\`, `$`, `&` unescaped, `_` ->
///    `\_` only when fewer than two `$` delimiters appear, and note escaping (`<`/`>` -> `$<$`/`$>$`
///    with unescaped `_`).
/// 2. `frmttable` / `outreg` RTF (`.doc` / `.rtf`): title `\sb79\sa79\fs29`, `append` blocks
///    rendered & included in widths/tabs, `substat(0)` / `nosubstat` omitting blank sub-rows and
///    `{\fs24}` wrappers, empty `ctitles` skipping header row, bottom borders when `stats` empty,
///    and exact `\tqdec\tx...` decimal tab stop formula.
/// 3. `esttab, tex width(...)` tabular* `@{\hskip\tabcolsep\extracolsep\fill}l` header.
/// 4. `outreg2` cleanups: `cttop("")` vs `cttop(" ")` vs `cttop("", "")` in
///    plain & `sideway`, column-scoped `-` check in `parse_txt`, trailing-blank `addnote` trim,
///    and `ologit`/`oprobit` `label cttop(T)` depvar label header.
#[test]
fn wave2j_m3_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 60
gen double x_1 = sin(_n * 0.7) + 0.2 * cos(_n * 1.9)
gen double x_2 = cos(_n * 0.5) - 0.3 * sin(_n * 1.3)
gen double x_3 = sin(_n * 1.1) + 0.2 * cos(_n * 2.3)
gen double x_4 = cos(_n * 1.3)
gen double zero = 0
gen double y_1 = 2.0 + 4.5*x_1 - 0.8*x_2 + 0.5*x_3 + 0.2*x_4 + 0.3*sin(_n * 2.9)
gen byte ocat = cond(0.5*x_1 + 0.4*x_2 + cos(_n * 2.1) < -0.4, 1, cond(0.5*x_1 + 0.4*x_2 + cos(_n * 2.1) < 0.4, 2, 3))

label var x_1 "Plain_under 50% a&b #1"
label var x_2 "Polarization $ \pi $"
label var x_3 "$ \mathbf{1}_{(\text{Process\_int}_{i} \neq 0)} $"
label var x_4 "foo_bar $ x_1 $ baz_qux"
label var y_1 "$ \mathbf{1}_{y} $"
label var ocat "Ordered"

* 1. outreg2, tex LaTeX escaping (math-mode passthrough, single-dollar, title/cttop/addnote)
quietly reg y_1 x_1 x_2 x_3 x_4
outreg2 using m3_tex_lbl, replace tex label
outreg2 using m3_tex_raw, replace tex
outreg2 using m3_tex_m1, replace tex(frag) label title("Title_1 50% #1 & a") cttop("top_1") addnote("Note_1 50% #1 & a < 0.05")
outreg2 using m3_tex_m2, replace tex(frag) label title("Title_1 $ a_1 $") cttop("top_1 $ t_2 $") addnote("Note_1 $ n_1 $")
outreg2 using m3_tex_ct1, replace tex(frag) label ctitle("h_1 $ y_2 $ h_3")
outreg2 using m3_tex_ct2, replace tex(frag) label ctitle("plain_ct")
label var x_4 "single $ dollar and_under"
outreg2 using m3_tex_1d, replace tex(frag) label
label var x_4 "already\_escaped and_raw"
outreg2 using m3_tex_esc, replace tex(frag) label

* 2. frmttable & outreg RTF (.doc / .rtf)
quietly reg y_1 x_1 x_2
outreg using m3_or_t.doc, replace title("Outreg Title")
outreg using m3_or_ns.doc, replace nosubstat
matrix A3 = (274, 0.45, -0.30, 0.00 \ 186, 0.49, -0.26, 0.00)
matrix B3 = (274, 30.90, -8.13, 0.00 \ 186, 31.26, -7.77, 0.00)
matrix C3 = (0.45, 30.90, 274.00, 1234.56, 0.1, 0.123, 0.1234, -0.30, -12.34, 5)
frmttable using m3_ft_s0.rtf, statmat(A3) sdec(2) rtitles("short_row" \ "longer_row_name") ctitles("", "N", "Mean (Comparator)", "Diff", "(p-value)") title("Table 1: Test") replace
frmttable, statmat(A3) sdec(2) rtitles("short_row" \ "longer_row_name") ctitles("", "N", "Mean (Comparator)", "Diff", "(p-value)") store(m3t1)
frmttable, statmat(B3) sdec(2) rtitles("very_long_appended_row" \ "row_4") replay(m3t1) append store(m3t1)
frmttable using m3_ft_app.rtf, replay(m3t1) title("Table 2: Appended") replace
frmttable using m3_ft_dec.rtf, statmat(C3) sdec(2,2,2,2,1,3,4,2,2,0) rtitles("values") ctitles("", "12345678901234567890", "12345678901234567890", "12345678901234567890", "12345678901234567890", "12345678901234567890", "12345678901234567890", "12345678901234567890", "12345678901234567890", "12345678901234567890", "12345678901234567890") replace
frmttable using m3_ft_s1.doc, statmat(A3) sdec(2) substat(1) rtitles("row1" \ "" \ "row2" \ "") ctitles("", "Col1", "Col2") title("Substat 1") note("A note") replace

* 3. esttab, tex width(...) tabular* header
eststo clear
eststo w1: quietly reg y_1 x_1 x_2
esttab w1 using m3_est_w1.tex, replace width(0.9\hsize)
esttab w1 using m3_est_w2.tex, replace width(1\hsize) booktabs title("T")
esttab w1 using m3_est_w3.tex, replace width(\hsize) plain

* 4. Fable R2 P2-A: cttop("") vs cttop(" ") vs cttop("", "")
quietly reg y_1 x_1 x_2
outreg2 using m3_ct_ple, replace cttop("")
outreg2 using m3_ct_pls, replace cttop(" ")
outreg2 using m3_ct_ee, replace cttop("", "")
outreg2 using m3_ct_swe, replace sideway cttop("")
outreg2 using m3_ct_sws, replace sideway cttop(" ")
outreg2 using m3_ct_sw2, replace sideway cttop("", "Top2")
outreg2 using m3_ct_sce, replace sideway stats(coef) cttop("")
outreg2 using m3_ct_scs, replace sideway stats(coef) cttop(" ")

* 5. Fable R2 P2-B: parse_txt column-scoped '-' + addnote trailing-blank trim
quietly reg y_1 zero, nocons
outreg2 using m3_om_swz, replace sideway noobs nor2
outreg2 using m3_om_swz, append noobs nor2
quietly reg y_1 x_1 x_2 x_3
outreg2 using m3_om_swz, append

quietly reg y_1 zero, nocons
outreg2 using m3_om_an, replace stats(coef) noobs nor2 nonotes addnote("")
quietly reg y_1 x_1 x_2 x_3
outreg2 using m3_om_an, append stats(coef)

quietly reg y_1 x_1 x_2
outreg2 using m3_an_e, replace addnote("")
outreg2 using m3_an_ne, replace nonotes addnote("")
outreg2 using m3_an_ns, replace nonotes addnote(" ")
outreg2 using m3_an_ae, replace nonotes addnote("A", "")
outreg2 using m3_an_eb, replace nonotes addnote("", "B")
outreg2 using m3_an_aeb, replace nonotes addnote("A", "", "B")
outreg2 using m3_an_asb, replace nonotes addnote("A", " ", "B")

* 6. Fable R2 P3: ologit / oprobit label + cttop()
quietly ologit ocat x_1 x_2
outreg2 using m3_ol_l, replace label
outreg2 using m3_ol_lct, replace label cttop(T)
outreg2 using m3_ol_swl, replace sideway label
outreg2 using m3_ol_swlct, replace sideway label cttop(T)
outreg2 using m3_ol_swcl, replace sideway stats(coef) label
quietly oprobit ocat x_1 x_2
outreg2 using m3_op_swlct, replace sideway label cttop(T)

file open _w2jm3done using "w2j_m3_done.ok", write replace
file write _w2jm3done "ok" _n
file close _w2jm3done
"#;

    let exact_files: &[&str] = &[
        // 1. outreg2, tex LaTeX escaping
        "m3_tex_lbl.tex",
        "m3_tex_raw.tex",
        "m3_tex_m1.tex",
        "m3_tex_m2.tex",
        "m3_tex_ct1.tex",
        "m3_tex_ct2.tex",
        "m3_tex_1d.tex",
        "m3_tex_esc.tex",
        // 2. frmttable & outreg RTF
        "m3_or_t.doc",
        "m3_or_ns.doc",
        "m3_ft_s0.rtf",
        "m3_ft_app.rtf",
        "m3_ft_dec.rtf",
        "m3_ft_s1.doc",
        // 3. esttab, tex width(...)
        "m3_est_w1.tex",
        "m3_est_w2.tex",
        "m3_est_w3.tex",
        // 4. cttop("") vs cttop(" ")
        "m3_ct_ple.txt",
        "m3_ct_pls.txt",
        "m3_ct_ee.txt",
        "m3_ct_swe.txt",
        "m3_ct_sws.txt",
        "m3_ct_sw2.txt",
        "m3_ct_sce.txt",
        "m3_ct_scs.txt",
        // 5. parse_txt & addnote
        "m3_om_swz.txt",
        "m3_om_an.txt",
        "m3_an_e.txt",
        "m3_an_ne.txt",
        "m3_an_ns.txt",
        "m3_an_ae.txt",
        "m3_an_eb.txt",
        "m3_an_aeb.txt",
        "m3_an_asb.txt",
        // 6. ologit / oprobit label + cttop()
        "m3_ol_l.txt",
        "m3_ol_lct.txt",
        "m3_ol_swl.txt",
        "m3_ol_swlct.txt",
        "m3_ol_swcl.txt",
        "m3_op_swlct.txt",
    ];

    assert_exact_files("m3", script, exact_files);
}

/// Table-export parity suite:
/// 1. `esttab` / `estout, margin` / `nomargin` / `discrete(...)` / `nodiscrete` across
///    `dprobit`, `probit`/`logit`/`regress` + `mfx` (`dydx` & `eyex`), and raw `probit` across
///    TXT, CSV, TeX, and RTF (including explicit `cells(...)`, `constant`, `coeflabels()`,
///    `label`, `plain`, `nonotes`, `note()`, abbreviations, and long dummy-label abbreviation).
/// 2. P2-1..P2-5 `outreg.rs` parity:
///    - Exact independent `max_before`/`max_after` RTF decimal tab stop formula (`frmttable` & `outreg`).
///    - Exact `outreg2, tex` `tex_note` escaping (`>`, `<=`, `<`, `_` under `<2` `$`).
///    - `frmttable` `replay(k) append store(k)` target (default unnamed table `""`), label-less
///      `has_row_titles == false` RTF column omission, `substat(1)` sub-row `rtitles`, and
///      base-block `substat()` wrapping inheritance across appended blocks.
///    - `outreg` `.doc` legend `\sb` (footer-driven) and per-block `R^2`/`N` retention on `append`.
#[test]
fn wave2j_m4_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 120
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen byte d = mod(_n, 2)
gen byte very_long_dummy_var_name = d
gen byte yb = (0.3 + 0.8*x1 + 0.5*d + 0.4*cos(_n * 2.3) > 0.5)
gen double yc = 1.0 + 2.0*x1 - 0.8*x2 + 0.5*d + 0.3*cos(_n * 2.3)

label var x1 "Income"
label var x2 "Age"
label var d "Treated"
label var yb "Outcome"
label var yc "Continuous"

* 1. esttab / estout margin + nomargin + discrete + nodiscrete
eststo clear
quietly dprobit yb x1 d
eststo m_dp
quietly probit yb x1 d
quietly mfx
eststo m_pm
quietly probit yb x1 d
quietly mfx, eyex
eststo m_ey
quietly logit yb x1 d
quietly mfx
eststo m_lm
quietly reg yc x1 d
quietly mfx
eststo m_rm
quietly probit yb x1 d
eststo m_raw
quietly probit yb x1 very_long_dummy_var_name
quietly mfx
eststo m_long

esttab m_dp m_pm m_lm m_rm m_raw using m4_mg_all.txt, replace margin
esttab m_dp m_pm m_lm m_rm m_raw using m4_mg_all.csv, replace margin
esttab m_dp m_pm m_lm m_rm m_raw using m4_mg_all.tex, replace margin
esttab m_dp m_pm m_lm m_rm m_raw using m4_mg_all.rtf, replace margin
esttab m_dp m_pm m_lm using m4_mg_se.txt, replace margin se label
esttab m_dp m_pm m_lm using m4_mg_se.tex, replace margin se label
esttab m_dp m_pm m_lm using m4_mg_se.rtf, replace margin se label
esttab m_rm m_pm using m4_mg_p.txt, replace margin p(4)
esttab m_rm m_pm using m4_mg_ci.txt, replace margin ci(4)
esttab m_pm using m4_mg_not.txt, replace margin not
esttab m_pm m_dp using m4_mg_cells.rtf, replace margin cells("b(fmt(3) star) se(fmt(3) par) ci(fmt(3) par([ , ]))")
esttab m_pm m_dp using m4_mg_cells.tex, replace margin cells("b(fmt(3) star) se(fmt(3) par)")
esttab m_pm m_dp using m4_mg_cells.txt, replace margin cells("b(fmt(3) star) se(fmt(3) par)")
esttab m_pm using m4_mg_const.txt, replace margin constant
esttab m_pm using m4_mg_const.tex, replace margin constant
esttab m_dp using m4_mg_dconst.tex, replace margin constant
esttab m_pm using m4_mg_disc.txt, replace margin discrete(" [D]" " for discrete")
esttab m_pm using m4_mg_disc.tex, replace margin discrete(" [D]" " for discrete")
esttab m_pm using m4_mg_nodisc.txt, replace margin nodiscrete
esttab m_pm using m4_mg_nodisc.tex, replace margin nodiscrete
esttab m_pm using m4_mg_cl.txt, replace margin coeflabels(d "Custom")
esttab m_pm using m4_mg_nomg.txt, replace margin nomargin
esttab m_pm using m4_mg_plain.txt, replace margin plain
esttab m_pm using m4_mg_nonote.txt, replace margin nonotes
esttab m_pm using m4_mg_note.txt, replace margin note("Custom note")
esttab m_pm using m4_mg_abbr.txt, replace ma dis(" [D]")
esttab m_pm using m4_mg_abnd.txt, replace ma nodis
esttab m_pm using m4_mg_mc.txt, replace margin(c)
esttab m_long using m4_mg_long.txt, replace margin
esttab m_ey using m4_mg_eyex.txt, replace margin se
esttab m_ey using m4_mg_eyex.tex, replace margin se
estout m_dp m_pm using m4_eo_mg.txt, replace margin
estout m_dp m_pm using m4_eo_mg.tex, replace margin style(tex)

* 2. Fable M3 R1 P2-1: independent max_before/max_after RTF decimal tab stop
matrix F4 = (0.5 \ 123.456 \ -7.25)
frmttable using m4_ft_tab.rtf, statmat(F4) sdec(3 \ 1 \ 2) rtitles("r1" \ "r2" \ "r3") replace
quietly reg yc x1 x2
outreg using m4_or_sum.doc, replace summstat(r2_a \ F \ N) summdec(3 2 0) summtitle("Adj. R2" \ "F" \ "N")
outreg using m4_or_sl1.doc, replace starloc(1)

* 3. Fable M3 R1 P2-2: outreg2 tex_note escaping
quietly reg yc x1 x2
outreg2 using m4_tn_1, replace tex(frag) addnote("a_b")
outreg2 using m4_tn_2, replace tex(frag) addnote("p > 0.05")
outreg2 using m4_tn_3, replace tex(frag) addnote("p <0.05")
outreg2 using m4_tn_4, replace tex(frag) addnote("p<=0.05")
outreg2 using m4_tn_5, replace tex(frag) addnote("a_b p < 0.05")

* 4. Fable M3 R1 P2-3 & P2-4: frmttable replay+append target, label-less, sub-row rtitles, wrapping
matrix Z4 = (9.5, 8.5 \ 7.5, 6.5)
matrix T4 = (1.5, 2.25 \ 10.125, 4)
matrix G4 = (1.5, 0.2, 2.5, 0.3 \ 3.5, 0.4, 4.5, 0.5)
matrix G5 = (5.5, 0.6, 6.5, 0.7 \ 7.5, 0.8, 8.5, 0.9)
matrix S4 = (5.5, 6.5 \ 7.5, 8.5)
frmttable, statmat(Z4) rtitles("zz1" \ "zz2")
frmttable, statmat(T4) rtitles("a1" \ "a2") store(m4k)
frmttable, statmat(G4) substat(1) replay(m4k) append store(m4k)
frmttable using m4_ft_z.rtf, replay(m4k) replace

frmttable, clear
frmttable, statmat(T4) rtitles("a1" \ "a2") store(m4f)
frmttable, statmat(G4) substat(1) replay(m4f) append store(m4f)
frmttable using m4_ft_fresh.rtf, replay(m4f) replace

frmttable, statmat(G4) substat(1) rtitles("a1" \ "" \ "a2" \ "")
frmttable using m4_ft_s1s1.rtf, statmat(G5) substat(1) rtitles("b1" \ "" \ "b2" \ "") append replace

frmttable, statmat(G4) substat(1) rtitles("a1" \ "" \ "a2" \ "")
frmttable using m4_ft_s1s0.rtf, statmat(S4) rtitles("b1" \ "b2") append replace

frmttable using m4_ft_subrt.doc, statmat(G4) sdec(2) substat(1) rtitles("Female" \ "Parent" \ "Age" \ "Income") ctitles("", "Col1", "Col2") title("Subrow Labels") replace

* 5. Fable M3 R1 P2-5: outreg .doc legend \sb & append stats rows
quietly reg yc x1 d
outreg using m4_or_noauto.doc, replace noautosumm
outreg using m4_or_ns_noauto.doc, replace nosubstat noautosumm
outreg using m4_or_ns_fn.doc, replace nosubstat summstat(F \ N) summdec(2 0) summtitle("F" \ "N")
outreg using m4_or_app.doc, replace
quietly reg yc x1
outreg using m4_or_app.doc, append

* 6. Fable M4 R1 P1-A (frmttable custom matrix rownames), P1-B (3-token par on non-ci), option spellings/precedence
quietly tabstat yc x1 x2, stat(mean sd) save
matrix ST4 = r(StatTotal)'
frmttable using m4_p1a_tabstat.rtf, statmat(ST4) sdec(3) ctitles("", "Mean", "SD") replace

matrix M4N = (1.25, 2.5 \ 3.75, 4)
matrix rownames M4N = alpha beta
frmttable using m4_p1a_app.rtf, statmat(T4) rtitles("t1" \ "t2") replace
frmttable using m4_p1a_app.rtf, statmat(M4N) append

matrix R4N = (1.25, 2.5 \ 3.75, 4)
matrix rownames R4N = r2 r1
frmttable using m4_p1a_r2r1.rtf, statmat(R4N) replace

quietly reg yc x1 x2
eststo m4_ols
esttab m4_ols using m4_p1b_se.txt, replace cells("b se(par([ , ]))")
esttab m4_ols using m4_p1b_se.tex, replace cells("b se(par([ , ]))")
estout m4_ols using m4_p1b_t.txt, replace cells(b t(fmt(2) par(( - ))))

esttab m_pm using m4_opt_nom_m.txt, replace nomargin margin
esttab m_pm using m4_opt_nd_d.txt, replace nodiscrete discrete(" [D]")
esttab m_pm using m4_opt_mempty.txt, replace margin()
esttab m_pm using m4_opt_short.txt, replace m di(" [D]")
esttab m_pm using m4_opt_nodi.txt, replace m nodi
esttab m_pm using m4_opt_nom.txt, replace m nom
capture esttab m_pm, margins
assert _rc == 198
capture esttab m_pm, nomargins
assert _rc == 198
capture esttab m_pm, margin(U)
assert _rc == 198
capture esttab m_pm, margin margin
assert _rc == 198
capture esttab m_pm using m4_bad.tex, replace margins
assert _rc == 198
capture esttab m_pm using m4_bad.tex, replace nomargins
assert _rc == 198
capture esttab m_pm using m4_bad.tex, replace margin(U)
assert _rc == 198

file open _w2jm4done using "w2j_m4_done.ok", write replace
file write _w2jm4done "ok" _n
file close _w2jm4done
capture assert 1 == 1
"#;

    let exact_files: &[&str] = &[
        // 1. esttab / estout margin
        "m4_mg_all.txt",
        "m4_mg_all.csv",
        "m4_mg_all.tex",
        "m4_mg_all.rtf",
        "m4_mg_se.txt",
        "m4_mg_se.tex",
        "m4_mg_se.rtf",
        "m4_mg_p.txt",
        "m4_mg_ci.txt",
        "m4_mg_not.txt",
        "m4_mg_cells.rtf",
        "m4_mg_cells.tex",
        "m4_mg_cells.txt",
        "m4_mg_const.txt",
        "m4_mg_const.tex",
        "m4_mg_dconst.tex",
        "m4_mg_disc.txt",
        "m4_mg_disc.tex",
        "m4_mg_nodisc.txt",
        "m4_mg_nodisc.tex",
        "m4_mg_cl.txt",
        "m4_mg_nomg.txt",
        "m4_mg_plain.txt",
        "m4_mg_nonote.txt",
        "m4_mg_note.txt",
        "m4_mg_abbr.txt",
        "m4_mg_abnd.txt",
        "m4_mg_mc.txt",
        "m4_mg_long.txt",
        "m4_mg_eyex.txt",
        "m4_mg_eyex.tex",
        "m4_eo_mg.txt",
        "m4_eo_mg.tex",
        // 2. RTF decimal tab stop
        "m4_ft_tab.rtf",
        "m4_or_sum.doc",
        "m4_or_sl1.doc",
        // 3. outreg2 tex_note escaping
        "m4_tn_1.tex",
        "m4_tn_2.tex",
        "m4_tn_3.tex",
        "m4_tn_4.tex",
        "m4_tn_5.tex",
        // 4. frmttable replay/append/sub-row rtitles/label-less/wrapping
        "m4_ft_z.rtf",
        "m4_ft_fresh.rtf",
        "m4_ft_s1s1.rtf",
        "m4_ft_s1s0.rtf",
        "m4_ft_subrt.doc",
        // 5. outreg .doc legend \sb & append stats
        "m4_or_noauto.doc",
        "m4_or_ns_noauto.doc",
        "m4_or_ns_fn.doc",
        "m4_or_app.doc",
        // 6. P1-A, P1-B, and option spellings/precedence
        "m4_p1a_tabstat.rtf",
        "m4_p1a_app.rtf",
        "m4_p1a_r2r1.rtf",
        "m4_p1b_se.txt",
        "m4_p1b_se.tex",
        "m4_p1b_t.txt",
        "m4_opt_nom_m.txt",
        "m4_opt_nd_d.txt",
        "m4_opt_mempty.txt",
        "m4_opt_short.txt",
        "m4_opt_nodi.txt",
        "m4_opt_nom.txt",
    ];

    assert_exact_files("m4", script, exact_files);
}

/// Clean-room synthetic differential parity tests:
/// 1. `esttab`/`estout` bare `ci(par)` defaults to `[lo,hi]` across TXT/RTF/TeX/CSV (even with
///    `parentheses`) and empty `par()` clears delimiters on both `se` and `ci`.
/// 2. `esttab, tex` pads raw labels to `varwidth` before applying TeX `_` -> `\_` escaping on
///    `stats()`, `stats(..., labels())`, `scalars()`, and `indicate()`.
/// 3. `frmttable` `substat(1)` `sdec()` indexes logical columns and physical rows (wrapping a
///    2-row `sdec` across `substat(1)` pairs), and `rtitles()` always indexes physical lines even
///    when `rtitles.len() < 2 * rows`.
/// 4. `frmttable` RTF `addrows()` continues alternating `{\fs24}`/`{\fs20}` styling on
///    `substat(1)` tables without `stats` (with `\sa0` on non-last extra rows), and formats exact
///    `"N"` / `"R2"` row labels as `{\i N}` / `{\i R}{\super 2}` in both `rtitles()` and `addrows()`.
/// 5. `outreg` and `frmttable` preserve the leading minus sign on tiny negative numbers rounding
///    to zero (`-0.000`).
/// 6. Cleanups: F1 (`frmttable` row-title column omitted iff first
///    matrix row name is `r1`), F2 (`OutregTable::merge` positional merge adopting titled names
///    when merging into an untitled base), and F3/F4 (`margin`/`nomargin` repeat, empty `margin()`,
///    quoted-whitespace rejection, and `nomargin` suppression of invalid `margin(x)`).
#[test]
fn wave2j_m5_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 80
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen double x_tiny = x1 * 1e5
gen double y = 2.0 + 4.5*x1 - 0.4*x2 + 0.3*sin(_n * 2.9)
gen double y_neg0 = 1.0 - 0.00008*x1 + 0.5*x2 + 0.00001*sin(_n * 2.9)
gen byte bcat = (0.8*x1 - 0.6*x2 + 0.4*sin(_n * 1.7) > 0)

eststo clear
eststo m1: quietly reg y x1 x2
eststo m2: quietly logit bcat x1 x2
eststo m_neg0: quietly reg y_neg0 x1 x2

* 1. esttab / estout bare ci(par) default brackets & empty par()
esttab m1 using m5_ci_par.txt, replace cells("b(fmt(3) star) se(fmt(3) par) ci(fmt(3) par)")
esttab m1 using m5_ci_par.rtf, replace cells("b(fmt(3) star) se(fmt(3) par) ci(fmt(3) par)")
esttab m1 using m5_ci_par.tex, replace cells("b(fmt(3) star) se(fmt(3) par) ci(fmt(3) par)")
esttab m1 using m5_ci_par.csv, replace cells("b(fmt(3) star) se(fmt(3) par) ci(fmt(3) par)")
esttab m1 using m5_ci_pp.txt, replace cells("b(fmt(3)) ci(fmt(3) par)") parentheses
estout m1 using m5_eo_ci.txt, replace cells("b(fmt(3)) se(fmt(3) par) ci(fmt(3) par)")
estout m1 using m5_eo_ci.tex, replace style(tex) cells("b(fmt(3)) se(fmt(3) par) ci(fmt(3) par)")
esttab m1 using m5_par_emp.txt, replace cells("b(fmt(3)) se(fmt(3) par()) ci(fmt(3) par())")
esttab m1 using m5_par_emp.tex, replace cells("b(fmt(3)) se(fmt(3) par()) ci(fmt(3) par())")
estout m1 using m5_eo_emp.txt, replace cells("b(fmt(3)) se(fmt(3) par()) ci(fmt(3) par())")

* 2. esttab, tex pad-before-escape on stats, stats labels, scalars, indicate
esttab m2 using m5_tex_st1.tex, replace stats(N r2_p ll_0)
esttab m2 using m5_tex_st2.tex, replace stats(N r2_p ll_0, labels("Obs_1" "Pseudo_R2" "Log\_Lik"))
esttab m2 using m5_tex_sc1.tex, replace scalars(r2_p ll_0)
esttab m2 using m5_tex_sc2.tex, replace scalars("r2_p Pseudo_R2" "ll_0 Log\_Lik")
esttab m1 using m5_tex_ind.tex, replace indicate("Year_FE = x2")

* 3. frmttable substat(1) sdec logical-col & physical-row indexing
matrix S5 = (1.23456, 0.12345, 2.34567, 0.23456, 3.45678, 0.34567, 4.56789, 0.45678, 5.67891, 0.56789 \ 6.12345, 0.61234, 7.23456, 0.72345, 8.34567, 0.83456, 9.45678, 0.94567, 1.56789, 0.15678)
frmttable using m5_ft_sd5.doc, statmat(S5) substat(1) sdec(2,2,2,3,3) rtitles("Row 1" \ "" \ "Row 2" \ "") ctitles("", "C1", "C2", "C3", "C4", "C5") replace
frmttable using m5_ft_sd10.doc, statmat(S5) substat(1) sdec(2,3,1,4,2,0,0,0,0,0) rtitles("Row 1" \ "" \ "Row 2" \ "") ctitles("", "C1", "C2", "C3", "C4", "C5") replace
frmttable using m5_ft_sd3.doc, statmat(S5) substat(1) sdec(1,2,3) rtitles("Row 1" \ "" \ "Row 2" \ "") ctitles("", "C1", "C2", "C3", "C4", "C5") replace
matrix S2 = (1.2345, 0.1234, 2.3456, 0.2345 \ 3.4567, 0.3456, 4.5678, 0.4567)
frmttable using m5_ft_sdr2.doc, statmat(S2) substat(1) sdec(2,3 \ 4,1) rtitles("A" \ "" \ "B" \ "") ctitles("", "C1", "C2") replace
frmttable using m5_ft_sdr3.doc, statmat(S2) substat(1) sdec(1,2 \ 3,4 \ 2,1) rtitles("A" \ "" \ "B" \ "") ctitles("", "C1", "C2") replace
frmttable using m5_ft_sdr4.doc, statmat(S2) substat(1) sdec(1,2 \ 3,4 \ 2,1 \ 4,3) rtitles("A" \ "" \ "B" \ "") ctitles("", "C1", "C2") replace

* 4. frmttable substat(1) short rtitles, addrows styling/spacing, N & R2 italicization
frmttable using m5_ft_shrt.doc, statmat(S2) substat(1) sdec(2) rtitles("OnlyFirst" \ "SubFirst" \ "Second") ctitles("", "C1", "C2") replace
frmttable using m5_ft_add4.doc, statmat(S2) substat(1) sdec(2) rtitles("A" \ "" \ "B" \ "") ctitles("", "C1", "C2") addrows("Extra 1", "10", "20" \ "Extra 2", "30", "40" \ "N", "80", "80" \ "R2", "0.75", "0.80") replace
frmttable using m5_ft_s0ad.doc, statmat(S2) sdec(2) rtitles("A" \ "B") ctitles("", "C1", "C2", "C3", "C4") addrows("N", "80", "80", "80", "80" \ "R2", "0.50", "0.60", "0.70", "0.80") replace
frmttable using m5_ft_nrrt.doc, statmat(S2) sdec(2) rtitles("N" \ "R2") ctitles("", "C1", "C2", "C3", "C4") replace

* 5. outreg & frmttable signed -0.000 formatting
quietly reg y_neg0 x1 x2
outreg using m5_or_neg0.doc, replace bdec(3)
matrix NZ = (-0.0001, 0.0001, -1234.567 \ -0.0004, 0.0, 1234.567)
frmttable using m5_ft_neg0.doc, statmat(NZ) sdec(3) rtitles("r_a" \ "r_b") ctitles("", "C1", "C2", "C3") replace

* 6. Fable M4 R2 F1 & F2: first-row "r1" rule & untitled-base positional merge
matrix MN = (1.25, 2.5 \ 3.75, 4)
matrix rownames MN = alpha beta
matrix MP = (1.5, 2 \ 3, 4.5)
matrix rownames MP = r1 beta
matrix MU = (1.5, 2 \ 3, 4.5)
frmttable using m5_f1_sng.rtf, statmat(MP) replace
frmttable using m5_f1_mrg.rtf, statmat(MN) ctitles("", "H1", "H2") replace
frmttable using m5_f1_mrg.rtf, statmat(MP) merge
frmttable using m5_f2_mrg.rtf, statmat(MU) replace
frmttable using m5_f2_mrg.rtf, statmat(MN) merge

* 7. Fable M4 R2 F3 & F4: margin / nomargin repeats, empty margin(), quoted whitespace, nomargin deferral
quietly probit bcat x1 x2
quietly mfx
eststo m_pm
esttab m_pm using m5_mg_nn.txt, replace nomargin nomargin
esttab m_pm using m5_mg_mmu.txt, replace margin margin(u)
esttab m_pm using m5_mg_em.txt, replace margin() margin
esttab m_pm using m5_mg_emu.txt, replace margin() margin(u)
esttab m_pm using m5_mg_ee.txt, replace margin() margin()
esttab m_pm using m5_mg_um.txt, replace margin(u) m
esttab m_pm using m5_mg_xn.txt, replace margin(x) nomargin
esttab m_pm using m5_mg_nx.txt, replace nomargin margin(x)
esttab m_pm using m5_mg_sn.txt, replace margin(" ") nomargin
esttab m_pm using m5_mg_su.txt, replace margin( u )
esttab m_pm using m5_mg_qu.txt, replace margin("u")
esttab m_pm using m5_mg_mqe.txt, replace margin margin("")
esttab m_pm using m5_mg_xn.tex, replace margin(x) nomargin
esttab m_pm using m5_mg_mmu.tex, replace margin margin(u)
estout m_pm using m5_eo_mmu.txt, replace margin margin(u)
estout m_pm using m5_eo_xn.txt, replace margin(x) nomargin
capture esttab m_pm, margin(" u ")
assert _rc == 198
capture esttab m_pm, margin(" ")
assert _rc == 198
capture esttab m_pm, margin(u) margin()
assert _rc == 198
capture esttab m_pm, margin(u) margin(c)
assert _rc == 198
capture esttab m_pm, margin(x) margin(u)
assert _rc == 198
capture esttab m_pm, margin(x) nomargin margin(u)
assert _rc == 198
capture esttab m_pm, margin() margin margin
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace margin(" u ")
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace margin(u) margin()
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace margin(x) nomargin margin(u)
assert _rc == 198

* 8. Fable M5 R1 P1-A, P1-B, P2-C, P2-D locks
quietly reg y x1 x2
outreg using m5_r2_or_add.doc, replace noautosumm addrows("A", "1" \ "B", "2" \ "C", "3")
matrix C2 = (1.5 \ 3.5)
matrix C3 = (1.5 \ 3.5 \ 5.25)
matrix C4 = (1.5 \ 3.5 \ 5.25 \ 7.5)
quietly reg y x1 x2
outreg using m5_r2_or_aa.doc, replace noautosumm addrows("A", "1" \ "B", "2")
frmttable using m5_r2_or_aa.doc, statmat(C2) append
matrix S2b = (1.5, 0.25 \ 3.5, 0.45)
frmttable using m5_r2_ft_app3.doc, statmat(S2b) substat(1) replace
frmttable using m5_r2_ft_app3.doc, statmat(C3) append
frmttable using m5_r2_ft_app4.doc, statmat(S2b) substat(1) replace
frmttable using m5_r2_ft_app4.doc, statmat(C4) append
quietly reg y x1 x2
outreg using m5_r2_or_app3.doc, replace noautosumm
frmttable using m5_r2_or_app3.doc, statmat(C3) append
frmttable using m5_r2_ft_add3.doc, statmat(S2b) substat(1) rtitles("Row1" \ "" \ "Row2" \ "") replace addrows("A", "1" \ "B", "2" \ "C", "3")
frmttable using m5_r2_ft_aa.doc, statmat(S2b) substat(1) rtitles("Row1" \ "" \ "Row2" \ "") replace addrows("A", "1" \ "B", "2")
frmttable using m5_r2_ft_aa.doc, statmat(C2) append
frmttable using m5_r2_plain_nr.doc, statmat(S2) rtitles("N" \ "R2") plain replace

esttab m_pm using m5_r2_mg_nnn.txt, replace nom nom nom
esttab m_pm using m5_r2_mg_emq.txt, replace margin() margin("")
capture estout m_pm, margin() margin(u)
assert _rc == 198
capture estout m_pm, m() m(u)
assert _rc == 198
capture estout m_pm, ma() ma()
assert _rc == 198
capture estout m_pm, nom nom nom
assert _rc == 198
capture estout m_pm using m5_bad.tex, replace style(tex) margin() margin(u)
assert _rc == 198
capture esttab m_pm, margin("") ma()
assert _rc == 198
capture esttab m_pm, margin( ) ma()
assert _rc == 198
capture esttab m_pm, nom nom margin
assert _rc == 198
capture esttab m_pm, nom margin nom
assert _rc == 198
capture esttab m_pm, margin nom nom
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace margin("") ma()
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace margin( ) ma()
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace nom nom margin
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace nom margin nom
assert _rc == 198

* 9. Fable M5 R2 P1-1, P1-2, P2-3, P2-4 locks
quietly reg y x1 x2
outreg using m5_r3_t1.doc, replace noautosumm keep(x1)
matrix C1 = (1.5)
frmttable using m5_r3_t1.doc, statmat(C1) append
quietly reg y x1 x2
outreg using m5_r3_t2.doc, replace noautosumm keep(x1)
frmttable using m5_r3_t2.doc, statmat(C3) append
matrix M24 = (1.89, 8.76, 2.47, 2.91 \ 6.60, 7.07, 8.76, 6.46)
frmttable using m5_r3_t3.doc, statmat(M24) substat(1) rtitles("a1" \ "a2" \ "a3" \ "a4") addrows("F", "10", "11") replace
frmttable using m5_r3_t3.doc, statmat(M24) substat(1) append
matrix A2 = (1.5, 2.5 \ 3.5, 4.5)
frmttable using m5_r3_t4.doc, statmat(A2) replace
frmttable using m5_r3_t4.doc, statmat(A2) merge
quietly reg y x1 x2
outreg using m5_r3_t4.doc, append noautosumm
frmttable using m5_r3_t5.doc, statmat(A2) rtitles("N" \ "R2") plain replace
frmttable using m5_r3_t5.doc, statmat(A2) append
capture esttab m_pm, nomargin nomargin nomargin nomargin
assert _rc == 198
capture esttab m_pm, margin() margin() margin()
assert _rc == 198
capture esttab m_pm, margin() margin() margin(u)
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace nomargin nomargin nomargin nomargin
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace margin() margin() margin()
assert _rc == 198
capture esttab m_pm using m5_bad.tex, replace margin() margin() margin(u)
assert _rc == 198

* 10. Fable M5 R3 P1 (append/merge/single nolegend & note) + P2 (titled-append merge & appended addrows sa) locks
quietly reg y x1 x2
outreg using m5_r4_wbr1.doc, replace noautosumm starlevels(10 5 1)
quietly reg y x1
outreg using m5_r4_wbr1.doc, append noautosumm nolegend

quietly reg y x1 x2
outreg using m5_r4_wbr2.doc, replace noautosumm nostars
quietly reg y x1
outreg using m5_r4_wbr2.doc, append noautosumm nolegend

quietly reg y x1 x2
outreg using m5_r4_wbr3.doc, replace noautosumm sigsymbols(+,*)
quietly reg y x1
outreg using m5_r4_wbr3.doc, append noautosumm nolegend

quietly reg y x1 x2
outreg using m5_r4_wbr5.doc, replace starlevels(10 5 1)
quietly reg y x1
outreg using m5_r4_wbr5.doc, append nolegend

quietly reg y x1 x2
outreg using m5_r4_sngnl.doc, replace noautosumm nolegend

quietly reg y x1 x2
outreg using m5_r4_mrgnl.doc, replace noautosumm starlevels(10 5 1)
quietly reg y x1
outreg using m5_r4_mrgnl.doc, merge noautosumm nolegend

quietly reg y x1 x2
outreg using m5_r4_ntkp.doc, replace noautosumm note("base note")
quietly reg y x1
outreg using m5_r4_ntkp.doc, append noautosumm

quietly reg y x1 x2
outreg using m5_r4_ntad.doc, replace noautosumm
quietly reg y x1
outreg using m5_r4_ntad.doc, append noautosumm note("app note")

quietly reg y x1 x2
outreg using m5_r4_ntnl.doc, replace noautosumm starlevels(10 5 1)
quietly reg y x1
outreg using m5_r4_ntnl.doc, append noautosumm nolegend note("only note")

matrix RN4 = A2
matrix rownames RN4 = pp qq
frmttable using m5_r4_wbm1.doc, statmat(A2) replace
frmttable using m5_r4_wbm1.doc, statmat(A2) rtitles("p" \ "q") append
frmttable using m5_r4_wbm1.doc, statmat(RN4) merge

matrix S4 = (1.5, 0.25, 2.5, 0.35 \ 3.5, 0.45, 4.5, 0.55)
frmttable using m5_r4_wbs1.doc, statmat(S4) substat(1) rtitles("r1" \ "" \ "r2" \ "") replace
frmttable using m5_r4_wbs1.doc, statmat(A2) rtitles("a1" \ "a2") addrows("x", "1", "2") append

quietly reg y x1 x2
outreg using m5_r4_wbs2.doc, replace noautosumm
frmttable using m5_r4_wbs2.doc, statmat(C2) rtitles("a1" \ "a2") addrows("x", "1") append

* 11. Fable M5 R4 P1-1, P1-2, P2-1, P2-2, P2-3 locks
gen double x3 = sin(_n * 1.3) + 0.15 * cos(_n * 2.9)
quietly reg y x1 x2
outreg using m5_r5_p11a.doc, replace noautosumm
frmttable using m5_r5_p11a.doc, statmat(C2) append
quietly reg y x2 x3
outreg using m5_r5_p11a.doc, merge noautosumm

quietly reg y x1 x2
outreg using m5_r5_p11b.doc, replace noautosumm
quietly reg y x1, nocons
outreg using m5_r5_p11b.doc, append noautosumm
quietly reg y x2 x3
outreg using m5_r5_p11b.doc, merge noautosumm

quietly reg y x1 x2
outreg using m5_r5_p12d.doc, replace noautosumm note("bn")
quietly reg y x1
outreg using m5_r5_p12d.doc, merge noautosumm

quietly reg y x1 x2
outreg using m5_r5_p12t.tex, replace note("bn") tex
quietly reg y x1
outreg using m5_r5_p12t.tex, merge tex

quietly reg y x1 x2
outreg using m5_r5_p12n.tex, replace noautosumm nolegend tex
quietly reg y x1
outreg using m5_r5_p12n.tex, merge noautosumm tex

quietly reg y x1 x2
outreg using m5_r5_p21d.doc, replace noautosumm
quietly reg y x1
outreg using m5_r5_p21d.doc, append noautosumm nolegend note("")

frmttable, statmat(A2) rtitles("a1" \ "a2") store(m5p)
frmttable, statmat(RN4) append(m5p) store(m5p)
frmttable, statmat(A2) rtitles("a1" \ "a2") store(m5q)
frmttable, statmat(RN4) append(m5q) store(m5q)
frmttable using m5_r5_p22.doc, replay(m5p) merge(m5q) replace

matrix SN5 = (1.5, 0.25, 2.5, 0.35 \ 3.5, 0.45, 4.5, 0.55)
matrix rownames SN5 = pp qq
frmttable using m5_r5_p23.doc, statmat(A2) replace
frmttable using m5_r5_p23.doc, statmat(RN4) append
frmttable using m5_r5_p23.doc, statmat(SN5) substat(1) merge

* 12. Fable M5 R5 P1-A (no panic), P1-B (note() vs note("")/note(`""')), P1-C (stored merge notes), P2-A (titled frmttable merge), P2-B (stats(b) no stars/legend)
matrix RC6 = (1.5 \ 3.5 \ 5.25)
matrix rownames RC6 = aa bb cc
frmttable, statmat(A2) store(r6p)
quietly reg y x1
outreg, noautosumm append(r6p)
frmttable, statmat(RN4) store(r6q)
frmttable, statmat(RC6) append(r6q)
outreg using m5_r6_p1a.doc, replay(r6p) merge(r6q) replace

local nt ""
quietly reg y x1 x2
outreg using m5_r6_ntm.doc, replace noautosumm note(`nt')
outreg using m5_r6_nte.doc, replace noautosumm note()
outreg using m5_r6_ntq.doc, replace noautosumm note("")
outreg using m5_r6_ntc.doc, replace noautosumm note(`""')

quietly reg y x1 x2
outreg, noautosumm nolegend store(r6nl)
quietly reg y x1
outreg, noautosumm store(r6lg)
outreg using m5_r6_p1c1.doc, replay(r6nl) merge(r6lg) replace
quietly reg y x1 x2
outreg, noautosumm starlevels(10 5 1) store(r6s3)
outreg using m5_r6_p1c2.doc, replay(r6s3) merge(r6lg) replace

matrix RB6 = (1.5, 2.5 \ 3.5, 4.5)
matrix rownames RB6 = cc ee
matrix RD6 = (5.5, 6.5 \ 7.5, 8.5 \ 9.5, 10.5)
matrix rownames RD6 = aa cc dd
frmttable using m5_r6_p2a.doc, statmat(RN4) replace
frmttable using m5_r6_p2a.doc, statmat(RB6) append
frmttable using m5_r6_p2a.doc, statmat(RD6) merge

quietly reg y x1 x2
outreg using m5_r6_sbs.doc, replace noautosumm stats(b)
outreg using m5_r6_sbl.doc, replace noautosumm stats(b) starloc(1)
outreg using m5_r6_sba.doc, replace noautosumm note("N1")
quietly reg y x1
outreg using m5_r6_sba.doc, append noautosumm stats(b)

* 13. Fable M5 R6 P1 (merge_closed insertion marker) + P2 (note(,) & stats(t)/stats(se)) locks
matrix RA7 = (1.25, 2.25 \ 3.25, 4.25)
matrix rownames RA7 = aa bb
matrix RB7 = (5.25, 6.25 \ 7.25, 8.25)
matrix rownames RB7 = bb cc
matrix RD7 = (9.5 \ 8.5 \ 7.5)
matrix rownames RD7 = cc aa dd
frmttable using m5_r7_lm01.doc, statmat(RA7) addrows("zz", "9", "8") replace
frmttable using m5_r7_lm01.doc, statmat(RB7) append
frmttable using m5_r7_lm01.doc, statmat(RD7) merge

frmttable using m5_r7_lm05.doc, statmat(RA7) replace
quietly reg y x1 x2
outreg using m5_r7_lm05.doc, merge noautosumm
frmttable using m5_r7_lm05.doc, statmat(RB7) append
frmttable using m5_r7_lm05.doc, statmat(RD7) merge

frmttable using m5_r7_lm07.doc, statmat(RA7) replace
frmttable using m5_r7_lm07.doc, statmat(RB7) addrows("zz", "9", "8") merge
frmttable using m5_r7_lm07.doc, statmat(RB7) append
frmttable using m5_r7_lm07.doc, statmat(RD7) merge

quietly reg y x1 x2
outreg using m5_r7_ln01.doc, replace noautosumm
outreg using m5_r7_ln01.doc, append noautosumm nolegend note(,)

outreg using m5_r7_ln02.doc, replace noautosumm
outreg using m5_r7_ln02.doc, append noautosumm nolegend note(",")

outreg using m5_r7_ln03.doc, replace noautosumm
outreg using m5_r7_ln03.doc, append noautosumm nolegend note(" ")

outreg using m5_r7_ln04.doc, replace noautosumm
outreg using m5_r7_ln04.doc, append noautosumm nolegend note() note("x")

quietly reg y x1 x2
outreg using m5_r7_ls01.doc, replace noautosumm note("N1")
quietly reg y x1
outreg using m5_r7_ls01.doc, append noautosumm stats(t)

* 14. Fable M5 R7 P1 (merge_marker block position & footer _cons) + P2 (comma-containing notes)
matrix RK8 = (1.25, 2.25 \ 3.25, 4.25)
matrix rownames RK8 = _cons x1
matrix RC8 = (5.5, 6.5 \ 7.5, 8.5 \ 9.5, 10.5)
matrix rownames RC8 = aa bb cc
matrix C38 = (1.5 \ 3.5 \ 5.25)

frmttable using m5_r8_nm01.doc, statmat(RK8) replace
frmttable using m5_r8_nm01.doc, statmat(RK8) append
frmttable using m5_r8_nm01.doc, statmat(RB7) addrows("zz", "9", "8") merge
frmttable using m5_r8_nm01.doc, statmat(RC8) addrows("yy", "1", "2" \ "zz", "3", "4") merge

frmttable using m5_r8_nm02.doc, statmat(RA7) replace
frmttable using m5_r8_nm02.doc, statmat(RB7) append
quietly reg y x1 x2
outreg using m5_r8_nm02.doc, merge noautosumm
quietly reg y x1 x2 x3
outreg using m5_r8_nm02.doc, merge noautosumm

frmttable using m5_r8_nm02b.doc, statmat(RA7) replace
frmttable using m5_r8_nm02b.doc, statmat(RB7) append
quietly reg y x1 x2
outreg using m5_r8_nm02b.doc, merge noautosumm
frmttable using m5_r8_nm02b.doc, statmat(RA7) append
quietly reg y x1 x2 x3
outreg using m5_r8_nm02b.doc, merge noautosumm

frmttable using m5_r8_nm03.doc, statmat(C38) replace
quietly reg y x3, nocons
outreg using m5_r8_nm03.doc, append noautosumm
quietly reg y x2 x3
outreg using m5_r8_nm03.doc, merge noautosumm
quietly reg y x2 x3
outreg using m5_r8_nm03.doc, merge noautosumm

frmttable using m5_r8_nm04.doc, statmat(RA7) replace
frmttable using m5_r8_nm04.doc, statmat(RB7) append
frmttable using m5_r8_nm04.doc, statmat(RB7) addrows("zz", "9", "8") merge
frmttable using m5_r8_nm04.doc, statmat(RC8) merge

frmttable using m5_r8_nm05.doc, statmat(RA7) replace
quietly reg y x1 x2
outreg using m5_r8_nm05.doc, append noautosumm
quietly reg y x1 x2
outreg using m5_r8_nm05.doc, merge noautosumm
quietly reg y x1 x2 x3
outreg using m5_r8_nm05.doc, merge noautosumm

quietly reg y x1 x2
outreg using m5_r8_nn01.doc, replace noautosumm nolegend note(", ")
outreg using m5_r8_nn02.tex, replace tex note(" , ")
outreg using m5_r8_nn03.doc, replace noautosumm nolegend note(" ,")
outreg using m5_r8_nn04.doc, replace noautosumm nolegend note(",,")
outreg using m5_r8_nn05.doc, replace noautosumm nolegend note(", ,")
outreg using m5_r8_nn06.doc, replace noautosumm nolegend note(`" , "')
outreg using m5_r8_nn07.doc, replace noautosumm note("base")
outreg using m5_r8_nn07.doc, replay note(",,") replace

* 15. Fable M5 R8 P1 (merged rows into untitled block keep their titles; untitled rows stay blank)
matrix RC9 = (1.5 \ 3.5 \ 5.25)
matrix rownames RC9 = aa bb cc
matrix A29 = (1.5, 2.5 \ 3.5, 4.5)
matrix A39 = (1.5, 2.5 \ 3.5, 4.5 \ 5.25, 6.75)
matrix RK9 = (0.5 \ 1.5)
matrix rownames RK9 = _cons x1
matrix RV9 = (0.25, 0.5 \ 0.75, 1.25 \ 2.25, 2.75)
matrix rownames RV9 = x1 x2 _cons

frmttable using m5_r9_a.doc, statmat(RC9) replace
frmttable using m5_r9_a.doc, statmat(A29) append
frmttable using m5_r9_a.doc, statmat(RB7) addrows("zz", "9") merge
frmttable using m5_r9_a.doc, statmat(RK9) merge

frmttable using m5_r9_a5.doc, statmat(RC9) replace
frmttable using m5_r9_a5.doc, statmat(A29) append
frmttable using m5_r9_a5.doc, statmat(RB7) addrows("zz", "9") merge
frmttable using m5_r9_a5.doc, statmat(RK9) merge
frmttable using m5_r9_a5.doc, statmat(RK9) merge

frmttable using m5_r9_b.doc, statmat(RV9) replace
frmttable using m5_r9_b.doc, statmat(A39) append
quietly reg y x1 x2
outreg using m5_r9_b.doc, merge noautosumm drop(_cons)
quietly reg y x1 x2 x3
outreg using m5_r9_b.doc, merge noautosumm

frmttable using m5_r9_b5.doc, statmat(RV9) replace
frmttable using m5_r9_b5.doc, statmat(A39) append
quietly reg y x1 x2
outreg using m5_r9_b5.doc, merge noautosumm drop(_cons)
quietly reg y x1 x2 x3
outreg using m5_r9_b5.doc, merge noautosumm
quietly reg y x1 x2 x3
outreg using m5_r9_b5.doc, merge noautosumm

frmttable using m5_r9_c.doc, statmat(A29) addrows("zz", "9", "8") replace
frmttable using m5_r9_c.doc, statmat(RC9) append
quietly reg y x1 x2
outreg using m5_r9_c.doc, merge noautosumm

frmttable using m5_r9_c5.doc, statmat(A29) addrows("zz", "9", "8") replace
frmttable using m5_r9_c5.doc, statmat(RC9) append
quietly reg y x1 x2
outreg using m5_r9_c5.doc, merge noautosumm
quietly reg y x1 x2 x3
outreg using m5_r9_c5.doc, merge noautosumm

file open _w2jm5done using "w2j_m5_done.ok", write replace
file write _w2jm5done "ok" _n
file close _w2jm5done
"#;

    let exact_files: &[&str] = &[
        // 1. ci(par) default brackets & empty par()
        "m5_ci_par.txt",
        "m5_ci_par.rtf",
        "m5_ci_par.tex",
        "m5_ci_par.csv",
        "m5_ci_pp.txt",
        "m5_eo_ci.txt",
        "m5_eo_ci.tex",
        "m5_par_emp.txt",
        "m5_par_emp.tex",
        "m5_eo_emp.txt",
        // 2. esttab, tex pad-before-escape
        "m5_tex_st1.tex",
        "m5_tex_st2.tex",
        "m5_tex_sc1.tex",
        "m5_tex_sc2.tex",
        "m5_tex_ind.tex",
        // 3. frmttable substat(1) sdec logical-col & physical-row
        "m5_ft_sd5.doc",
        "m5_ft_sd10.doc",
        "m5_ft_sd3.doc",
        "m5_ft_sdr2.doc",
        "m5_ft_sdr3.doc",
        "m5_ft_sdr4.doc",
        // 4. frmttable short rtitles, addrows, N & R2 italicization
        "m5_ft_shrt.doc",
        "m5_ft_add4.doc",
        "m5_ft_s0ad.doc",
        "m5_ft_nrrt.doc",
        // 5. outreg & frmttable -0.000
        "m5_or_neg0.doc",
        "m5_ft_neg0.doc",
        // 6. F1 & F2
        "m5_f1_sng.rtf",
        "m5_f1_mrg.rtf",
        "m5_f2_mrg.rtf",
        // 7. F3 & F4
        "m5_mg_nn.txt",
        "m5_mg_mmu.txt",
        "m5_mg_em.txt",
        "m5_mg_emu.txt",
        "m5_mg_ee.txt",
        "m5_mg_um.txt",
        "m5_mg_xn.txt",
        "m5_mg_nx.txt",
        "m5_mg_sn.txt",
        "m5_mg_su.txt",
        "m5_mg_qu.txt",
        "m5_mg_mqe.txt",
        "m5_mg_xn.tex",
        "m5_mg_mmu.tex",
        "m5_eo_mmu.txt",
        "m5_eo_xn.txt",
        // 8. Further cases
        "m5_r2_or_add.doc",
        "m5_r2_or_aa.doc",
        "m5_r2_ft_app3.doc",
        "m5_r2_ft_app4.doc",
        "m5_r2_or_app3.doc",
        "m5_r2_ft_add3.doc",
        "m5_r2_ft_aa.doc",
        "m5_r2_mg_nnn.txt",
        "m5_r2_mg_emq.txt",
        // 9. Further cases
        "m5_r3_t1.doc",
        "m5_r3_t2.doc",
        "m5_r3_t3.doc",
        "m5_r3_t4.doc",
        "m5_r3_t5.doc",
        // 10. Further cases
        "m5_r4_wbr1.doc",
        "m5_r4_wbr2.doc",
        "m5_r4_wbr3.doc",
        "m5_r4_wbr5.doc",
        "m5_r4_sngnl.doc",
        "m5_r4_mrgnl.doc",
        "m5_r4_ntkp.doc",
        "m5_r4_ntad.doc",
        "m5_r4_ntnl.doc",
        "m5_r4_wbm1.doc",
        "m5_r4_wbs1.doc",
        "m5_r4_wbs2.doc",
        // 11. Further cases
        "m5_r5_p11a.doc",
        "m5_r5_p11b.doc",
        "m5_r5_p12d.doc",
        "m5_r5_p12t.tex",
        "m5_r5_p12n.tex",
        "m5_r5_p21d.doc",
        "m5_r5_p22.doc",
        "m5_r5_p23.doc",
        // 12. Further cases
        "m5_r6_p1a.doc",
        "m5_r6_ntm.doc",
        "m5_r6_nte.doc",
        "m5_r6_ntq.doc",
        "m5_r6_ntc.doc",
        "m5_r6_p1c1.doc",
        "m5_r6_p1c2.doc",
        "m5_r6_p2a.doc",
        "m5_r6_sbs.doc",
        "m5_r6_sbl.doc",
        "m5_r6_sba.doc",
        // 13. Further cases
        "m5_r7_lm01.doc",
        "m5_r7_lm07.doc",
        "m5_r7_ln01.doc",
        "m5_r7_ln02.doc",
        "m5_r7_ln03.doc",
        "m5_r7_ln04.doc",
        // 14. Further cases
        "m5_r8_nm01.doc",
        "m5_r8_nm02.doc",
        "m5_r8_nm03.doc",
        "m5_r8_nm04.doc",
        "m5_r8_nm05.doc",
        "m5_r8_nn01.doc",
        "m5_r8_nn02.tex",
        "m5_r8_nn03.doc",
        "m5_r8_nn04.doc",
        "m5_r8_nn05.doc",
        "m5_r8_nn06.doc",
        "m5_r8_nn07.doc",
        // 15. Further cases
        "m5_r9_a.doc",
        "m5_r9_a5.doc",
    ];

    let rdir = assert_exact_files("m5", script, exact_files);
    let plain_nr = std::fs::read_to_string(rdir.path().join("m5_r2_plain_nr.doc")).unwrap();
    assert!(
        !plain_nr.contains("{\\i N}") && !plain_nr.contains("{\\i R}{\\super 2}"),
        "frmttable plain must not italicise N or R2:\n{plain_nr}"
    );
    let lm05 = std::fs::read_to_string(rdir.path().join("m5_r7_lm05.doc")).unwrap();
    let dd_pos = lm05.find("\\ql dd\\cell").expect("lm05 has dd");
    let cons_pos = lm05.find("\\ql _cons\\cell").expect("lm05 has _cons");
    assert!(
        dd_pos < cons_pos,
        "lm05 must insert merged dd above _cons after closed outreg merge:\n{lm05}"
    );
    let ls01 = std::fs::read_to_string(rdir.path().join("m5_r7_ls01.doc")).unwrap();
    assert!(
        ls01.contains("* {\\i p}<0.05; ** {\\i p}<0.01") && ls01.contains("N1\\par"),
        "append stats(t) must preserve stored legend and note N1:\n{ls01}"
    );
    let nm02b = std::fs::read_to_string(rdir.path().join("m5_r8_nm02b.doc")).unwrap();
    let x3_pos = nm02b.find("\\ql x3\\cell").expect("nm02b has x3");
    let cons_pos_b = nm02b.find("\\ql _cons\\cell").expect("nm02b has _cons");
    let last_aa_pos = nm02b.rfind("\\ql aa\\cell").expect("nm02b has trailing aa");
    assert!(
        x3_pos < cons_pos_b && cons_pos_b < last_aa_pos,
        "nm02b must insert x3 before _cons in block 2 and before trailing appended RA7:\n{nm02b}"
    );
    let r9_b = std::fs::read_to_string(rdir.path().join("m5_r9_b.doc")).unwrap();
    assert!(
        r9_b.contains("\\ql x3\\cell")
            && r9_b.matches("\\ql _cons\\cell").count() == 2
            && !r9_b.contains("\\ql r1\\cell")
            && !r9_b.contains("\\ql r2\\cell"),
        "m5_r9_b must print titles x3/_cons while keeping A39 rows blank:\n{r9_b}"
    );
    let r9_b5 = std::fs::read_to_string(rdir.path().join("m5_r9_b5.doc")).unwrap();
    assert!(
        r9_b5.matches("\\ql x3\\cell").count() == 1
            && r9_b5.matches("\\ql _cons\\cell").count() == 2
            && !r9_b5.contains("\\ql r1\\cell"),
        "m5_r9_b5 repeat merge must match x3/_cons without duplicating rows:\n{r9_b5}"
    );
    let r9_c = std::fs::read_to_string(rdir.path().join("m5_r9_c.doc")).unwrap();
    assert!(
        r9_c.contains("\\ql x1\\cell")
            && r9_c.contains("\\ql x2\\cell")
            && r9_c.contains("\\ql _cons\\cell")
            && !r9_c.contains("\\ql r1\\cell")
            && !r9_c.contains("\\ql r2\\cell"),
        "m5_r9_c must print titles x1/x2/_cons while keeping A29 rows blank:\n{r9_c}"
    );
    let r9_c5 = std::fs::read_to_string(rdir.path().join("m5_r9_c5.doc")).unwrap();
    assert!(
        r9_c5.matches("\\ql x1\\cell").count() == 1
            && r9_c5.matches("\\ql x2\\cell").count() == 1
            && r9_c5.matches("\\ql x3\\cell").count() == 1
            && r9_c5.matches("\\ql _cons\\cell").count() == 1
            && !r9_c5.contains("\\ql r1\\cell"),
        "m5_r9_c5 repeat merge must match x1/x2/_cons and insert x3 without duplicating:\n{r9_c5}"
    );
}

/// Clean-room synthetic differential parity tests:
/// 1. P2 (`frmttable` merge): blanked untitled rows and explicit `""` rows in appended
///    blocks never fuse with incoming `rtitles("")` rows, while base-block leading `""` rows still
///    join cleanly.
/// 2. `outreg2` `Table2::append`: hoist `Observations` to row 0 and `R-squared` immediately after
///    `Observations` (or row 0 under `noobs`), ahead of `Number of <ivar>`, `addtext()`,
///    `addstat()`, `Adjusted R-squared`, and `e(...)`.
/// 3. `outreg2` / `outreg` under `margins, post`: default empty `e(depvar)` column header to `"y1"`
///    (overridden by explicit `ctitle()`), omit simple base-level zero factor rows (`1b.g`), and
///    preserve estimated `1bn.g` and interaction base terms (`1b.g#1b.h`).
/// 4. `outreg2, e(all)`: canonical Stata 19.5 per-estimator scalar ordering (clustered and
///    unclustered) across `regress`, `logit`, `probit`, `poisson`, `nbreg`, `areg`, and `xtreg`.
// Good test, 2026-12-22: outreg2 after margins wrote an empty row in place of the level names and
// values.
#[test]
fn wave2j_m6_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 150
gen int id = ceil(_n / 15)
gen double x1 = sin(_n * 0.61) + 0.25 * cos(_n * 1.7)
gen double x2 = cos(_n * 0.43) - 0.35 * sin(_n * 1.21)
gen byte g = mod(_n, 3) + 1
gen byte h = mod(_n, 2) + 1
gen double y = 1.5 + 2.5*x1 - 0.7*x2 + 0.4*g + 0.35*sin(_n * 2.9)
gen byte b = (0.6*x1 - 0.4*x2 + 0.4*g - 0.8 + 0.5*sin(_n * 1.3) > 0)
gen int cnt = max(0, round(2 + 1.5*x1 - 0.5*x2 + 1.5*sin(_n * 1.9)))

* 1. Fable M5 R9 P2: frmttable empty rtitles("") merges in appended vs base blocks
matrix RC6 = (1.5 \ 3.5 \ 5.25)
matrix rownames RC6 = aa bb cc
matrix C36 = (1.5 \ 3.5 \ 5.25)
matrix C26 = (1.5 \ 3.5)
matrix RA6 = (1.25, 2.25 \ 3.25, 4.25)
matrix rownames RA6 = aa bb

frmttable using m6_p2_app.doc, statmat(RC6) replace
frmttable using m6_p2_app.doc, statmat(C36) append
frmttable using m6_p2_app.doc, statmat(RA6) addrows("zz", "9", "8") merge
frmttable using m6_p2_app.doc, statmat(C36) rtitles("" \ "" \ "bb") merge
frmttable using m6_p2_app.doc, statmat(C36) rtitles("" \ "" \ "bb") merge

frmttable using m6_p2_t1.doc, statmat(RC6) replace
frmttable using m6_p2_t1.doc, statmat(C26) rtitles("" \ "dd") append
frmttable using m6_p2_t1.doc, statmat(C26) rtitles("" \ "ee") merge

frmttable using m6_p2_t2.doc, statmat(C26) rtitles("" \ "dd") replace
frmttable using m6_p2_t2.doc, statmat(C26) rtitles("" \ "ee") merge

frmttable using m6_p2_t3.doc, statmat(C26) rtitles("" \ "dd") replace
frmttable using m6_p2_t3.doc, statmat(RC6) append
frmttable using m6_p2_t3.doc, statmat(C26) rtitles("" \ "ee") merge

* 1b. M6 R2 P1-A locks: blank sub-row anchoring vs leading blanks in frmttable merges
matrix RB6 = (5.25, 6.25 \ 7.25, 8.25)
matrix rownames RB6 = bb cc
matrix RE6 = (1.75, 2.75 \ 3.75, 4.75)
matrix rownames RE6 = cc ee
matrix A26 = (1.5, 2.5 \ 3.5, 4.5)
matrix A36 = (1.5, 2.5 \ 3.5, 4.5 \ 5.25, 6.75)

frmttable using m6_r2_p1a_1.doc, statmat(RA6) replace
frmttable using m6_r2_p1a_1.doc, statmat(A26) rtitles("kk" \ "") append
frmttable using m6_r2_p1a_1.doc, statmat(A26) rtitles("kk" \ "") merge

frmttable using m6_r2_p1a_2.doc, statmat(RB6) replace
frmttable using m6_r2_p1a_2.doc, statmat(RE6) append
frmttable using m6_r2_p1a_2.doc, statmat(A36) rtitles("aa" \ "" \ "kk") merge
frmttable using m6_r2_p1a_2.doc, statmat(A36) rtitles("aa" \ "" \ "kk") merge

frmttable using m6_r2_p1a_ins_b.doc, statmat(RA6) replace
frmttable using m6_r2_p1a_ins_b.doc, statmat(A26) rtitles("aa" \ "") merge

frmttable using m6_r2_p1a_ins_a.doc, statmat(RA6) replace
frmttable using m6_r2_p1a_ins_a.doc, statmat(RE6) append
frmttable using m6_r2_p1a_ins_a.doc, statmat(A26) rtitles("cc" \ "") merge

frmttable using m6_r2_p1a_2blk.doc, statmat(RA6) replace
frmttable using m6_r2_p1a_2blk.doc, statmat(A26) rtitles("kk" \ "") append
frmttable using m6_r2_p1a_2blk.doc, statmat(A36) rtitles("kk" \ "" \ "") merge

frmttable using m6_r2_p1a_lead2.doc, statmat(A26) rtitles("" \ "dd") replace
frmttable using m6_r2_p1a_lead2.doc, statmat(A36) rtitles("" \ "" \ "ee") merge

frmttable using m6_r2_p1a_base_sub.doc, statmat(A36) rtitles("" \ "aa" \ "") replace
frmttable using m6_r2_p1a_base_sub.doc, statmat(A26) rtitles("aa" \ "") merge

frmttable using m6_r2_p1a_nolead.doc, statmat(A26) rtitles("aa" \ "") replace
frmttable using m6_r2_p1a_nolead.doc, statmat(A26) rtitles("" \ "bb") merge

frmttable using m6_r2_p1a_app_lead.doc, statmat(RA6) replace
frmttable using m6_r2_p1a_app_lead.doc, statmat(C26) rtitles("" \ "dd") append
frmttable using m6_r2_p1a_app_lead.doc, statmat(C26) rtitles("" \ "dd") merge

frmttable using m6_r2_p1a_unm.doc, statmat(RA6) replace
frmttable using m6_r2_p1a_unm.doc, statmat(A26) rtitles("kk" \ "") append
frmttable using m6_r2_p1a_unm.doc, statmat(A36) rtitles("zz" \ "" \ "kk") merge

frmttable using m6_r2_p1a_ubase.doc, statmat(A26) replace
frmttable using m6_r2_p1a_ubase.doc, statmat(A26) rtitles("" \ "kk") append
frmttable using m6_r2_p1a_ubase.doc, statmat(A26) rtitles("" \ "kk") merge

frmttable using m6_r2_p1a_sub1.doc, statmat(RA6) substat(1) replace
frmttable using m6_r2_p1a_sub1.doc, statmat(A36) rtitles("aa" \ "" \ "bb") merge

frmttable using m6_r2_p1a_mix.doc, statmat(RA6) replace
frmttable using m6_r2_p1a_mix.doc, statmat(A26) rtitles("cc" \ "") append
frmttable using m6_r2_p1a_mix.doc, statmat(A36) rtitles("" \ "cc" \ "") merge

* 1c. M6 R3 P1-A locks: cross-block blanks & live sub-stat slot gating
matrix A46 = (1.5, 2.5 \ 3.5, 4.5 \ 5.25, 6.75 \ 7.25, 8.75)
matrix RD6 = (5.25, 6.25 \ 7.25, 8.25)
matrix rownames RD6 = cc dd

frmttable using m6_r3_xb1.doc, statmat(RA6) replace
frmttable using m6_r3_xb1.doc, statmat(A26) rtitles("" \ "kk") append
frmttable using m6_r3_xb1.doc, statmat(A26) rtitles("bb" \ "") merge

frmttable using m6_r3_xb2.doc, statmat(RA6) replace
frmttable using m6_r3_xb2.doc, statmat(A26) append
frmttable using m6_r3_xb2.doc, statmat(A46) rtitles("bb" \ "" \ "" \ "") merge

frmttable using m6_r3_xb3.doc, statmat(RA6) replace
frmttable using m6_r3_xb3.doc, statmat(RD6) append
frmttable using m6_r3_xb3.doc, statmat(A26) rtitles("" \ "kk") append
frmttable using m6_r3_xb3.doc, statmat(A26) rtitles("dd" \ "") merge

frmttable using m6_r3_xb4.doc, statmat(RA6) addrows("zz", "9", "8") replace
frmttable using m6_r3_xb4.doc, statmat(A26) rtitles("" \ "kk") append
frmttable using m6_r3_xb4.doc, statmat(A26) rtitles("bb" \ "") merge

frmttable, statmat(RA6) store(m6p4)
frmttable, statmat(A26) rtitles("" \ "kk") append(m6p4)
frmttable, statmat(A26) rtitles("bb" \ "") store(m6q4)
frmttable, statmat(A26) rtitles("kk" \ "") append(m6q4)
outreg using m6_r3_xb5.doc, replay(m6p4) merge(m6q4) replace

frmttable, statmat(RA6) store(m6p6)
frmttable, statmat(A26) rtitles("" \ "kk") append(m6p6)
frmttable, statmat(A26) rtitles("bb" \ "") store(m6q6)
outreg using m6_r3_xb6.doc, replay(m6p6) merge(m6q6) replace

frmttable using m6_r3_sub_s1.doc, statmat(RA6) substat(1) replace
frmttable using m6_r3_sub_s1.doc, statmat(A26) rtitles("kk" \ "") merge
frmttable using m6_r3_sub_s1.doc, statmat(A26) rtitles("kk" \ "") merge

quietly reg y x1
outreg using m6_r3_sub_or.doc, replace noautosumm
frmttable using m6_r3_sub_or.doc, statmat(A26) rtitles("kk" \ "") merge
frmttable using m6_r3_sub_or.doc, statmat(A26) rtitles("kk" \ "") merge

frmttable using m6_r3_sub_f4.doc, statmat(RA6) substat(1) replace
frmttable using m6_r3_sub_f4.doc, statmat(A36) rtitles("aa" \ "" \ "kk") merge
frmttable using m6_r3_sub_f4.doc, statmat(A26) rtitles("kk" \ "") merge

quietly reg y x1
outreg using m6_r3_sub_f6.doc, replace noautosumm
frmttable using m6_r3_sub_f6.doc, statmat(A36) rtitles("x1" \ "" \ "kk") merge
frmttable using m6_r3_sub_f6.doc, statmat(A26) rtitles("kk" \ "") merge

* 1d. M6 R4 P1-B locks: no fold_unmatched loss/duplication across nosubstat, stored tables, missing rows
matrix M36 = (1.5, 2.5 \ ., . \ 5.5, 6.5)

quietly reg y x1
outreg using m6_r4_drf01.doc, replace noautosumm
frmttable using m6_r4_drf01.doc, statmat(A26) rtitles("kk" \ "") merge
quietly reg y x1 x2
outreg using m6_r4_drf01.doc, merge noautosumm nosubstat

frmttable, statmat(A26) rtitles("kk" \ "") store(m6drp)
quietly reg y x1
outreg, noautosumm store(m6drq)
frmttable, statmat(C26) rtitles("kk" \ "") merge(m6drq)
outreg using m6_r4_drg01.doc, replay(m6drp) merge(m6drq) replace

quietly reg y x1
outreg using m6_r4_drh01.doc, replace noautosumm
frmttable using m6_r4_drh01.doc, statmat(M36) rtitles("kk" \ "" \ "") merge
frmttable using m6_r4_drh01.doc, statmat(C26) rtitles("kk" \ "") merge

* 1e. M6 R5 P1-A locks: two-stat rows with missing (`.`) sub-stats own their inline sub-row
matrix SM6 = (1.5, . \ 3.5, . \ 5.5, .)
matrix rownames SM6 = kk aa zz
frmttable using m6_r5_p1a_sm6.doc, statmat(SM6) substat(1) replace
frmttable using m6_r5_p1a_sm6.doc, statmat(A36) append
frmttable using m6_r5_p1a_sm6.doc, statmat(A26) rtitles("zz" \ "") merge

matrix SM26 = (1.5, . \ 3.5, .)
matrix rownames SM26 = aa bb
matrix C16 = (1.5)
frmttable, statmat(SM26) substat(1) store(m6smp)
frmttable, statmat(C16) append(m6smp)
frmttable, statmat(C26) rtitles("bb" \ "") store(m6smq)
frmttable, statmat(C16) append(m6smq)
outreg using m6_r5_p1a_rep.doc, replay(m6smp) merge(m6smq) replace

* 1f. M6 R6 P1-B & P1-C locks: nosubstat sub-row preservation, outreg empty-sub drop, two-stat rematch
matrix SV6 = (1.5, 0.25 \ 3.5, 0.45)
matrix rownames SV6 = cc dd
matrix SM16 = (1.5, . \ 3.5, 0.5)
matrix rownames SM16 = aa bb
matrix SW6 = (1.5, 0.25 \ 3.5, 0.5)
matrix rownames SW6 = aa bb
matrix RA6z = (1.25, 2.25 \ 3.25, 4.25)
matrix rownames RA6z = aa zz
matrix RB6z = (1.25, 2.25 \ 3.25, 4.25)
matrix rownames RB6z = zz aa

frmttable using m6_r6_b1.doc, statmat(SM26) substat(1) replace
frmttable using m6_r6_b1.doc, statmat(A26) rtitles("bb" \ "") merge
quietly reg y x1 x2
outreg using m6_r6_b1.doc, merge nosubstat

frmttable using m6_r6_b2.doc, statmat(SV6) substat(1) replace
frmttable using m6_r6_b2.doc, statmat(A26) rtitles("dd" \ "") merge
quietly reg y x1 x2
outreg using m6_r6_b2.doc, merge nosubstat

frmttable using m6_r6_b5.doc, statmat(SM26) substat(1) replace
frmttable using m6_r6_b5.doc, statmat(A26) rtitles("bb" \ "") merge
quietly reg y x1 x2
outreg using m6_r6_b5.doc, merge nosubstat
frmttable using m6_r6_b5.doc, statmat(A26) rtitles("bb" \ "") merge

frmttable using m6_r6_b12.doc, statmat(SM26) substat(1) replace
frmttable using m6_r6_b12.doc, statmat(A26) rtitles("bb" \ "") merge
quietly reg y x1 x2
outreg using m6_r6_b12.doc, merge noautosumm

frmttable using m6_r6_b13.doc, statmat(SM26) substat(1) replace
frmttable using m6_r6_b13.doc, statmat(A26) rtitles("bb" \ "") merge
quietly reg y x1 x2
outreg using m6_r6_b13.doc, merge stats(b)

frmttable using m6_r6_c1.doc, statmat(SV6) substat(1) replace
frmttable using m6_r6_c1.doc, statmat(A26) rtitles("aa" \ "") merge
frmttable using m6_r6_c1.doc, statmat(SM16) substat(1) merge
frmttable using m6_r6_c1.doc, statmat(A26) rtitles("aa" \ "") merge

frmttable using m6_r6_c2.doc, statmat(SV6) substat(1) replace
frmttable using m6_r6_c2.doc, statmat(A26) rtitles("aa" \ "") merge
frmttable using m6_r6_c2.doc, statmat(SW6) substat(1) merge
frmttable using m6_r6_c2.doc, statmat(A26) rtitles("aa" \ "") merge

quietly reg y x1
outreg using m6_r6_c3.doc, replace noautosumm
frmttable using m6_r6_c3.doc, statmat(A26) rtitles("aa" \ "") merge
frmttable using m6_r6_c3.doc, statmat(SM16) substat(1) merge
frmttable using m6_r6_c3.doc, statmat(A26) rtitles("aa" \ "") merge

frmttable using m6_r6_c4.doc, statmat(SV6) substat(1) replace
frmttable using m6_r6_c4.doc, statmat(A26) rtitles("aa" \ "") append
frmttable using m6_r6_c4.doc, statmat(SM16) substat(1) merge
frmttable using m6_r6_c4.doc, statmat(A26) rtitles("aa" \ "") merge

frmttable using m6_r6_c5.doc, statmat(RA6z) replace
frmttable using m6_r6_c5.doc, statmat(SM16) substat(1) merge
frmttable using m6_r6_c5.doc, statmat(A26) rtitles("aa" \ "") merge

frmttable using m6_r6_c6.doc, statmat(RA6z) replace
frmttable using m6_r6_c6.doc, statmat(SW6) substat(1) merge
frmttable using m6_r6_c6.doc, statmat(A26) rtitles("aa" \ "") merge

frmttable using m6_r6_c8.doc, statmat(RB6z) replace
frmttable using m6_r6_c8.doc, statmat(A26) rtitles("" \ "kk") append
frmttable using m6_r6_c8.doc, statmat(SW6) substat(1) merge

* 1f. M6 R7 locks: slot-less two-stat rematch without blank row (P1-A), immutable base_styled
* (P1-B), write-time drop_empty_subs & font parity (P1-D + P2-1/P2-2).
gen double x3r7 = sin(_n * 1.1) + 0.2 * cos(_n * 2.3)
matrix RK7 = (1.5 \ 2.5)
matrix rownames RK7 = _cons x1
matrix XD7 = (0.5, . \ 1.5, . \ 2.5, .)
matrix rownames XD7 = x1 x2 _cons

quietly reg y x1 x2
outreg using m6_r7_p1a_tex.tex, replace tex
quietly reg y x2 x3r7
outreg using m6_r7_p1a_tex.tex, noautosumm stats(b) merge tex
quietly reg y x2 x3r7
outreg using m6_r7_p1a_tex.tex, noautosumm merge tex

quietly reg y x1 x2
outreg using m6_r7_p1a_doc.doc, replace
quietly reg y x2 x3r7
outreg using m6_r7_p1a_doc.doc, noautosumm stats(b) merge
quietly reg y x2 x3r7
outreg using m6_r7_p1a_doc.doc, noautosumm merge

frmttable using m6_r7_p1a_rk2.doc, statmat(RK7) replace
frmttable using m6_r7_p1a_rk2.doc, statmat(XD7) substat(1) merge

frmttable using m6_r7_p1a_rk3.doc, statmat(RK7) replace
frmttable using m6_r7_p1a_rk3.doc, statmat(XD7) substat(1) merge
quietly reg y x1 x2
outreg using m6_r7_p1a_rk3.doc, noautosumm nosubstat merge

quietly reg y x1 x2
outreg, noautosumm store(r7_p)
quietly reg y x1
outreg, noautosumm stats(b) store(r7_q)
quietly reg y x2 x3r7
outreg, noautosumm merge(r7_q)
outreg using m6_r7_p1a_st.doc, replay(r7_p) merge(r7_q) replace

frmttable using m6_r7_p1a_bx.doc, statmat(A26) rtitles("x1" \ "") replace
frmttable using m6_r7_p1a_bx.doc, statmat(XD7) substat(1) merge

quietly reg y x1 x2
outreg using m6_r7_p1a_s1.doc, noautosumm stats(b) replace
quietly reg y x2 x3r7
outreg using m6_r7_p1a_s1.doc, noautosumm merge

quietly reg y x1 x2
outreg using m6_r7_p1a_s1.tex, noautosumm stats(b) replace tex
quietly reg y x2 x3r7
outreg using m6_r7_p1a_s1.tex, noautosumm merge tex

quietly reg y x1 x2
outreg using m6_r7_p1b_tx.tex, noautosumm stats(b) replace tex
outreg using m6_r7_p1b_tx.tex, noautosumm nosubstat merge tex
outreg using m6_r7_p1b_tx.tex, noautosumm stats(b) merge tex

quietly reg y x1 x2
outreg using m6_r7_p1b_doc.doc, noautosumm stats(b) replace
outreg using m6_r7_p1b_doc.doc, noautosumm nosubstat merge
outreg using m6_r7_p1b_doc.doc, noautosumm stats(b) merge

quietly reg y x1 x2
outreg using m6_r7_p1b_tn.doc, noautosumm replace
outreg using m6_r7_p1b_tn.doc, noautosumm nosubstat merge
outreg using m6_r7_p1b_tn.doc, noautosumm stats(b) merge

quietly reg y x1 x2
outreg using m6_r7_p1d_app.doc, noautosumm replace
frmttable using m6_r7_p1d_app.doc, statmat(XD7) substat(1) append

frmttable, statmat(XD7) substat(1) store(r7_d2)
quietly reg y x1 x2
outreg, merge(r7_d2)
frmttable using m6_r7_p1d_rep.doc, replay(r7_d2) replace
outreg using m6_r7_p1d_or.doc, replay(r7_d2) replace

frmttable using m6_r7_p2_1.doc, statmat(XD7) substat(1) replace
quietly reg y x1 x2
outreg using m6_r7_p2_1.doc, merge

frmttable using m6_r7_p2_2.doc, statmat(XD7) substat(1) replace
quietly reg y x1 x2
outreg using m6_r7_p2_2.doc, noautosumm append
drop x3r7

* 2. outreg2 append: Observations & R-squared hoisting across noobs/addtext/addstat/adjr2/sum/xtreg
quietly logit b x1 x2
outreg2 using m6_r2_no1, replace noobs addtext(FE, Yes)
quietly reg y x1 x2
outreg2 using m6_r2_no1, append addtext(FE, No)

quietly logit b x1 x2
outreg2 using m6_r2_at, replace addtext(FE, Yes) addstat(MyS, 1.2)
quietly reg y x1 x2
outreg2 using m6_r2_at, append addtext(FE, No) addstat(MyS, 2.3)

quietly logit b x1 x2
outreg2 using m6_r2_at_tx, replace tex addtext(FE, Yes) addstat(MyS, 1.2)
quietly reg y x1 x2
outreg2 using m6_r2_at_tx, append tex addtext(FE, No) addstat(MyS, 2.3)

quietly logit b x1 x2
outreg2 using m6_r2_at_xl, replace excel addtext(FE, Yes) addstat(MyS, 1.2)
quietly reg y x1 x2
outreg2 using m6_r2_at_xl, append excel addtext(FE, No) addstat(MyS, 2.3)

quietly logit b x1 x2
outreg2 using m6_r2_noobs, replace noobs addstat(S, 1.5)
quietly reg y x1 x2
outreg2 using m6_r2_noobs, append noobs

quietly reg y x1
outreg2 using m6_r2_s1, replace noobs adjr2
quietly reg y x1 x2
outreg2 using m6_r2_s1, append

quietly reg y x1
outreg2 using m6_r2_s4, replace
quietly reg y x1 x2
outreg2 using m6_r2_s4, append noobs adjr2

quietly logit b x1 x2
outreg2 using m6_r2_adj, replace addtext(FE, Yes) addstat(MyS, 1.2)
quietly reg y x1 x2
outreg2 using m6_r2_adj, append addtext(FE, No) addstat(MyS, 2.3) adjr2

outreg2 using m6_r2_sum, replace sum(log)
quietly reg y x1 x2
outreg2 using m6_r2_sum, append

xtset id
quietly xtreg y x1 x2, fe
outreg2 using m6_r2_xt, replace
quietly reg y x1 x2
outreg2 using m6_r2_xt, append

* 2b. M6 R2 P1-B locks: sideway R-squared non-hoist on multi-col appends & blank-label stats
quietly logit b x1 x2
outreg2 using m6_r2_sw1, replace sideway addtext(FE, Yes)
quietly reg y x1 x2
outreg2 using m6_r2_sw1, append sideway addtext(FE, No)

quietly logit b x1 x2
outreg2 using m6_r2_sw2, replace sideway noobs addtext(FE, Yes)
quietly reg y x1 x2
outreg2 using m6_r2_sw2, append sideway addtext(FE, No)

xtset id
quietly xtreg y x1 x2, fe
outreg2 using m6_r2_sw_xt, replace sideway adjr2 noni
quietly xtreg y x1 x2, fe
outreg2 using m6_r2_sw_xt, append sideway

quietly logit b x1 x2
outreg2 using m6_r2_sw_sc, replace sideway stats(coef) addtext(FE, Yes)
quietly reg y x1 x2
outreg2 using m6_r2_sw_sc, append sideway stats(coef) addtext(FE, No)

quietly logit b x1 x2
outreg2 using m6_r2_sw_m1, replace addtext(FE, Yes)
quietly reg y x1 x2
outreg2 using m6_r2_sw_m1, append sideway addtext(FE, No)

quietly logit b x1 x2
outreg2 using m6_r2_sw_m2, replace sideway addtext(FE, Yes)
quietly reg y x1 x2
outreg2 using m6_r2_sw_m2, append addtext(FE, No)

quietly logit b x1 x2
outreg2 using m6_r2_sw_m3, replace addtext(FE, Yes)
quietly logit b x1
outreg2 using m6_r2_sw_m3, append addtext(FE, No)
quietly reg y x1 x2
outreg2 using m6_r2_sw_m3, append sideway addtext(FE, Yes)

quietly logit b x1 x2
outreg2 using m6_r2_sw_ell, replace sideway e(ll)
quietly reg y x1 x2
outreg2 using m6_r2_sw_ell, append sideway

quietly reg y x1 x2
outreg2 using m6_r2_blk1, replace noobs nor2 addstat("", 1)
quietly reg y x1
outreg2 using m6_r2_blk1, append

quietly reg y x1 x2
outreg2 using m6_r2_blk2, replace noobs nor2 addstat("", 1, "A", 2)
quietly reg y x1
outreg2 using m6_r2_blk2, append

quietly logit b x1 x2
outreg2 using m6_r2_blk3, replace sideway noobs addstat("", 1, "A", 2)
quietly reg y x1 x2
outreg2 using m6_r2_blk3, append sideway

* 2c. M6 R3 P1-B locks: exact Bucket A / Bucket B outreg2 append stat ordering
xtset id
quietly poisson cnt x1 x2
outreg2 using m6_r3_sw_pxr, replace sideway
quietly xtreg y x1 x2, re
outreg2 using m6_r3_sw_pxr, append sideway
quietly reg y x1 x2
outreg2 using m6_r3_sw_pxr, append sideway

quietly poisson cnt x1 x2
outreg2 using m6_r3_sw_pxrx, replace sideway
quietly xtreg y x1 x2, re
outreg2 using m6_r3_sw_pxrx, append sideway
quietly reg y x1 x2
outreg2 using m6_r3_sw_pxrx, append sideway
quietly xtreg y x1 x2, re
outreg2 using m6_r3_sw_pxrx, append sideway

quietly logit b x1 x2
outreg2 using m6_r3_sw_rehoist, replace sideway addtext(FE, No)
quietly reg y x1 x2
outreg2 using m6_r3_sw_rehoist, append sideway
quietly poisson cnt x1 x2
outreg2 using m6_r3_sw_rehoist, append

quietly probit b x1
outreg2 using m6_r3_sw_reord, replace sideway e(ll)
quietly reg y x1 x2
outreg2 using m6_r3_sw_reord, append
quietly logit b x1 x2
outreg2 using m6_r3_sw_reord, append sideway stats(coef)

quietly probit b x1
outreg2 using m6_r3_bkt_z5, replace e(ll)
quietly logit b x1 x2
outreg2 using m6_r3_bkt_z5, append addstat(B, 2)
quietly logit b x1
outreg2 using m6_r3_bkt_z5, append addstat(C, 3)
quietly reg y x1 x2
outreg2 using m6_r3_bkt_z5, append
quietly logit b x1
outreg2 using m6_r3_bkt_z5, append

quietly logit b x1
outreg2 using m6_r3_bkt_k2, replace
quietly logit b x1
outreg2 using m6_r3_bkt_k2, append
quietly logit b x1
outreg2 using m6_r3_bkt_k2, append addstat(C, 3)
quietly logit b x1
outreg2 using m6_r3_bkt_k2, append addstat(D, 4)
quietly logit b x1
outreg2 using m6_r3_bkt_k2, append addstat(E, 5)

quietly logit b x1
outreg2 using m6_r3_bkt_k9, replace sideway addtext(FE, Yes) addstat(A, 1)
quietly reg y x1 x2
outreg2 using m6_r3_bkt_k9, append sideway
quietly logit b x1
outreg2 using m6_r3_bkt_k9, append sideway addstat(C, 3)

quietly xtreg y x1 x2, fe
outreg2 using m6_r3_bkt_w1, replace
quietly logit b x1
outreg2 using m6_r3_bkt_w1, append

quietly logit b x1
outreg2 using m6_r3_bkt_w2, replace sideway addstat(A, 1)
quietly logit b x1
outreg2 using m6_r3_bkt_w2, append sideway addstat(B, 2)
quietly reg y x1 x2
outreg2 using m6_r3_bkt_w2, append sideway
quietly logit b x1
outreg2 using m6_r3_bkt_w2, append sideway addstat(C, 3)
quietly reg y x1 x2
outreg2 using m6_r3_bkt_w2, append sideway

quietly probit b x1
outreg2 using m6_r3_bkt_p4, replace e(ll)
quietly logit b x1
outreg2 using m6_r3_bkt_p4, append addstat(B, 2)
quietly reg y x1 x2
outreg2 using m6_r3_bkt_p4, append
quietly reg y x1
outreg2 using m6_r3_bkt_p4, append sideway

quietly logit b x1
outreg2 using m6_r3_bkt_p6, replace noobs addstat(A, 1)
quietly logit b x1
outreg2 using m6_r3_bkt_p6, append noobs addstat(B, 2)
quietly reg y x1 x2
outreg2 using m6_r3_bkt_p6, append noobs
quietly logit b x1
outreg2 using m6_r3_bkt_p6, append noobs

quietly poisson cnt x1 x2
outreg2 using m6_r3_bkt_b10, replace sideway addtext(FE, Yes)
quietly xtreg y x1 x2, re
outreg2 using m6_r3_bkt_b10, append sideway
quietly reg y x1 x2
outreg2 using m6_r3_bkt_b10, append sideway

* 2d. M6 R4 P1-A locks: Bucket A (0..nc.min(2)) + 4-part Bucket B (new_r2, shared, new, old)
gen double x3_r4 = sin(_n * 1.1) + 0.2 * cos(_n * 2.3)
gen double y2_r4 = 0.5 - 0.8 * x1 + 0.4 * x2 + 0.3 * cos(_n * 2.3)

quietly reg y x1
outreg2 using m6_r4_dsl02, replace addtext(Lone)
quietly reg y x1 x2
outreg2 using m6_r4_dsl02, append addtext(Lone) addstat(MyS, 1.2)

quietly reg y x1
estimates store m6zm1
quietly xtreg y x1 x2, re
estimates store m6zm2
outreg2 [m6zm1 m6zm2] using m6_r4_dsl04, replace addtext(Lone)

quietly reg y x1
outreg2 using m6_r4_dsw01, replace
quietly reg y x1 x2
outreg2 using m6_r4_dsw01, append
quietly reg y x1 x2 x3_r4
outreg2 using m6_r4_dsw01, append addtext(FE, Yes)
quietly reg y2_r4 x1
outreg2 using m6_r4_dsw01, append adjr2 addtext(FE, Yes, Ctl, No)

quietly reg y x1
outreg2 using m6_r4_dsw02, replace
quietly reg y x1 x2
outreg2 using m6_r4_dsw02, append
quietly reg y x1 x2 x3_r4
outreg2 using m6_r4_dsw02, append addstat(MyS, 2.3)
quietly reg y2_r4 x1
outreg2 using m6_r4_dsw02, append addstat(Zed, 3.5, MyS, 4.5)

outreg2 using m6_r4_dss01, replace sum(log) keep(y x1 x2)
quietly logit b x1 x2
outreg2 using m6_r4_dss01, append addtext(FE, Yes)
quietly xtreg y x1 x2, re
outreg2 using m6_r4_dss01, append addtext(FE, Yes)

quietly reg y x1
outreg2 using m6_r4_l1, replace addtext(Lone)
quietly reg y x1 x2
outreg2 using m6_r4_l1, append addtext(Lone) addstat(MyS, 1.2)
quietly reg y x1 x2 x3_r4
outreg2 using m6_r4_l1, append addstat(Zed, 3.5)

quietly reg y x1
outreg2 using m6_r4_l2, replace addtext(Lone)
quietly reg y x1 x2
outreg2 using m6_r4_l2, append addtext(Lone) addstat(MyS, 1.2)
quietly reg y x1 x2 x3_r4
outreg2 using m6_r4_l2, append addtext(Lone) addstat(Zed, 3.5)

quietly reg y x1
outreg2 using m6_r4_l3, replace addstat(A, 1) addtext(Lone)
quietly reg y x1 x2
outreg2 using m6_r4_l3, append addstat(B, 2) addtext(Lone)
quietly reg y x1 x2 x3_r4
outreg2 using m6_r4_l3, append addstat(C, 3)

quietly reg y x1
outreg2 using m6_r4_l4, replace addtext(Lone)
quietly reg y x1 x2
outreg2 using m6_r4_l4, append addtext(Lone, Yes) addstat(MyS, 1.2)

quietly reg y x1
outreg2 using m6_r4_l5, replace addstat(A, 1)
quietly reg y x1 x2
outreg2 using m6_r4_l5, append addstat(B, 2)
quietly reg y x1 x2 x3_r4
outreg2 using m6_r4_l5, append addtext(Lone)
quietly reg y2_r4 x1
outreg2 using m6_r4_l5, append addtext(Lone) addstat(MyS, 1.2)

quietly reg y x1
outreg2 using m6_r4_l7, replace sideway addtext(Lone)
quietly reg y x1 x2
outreg2 using m6_r4_l7, append sideway addtext(Lone) addstat(MyS, 1.2)

* 2e. M6 R5 P1-B & P1-C locks: Bucket B shared R2 under sideway, lone addtext demotion, dup Observations
quietly poisson cnt x1 x2
outreg2 using m6_r5_p1b_xt, replace
quietly probit b x1
outreg2 using m6_r5_p1b_xt, append
quietly xtreg y x1 x2, fe
outreg2 using m6_r5_p1b_xt, append
quietly xtreg y x3_r4, re
outreg2 using m6_r5_p1b_xt, append
quietly xtreg y x3_r4, fe
outreg2 using m6_r5_p1b_xt, append sideway

quietly poisson cnt x1 x2
outreg2 using m6_r5_p1b_qq, replace
quietly probit b x1
outreg2 using m6_r5_p1b_qq, append
quietly reg y x1
outreg2 using m6_r5_p1b_qq, append
quietly probit b x1
outreg2 using m6_r5_p1b_qq, append addstat(Qq, 3.5)
quietly reg y x1 x2
outreg2 using m6_r5_p1b_qq, append sideway addstat(Qq, 1.2)

quietly poisson cnt x1 x2
outreg2 using m6_r5_p1b_s3, replace
quietly probit b x1
outreg2 using m6_r5_p1b_s3, append
quietly logit b x1
outreg2 using m6_r5_p1b_s3, append addtext(FE, Yes)
quietly reg y x1 x2
outreg2 using m6_r5_p1b_s3, append sideway addtext(FE, No)

outreg2 using m6_r5_p1b_sum, replace sum(log) keep(y x1)
quietly reg y x1
outreg2 using m6_r5_p1b_sum, append addtext(Solo)
quietly probit b x1
outreg2 using m6_r5_p1b_sum, append addtext(Solo)
quietly reg y x1
outreg2 using m6_r5_p1b_sum, append tex(frag) addtext(Trio)

quietly logit b x1
outreg2 using m6_r5_p1b_t1, replace tex(frag)
quietly logit b x1
outreg2 using m6_r5_p1b_t1, append tex(frag)
quietly logit b x1
outreg2 using m6_r5_p1b_t1, append tex(frag) addstat(MyS, 1.2)
quietly reg y x1
outreg2 using m6_r5_p1b_t1, append tex(frag) addtext(Trio)

quietly logit b x1
outreg2 using m6_r5_p1b_t4, replace
quietly logit b x1
outreg2 using m6_r5_p1b_t4, append
quietly reg y x1
outreg2 using m6_r5_p1b_t4, append addtext(FE, Yes, Trio) addstat(Zed, 3.5)

quietly logit b x1 x2
outreg2 using m6_r5_p1c_o1, replace addstat(Observations, 7)
quietly reg y x1
outreg2 using m6_r5_p1c_o1, append noobs

quietly logit b x1 x2
outreg2 using m6_r5_p1c_o1_3, replace addstat(Observations, 7)
quietly reg y x1
outreg2 using m6_r5_p1c_o1_3, append noobs
quietly reg y x1 x2
outreg2 using m6_r5_p1c_o1_3, append

quietly logit b x1 x2
outreg2 using m6_r5_p1c_o2, replace addtext("Observations", many)
quietly reg y x1
outreg2 using m6_r5_p1c_o2, append noobs

quietly logit b x1 x2
outreg2 using m6_r5_p1c_o3, replace sideway addstat(Observations, 7)
quietly reg y x1
outreg2 using m6_r5_p1c_o3, append sideway noobs

quietly reg y x1
outreg2 using m6_r5_p1c_o4, replace noobs
quietly logit b x1 x2
outreg2 using m6_r5_p1c_o4, append addstat(Observations, 7)

quietly reg y x1
outreg2 using m6_r5_p1c_o5, replace noobs nor2 addstat("", 1)
quietly logit b x1 x2
outreg2 using m6_r5_p1c_o5, append addstat(Observations, 7)

* 2f. M6 R6 P1-A locks: fresh & 1-col-base sideway with lone addtext() vs plain/2-col/empty-pair
quietly reg y x1 x2
outreg2 using m6_r6_sw_lone, replace sideway addtext(Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_sw_lone_tx, replace sideway tex(frag) addtext(Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_sw_lone_xl, replace sideway excel addtext(Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_sw_lone_wd, replace sideway word addtext(Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_sw_lone_pv, replace sideway stats(coef pval) addtext(Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_sw_lone_ell, replace sideway e(ll) addtext(Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_sw_lone_fe, replace sideway addtext(FE, Yes, Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_pl_lone, replace addtext(Lone) addstat(MyS, 1.2)
outreg2 using m6_r6_sc_lone, replace sideway stats(coef) addtext(Lone) addstat(MyS, 1.2)

quietly areg y x1, absorb(id)
outreg2 using m6_r6_1c_sw_lone, replace
quietly areg y x1 x2, absorb(id)
outreg2 using m6_r6_1c_sw_lone, append sideway addtext(Lone) addstat(MyS, 1.2)

quietly reg y x1
outreg2 using m6_r6_1c_sh_lone, replace addtext(Lone)
quietly reg y x1 x2
outreg2 using m6_r6_1c_sh_lone, append sideway addtext(Lone) addstat(MyS, 1.2)

quietly reg y x1
outreg2 using m6_r6_2c_sw_lone, replace
quietly reg y x2
outreg2 using m6_r6_2c_sw_lone, append
quietly reg y x1 x2
outreg2 using m6_r6_2c_sw_lone, append sideway addtext(Lone) addstat(MyS, 1.2)

* 2g. M6 R7 P1-C locks: two-pass 1-col base + sideway append promoting lone addtext()
quietly reg y x1 x2
outreg2 using m6_r7_p1c_1, replace addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_1, append sideway addtext(Lone, Yes)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_1_tx, replace tex(frag) addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_1_tx, append sideway tex(frag) addtext(Lone, Yes)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_1_xl, replace excel addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_1_xl, append sideway excel addtext(Lone, Yes)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_1_wd, replace word addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_1_wd, append sideway word addtext(Lone, Yes)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_2, replace addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_2, append sideway addtext(Lone, Solo, Trio)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_2_tx, replace tex(frag) addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_2_tx, append sideway tex(frag) addtext(Lone, Solo, Trio)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_2_xl, replace excel addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_2_xl, append sideway excel addtext(Lone, Solo, Trio)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_2_wd, replace word addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_2_wd, append sideway word addtext(Lone, Solo, Trio)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_ell, replace addtext(Lone) e(ll)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_ell, append sideway addtext(Lone, Yes)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_sc, replace stats(coef) addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_sc, append sideway addtext(Lone, Yes)

quietly reg y x1 x2
outreg2 using m6_r7_p1c_noobs, replace noobs addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_noobs, append sideway addtext(Lone, Yes)

xtset id
quietly xtreg y x1 x2, fe
outreg2 using m6_r7_p1c_xt, replace addtext(Lone) addstat(MyS, 1.2)
quietly reg y2_r4 x1 x2 x3_r4
outreg2 using m6_r7_p1c_xt, append sideway addtext(Lone, Yes)

drop x3_r4 y2_r4

* 3. outreg2 margins, post: y1 default depvar & base-level omission
quietly logit b i.g x1 x2
outreg2 using m6_mp_dydx, replace
quietly margins, dydx(*) post
outreg2 using m6_mp_dydx, append
outreg2 using m6_mp_sw, replace sideway
outreg2 using m6_mp_lb, replace label
outreg2 using m6_mp_ct, replace ctitle("ME")
outreg2 using m6_mp_nd, replace nodepvar
outreg2 using m6_mp_sc, replace sideway stats(coef)
outreg2 using m6_mp_top, replace cttop("Top")

matrix B6 = (1.5, -0.5)
matrix colnames B6 = x1 x2
matrix V6 = (0.04, 0 \ 0, 0.09)
matrix rownames V6 = x1 x2
matrix colnames V6 = x1 x2
ereturn post B6 V6, obs(100)
outreg2 using m6_mp_ep, replace

quietly logit b i.g x1 x2
quietly margins i.g, post
outreg2 using m6_mp_pred, replace

quietly logit b i.g##i.h x1 x2
outreg2 using m6_mp_int, replace
quietly margins, dydx(i.g i.h x1 x2) post
outreg2 using m6_mp_int, append

quietly logit b i.g##i.h x1 x2
quietly margins i.g, over(h) post
outreg2 using m6_mp_over, replace

quietly reg y ib2.g x1 x2
outreg2 using m6_mp_ib2, replace
quietly reg y ibn.g x1 x2, nocons
outreg2 using m6_mp_ibn, replace

* 4. outreg2 e(all): canonical scalar ordering across estimators (exact + order-checked)
quietly reg y x1 x2
outreg2 using m6_ea_reg, replace e(all)
quietly reg y x1 x2, vce(cluster id)
outreg2 using m6_ea_regc, replace e(all)
quietly logit b x1 x2
outreg2 using m6_ea_log, replace e(all)
quietly logit b x1 x2, vce(cluster id)
outreg2 using m6_ea_logc, replace e(all)
quietly probit b x1 x2
outreg2 using m6_ea_prb, replace e(all)
quietly probit b x1 x2, vce(cluster id)
outreg2 using m6_ea_prbc, replace e(all)
quietly poisson cnt x1 x2
outreg2 using m6_ea_poi, replace e(all)
quietly poisson cnt x1 x2, vce(cluster id)
outreg2 using m6_ea_poic, replace e(all)
quietly nbreg cnt x1 x2, vce(cluster id)
outreg2 using m6_ea_nbrc, replace e(all)
quietly reg y x1 x2, vce(cluster id)
outreg2 using m6_ea_nbrc, append e(all)
quietly areg y x1 x2, absorb(id)
outreg2 using m6_ea_arg, replace e(all)
quietly areg y x1 x2, absorb(id) vce(cluster id)
outreg2 using m6_ea_argc, replace e(all)
xtset id
quietly xtreg y x1 x2, fe
outreg2 using m6_ea_xfe, replace e(all)
quietly xtreg y x1 x2, re
outreg2 using m6_ea_xre, replace e(all)

file open _w2jm6done using "w2j_m6_done.ok", write replace
file write _w2jm6done "ok" _n
file close _w2jm6done
"#;

    let exact_files: &[&str] = &[
        // 1. Blank sub-row anchoring
        "m6_p2_app.doc",
        "m6_p2_t1.doc",
        "m6_p2_t2.doc",
        "m6_p2_t3.doc",
        "m6_r2_p1a_1.doc",
        "m6_r2_p1a_2.doc",
        "m6_r2_p1a_ins_b.doc",
        "m6_r2_p1a_ins_a.doc",
        "m6_r2_p1a_2blk.doc",
        "m6_r2_p1a_lead2.doc",
        "m6_r2_p1a_base_sub.doc",
        "m6_r2_p1a_nolead.doc",
        "m6_r2_p1a_app_lead.doc",
        "m6_r2_p1a_unm.doc",
        "m6_r2_p1a_ubase.doc",
        "m6_r2_p1a_sub1.doc",
        "m6_r2_p1a_mix.doc",
        "m6_r3_xb1.doc",
        "m6_r3_xb2.doc",
        "m6_r3_xb3.doc",
        "m6_r3_xb4.doc",
        "m6_r3_xb5.doc",
        "m6_r3_xb6.doc",
        "m6_r5_p1a_sm6.doc",
        "m6_r5_p1a_rep.doc",
        "m6_r7_p1a_tex.tex",
        "m6_r7_p1a_doc.doc",
        "m6_r7_p1a_rk2.doc",
        "m6_r7_p1a_rk3.doc",
        "m6_r7_p1a_st.doc",
        "m6_r7_p1a_bx.doc",
        "m6_r7_p1a_s1.doc",
        "m6_r7_p1a_s1.tex",
        "m6_r7_p1b_tx.tex",
        "m6_r7_p1b_doc.doc",
        "m6_r7_p1b_tn.doc",
        "m6_r7_p1d_app.doc",
        "m6_r7_p1d_rep.doc",
        "m6_r7_p1d_or.doc",
        "m6_r7_p2_1.doc",
        "m6_r7_p2_2.doc",
        // 2. outreg2 append Observations & R-squared hoisting
        "m6_r2_no1.txt",
        "m6_r2_at.txt",
        "m6_r2_at_tx.tex",
        "m6_r2_at_xl.xml",
        "m6_r2_noobs.txt",
        "m6_r2_s1.txt",
        "m6_r2_s4.txt",
        "m6_r2_adj.txt",
        "m6_r2_sum.txt",
        "m6_r2_xt.txt",
        "m6_r2_sw1.txt",
        "m6_r2_sw2.txt",
        "m6_r2_sw_xt.txt",
        "m6_r2_sw_sc.txt",
        "m6_r2_sw_m1.txt",
        "m6_r2_sw_m2.txt",
        "m6_r2_sw_m3.txt",
        "m6_r2_sw_ell.txt",
        "m6_r2_blk1.txt",
        "m6_r2_blk2.txt",
        "m6_r2_blk3.txt",
        "m6_r3_sw_pxr.txt",
        "m6_r3_sw_pxrx.txt",
        "m6_r3_sw_rehoist.txt",
        "m6_r3_sw_reord.txt",
        "m6_r3_bkt_z5.txt",
        "m6_r3_bkt_k2.txt",
        "m6_r3_bkt_k9.txt",
        "m6_r3_bkt_w1.txt",
        "m6_r3_bkt_w2.txt",
        "m6_r3_bkt_p4.txt",
        "m6_r3_bkt_p6.txt",
        "m6_r3_bkt_b10.txt",
        "m6_r4_dsl02.txt",
        "m6_r4_dsl04.txt",
        "m6_r4_dsw01.txt",
        "m6_r4_dsw02.txt",
        "m6_r4_dss01.txt",
        "m6_r4_l1.txt",
        "m6_r4_l2.txt",
        "m6_r4_l3.txt",
        "m6_r4_l4.txt",
        "m6_r4_l5.txt",
        "m6_r4_l7.txt",
        "m6_r5_p1b_xt.txt",
        "m6_r5_p1b_qq.txt",
        "m6_r5_p1b_s3.txt",
        "m6_r5_p1b_sum.txt",
        "m6_r5_p1b_sum.tex",
        "m6_r5_p1b_t1.txt",
        "m6_r5_p1b_t1.tex",
        "m6_r5_p1b_t4.txt",
        "m6_r5_p1c_o1.txt",
        "m6_r5_p1c_o1_3.txt",
        "m6_r5_p1c_o2.txt",
        "m6_r5_p1c_o3.txt",
        "m6_r5_p1c_o4.txt",
        "m6_r5_p1c_o5.txt",
        "m6_r6_sw_lone.txt",
        "m6_r6_sw_lone_tx.tex",
        "m6_r6_sw_lone_xl.xml",
        "m6_r6_sw_lone_wd.rtf",
        "m6_r6_sw_lone_pv.txt",
        "m6_r6_sw_lone_ell.txt",
        "m6_r6_sw_lone_fe.txt",
        "m6_r6_pl_lone.txt",
        "m6_r6_sc_lone.txt",
        "m6_r6_1c_sw_lone.txt",
        "m6_r6_1c_sh_lone.txt",
        "m6_r6_2c_sw_lone.txt",
        "m6_r7_p1c_1.txt",
        "m6_r7_p1c_1_tx.tex",
        "m6_r7_p1c_1_xl.xml",
        "m6_r7_p1c_1_wd.rtf",
        "m6_r7_p1c_2.txt",
        "m6_r7_p1c_2_tx.tex",
        "m6_r7_p1c_2_xl.xml",
        "m6_r7_p1c_2_wd.rtf",
        "m6_r7_p1c_ell.txt",
        "m6_r7_p1c_sc.txt",
        "m6_r7_p1c_noobs.txt",
        "m6_r7_p1c_xt.txt",
        // 3. outreg2 margins, post y1 & base-level omission
        "m6_mp_dydx.txt",
        "m6_mp_sw.txt",
        "m6_mp_lb.txt",
        "m6_mp_ct.txt",
        "m6_mp_nd.txt",
        "m6_mp_sc.txt",
        "m6_mp_top.txt",
        "m6_mp_ep.txt",
        "m6_mp_pred.txt",
        "m6_mp_int.txt",
        "m6_mp_over.txt",
        "m6_mp_ib2.txt",
        "m6_mp_ibn.txt",
        // 4. outreg2 e(all) exact regress files
        "m6_ea_reg.txt",
        "m6_ea_regc.txt",
    ];
    let eall_order_files: &[&str] = &[
        "m6_ea_log.txt",
        "m6_ea_logc.txt",
        "m6_ea_prb.txt",
        "m6_ea_prbc.txt",
        "m6_ea_poi.txt",
        "m6_ea_poic.txt",
        "m6_ea_nbrc.txt",
        "m6_ea_arg.txt",
        "m6_ea_argc.txt",
        "m6_ea_xfe.txt",
        "m6_ea_xre.txt",
    ];

    let extract_stat_labels = |text: &str| -> Vec<String> {
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .position(|l| l.starts_with("Observations\t"))
            .unwrap_or(0);
        lines[start..]
            .iter()
            .filter_map(|l| {
                let first = l.split('\t').next().unwrap_or("");
                if first.is_empty()
                    || first.contains("standard errors")
                    || first.contains("Standard errors")
                    || first.starts_with('*')
                {
                    None
                } else {
                    Some(first.to_string())
                }
            })
            .collect()
    };
    let (rdir, extras) = assert_exact_files_and("m6", script, exact_files, |dir| {
        eall_order_files
            .iter()
            .map(|f| {
                let raw = std::fs::read(dir.join(f)).expect(f);
                let labels = extract_stat_labels(&String::from_utf8_lossy(&raw));
                (format!("__eall_order:{f}"), labels.join("\n"))
            })
            .collect()
    });
    let sub_or = std::fs::read_to_string(rdir.path().join("m6_r3_sub_or.doc")).unwrap();
    let sub_or_350_rows: Vec<&str> = sub_or
        .split("\\trowd")
        .filter(|tr| tr.contains("3.50"))
        .collect();
    assert!(
        sub_or.matches("\\ql kk\\cell").count() == 1
            && sub_or_350_rows.len() == 1
            && sub_or_350_rows[0].matches("3.50").count() == 2
            && sub_or_350_rows[0].matches("4.50").count() == 2,
        "m6_r3_sub_or must join both blank sub-rows onto the single stored blank row below kk:\n{sub_or}"
    );
    let sub_s1 = std::fs::read_to_string(rdir.path().join("m6_r3_sub_s1.doc")).unwrap();
    let sub_s1_350_rows: Vec<&str> = sub_s1
        .split("\\trowd")
        .filter(|tr| tr.contains("3.50"))
        .collect();
    assert!(
        sub_s1.matches("\\ql kk\\cell").count() == 1
            && sub_s1_350_rows.len() == 1
            && sub_s1_350_rows[0].matches("3.50").count() == 2
            && sub_s1_350_rows[0].matches("4.50").count() == 2,
        "m6_r3_sub_s1 must join both blank sub-rows onto the single stored blank row below kk:\n{sub_s1}"
    );
    let drf01 = std::fs::read_to_string(rdir.path().join("m6_r4_drf01.doc")).unwrap();
    assert!(
        drf01.contains("3.50") && drf01.contains("4.50"),
        "m6_r4_drf01 must preserve the blank row under kk after nosubstat merge:\n{drf01}"
    );
    let drg01 = std::fs::read_to_string(rdir.path().join("m6_r4_drg01.doc")).unwrap();
    let drg01_350_rows: Vec<&str> = drg01
        .split("\\trowd")
        .filter(|tr| tr.contains("3.50"))
        .collect();
    assert!(
        drg01.matches("\\ql kk\\cell").count() == 1
            && drg01_350_rows.len() == 1
            && drg01_350_rows[0].matches("3.50").count() == 2,
        "m6_r4_drg01 must join stored blank rows cleanly without duplicating:\n{drg01}"
    );
    let drh01 = std::fs::read_to_string(rdir.path().join("m6_r4_drh01.doc")).unwrap();
    let drh01_350_rows: Vec<&str> = drh01
        .split("\\trowd")
        .filter(|tr| tr.contains("3.50"))
        .collect();
    let drh01_550_rows: Vec<&str> = drh01
        .split("\\trowd")
        .filter(|tr| tr.contains("5.50"))
        .collect();
    assert!(
        drh01_350_rows.len() == 1
            && drh01_550_rows.len() == 1
            && !drh01_350_rows[0].contains("5.50"),
        "m6_r4_drh01 must join C2's blank onto M3's missing row rather than collapsing into 5.50:\n{drh01}"
    );
    let rtf_row_count = |doc: &str| doc.split("\\trowd").count().saturating_sub(1);
    let r6_b1 = std::fs::read_to_string(rdir.path().join("m6_r6_b1.doc")).unwrap();
    assert!(
        rtf_row_count(&r6_b1) == 6 && r6_b1.contains("3.50") && r6_b1.contains("4.50"),
        "m6_r6_b1 must keep bb's merged 3.50/4.50 sub-row after nosubstat merge (6 rows):\n{r6_b1}"
    );
    let r6_b2 = std::fs::read_to_string(rdir.path().join("m6_r6_b2.doc")).unwrap();
    assert!(
        rtf_row_count(&r6_b2) == 7
            && r6_b2.contains("(0.25)")
            && r6_b2.contains("(0.45)")
            && r6_b2.contains("3.50"),
        "m6_r6_b2 must keep SV sub-rows and dd's merged 3.50/4.50 after nosubstat merge (7 rows):\n{r6_b2}"
    );
    let r6_b5 = std::fs::read_to_string(rdir.path().join("m6_r6_b5.doc")).unwrap();
    let r6_b5_350: Vec<&str> = r6_b5
        .split("\\trowd")
        .filter(|tr| tr.contains("3.50") && tr.contains("4.50"))
        .collect();
    assert!(
        rtf_row_count(&r6_b5) == 7
            && r6_b5_350.len() == 1
            && r6_b5_350[0].matches("3.50").count() == 2,
        "m6_r6_b5 must rejoin bb's blank row after nosubstat merge (7 rows):\n{r6_b5}"
    );
    let r6_b12 = std::fs::read_to_string(rdir.path().join("m6_r6_b12.doc")).unwrap();
    assert_eq!(
        rtf_row_count(&r6_b12),
        10,
        "m6_r6_b12 must omit aa's empty sub-row under outreg noautosumm (10 rows):\n{r6_b12}"
    );
    let r6_b13 = std::fs::read_to_string(rdir.path().join("m6_r6_b13.doc")).unwrap();
    assert_eq!(
        rtf_row_count(&r6_b13),
        9,
        "m6_r6_b13 must omit aa's empty sub-row under outreg stats(b) (9 rows):\n{r6_b13}"
    );
    for (fname, expected_rows) in [
        ("m6_r6_c1.doc", 8),
        ("m6_r6_c2.doc", 8),
        ("m6_r6_c3.doc", 9),
        ("m6_r6_c4.doc", 8),
        ("m6_r6_c5.doc", 5),
        ("m6_r6_c6.doc", 5),
        ("m6_r6_c8.doc", 6),
    ] {
        let doc = std::fs::read_to_string(rdir.path().join(fname)).unwrap();
        assert_eq!(
            rtf_row_count(&doc),
            expected_rows,
            "{fname} must match Stata row count ({expected_rows}):\n{doc}"
        );
    }
    let r6_c2 = std::fs::read_to_string(rdir.path().join("m6_r6_c2.doc")).unwrap();
    let r6_c2_sub: Vec<&str> = r6_c2
        .split("\\trowd")
        .filter(|tr| tr.contains("(0.25)"))
        .collect();
    assert!(
        r6_c2_sub.len() == 2 && r6_c2_sub[1].matches("3.50").count() == 2,
        "m6_r6_c2 must align SW's (0.25) with both A2 3.50/4.50 merges on aa's blank row:\n{r6_c2}"
    );

    let mut failures = Vec::new();
    for &file in eall_order_files {
        let actual_raw = std::fs::read_to_string(rdir.path().join(file)).expect(file);
        let actual_labels = extract_stat_labels(&actual_raw);
        let expected_labels: Vec<String> = extras
            .get(&format!("__eall_order:{file}"))
            .unwrap_or_else(|| panic!("missing __eall_order:{file}"))
            .lines()
            .map(str::to_string)
            .collect();
        let actual_shared: Vec<&String> = actual_labels
            .iter()
            .filter(|l| expected_labels.contains(l))
            .collect();
        let expected_shared: Vec<&String> = expected_labels
            .iter()
            .filter(|l| actual_labels.contains(l))
            .collect();
        if actual_shared != expected_shared {
            failures.push(format!(
                "{file} e(all) scalar order mismatch:\n  actual:   {actual_shared:?}\n  expected: {expected_shared:?}"
            ));
        }
        if file == "m6_ea_nbrc.txt" && actual_labels.get(1).map(String::as_str) != Some("R-squared")
        {
            failures.push(format!(
                "m6_ea_nbrc.txt must hoist R-squared right after Observations: {actual_labels:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} parity mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Clean-room synthetic differential parity tests:
/// 1. `esttab`/`estout` `nodepvars` + `label` (and `plain label`, `estout, label`) selecting
///    stored `e(_estimates_title)` (`eststo, title(...)`) before model name, while preserving
///    `est1`/`est2` without `label` or under explicit `notitles`, and honoring `plain label
///    depvars` / `plain label compress`.
/// 2. `esttab`/`estout` positive `abbrev` (`ab`..`abbrev`) & `noabbrev` (`noab`..`noabbrev`)
///    option parsing (mutually exclusive in `esttab`, `noabbrev` precedence in `estout`) plus
///    exact Stata 19.5 `abbrev(s, w)` dot-separator prefix/suffix budgeting (`width <= 32`)
///    and plain truncation (`width > 32`).
/// 3. `esttab` TeX explicit `alignment(...)` emitted verbatim once per model (`*{M}{<spec>}`)
///    even with multi-column `cells(...)`, while default `"c"` still repeats `cpm` times.
/// 4. `esttab`/`estout` `indicate("Label = patterns")` preserving trailing whitespace before `=`
///    (stripping only leading whitespace) across TXT, CSV, TeX, and RTF.
/// 5. `esttab`/`estout` `refcat(...)` emitting `"Ref."` only in model columns containing the
///    anchored coefficient across TXT, TAB, CSV, plain, TeX, and RTF (both above and `below`).
/// 6. `esttab`/`estout` duplicate omitted regressor alignment across stacked models: 1-to-1
///    alignment when the incoming equation's display-name sequence matches the accumulated table,
///    and distinct appended rows otherwise (including 3-model chains, `sureg`, `order`/`keep`/`drop`).
/// 7. `esttab`/`estout` `aic`/`bic` rendering `.` instead of blank when `e(ll)` is absent
///    (e.g., `xtreg, re`, `estpost summarize`) across TXT, CSV, TeX, and RTF.
#[test]
fn wave2j_m7_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 50
gen double y = sin(_n) + 0.1 * cos(_n * 2)
gen double y2 = cos(_n * 0.8) + 0.1 * sin(_n * 1.3)
gen double v1 = cos(_n * 0.37)
gen double v2 = sin(_n * 0.51)
gen double v3 = cos(_n * 0.73)
gen double v4 = sin(_n * 0.91)
gen byte g = mod(_n, 3)
gen int pid = ceil(_n / 5)
bysort pid: gen int tt = _n
xtset pid tt

* 1. abbrev / noabbrev options + dot-separator abbrev_fixed_text across widths
label var v1 "Number of small livestock (sheep, goats, ..) owned"
label var v2 "VeryLongPrefixBeforeDot.var123456"
label var v3 "Short.VeryLongSuffixAfterTheDotHere"
label var v4 ".OnlyLeadingDotAndLongSuffixHere"

eststo clear
eststo m1: quietly reg y v1 v2 v3 v4
esttab m1 using m7_ab_w12.txt, replace label varwidth(12) abbrev nostar not noobs
esttab m1 using m7_ab_w20.txt, replace label varwidth(20) ab nostar not noobs
esttab m1 using m7_ab_w28.txt, replace label varwidth(28) abbr nostar not noobs
esttab m1 using m7_ab_w32.txt, replace label varwidth(32) abbrev nostar not noobs
esttab m1 using m7_ab_w35.txt, replace label varwidth(35) abbrev nostar not noobs
esttab m1 using m7_noab_w20.txt, replace label varwidth(20) noab nostar not noobs
estout m1 using m7_eo_ab.txt, replace style(fixed) label abbrev
estout m1 using m7_eo_noab.txt, replace style(fixed) label noabbrev
estout m1 using m7_eo_noab_ab.txt, replace style(fixed) label noabbrev abbrev

* Option rc checks (esttab abbrev/noabbrev mutual exclusion and spelling bounds)
capture esttab m1 using m7_rc_tmp.txt, replace abbrev noabbrev not nostar noobs
assert _rc == 198
capture esttab m1 using m7_rc_tmp.txt, replace abbrev abbrev not nostar noobs
assert _rc == 198
capture esttab m1 using m7_rc_tmp.txt, replace abbreviate not nostar noobs
assert _rc == 198
capture esttab m1 using m7_rc_tmp.txt, replace noabbreviate not nostar noobs
assert _rc == 198
capture esttab m1 using m7_rc_tmp.txt, replace a not nostar noobs
assert _rc == 198
capture esttab m1 using m7_rc_tmp.txt, replace noabbrev noabbrev not nostar noobs
assert _rc == 0
capture estout m1 using m7_rc_tmp.txt, replace abbrev abbrev
assert _rc == 198
capture estout m1 using m7_rc_tmp.tex, replace style(tex) abbrev abbrev
assert _rc == 198
capture estout m1 using m7_rc_tmp.txt, replace noabbrev noabbrev
assert _rc == 0

* R2 P2-3: estout style(tab) varwidth + abbrev/noabbrev
estout m1 using m7_eo_t1.txt, replace label varwidth(12) abbrev
estout m1 using m7_eo_t2.txt, replace label abbrev
estout m1 using m7_eo_t3.txt, replace label varwidth(12)

* 2. nodepvars + label + plain + eststo title + notitles
label var v1 "Long.Variable.Label.One"
label var v2 ""
label var v3 ""
label var v4 ""
eststo clear
eststo, title("Title One"): quietly reg y v1 v2
eststo, title("Title Two"): quietly reg y v1 v3
eststo, title(""): quietly reg y v2 v3
esttab using m7_nd_nolab.txt, replace nodepvars not nostar noobs
esttab using m7_nd_lab.txt, replace label nodepvars not nostar noobs
esttab using m7_nd_lab.tex, replace tex label nodepvars not nostar noobs
esttab using m7_nd_lab.rtf, replace rtf label nodepvars not nostar noobs
esttab using m7_nd_lab.csv, replace csv label nodepvars not nostar noobs
esttab using m7_pl_lab.txt, replace plain label not nostar noobs
esttab using m7_pl_lab_cmp.txt, replace plain label compress not nostar noobs
esttab using m7_pl_lab_dep.txt, replace plain label depvars not nostar noobs
esttab using m7_pl_lab_dep.tex, replace tex plain label depvars not nostar noobs
esttab using m7_pl_lab_dep.rtf, replace rtf plain label depvars not nostar noobs
esttab using m7_pl_lab_dep.csv, replace csv plain label depvars not nostar noobs
estout using m7_eo_lab.txt, replace label
estout using m7_eo_lab_nt.txt, replace label mlabels(, notitles)

eststo clear
eststo, title("Post One"): quietly estpost summarize v1 v2
eststo, title("Post Two"): quietly estpost summarize v2 v3
eststo: quietly estpost summarize v1 v3
esttab using m7_ep_nd_lab.txt, replace cells("mean") label nodepvars noobs
esttab using m7_ep_nd_lab.tex, replace tex cells("mean") label nodepvars noobs
esttab using m7_ep_nd_lab.rtf, replace rtf cells("mean") label nodepvars noobs
esttab using m7_ep_nd_lab.csv, replace csv cells("mean") label nodepvars noobs

* 3. TeX alignment() with multi-column cells()
eststo clear
estpost summarize v1 v2 v3
esttab using m7_al_def.tex, replace cells("mean sd min max") noobs
esttab using m7_al_d.tex, replace cells("mean sd min max") alignment(D{.}{.}{-1}) noobs
esttab using m7_al_r.tex, replace cells("mean sd min max") alignment(r) noobs
esttab using m7_al_c.tex, replace cells("mean sd") alignment(c) noobs
esttab using m7_al_lr.tex, replace cells("mean sd") alignment(lr) noobs

* 4. indicate() trailing-whitespace preservation (strip leading only)
eststo clear
eststo: quietly reg y v1 i.g
eststo: quietly reg y v1 v2
esttab using m7_ind_sp.tex, replace tex indicate("Longer Controls Label = *.g") not nostar noobs
esttab using m7_ind_nosp.tex, replace tex indicate("Longer Controls Label=*.g") not nostar noobs
esttab using m7_ind_sp.rtf, replace rtf indicate("  Party FE  = *.g") not nostar noobs
esttab using m7_ind_qsp.rtf, replace rtf indicate("G FE " = *.g) not nostar noobs
esttab using m7_ind_sp.csv, replace csv indicate("Party FE = *.g") not nostar noobs

* 5. refcat() per-model applicability across TXT/TAB/CSV/plain/TeX/RTF
eststo clear
eststo: quietly reg y v1 i.g
eststo: quietly reg y v1 v2
eststo: quietly reg y v2 i.g
esttab using m7_rc.txt, replace refcat(1.g "Group 0", label("Ref.")) se nostar noobs
esttab using m7_rc_below.txt, replace refcat(1.g "Group 0", label("Ref.") below) se nostar noobs
esttab using m7_rc_tab.txt, replace tab refcat(1.g "Group 0", label("Ref.")) se nostar noobs
esttab using m7_rc.csv, replace csv refcat(1.g "Group 0", label("Ref.")) se nostar noobs
esttab using m7_rc_pl.txt, replace plain refcat(1.g "Group 0", label("Ref.")) not nostar noobs
esttab using m7_rc.tex, replace tex refcat(1.g "Group 0", label("Ref.")) se nostar noobs
esttab using m7_rc_below.tex, replace tex refcat(1.g "Group 0", label("Ref.") below) se nostar noobs
esttab using m7_rc.rtf, replace rtf refcat(1.g "Group 0", label("Ref.")) se nostar noobs
esttab using m7_rc_multi.tex, replace tex refcat(1.g "G0" v2 "V2R", label("Ref.")) nogaps se nostar noobs
estout using m7_eo_rc.txt, replace refcat(1.g "Group 0", label("Ref."))

* 6. duplicate omitted regressor alignment across models
eststo clear
eststo r1: quietly reg y v1 v1 v2
eststo r2: quietly reg y v2 v1 v1
esttab r1 r2 using m7_dup_diff.txt, replace not nostar noobs
esttab r1 r2 using m7_dup_diff.tex, replace tex not nostar noobs
esttab r1 r2 using m7_dup_diff.rtf, replace rtf not nostar noobs
esttab r1 r2 using m7_dup_diff.csv, replace csv not nostar noobs
esttab r1 r2 using m7_dup_ord.tex, replace tex order(v2 v1) not nostar noobs
esttab r1 r2 using m7_dup_keep.txt, replace keep(v1) not nostar noobs

eststo clear
eststo r1: quietly reg y v1 v1 v2
eststo r2: quietly reg y v1 v1 v2
eststo r3: quietly reg y v1 v1 v3
esttab r1 r2 r3 using m7_dup_3m.txt, replace not nostar noobs
esttab r1 r2 r3 using m7_dup_3m.tex, replace tex not nostar noobs

eststo clear
eststo m1: quietly reg y v1 v2
eststo m2: quietly reg y v1 v1 v2
eststo m3: quietly reg y v1 v2 v1
esttab m1 m2 m3 using m7_dup_seq.txt, replace not nostar noobs

eststo clear
eststo s1: quietly sureg (y v1 v2) (y2 v1 v2)
eststo s2: quietly sureg (y v1 v1 v2) (y2 v1 v2)
esttab s1 s2 using m7_dup_sureg.txt, replace not nostar noobs
esttab s1 s2 using m7_dup_sureg.tex, replace tex not nostar noobs
esttab s1 s2 using m7_dup_sureg.rtf, replace rtf not nostar noobs

* 7. aic / bic missing-ll rendering "." across TXT/CSV/TeX/RTF
eststo clear
eststo: quietly reg y v1 v2
eststo: quietly xtreg y v1 v2, re
esttab using m7_aic.txt, replace aic bic not nostar
esttab using m7_aic.tex, replace tex aic bic not nostar
esttab using m7_aic.rtf, replace rtf aic bic not nostar
esttab using m7_aic.csv, replace csv aic bic not nostar
esttab using m7_aic_st.txt, replace stats(N ll aic bic) not nostar
esttab using m7_aic_st.tex, replace tex stats(N ll aic bic) not nostar
esttab using m7_aic_st.rtf, replace rtf stats(N ll aic bic) not nostar
esttab using m7_aic_st.csv, replace csv stats(N ll aic bic) not nostar

* 8. R2 Carbon R1 P1-1, P1-3, P2-1, P2-2 locks
* P1-1: refcat + unstack + noomitted suppression
eststo clear
eststo s1: quietly sureg (y v1 i.g) (y2 v1 v2)
eststo s2: quietly sureg (y v1 v2) (y2 v1 v3)
esttab s1 using m7_r2_rcu1.tex, replace tex unstack nobaselevels not nostar noobs refcat(1.g "Group 0", label("Ref."))
esttab s1 using m7_r2_rcu1.rtf, replace rtf unstack nobaselevels not nostar noobs refcat(1.g "Group 0", label("Ref."))
esttab s1 s2 using m7_r2_rcu2.txt, replace unstack nobaselevels not nostar noobs refcat(1.g "Group 0", label("Ref."))
esttab s1 s2 using m7_r2_rcu2.tex, replace tex unstack nobaselevels not nostar noobs refcat(1.g "Group 0", label("Ref."))
esttab s1 s2 using m7_r2_rcu2.rtf, replace rtf unstack nobaselevels not nostar noobs refcat(1.g "Group 0", label("Ref."))
eststo clear
eststo r1: quietly reg y v1 o.v2
eststo r2: quietly reg y v1 v2
esttab r1 r2 using m7_r2_rcno.txt, replace noomitted not nostar noobs refcat(v2 "Ref V2", label("Ref."))
esttab r1 r2 using m7_r2_rcno.tex, replace tex noomitted not nostar noobs refcat(v2 "Ref V2", label("Ref."))
esttab r1 r2 using m7_r2_rcno.rtf, replace rtf noomitted not nostar noobs refcat(v2 "Ref V2", label("Ref."))

* P1-3: indicate("G FE " = *.g) across TXT/CSV + quoted leading/trailing spaces + unquoted trailing spaces
eststo clear
eststo: quietly reg y v1 i.g
eststo: quietly reg y v1 v2
esttab using m7_r2_iqsp.txt, replace indicate("G FE " = *.g) not nostar noobs
esttab using m7_r2_iqsp.csv, replace csv indicate("G FE " = *.g) not nostar noobs
esttab using m7_r2_iqld.txt, replace indicate("  Quoted FE  " = *.g) not nostar noobs
esttab using m7_r2_iqld.csv, replace csv indicate("  Quoted FE  " = *.g) not nostar noobs
esttab using m7_r2_iqld.tex, replace tex indicate("  Quoted FE  " = *.g) not nostar noobs
esttab using m7_r2_iqld.rtf, replace rtf indicate("  Quoted FE  " = *.g) not nostar noobs
esttab using m7_r2_iunq.csv, replace csv indicate(  Unquoted FE  = *.g) not nostar noobs

* P2-1: whole-model sequence equality & collision-free cross-equation keys in sureg
eststo clear
eststo sb1: quietly sureg (y v1 v2) (y2 v1 v1 v2)
eststo sb2: quietly sureg (y v1 v3) (y2 v1 v1 v2)
esttab sb1 sb2 using m7_r2_dsb.txt, replace not nostar noobs
esttab sb1 sb2 using m7_r2_dsb.tex, replace tex not nostar noobs
esttab sb1 sb2 using m7_r2_dsb.rtf, replace rtf not nostar noobs
eststo clear
eststo sx1: quietly sureg (y v2) (y2 v1 v1 v2)
eststo sx2: quietly sureg (y v1 v2) (y2 v1 v1 v2)
esttab sx1 sx2 using m7_r2_dsx.txt, replace not nostar noobs
esttab sx1 sx2 using m7_r2_dsx.tex, replace tex not nostar noobs
esttab sx1 sx2 using m7_r2_dsx.rtf, replace rtf not nostar noobs

* P2-2: tex unstack nodepvars/plain/mtitles + unstored "." in nodepvars label
eststo clear
eststo, title("SUR One"): quietly sureg (y v1 v2) (y2 v1 v3)
eststo, title("SUR Two"): quietly sureg (y v1 v3) (y2 v1 v2)
esttab using m7_r2_unnd.tex, replace tex unstack nodepvars label not nostar noobs
esttab using m7_r2_unpl.tex, replace tex unstack plain label not nostar noobs
esttab using m7_r2_unmt.tex, replace tex unstack mtitles("M1" "M2") not nostar noobs
eststo clear
eststo est1, title("T1"): quietly reg y v1 v2
quietly reg y v1 v3
esttab est1 . using m7_r2_dot.txt, replace nodepvars label not nostar noobs
esttab est1 . using m7_r2_dot.csv, replace csv nodepvars label not nostar noobs

* 9. R3 Carbon R2 P1-1, P1-2, P2-1 locks
* P1-1: indicate() in estout tab & plain fixed, and trim-on-overflow in abbrev_fixed_text
eststo clear
eststo m_i1: quietly reg y v1 i.g
eststo m_i2: quietly reg y v1 v2
esttab m_i1 m_i2 using m7_r3_ind_def.txt, replace indicate("  Quoted FE  = *.g" "Longer Controls Label = v2") stats(N, labels("VeryLongObsLabel")) not nostar
esttab m_i1 m_i2 using m7_r3_ind_noab.txt, replace noabbrev indicate("  Quoted FE  = *.g" "Longer Controls Label = v2") stats(N, labels("VeryLongObsLabel")) not nostar
esttab m_i1 m_i2 using m7_r3_ind_q20.txt, replace varwidth(20) indicate("  Quoted FE  " = *.g) not nostar noobs
esttab m_i1 m_i2 using m7_r3_ind_pl.txt, replace plain indicate("G FE" = *.g) noobs
esttab m_i1 m_i2 using m7_r3_ind_plq.txt, replace plain indicate("  Quoted FE  " = *.g) noobs
esttab m_i1 m_i2 using m7_r3_ind_plqna.txt, replace plain noabbrev indicate("  Quoted FE  " = *.g) noobs
estout m_i1 m_i2 using m7_r3_eo_ind.txt, replace indicate("  Quoted FE  = *.g" "Longer Controls Label = v2")
estout m_i1 m_i2 using m7_r3_eo_ind16.txt, replace varwidth(16) indicate("  Quoted FE  " = *.g)
estout m_i1 m_i2 using m7_r3_eo_ind12ab.txt, replace varwidth(12) abbrev indicate("Longer Controls Label " = v2) stats(N, labels("VeryLongObsLabel"))

* P1-2: orig_name across Model::unstacked + !span_headers number/title/eq rows with cpm > 1
esttab m_i1 m_i2 using m7_r3_swide_ns.tex, replace tex wide nodepvars label nostar noobs
esttab m_i1 m_i2 using m7_r3_swide_st.tex, replace tex wide nodepvars label noobs
eststo clear
eststo su1: quietly sureg (y v1 v2) (y2 v1 v3)
eststo su2: quietly sureg (y v1 v3) (y2 v1 v2)
quietly sureg (y v1 v2) (y2 v1 v3)
esttab su1 . using m7_r3_und_nt.tex, replace tex unstack nodepvars label not nostar noobs
esttab su1 . using m7_r3_und_nt.rtf, replace rtf unstack nodepvars label not nostar noobs
esttab su1 su2 using m7_r3_uwide_ns.tex, replace tex unstack wide nodepvars label nostar noobs
esttab su1 su2 using m7_r3_uwide_st.tex, replace tex unstack wide nodepvars label noobs

* P2-1: positive abbrev in render_tex + non-coef stubs across fixed/estout/tex
gen double verylongvar_ab1 = v1
label variable verylongvar_ab1 "VeryLongPrefixPart.var123456"
gen double verylongdepvar1 = y
gen double verylongdepvar2 = y2
eststo clear
eststo ma1: quietly reg verylongdepvar1 verylongvar_ab1 v2
eststo ma2: quietly reg verylongdepvar1 verylongvar_ab1 v3
esttab ma1 ma2 using m7_r3_tex_ab.tex, replace tex abbrev indicate("Longer Controls Label " = v2) stats(N, labels("VeryLongObsLabel")) not nostar
esttab ma1 ma2 using m7_r3_tex_lab_ab.tex, replace tex label abbrev not nostar noobs
estout ma1 ma2 using m7_r3_eo_tex_ab.tex, replace style(tex) abbrev stats(N, labels("VeryLongObsLabel"))
estout ma1 ma2 using m7_r3_eo_tex_lab.tex, replace style(tex) label
estout ma1 ma2 using m7_r3_eo_tex_lab_ab.tex, replace style(tex) label abbrev
esttab ma1 using m7_r3_lc_ar2.txt, replace label compress ar2 not nostar
esttab ma1 using m7_r3_lc_ar2.tex, replace tex label compress ar2 abbrev not nostar
eststo clear
eststo sl1: quietly sureg (verylongdepvar1 v1) (verylongdepvar2 v2)
esttab sl1 using m7_r3_eq_fix.txt, replace not nostar noobs
esttab sl1 using m7_r3_eq_tex_ab.tex, replace tex abbrev not nostar noobs
estout sl1 using m7_r3_eq_eo_ab.txt, replace varwidth(12) abbrev
esttab sl1 using m7_r3_uab.tex, replace tex unstack abbrev not nostar noobs
esttab sl1 using m7_r3_und_ab.tex, replace tex unstack nodepvars abbrev not nostar noobs

* 10. R4 Carbon R3 P1-1, P2-1, P2-2, P3-1 locks
* P1-1: spanned \multicolumn abbrev width (with col_star_w & sep.len()) + pad-before-esc
eststo clear
eststo sp1: quietly reg y v1
eststo sp2: quietly reg y v1 v2
eststo sp3: quietly reg y v1 v2 v3
esttab sp1 sp2 sp3 using m7_r4_sp_star.tex, replace tex abbrev mtitles("T_Len20_123456789012" "T_Len21_1234567890123" "T_Len22_12345678901234") noobs
esttab sp1 sp2 using m7_r4_sp_sl1.tex, replace tex abbrev starlevels(* 0.05) mtitles("T_Len13_12345" "T_Len14_123456") noobs
esttab sp1 using m7_r4_sp_wc.tex, replace tex wide compress abbrev mtitles("T_Len28_12345678901234567890") noobs
eststo su_b_1: quietly sureg (y v1) (y2 v2)
eststo su_b_2: quietly sureg (y v1 v2) (y2 v2 v3)
esttab su_b_1 using m7_r4_sp_uc.tex, replace tex unstack compress abbrev starlevels(* 0.05) mtitles("T_Len21_1234567890123") noobs
esttab su_b_1 using m7_r4_sp_del.tex, replace tex unstack nostar abbrev delimiter(" & ") mtitles("T_Len27_1234567890123456789") noobs
esttab su_b_1 su_b_2 using m7_r4_sp_us.tex, replace tex unstack mtitles("Custom_1") not nostar noobs

* P2-1: dataset-unique abname in estout tab eq headers, under label, and varwidth < 5 floor
gen double Gemiddeldewinstalpha = v1 + 0.1 * v2
gen double Gemiddeldewinstomega = v2 + 0.1 * v3
eststo csur: quietly sureg (Gemiddeldewinstalpha v1) (Gemiddeldewinstomega v2)
estout csur using m7_r4_col_eo.txt, replace varwidth(12) abbrev
eststo cm: quietly reg y Gemiddeldewinstalpha Gemiddeldewinstomega
esttab cm using m7_r4_col_lab.txt, replace label abbrev varwidth(12) not nostar noobs
esttab cm using m7_r4_col_lab.tex, replace tex label abbrev varwidth(12) not nostar noobs
esttab cm using m7_r4_col_vw2.txt, replace varwidth(2) abbrev not nostar noobs
esttab cm using m7_r4_col_vw4.txt, replace varwidth(4) abbrev not nostar noobs

* P2-2: emit_refcat pad-before-esc + tex plain numbers [unstack] wide
esttab sp1 sp2 using m7_r4_rc_us.tex, replace tex abbrev refcat(v1 "rc_short", label("Ref.")) not nostar noobs
esttab sp1 sp2 using m7_r4_pl_wn.tex, replace tex plain numbers wide noobs
esttab su_b_1 su_b_2 using m7_r4_pl_uwn.tex, replace tex plain numbers unstack wide noobs

* P3-1: render_tex compress label_w = 10 without label
esttab cm using m7_r4_cmp_tex.tex, replace tex compress abbrev not nostar noobs

* 11. R5 Carbon R4 P1-1, P2-1, P2-2, P3-1 locks
* P1-1: varwidth(0) / modelwidth(0) disables abbreviation
esttab cm using m7_r5_vw0_tab.txt, replace varwidth(0) not nostar noobs
estout cm using m7_r5_vw0_eo.txt, replace style(fixed) varwidth(0)
esttab cm using m7_r5_vw0_lab.txt, replace label varwidth(0) not nostar noobs
esttab cm using m7_r5_vw0_tex.tex, replace tex varwidth(0) abbrev not nostar noobs
esttab cm using m7_r5_mw0_tex.tex, replace tex modelwidth(0) abbrev mtitles("Gemiddeldewinstalpha") not nostar noobs

* P2-1: dataset-unique abname after .trim() and after . operator prefixes
xtset pid tt
eststo c_lag: quietly reg y L.Gemiddeldewinstalpha L.Gemiddeldewinstomega
esttab c_lag using m7_r5_lag_w12.txt, replace varwidth(12) abbrev not nostar noobs
esttab c_lag using m7_r5_lag_w4.txt, replace varwidth(4) abbrev not nostar noobs
gen byte Gemiddeldewinstalpha_g = mod(_n, 3)
gen byte Gemiddeldewinstomega_g = mod(_n + 1, 3)
eststo c_fac: quietly reg y i.Gemiddeldewinstalpha_g i.Gemiddeldewinstomega_g
esttab c_fac using m7_r5_fac_w14.txt, replace varwidth(14) abbrev not nostar noobs
esttab c_fac using m7_r5_fac_w4.txt, replace varwidth(4) abbrev not nostar noobs
esttab cm using m7_r5_ind_trim.txt, replace indicate("Gemiddeldewinstalpha = Gemiddeldewinstomega") varwidth(12) not nostar noobs
esttab cm using m7_r5_dot_var.txt, replace varlabels(Gemiddeldewinstalpha "VeryLongPrefix.Gemiddeldewinstalpha" Gemiddeldewinstomega ".Gemiddeldewinstomega") varwidth(14) not nostar noobs

* P2-2 & P3-1: tex plain header spanning + mlabels + refcat/indicate/collabels/dropped pad-before-esc
esttab sp1 sp2 using m7_r5_pl_dv_w.tex, replace tex plain numbers depvars wide noobs
esttab sp1 sp2 using m7_r5_pl_mt_w.tex, replace tex plain numbers mtitles("M_1" "M_2") wide noobs
esttab su_b_1 su_b_2 using m7_r5_pl_udv_w.tex, replace tex plain numbers unstack depvars wide noobs
esttab sp1 sp2 using m7_r5_ml_w.tex, replace tex mlabels("A" "B") wide noobs
esttab sp1 sp2 using m7_r5_rc_cell.tex, replace tex refcat(v1 "rc_short", label("Ref_1")) not nostar noobs
eststo m_om1: quietly reg y v1 o.v2
eststo m_om2: quietly reg y v1 v2
esttab m_om1 m_om2 using m7_r5_p3_cells.tex, replace tex indicate("Ind_1" = v1, labels("Yes_1" "No_0")) collabels("b_1" "se_1") dropped("om_1") wide noobs

file open fh using w2j_m7_done.ok, write replace
file write fh "ok" _n
file close fh
"#;

    let exact_files: &[&str] = &[
        // 1. abbrev / noabbrev & dot-separator abbrev_fixed_text
        "m7_ab_w12.txt",
        "m7_ab_w20.txt",
        "m7_ab_w28.txt",
        "m7_ab_w32.txt",
        "m7_ab_w35.txt",
        "m7_noab_w20.txt",
        "m7_eo_ab.txt",
        "m7_eo_noab.txt",
        "m7_eo_noab_ab.txt",
        // 2. nodepvars + label + plain + eststo title + notitles
        "m7_nd_nolab.txt",
        "m7_nd_lab.txt",
        "m7_nd_lab.tex",
        "m7_nd_lab.rtf",
        "m7_nd_lab.csv",
        "m7_pl_lab.txt",
        "m7_pl_lab_cmp.txt",
        "m7_pl_lab_dep.txt",
        "m7_pl_lab_dep.tex",
        "m7_pl_lab_dep.rtf",
        "m7_pl_lab_dep.csv",
        "m7_eo_lab.txt",
        "m7_eo_lab_nt.txt",
        "m7_ep_nd_lab.txt",
        "m7_ep_nd_lab.tex",
        "m7_ep_nd_lab.rtf",
        "m7_ep_nd_lab.csv",
        // 3. TeX alignment() with multi-column cells()
        "m7_al_def.tex",
        "m7_al_d.tex",
        "m7_al_r.tex",
        "m7_al_c.tex",
        "m7_al_lr.tex",
        // 4. indicate() trailing whitespace
        "m7_ind_sp.tex",
        "m7_ind_nosp.tex",
        "m7_ind_sp.rtf",
        "m7_ind_qsp.rtf",
        "m7_ind_sp.csv",
        // 5. refcat() per-model applicability
        "m7_rc.txt",
        "m7_rc_below.txt",
        "m7_rc_tab.txt",
        "m7_rc.csv",
        "m7_rc_pl.txt",
        "m7_rc.tex",
        "m7_rc_below.tex",
        "m7_rc.rtf",
        "m7_rc_multi.tex",
        "m7_eo_rc.txt",
        // 6. duplicate omitted regressor alignment
        "m7_dup_diff.txt",
        "m7_dup_diff.tex",
        "m7_dup_diff.rtf",
        "m7_dup_diff.csv",
        "m7_dup_ord.tex",
        "m7_dup_keep.txt",
        "m7_dup_3m.txt",
        "m7_dup_3m.tex",
        "m7_dup_seq.txt",
        "m7_dup_sureg.txt",
        "m7_dup_sureg.tex",
        "m7_dup_sureg.rtf",
        // 7. aic / bic missing-ll "."
        "m7_aic.txt",
        "m7_aic.tex",
        "m7_aic.rtf",
        "m7_aic.csv",
        "m7_aic_st.txt",
        "m7_aic_st.tex",
        "m7_aic_st.rtf",
        "m7_aic_st.csv",
        // 8. Further cases
        "m7_eo_t1.txt",
        "m7_eo_t2.txt",
        "m7_eo_t3.txt",
        "m7_r2_rcu1.tex",
        "m7_r2_rcu1.rtf",
        "m7_r2_rcu2.txt",
        "m7_r2_rcu2.tex",
        "m7_r2_rcu2.rtf",
        "m7_r2_rcno.txt",
        "m7_r2_rcno.tex",
        "m7_r2_rcno.rtf",
        "m7_r2_iqsp.txt",
        "m7_r2_iqsp.csv",
        "m7_r2_iqld.txt",
        "m7_r2_iqld.csv",
        "m7_r2_iqld.tex",
        "m7_r2_iqld.rtf",
        "m7_r2_iunq.csv",
        "m7_r2_dsb.txt",
        "m7_r2_dsb.tex",
        "m7_r2_dsb.rtf",
        "m7_r2_dsx.txt",
        "m7_r2_dsx.tex",
        "m7_r2_dsx.rtf",
        "m7_r2_unnd.tex",
        "m7_r2_unpl.tex",
        "m7_r2_unmt.tex",
        "m7_r2_dot.txt",
        "m7_r2_dot.csv",
        // 9. Further cases
        "m7_r3_ind_def.txt",
        "m7_r3_ind_noab.txt",
        "m7_r3_ind_q20.txt",
        "m7_r3_ind_pl.txt",
        "m7_r3_ind_plq.txt",
        "m7_r3_ind_plqna.txt",
        "m7_r3_eo_ind.txt",
        "m7_r3_eo_ind16.txt",
        "m7_r3_eo_ind12ab.txt",
        "m7_r3_und_nt.tex",
        "m7_r3_und_nt.rtf",
        "m7_r3_uwide_ns.tex",
        "m7_r3_uwide_st.tex",
        "m7_r3_swide_ns.tex",
        "m7_r3_swide_st.tex",
        "m7_r3_tex_ab.tex",
        "m7_r3_tex_lab_ab.tex",
        "m7_r3_eo_tex_ab.tex",
        "m7_r3_eo_tex_lab.tex",
        "m7_r3_eo_tex_lab_ab.tex",
        "m7_r3_lc_ar2.txt",
        "m7_r3_lc_ar2.tex",
        "m7_r3_eq_fix.txt",
        "m7_r3_eq_tex_ab.tex",
        "m7_r3_eq_eo_ab.txt",
        "m7_r3_uab.tex",
        "m7_r3_und_ab.tex",
        // 10. Further cases
        "m7_r4_sp_star.tex",
        "m7_r4_sp_sl1.tex",
        "m7_r4_sp_wc.tex",
        "m7_r4_sp_uc.tex",
        "m7_r4_sp_del.tex",
        "m7_r4_sp_us.tex",
        "m7_r4_col_eo.txt",
        "m7_r4_col_lab.txt",
        "m7_r4_col_lab.tex",
        "m7_r4_col_vw2.txt",
        "m7_r4_col_vw4.txt",
        "m7_r4_rc_us.tex",
        "m7_r4_pl_wn.tex",
        "m7_r4_pl_uwn.tex",
        "m7_r4_cmp_tex.tex",
        // 11. Further cases
        "m7_r5_vw0_tab.txt",
        "m7_r5_vw0_eo.txt",
        "m7_r5_vw0_lab.txt",
        "m7_r5_vw0_tex.tex",
        "m7_r5_mw0_tex.tex",
        "m7_r5_lag_w12.txt",
        "m7_r5_lag_w4.txt",
        "m7_r5_fac_w14.txt",
        "m7_r5_fac_w4.txt",
        "m7_r5_ind_trim.txt",
        "m7_r5_dot_var.txt",
        "m7_r5_pl_dv_w.tex",
        "m7_r5_pl_mt_w.tex",
        "m7_r5_pl_udv_w.tex",
        "m7_r5_ml_w.tex",
        "m7_r5_rc_cell.tex",
        "m7_r5_p3_cells.tex",
    ];

    assert_exact_files("m7", script, exact_files);
}

/// Clean-room synthetic differential parity tests:
/// 1. `outreg, varlabels` labels `_cons` as `Constant` (RTF & TeX) and preserves exact
///    constant-footer alignment across same-label, mixed-label, 3-step, `nocons`, `append`, and
///    parallel multi-block `replay() merge()` chains.
/// 2. `outreg` / `frmttable` `landscape` orientation is strictly call-level in both RTF
///    (`\paperw15840\paperh12240\lndscpsxn`) and TeX
///    (`\documentclass[landscape]{article}\pagestyle{empty}\setlength{\pdfpagewidth}{11in}\setlength{\pdfpageheight}{8.5in}\begin{document}`).
/// 3. `outreg2, e(all)` canonical scalar ordering for `nbreg, vce(robust)`.
/// 4. `esttab` `dropped()` respects `noomitted` / `nobaselevels` suppression in TeX, RTF, TXT,
///    and CSV (single-model and multi-model tables).
/// 5. `esttab` / `estout` `modelwidth(0)` zeros star padding and spanned header abbreviation width
///    in TeX, fixed-text, plain, `wide`, `unstack`, `abbrev`, and `matrix() mgroups()`.
#[test]
fn wave2j_m8_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 100
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen double x3 = sin(_n * 1.1) + 0.2 * cos(_n * 2.3)
gen double x4 = cos(_n * 1.3) - 0.2 * sin(_n * 0.9)
gen double x_cons_lbl = cos(_n * 1.9) + 0.25 * sin(_n * 0.6)
gen double x_col = cond(_n <= 50, x1, x2)
gen byte g = mod(_n, 3)
gen double zero = 0
gen double y = 2.0 + 4.5*x1 - 0.4*x2 + 0.3*x3 + 0.2*x4 + 0.2*g + 0.3*sin(_n * 2.9)
gen double y2 = 1.0 - 0.5*x1 + 0.8*x2 + 0.4*cos(_n * 3.1)

label variable x1 "Very Long Variable One"
label variable x2 "Var Two"
label variable x3 "Var Three"
label variable x4 "Var Four"
label variable x_cons_lbl "Constant"
label variable y "VeryLongDependentTitleName"

* 1. outreg varlabels Constant label + depvar label + merge / append / replay
quietly reg y x1 x2
outreg using m8_or_vl.doc, replace varlabels
outreg using m8_or_vl.tex, replace tex varlabels
outreg using m8_or_vl_ct.doc, replace varlabels ctitles("", "Custom Col")
outreg using m8_or_vl_side.doc, replace varlabels nosubstat
outreg using m8_or_vl_rt.doc, replace varlabels rtitles("A" \ "" \ "B" \ "" \ "MyCons")

quietly reg y x1 x2
outreg using m8_or_vl_m.doc, replace varlabels
quietly reg y x1 x3
outreg using m8_or_vl_m.doc, merge varlabels

quietly reg y x1 x2
outreg using m8_or_vl_m.tex, replace tex varlabels
quietly reg y x1 x3
outreg using m8_or_vl_m.tex, merge tex varlabels

quietly reg y x1 x2
outreg using m8_or_vl_mix1.doc, replace varlabels
quietly reg y x1 x3
outreg using m8_or_vl_mix1.doc, merge

quietly reg y x1 x2
outreg using m8_or_vl_mix2.doc, replace
quietly reg y x1 x3
outreg using m8_or_vl_mix2.doc, merge varlabels

quietly reg y x1 x2
outreg using m8_or_vl_m3a.doc, replace varlabels
quietly reg y x1 x3
outreg using m8_or_vl_m3a.doc, merge
quietly reg y x1 x4
outreg using m8_or_vl_m3a.doc, merge varlabels

quietly reg y x1 x2
outreg using m8_or_vl_m3b.doc, replace varlabels
quietly reg y x1 x3
outreg using m8_or_vl_m3b.doc, merge
quietly reg y x1 x4
outreg using m8_or_vl_m3b.doc, merge

quietly reg y x1 x2
outreg using m8_or_vl_m3c.doc, replace
quietly reg y x1 x3
outreg using m8_or_vl_m3c.doc, merge varlabels
quietly reg y x1 x4
outreg using m8_or_vl_m3c.doc, merge varlabels

quietly reg y x1 x2, nocons
outreg using m8_or_vl_nc2.doc, replace varlabels
quietly reg y x1 x3, nocons
outreg using m8_or_vl_nc2.doc, merge varlabels

quietly reg y x1 x2, nocons
outreg using m8_or_vl_nc2.tex, replace tex varlabels
quietly reg y x1 x3, nocons
outreg using m8_or_vl_nc2.tex, merge tex varlabels

quietly reg y x1 x2
outreg using m8_or_vl_app.doc, replace varlabels
quietly reg y x1 x3
outreg using m8_or_vl_app.doc, append varlabels

quietly reg y x1 x2
outreg, varlabels store(m8_pa)
quietly reg y x1 x3
outreg, varlabels append(m8_pa)
quietly reg y x1 x2
outreg, varlabels store(m8_pb)
quietly reg y x1 x3
outreg, varlabels append(m8_pb)
outreg using m8_or_vl_par.doc, replay(m8_pa) merge(m8_pb) replace

* 1b. Carbon R1 P1-1: per-row _cons provenance vs literal "Constant" / "_cons" labels & frmttable
quietly reg y x1 x2
outreg using m8_p1_reg_rt.tex, replace tex rtitles("A" \ "" \ "Constant" \ "" \ "_cons")
quietly reg y x1 x3
outreg using m8_p1_reg_rt.tex, merge tex

quietly reg y x1
outreg using m8_p1_drop_reg.tex, replace tex varlabels
quietly reg y x1 x_cons_lbl
outreg using m8_p1_drop_reg.tex, merge tex varlabels

quietly reg y x1 x2
outreg using m8_p1_rt_int.tex, replace tex rtitles("A" \ "" \ "Constant" \ "" \ "Intercept")
quietly reg y x1 x3
outreg using m8_p1_rt_int.tex, merge tex varlabels

quietly reg y x1 x2
outreg using m8_p1_rt_my.tex, replace tex rtitles("A" \ "" \ "B" \ "" \ "MyCons")
quietly reg y x1 x3
outreg using m8_p1_rt_my.tex, merge tex rtitles("A" \ "" \ "C" \ "" \ "MyCons")

matrix MF1 = (1.11, 0.22 \ 9.99, 0.33)
matrix rownames MF1 = "Var Two" "Constant"
quietly reg y x1 x2
outreg using m8_p1_or_ft.doc, replace varlabels
frmttable using m8_p1_or_ft.doc, statmat(MF1) substat(1) merge

matrix MF2 = (1.11, 0.22 \ 9.99, 0.33)
matrix rownames MF2 = x2 _cons
quietly reg y x1 x2
outreg using m8_p1_or_ftc.tex, replace tex
frmttable using m8_p1_or_ftc.tex, statmat(MF2) substat(1) merge tex

* 2. outreg & frmttable call-level landscape (RTF & TeX)
quietly reg y x1 x2
outreg using m8_ls_or.doc, replace varlabels landscape
outreg using m8_ls_or.tex, replace tex varlabels landscape
outreg using m8_ls_or_frag.tex, replace tex fragment landscape

quietly reg y x1 x2
outreg using m8_ls_m1.doc, replace landscape
quietly reg y x1 x3
outreg using m8_ls_m1.doc, merge

quietly reg y x1 x2
outreg using m8_ls_m1.tex, replace tex landscape
quietly reg y x1 x3
outreg using m8_ls_m1.tex, merge tex

quietly reg y x1 x2
outreg using m8_ls_m2.doc, replace
quietly reg y x1 x3
outreg using m8_ls_m2.doc, merge landscape

quietly reg y x1 x2
outreg using m8_ls_m2.tex, replace tex
quietly reg y x1 x3
outreg using m8_ls_m2.tex, merge tex landscape

quietly reg y x1 x2
outreg using m8_ls_a1.doc, replace landscape
quietly reg y x1 x3
outreg using m8_ls_a1.doc, append

quietly reg y x1 x2
outreg using m8_ls_a2.doc, replace
quietly reg y x1 x3
outreg using m8_ls_a2.doc, append landscape

quietly reg y x1 x2
outreg, store(m8_tls) landscape
outreg using m8_ls_r1.doc, replay(m8_tls) replace
outreg using m8_ls_r2.doc, replay(m8_tls) replace landscape

matrix M8 = (1.25, 2.5 \ 3.75, 4.0)
matrix rownames M8 = alpha beta
frmttable using m8_ls_ft.doc, statmat(M8) replace landscape
frmttable using m8_ls_ft.tex, statmat(M8) replace tex landscape
frmttable using m8_ls_ftm1.doc, statmat(M8) replace landscape
frmttable using m8_ls_ftm1.doc, statmat(M8) merge
frmttable using m8_ls_ftm2.doc, statmat(M8) replace
frmttable using m8_ls_ftm2.doc, statmat(M8) merge landscape
frmttable, statmat(M8) store(m8_fls) landscape
frmttable using m8_ls_ftr1.doc, replay(m8_fls) replace
frmttable using m8_ls_ftr2.doc, replay(m8_fls) replace landscape

* 3. esttab dropped() + noomitted / nobaselevels (TeX, RTF, TXT, CSV)
eststo clear
eststo d1: quietly reg y x1 zero i.g
eststo d2: quietly reg y x1 x2 i.g
esttab d1 using m8_drop_all.tex, replace tex dropped("Ref.")
esttab d1 using m8_drop_noom.tex, replace tex dropped("Ref.") noomitted
esttab d1 using m8_drop_nobase.tex, replace tex dropped("Ref.") nobaselevels
esttab d1 using m8_drop_both.tex, replace tex dropped("Ref.") noomitted nobaselevels
esttab d1 d2 using m8_drop_2m.tex, replace tex dropped("Ref.") noomitted
esttab d1 using m8_drop_all.rtf, replace rtf dropped("Ref.")
esttab d1 using m8_drop_noom.rtf, replace rtf dropped("Ref.") noomitted
esttab d1 using m8_drop_nobase.rtf, replace rtf dropped("Ref.") nobaselevels
esttab d1 d2 using m8_drop_2m.rtf, replace rtf dropped("Ref.") noomitted
esttab d1 using m8_drop_noom.txt, replace dropped("Ref.") noomitted
esttab d1 using m8_drop_nobase.txt, replace dropped("Ref.") nobaselevels
esttab d1 using m8_drop_noom.csv, replace csv dropped("Ref.") noomitted
esttab d1 using m8_drop_nobase.csv, replace csv dropped("Ref.") nobaselevels

* 3b. Carbon R1 P1-2: asymmetric multi-model noomitted / nobaselevels (both model orders, TeX/RTF/TXT/CSV)
eststo clear
eststo a1: quietly reg y x1 x_col zero i.g if _n <= 50
eststo a2: quietly reg y x1 x_col ib1.g
esttab a1 a2 using m8_as_noom_12.tex, replace tex dropped("Ref.") noomitted
esttab a2 a1 using m8_as_noom_21.tex, replace tex dropped("Ref.") noomitted
esttab a1 a2 using m8_as_nob_12.tex, replace tex dropped("Ref.") nobaselevels
esttab a2 a1 using m8_as_nob_21.tex, replace tex dropped("Ref.") nobaselevels
esttab a1 a2 using m8_as_both_12.tex, replace tex dropped("Ref.") noomitted nobaselevels
esttab a2 a1 using m8_as_both_21.tex, replace tex dropped("Ref.") noomitted nobaselevels
esttab a1 a2 using m8_as_noom_12.rtf, replace rtf dropped("Ref.") noomitted
esttab a2 a1 using m8_as_noom_21.rtf, replace rtf dropped("Ref.") noomitted
esttab a1 a2 using m8_as_nob_12.rtf, replace rtf dropped("Ref.") nobaselevels
esttab a2 a1 using m8_as_nob_21.rtf, replace rtf dropped("Ref.") nobaselevels
esttab a1 a2 using m8_as_noom_12.txt, replace dropped("Ref.") noomitted
esttab a1 a2 using m8_as_nob_12.txt, replace dropped("Ref.") nobaselevels
esttab a1 a2 using m8_as_ind.tex, replace tex noomitted indicate("C = x_col")
esttab a1 a2 using m8_as_ref.tex, replace tex noomitted refcat(x_col "RefCol", nolabel)

* 4. esttab / estout modelwidth(0) across TeX, fixed-text, plain, wide, unstack, abbrev, matrix
eststo clear
eststo m1: quietly reg y x1 x2
eststo m2: quietly reg y x1 x2 x3
eststo su1: quietly sureg (y x1 x2) (y2 x1 x2)

esttab m1 m2 using m8_mw0_t_ab.tex, replace tex abbrev modelwidth(0) mtitles("LongModelTitleOne" "LongModelTitleTwo")
esttab m1 m2 using m8_mw0_t_ns.tex, replace tex nostar abbrev modelwidth(0) mtitles("LongModelTitleOne" "LongModelTitleTwo")
esttab m1 m2 using m8_mw0_t_w.tex, replace tex wide abbrev modelwidth(0) mtitles("LongModelTitleOne" "LongModelTitleTwo")
esttab su1 using m8_mw0_t_un.tex, replace tex unstack abbrev modelwidth(0) mtitles("LongModelTitleOne")
esttab m1 m2 using m8_mw0_t_nd.tex, replace tex nodepvars abbrev modelwidth(0)
esttab m1 m2 using m8_mw0_t_pl.tex, replace tex plain abbrev modelwidth(0)
esttab m1 m2 using m8_mw0_t_eo.tex, replace tex style(tex) cells("b(star)") abbrev modelwidth(0)
esttab matrix(M8) using m8_mw0_t_mat.tex, replace tex abbrev modelwidth(0) mgroups("LongMatrixGroupHeader", pattern(1 0))

esttab m1 m2 using m8_mw0_f_def.txt, replace modelwidth(0)
esttab m1 m2 using m8_mw0_f_ab.txt, replace label abbrev modelwidth(0)
esttab m1 m2 using m8_mw0_f_mt.txt, replace abbrev modelwidth(0) mtitles("LongModelTitleOne" "LongModelTitleTwo")
esttab m1 m2 using m8_mw0_f_w.txt, replace wide abbrev modelwidth(0)
esttab su1 using m8_mw0_f_un.txt, replace unstack abbrev modelwidth(0)
esttab m1 m2 using m8_mw0_f_nd.txt, replace nodepvars abbrev modelwidth(0)
esttab m1 m2 using m8_mw0_f_pl.txt, replace plain cells("b(star)") abbrev modelwidth(0)
estout m1 m2 using m8_mw0_f_eo.txt, replace cells("b(star)") style(fixed) abbrev modelwidth(0)

file open _w2jm8done using "w2j_m8_done.ok", write replace
file write _w2jm8done "ok" _n
file close _w2jm8done
"#;

    let exact_files: &[&str] = &[
        // 1. outreg varlabels Constant + merges
        "m8_or_vl.doc",
        "m8_or_vl.tex",
        "m8_or_vl_ct.doc",
        "m8_or_vl_side.doc",
        "m8_or_vl_rt.doc",
        "m8_or_vl_m.doc",
        "m8_or_vl_m.tex",
        "m8_or_vl_mix1.doc",
        "m8_or_vl_mix2.doc",
        "m8_or_vl_m3a.doc",
        "m8_or_vl_m3b.doc",
        "m8_or_vl_m3c.doc",
        "m8_or_vl_nc2.doc",
        "m8_or_vl_nc2.tex",
        "m8_or_vl_app.doc",
        "m8_or_vl_par.doc",
        "m8_p1_reg_rt.tex",
        "m8_p1_drop_reg.tex",
        "m8_p1_rt_int.tex",
        "m8_p1_rt_my.tex",
        "m8_p1_or_ft.doc",
        "m8_p1_or_ftc.tex",
        // 2. outreg & frmttable call-level landscape
        "m8_ls_or.doc",
        "m8_ls_or.tex",
        "m8_ls_or_frag.tex",
        "m8_ls_m1.doc",
        "m8_ls_m1.tex",
        "m8_ls_m2.doc",
        "m8_ls_m2.tex",
        "m8_ls_a1.doc",
        "m8_ls_a2.doc",
        "m8_ls_r1.doc",
        "m8_ls_r2.doc",
        "m8_ls_ft.doc",
        "m8_ls_ft.tex",
        "m8_ls_ftm1.doc",
        "m8_ls_ftm2.doc",
        "m8_ls_ftr1.doc",
        "m8_ls_ftr2.doc",
        // 3. esttab dropped() + noomitted / nobaselevels
        "m8_drop_all.tex",
        "m8_drop_noom.tex",
        "m8_drop_nobase.tex",
        "m8_drop_both.tex",
        "m8_drop_2m.tex",
        "m8_drop_all.rtf",
        "m8_drop_noom.rtf",
        "m8_drop_nobase.rtf",
        "m8_drop_2m.rtf",
        "m8_drop_noom.txt",
        "m8_drop_nobase.txt",
        "m8_drop_noom.csv",
        "m8_drop_nobase.csv",
        "m8_as_noom_12.tex",
        "m8_as_noom_21.tex",
        "m8_as_nob_12.tex",
        "m8_as_nob_21.tex",
        "m8_as_both_12.tex",
        "m8_as_both_21.tex",
        "m8_as_noom_12.rtf",
        "m8_as_noom_21.rtf",
        "m8_as_nob_12.rtf",
        "m8_as_nob_21.rtf",
        "m8_as_noom_12.txt",
        "m8_as_nob_12.txt",
        "m8_as_ind.tex",
        "m8_as_ref.tex",
        // 4. esttab / estout modelwidth(0)
        "m8_mw0_t_ab.tex",
        "m8_mw0_t_ns.tex",
        "m8_mw0_t_w.tex",
        "m8_mw0_t_un.tex",
        "m8_mw0_t_nd.tex",
        "m8_mw0_t_pl.tex",
        "m8_mw0_t_eo.tex",
        "m8_mw0_t_mat.tex",
        "m8_mw0_f_def.txt",
        "m8_mw0_f_ab.txt",
        "m8_mw0_f_mt.txt",
        "m8_mw0_f_w.txt",
        "m8_mw0_f_un.txt",
        "m8_mw0_f_nd.txt",
        "m8_mw0_f_pl.txt",
        "m8_mw0_f_eo.txt",
    ];

    assert_exact_files("m8", script, exact_files);
}

/// Clean-room synthetic differential parity tests:
/// 1. `outreg` & `frmttable` `ctitles(...)` leading row-title column headers (`rtitle_headers`)
///    in RTF & TeX, including single-element `ctitles("Header")`, `nosubstat`, `plain`, `merge`
///    and `append` retention, `replay` override, multi-column `rtitles` TeX, and untitled tables.
/// 2. `esttab, onecell`: preserve blank sub-slots when joining (`"Ref. "`, `" "`), right-align
///    TeX `onecell` cells in `num_w` + `col_star_w` across `modelwidth(0)` & default widths, and
///    ignore `onecell` when explicit `cells(...)` is supplied.
/// 3. `esttab, mlabels(, notitles)` and `mlabels(,)`: switch model headers to stored model names
///    unless `depvars` is also requested inside `mlabels(...)` across TXT, TeX, and RTF.
#[test]
fn wave2j_m9_table_export_parity() {
    let script = r#"
clear all
set more off
set obs 100
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen double x3 = sin(_n * 1.1) + 0.2 * cos(_n * 2.3)
gen double zero = 0
gen byte g = mod(_n, 3)
gen byte grp = (_n > 50)
gen double y = 2.0 + 4.5*x1 - 0.4*x2 + 0.2*g + 0.3*sin(_n * 2.9)

* 1. outreg & frmttable ctitles row-title column headers (RTF & TeX)
quietly reg y x1 x2
outreg using m9_ct0_s.doc, replace ctitles("(1)", "Col A")
outreg using m9_ct0_s.tex, replace tex ctitles("(1)", "Col A")
outreg using m9_ct0_pl.tex, replace tex plain ctitles("(1)", "Col A")
outreg using m9_ct0_1el.doc, replace ctitles("OnlyCol0")
outreg using m9_ct0_1el.tex, replace tex ctitles("OnlyCol0")
outreg using m9_ct0_ns.doc, replace nosubstat ctitles("Hdr0", "Coef", "SE")

quietly reg y x1 x2
outreg using m9_ct0_m1.doc, replace ctitles("(1)", "Col A")
quietly reg y x1 x3
outreg using m9_ct0_m1.doc, merge ctitles("(2)", "Col B")

quietly reg y x1 x2
outreg using m9_ct0_m2.doc, replace ctitles("", "Col A")
quietly reg y x1 x3
outreg using m9_ct0_m2.doc, merge ctitles("Ignored", "Col B")

quietly reg y x1 x2
outreg using m9_ct0_app.doc, replace ctitles("(1)", "Col A")
quietly reg y x1 x3
outreg using m9_ct0_app.doc, append ctitles("(2)", "Col B")

quietly reg y x1 x2
outreg, store(m9_or1) ctitles("OldH", "Old1")
outreg using m9_ct0_rep.doc, replay(m9_or1) replace ctitles("NewH", "New1")
outreg using m9_ct0_rep.tex, replay(m9_or1) replace tex ctitles("NewH", "New1")
outreg using m9_ct0_rep1.doc, replay(m9_or1) replace ctitles("OnlyNew0")
outreg using m9_ct0_rep1.tex, replay(m9_or1) replace tex ctitles("OnlyNew0")

matrix M9 = (1.25, 2.5 \ 3.75, 4.0)
matrix rownames M9 = alpha beta
frmttable using m9_ft_ct0.doc, statmat(M9) replace ctitles("RowHdr", "C1", "C2")
frmttable using m9_ft_ct0.tex, statmat(M9) replace tex ctitles("RowHdr", "C1", "C2")
frmttable using m9_ft_ct2.doc, statmat(M9) replace ctitles("C1", "C2")
frmttable using m9_ft_ct2.tex, statmat(M9) replace tex ctitles("C1", "C2")
frmttable using m9_ft_ct0_m.doc, statmat(M9) replace ctitles("RowHdr1", "C1", "C2")
frmttable using m9_ft_ct0_m.doc, statmat(M9) merge ctitles("RowHdr2", "C3", "C4")
frmttable using m9_ft_ct0_ms.tex, statmat(M9) replace tex ctitles("RowHdr1", "C1", "C2")
frmttable using m9_ft_ct0_ms.tex, statmat(M9) merge tex ctitles("C3", "C4")
frmttable, statmat(M9) store(m9_ft1) ctitles("OldH", "Old1", "Old2")
frmttable using m9_ft_rep.doc, replay(m9_ft1) replace ctitles("NewH", "New1", "New2")
frmttable using m9_ft_rep.tex, replay(m9_ft1) replace tex ctitles("NewH", "New1", "New2")
frmttable using m9_ft_rep2.tex, replay(m9_ft1) replace tex ctitles("N0", "N1")
frmttable using m9_ft_2rt.tex, statmat(M9) replace tex rtitles("RowA", "S1" \ "RowB", "S2") ctitles("H1", "H2", "C1", "C2")
frmttable using m9_ft_2rt3.tex, statmat(M9) replace tex rtitles("RowA", "S1" \ "RowB", "S2") ctitles("H1", "C1", "C2")

matrix M9U = (1.25, 2.5 \ 3.75, 4.0)
frmttable using m9_ft_nort.doc, statmat(M9U) replace ctitles("C1", "C2")
frmttable using m9_ft_nort.tex, statmat(M9U) replace tex ctitles("C1", "C2")
frmttable using m9_ft_ua.tex, statmat(M9U) replace tex ctitles("C1", "C2")
frmttable using m9_ft_ua.tex, statmat(M9) append tex
frmttable using m9_ftu_ar3.tex, statmat(M9U) addrows("Tot", "5", "6.5") replace tex ctitles("H0", "C1", "C2")
frmttable using m9_ftu_ar2.tex, statmat(M9U) addrows("Tot", "5") replace tex ctitles("C1", "C2")

* 2. esttab onecell: sub-cell blank joining, TeX right-alignment, explicit cells() guard
eststo clear
eststo oc1: quietly reg y x1 zero i.g
eststo oc2: quietly reg y x1 x2 i.g
esttab oc1 oc2 using m9_oc_mw0.tex, replace tex onecell modelwidth(0)
esttab oc1 oc2 using m9_oc_mw0.txt, replace onecell modelwidth(0)
esttab oc1 oc2 using m9_oc_mw0_not.tex, replace tex onecell not modelwidth(0)
esttab oc1 oc2 using m9_oc_drop0.tex, replace tex onecell modelwidth(0) dropped("Ref.")
esttab oc1 oc2 using m9_oc_drop0.txt, replace onecell modelwidth(0) dropped("Ref.")
esttab oc1 oc2 using m9_oc_drop12.tex, replace tex onecell dropped("Ref.")
esttab oc1 oc2 using m9_oc_drop_u.tex, replace tex onecell dropped("Ref_1")
esttab oc1 oc2 using m9_oc_drop12.txt, replace onecell dropped("Ref.")
esttab oc1 oc2 using m9_oc_drop.csv, replace csv onecell dropped("Ref.")
esttab oc1 oc2 using m9_oc_drop.rtf, replace rtf onecell dropped("Ref.")
esttab oc1 oc2 using m9_oc_ns12.tex, replace tex onecell nostar dropped("Ref.")
esttab oc1 oc2 using m9_oc_ns0.tex, replace tex onecell nostar modelwidth(0) dropped("Ref.")
esttab oc1 oc2 using m9_oc_pl12.tex, replace tex onecell plain dropped("Ref.")
esttab oc1 oc2 using m9_oc_ns12.txt, replace onecell nostar dropped("Ref.")
esttab oc1 oc2 using m9_oc_ci12.tex, replace tex onecell ci
esttab oc1 oc2 using m9_oc_ci0.tex, replace tex onecell ci modelwidth(0)
esttab oc1 oc2 using m9_oc_sa12.tex, replace tex onecell staraux
esttab oc1 oc2 using m9_oc_sa0.tex, replace tex onecell staraux modelwidth(0)
esttab oc1 oc2 using m9_oc_sa12.txt, replace onecell staraux
esttab oc1 oc2 using m9_oc_sa0.txt, replace onecell staraux modelwidth(0)
esttab oc1 oc2 using m9_oc_sa_d12.txt, replace onecell staraux dropped("Ref.")
esttab oc1 oc2 using m9_oc_sa_d12.tex, replace tex onecell staraux dropped("Ref.")
esttab oc1 oc2 using m9_oc_bse.tex, replace tex onecell cells(b se)
esttab oc1 oc2 using m9_oc_bse.txt, replace onecell cells(b se)
esttab oc1 oc2 using m9_oc_bse_s.tex, replace tex onecell cells("b" "se")
esttab oc1 oc2 using m9_oc_bse_s.txt, replace onecell cells("b" "se")
esttab oc1 oc2 using m9_oc_3s12.tex, replace tex onecell cells("b(star fmt(2))" "se(par)" "p(par([ ]))")
esttab oc1 oc2 using m9_oc_3s12.txt, replace onecell cells("b(star fmt(2))" "se(par)" "p(par([ ]))")
esttab oc1 oc2 using m9_oc_3s.rtf, replace rtf onecell cells("b(star fmt(2))" "se(par)" "p(par([ ]))")

* 3. esttab mlabels(, notitles) & mlabels(,)
eststo clear
eststo, title("Title One"): quietly reg y x1 x2
eststo, title("Title Two"): quietly reg y x1
esttab using m9_ml_nt.txt, replace mlabels(, notitles)
esttab using m9_ml_nt_l.txt, replace label mlabels(, notitles)
esttab using m9_ml_nt_d.txt, replace depvars mlabels(, notitles)
esttab using m9_ml_nt_dd.txt, replace mlabels(, depvars notitles)
esttab using m9_ml_comma.txt, replace mlabels(,)
esttab using m9_ml_nt.tex, replace tex mlabels(, notitles)
esttab using m9_ml_nt_l.tex, replace tex label mlabels(, notitles)
esttab using m9_ml_nt_d.tex, replace tex depvars mlabels(, notitles)
esttab using m9_ml_nt_dd.tex, replace tex mlabels(, depvars notitles)
esttab using m9_ml_nt_w.tex, replace tex wide mlabels(, notitles)
esttab using m9_ml_nt.rtf, replace rtf mlabels(, notitles)
esttab using m9_ml_nt_l.rtf, replace rtf label mlabels(, notitles)
esttab using m9_ml_c.tex, replace tex mlabels(,)
esttab using m9_ml_c.rtf, replace rtf mlabels(,)
esttab using m9_ml_p_nt.txt, replace mlabels("A", notitles)
esttab using m9_ml_p_nt.tex, replace tex mlabels("A", notitles)
esttab using m9_ml_p_nt_l.txt, replace label mlabels("A", notitles)
esttab using m9_ml_p_nt_l.tex, replace tex label mlabels("A", notitles)
esttab using m9_ml_p_nt_l.rtf, replace rtf label mlabels("A", notitles)
esttab using m9_ml_nt_d_rev.txt, replace mlabels(, notitles depvars)
esttab using m9_ml_nt_d_rev.tex, replace tex mlabels(, notitles depvars)
label var y "Outcome Y"
esttab using m9_ml_ep.txt, replace mlabels()
esttab using m9_ml_ep.csv, replace csv mlabels()
esttab using m9_ml_ep.tex, replace tex mlabels()
esttab using m9_ml_ep.rtf, replace rtf mlabels()
esttab using m9_ml_epl.txt, replace label mlabels()
esttab using m9_ml_epl.csv, replace csv label mlabels()
esttab using m9_ml_epl.tex, replace tex label mlabels()
esttab using m9_ml_sp.txt, replace mlabels( )
esttab using m9_ml_sp.tex, replace tex mlabels( )
esttab using m9_ml_ord1.txt, replace mlabels(, notitles) depvars
esttab using m9_ml_ord1.tex, replace tex mlabels(, notitles) depvars
esttab using m9_ml_ord1c.txt, replace mlabels(,) depvars
esttab using m9_ml_ord1c.tex, replace tex mlabels(,) depvars
esttab using m9_ml_ord2.txt, replace mlabels(, depvars notitles) nodepvars
esttab using m9_ml_ord2.tex, replace tex mlabels(, depvars notitles) nodepvars
esttab using m9_ml_pso.txt, replace mlabels(, prefix("[") suffix("]"))
esttab using m9_ml_pso.csv, replace csv mlabels(, prefix("[") suffix("]"))
esttab using m9_ml_pso.tex, replace tex mlabels(, prefix("[") suffix("]"))
esttab using m9_ml_lhs.txt, replace mlabels(, lhs("L"))
esttab using m9_ml_lhs.csv, replace csv mlabels(, lhs("L"))

eststo clear
eststo, title("Group A"): quietly estpost ttest x1 x2, by(grp)
eststo, title("Group B"): quietly estpost ttest x1 x2, by(grp)
esttab using m9_ml_ep_nt.txt, replace mlabels(, notitles)

file open _w2jm9done using "w2j_m9_done.ok", write replace
file write _w2jm9done "ok" _n
file close _w2jm9done
"#;

    let exact_files: &[&str] = &[
        // 1. outreg & frmttable ctitles row-title column headers
        "m9_ct0_s.doc",
        "m9_ct0_s.tex",
        "m9_ct0_pl.tex",
        "m9_ct0_1el.doc",
        "m9_ct0_1el.tex",
        "m9_ct0_ns.doc",
        "m9_ct0_m1.doc",
        "m9_ct0_m2.doc",
        "m9_ct0_app.doc",
        "m9_ct0_rep.doc",
        "m9_ct0_rep.tex",
        "m9_ct0_rep1.doc",
        "m9_ct0_rep1.tex",
        "m9_ft_ct0.doc",
        "m9_ft_ct0.tex",
        "m9_ft_ct2.doc",
        "m9_ft_ct2.tex",
        "m9_ft_ct0_m.doc",
        "m9_ft_ct0_ms.tex",
        "m9_ft_rep.doc",
        "m9_ft_rep.tex",
        "m9_ft_rep2.tex",
        "m9_ft_2rt.tex",
        "m9_ft_2rt3.tex",
        "m9_ft_nort.doc",
        "m9_ft_nort.tex",
        "m9_ft_ua.tex",
        "m9_ftu_ar3.tex",
        "m9_ftu_ar2.tex",
        // 2. esttab onecell
        "m9_oc_mw0.tex",
        "m9_oc_mw0.txt",
        "m9_oc_mw0_not.tex",
        "m9_oc_drop0.tex",
        "m9_oc_drop0.txt",
        "m9_oc_drop12.tex",
        "m9_oc_drop_u.tex",
        "m9_oc_drop12.txt",
        "m9_oc_drop.csv",
        "m9_oc_drop.rtf",
        "m9_oc_ns12.tex",
        "m9_oc_ns0.tex",
        "m9_oc_pl12.tex",
        "m9_oc_ns12.txt",
        "m9_oc_ci12.tex",
        "m9_oc_ci0.tex",
        "m9_oc_sa12.tex",
        "m9_oc_sa0.tex",
        "m9_oc_sa12.txt",
        "m9_oc_sa0.txt",
        "m9_oc_sa_d12.txt",
        "m9_oc_sa_d12.tex",
        "m9_oc_bse.tex",
        "m9_oc_bse.txt",
        "m9_oc_bse_s.tex",
        "m9_oc_bse_s.txt",
        "m9_oc_3s12.tex",
        "m9_oc_3s12.txt",
        "m9_oc_3s.rtf",
        // 3. esttab mlabels(, notitles) & mlabels(,)
        "m9_ml_nt.txt",
        "m9_ml_nt_l.txt",
        "m9_ml_nt_d.txt",
        "m9_ml_nt_dd.txt",
        "m9_ml_comma.txt",
        "m9_ml_nt.tex",
        "m9_ml_nt_l.tex",
        "m9_ml_nt_d.tex",
        "m9_ml_nt_dd.tex",
        "m9_ml_nt_w.tex",
        "m9_ml_nt.rtf",
        "m9_ml_nt_l.rtf",
        "m9_ml_c.tex",
        "m9_ml_c.rtf",
        "m9_ml_p_nt.txt",
        "m9_ml_p_nt.tex",
        "m9_ml_p_nt_l.txt",
        "m9_ml_p_nt_l.tex",
        "m9_ml_p_nt_l.rtf",
        "m9_ml_nt_d_rev.txt",
        "m9_ml_nt_d_rev.tex",
        "m9_ml_ep.txt",
        "m9_ml_ep.csv",
        "m9_ml_ep.tex",
        "m9_ml_ep.rtf",
        "m9_ml_epl.txt",
        "m9_ml_epl.csv",
        "m9_ml_epl.tex",
        "m9_ml_sp.txt",
        "m9_ml_sp.tex",
        "m9_ml_ord1.txt",
        "m9_ml_ord1.tex",
        "m9_ml_ord1c.txt",
        "m9_ml_ord1c.tex",
        "m9_ml_ord2.txt",
        "m9_ml_ord2.tex",
        "m9_ml_pso.txt",
        "m9_ml_pso.csv",
        "m9_ml_pso.tex",
        "m9_ml_lhs.txt",
        "m9_ml_lhs.csv",
        "m9_ml_ep_nt.txt",
    ];

    assert_exact_files("m9", script, exact_files);
}

/// Byte-exact table-export parity against live StataNow/SE 19.5:
/// 1. `esttab` `mlabels(, lhs(...) prefix(...) suffix(...) span)` across TeX, RTF, `plain`,
///    `wide`, `unstack`, `matrix(...)`, and pre-escape padding on `_` labels.
/// 2. Untitled `frmttable` + `addrows(...)` across `statmat`, `replay`, `merge`, and `append`
///    (including mixed untitled + titled appends) in both TeX and RTF.
/// 3. `outreg` factor-variable `bn.` base-note suffix on the lowest non-omitted level (`i.g`,
///    `ib2.g`, `ib3.g`, `ibn.g`, `i.g##i.h`, `i.g##c.x`, `i.g#i.h`, `i.g#c.x`, `drop()`, `merge`,
///    `varlabels`, omitted levels, and `nocons`).
/// 4. `outreg2, tex(...)` landscape/fragment/pretty suboption abbreviations (`land`, `landscape`,
///    `la`, `fr`, `pr`, and combinations).
#[test]
fn wave2j_m10_table_export_parity() {
    let script = r#"
clear all
set obs 100
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen byte g = mod(_n, 3) + 1
gen byte g4 = mod(_n, 4) + 1
gen byte h = mod(_n, 3) + 1
gen byte b = mod(_n, 2) + 1
gen byte k2 = mod(_n, 2)
gen byte g2 = (g == 2)
gen int code = g * 10
gen double y = 1 + 2*x1 - 0.5*x2 + 0.4*g + 0.3*b + 0.2*g*b + sin(_n)
gen double y2 = 0.5 - 0.8*x1 + 1.2*x2 + 0.2*cos(_n)
label var x1 "My X1"
label var g "My Group"
label define glbl 1 "Low" 2 "Mid" 3 "High"
label values g glbl

* 1. esttab mlabels(, lhs/prefix/suffix/span) across TeX, RTF, plain, wide, unstack, matrix
eststo clear
eststo m_1, title("Title_1"): quietly reg y x1
eststo m_2, title("Title_2"): quietly reg y x1 x2
esttab m_1 m_2 using m10_et_lhs.tex, replace tex mlabels(, lhs("L"))
esttab m_1 m_2 using m10_et_lhs_u.tex, replace tex mlabels(, lhs("L_0"))
esttab m_1 m_2 using m10_et_lhs_pf.tex, replace tex mlabels("a_1" "b_2", lhs("L_0") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_lhs_sp.tex, replace tex mlabels("a_1" "b_2", lhs("L_0") prefix("[") suffix("]") span)
esttab m_1 m_2 using m10_et_mc_sp.tex, replace tex mlabels("a_1" "b_2", prefix(\multicolumn{@span}{c}{) suffix(}) span)
esttab m_1 m_2 using m10_et_pf_sp.tex, replace tex mlabels("a_1" "b_2", prefix("[") suffix("]") span)
esttab m_1 m_2 using m10_et_wd_pf.tex, replace tex wide mlabels("a_1" "b_2", prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_wd_sp.tex, replace tex wide mlabels("a_1" "b_2", prefix("[") suffix("]") span)
esttab m_1 m_2 using m10_et_sp_nopf.tex, replace tex mlabels(, span)
esttab m_1 m_2 using m10_et_sp_lbl.tex, replace tex mlabels("a_1" "b_2", span)
esttab m_1 m_2 using m10_et_sp_wd.tex, replace tex wide mlabels(, span)
estout m_1 m_2 using m10_eo_sp.tex, replace style(tex) mlabels(, span)
estout m_1 m_2 using m10_eo_pf_sp.tex, replace style(tex) mlabels(, prefix("[") suffix("]") span)
esttab m_1 m_2 using m10_et_pf.rtf, replace rtf mlabels(, prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_lhs_pf.rtf, replace rtf mlabels("a_1" "b_2", lhs("L_0") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_pl_ov.txt, replace plain mlabels("a_1" "b_2", lhs("L") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_pl_def.txt, replace plain mlabels(, lhs("L") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_pl_nt.txt, replace plain mlabels(, notitles lhs("L") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_wd_ns.tex, replace tex wide mlabels("a_1" "b_2", prefix("P@span:") suffix(":S"))
esttab m_1 m_2 using m10_et_wd_ns.rtf, replace rtf wide mlabels("a_1" "b_2", prefix("<@span:") suffix(">"))
esttab m_1 m_2 using m10_et_wd_sp.rtf, replace rtf wide mlabels("a_1" "b_2", prefix("<@span:") suffix(">") span)
esttab m_1 m_2 using m10_et_wd_sp_pl.txt, replace plain wide mlabels("a_1" "b_2", prefix("P@span:") suffix(":S") span)
esttab m_1 m_2 using m10_et_wd_ns_pl.txt, replace plain wide mlabels("a_1" "b_2", prefix("P@span:") suffix(":S"))
esttab m_1 m_2 using m10_et_wd_sp_fx.txt, replace fixed wide mlabels("a_1" "b_2", prefix("P@span:") suffix(":S") span)
esttab m_1 m_2 using m10_et_wd_sp.csv, replace csv wide mlabels("a_1" "b_2", prefix("P@span:") suffix(":S") span)
esttab m_1 m_2 using m10_et_wd_sp_tb.txt, replace tab wide mlabels("a_1" "b_2", prefix("P@span:") suffix(":S") span)
esttab m_1 m_2 using m10_et_ab_pl.txt, replace plain mlabels("VeryLongModelTitle1" "VeryLongModelTitle2", lhs("VeryLongLhsLabel") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_ab_fx.txt, replace fixed mlabels("VeryLongModelTitle1" "VeryLongModelTitle2", lhs("VeryLongLhsLabel") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_ab_tx.tex, replace tex abbrev mlabels("VeryLongModelTitle1" "VeryLongModelTitle2", lhs("VeryLongLhsLabel") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_noab_tx.tex, replace tex mlabels("VeryLongModelTitle1" "VeryLongModelTitle2", lhs("VeryLongLhsLabel") prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_em.tex, replace tex mlabels("" "b_2", prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_em.rtf, replace rtf mlabels("" "b_2", prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_em_pl.txt, replace plain mlabels("" "b_2", prefix("[") suffix("]"))
esttab m_1 m_2 using m10_et_em.csv, replace csv mlabels("" "b_2", prefix("[") suffix("]"))

eststo clear
eststo u_1: quietly sureg (y x1) (y2 x1 x2)
eststo u_2: quietly sureg (y x1 x2) (y2 x1)
esttab u_1 u_2 using m10_et_un_pf.tex, replace tex unstack mlabels("a_1" "b_2", prefix("[") suffix("]"))
esttab u_1 u_2 using m10_et_un_pf.rtf, replace rtf unstack mlabels("a_1" "b_2", prefix("[") suffix("]"))
esttab u_1 u_2 using m10_et_un_sp.tex, replace tex unstack mlabels("a_1" "b_2", lhs("L_0") span)
esttab u_1 u_2 using m10_et_un_sp_d.tex, replace tex unstack mlabels(, lhs("L_0") span)
esttab u_1 u_2 using m10_et_un_ps_sp.tex, replace tex unstack mlabels("a_1" "b_2", lhs("L_0") prefix(\multicolumn{@span}{c}{) suffix(}) span)
esttab u_1 u_2 using m10_et_un_wd_sp.tex, replace tex unstack wide mlabels("a_1" "b_2", lhs("L_0") prefix(\multicolumn{@span}{c}{) suffix(}) span)
estout u_1 u_2 using m10_eo_un_ps_sp.tex, replace style(tex) unstack mlabels(, lhs("L_0") prefix(\multicolumn{@span}{c}{) suffix(}) span)
esttab u_1 u_2 using m10_et_un_ps_ns.tex, replace tex unstack mlabels("a_1" "b_2", prefix("P@span:") suffix(":S"))
esttab u_1 u_2 using m10_et_un_sp_ab.tex, replace tex unstack abbrev mlabels("VeryLongModelTitle1" "VeryLongModelTitle2", lhs("VeryLongLhsLabel") prefix("[") suffix("]") span)
esttab u_1 u_2 using m10_et_un_sp.rtf, replace rtf unstack mlabels("a_1" "b_2", prefix("<@span:") suffix(">") span)

matrix M_10 = (1.25, 2.5 \ 3.75, 4.0)
matrix rownames M_10 = r_1 r_2
matrix colnames M_10 = c_1 c_2
esttab matrix(M_10) using m10_et_mat_lhs.tex, replace tex mlabels(, lhs("M_0"))
esttab matrix(M_10) using m10_et_mat_ps.tex, replace tex mlabels(, lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_2l.tex, replace tex mlabels("a_1" "b_2", lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_sp.tex, replace tex mlabels(, lhs("M_0") span)
esttab matrix(M_10) using m10_et_mat_mosp.tex, replace tex mlabels(, lhs("M_0") prefix(\multicolumn{@span}{c}{) suffix(}) span)
esttab matrix(M_10) using m10_et_mat_ns.tex, replace tex mlabels(, lhs("M_0") prefix("P@span:") suffix(":S"))
esttab matrix(M_10) using m10_et_mat_mt.tex, replace tex mtitles("a" "b")
esttab matrix(M_10) using m10_et_mat_ps.rtf, replace rtf mlabels(, lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_2l.rtf, replace rtf mlabels("a_1" "b_2", lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_sp.rtf, replace rtf mlabels(, lhs("M_0") prefix("<@span:") suffix(">") span)
esttab matrix(M_10) using m10_et_mat_ns.rtf, replace rtf mlabels(, lhs("M_0") prefix("<@span:") suffix(">"))
esttab matrix(M_10) using m10_et_mat_pl.txt, replace plain mlabels(, lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_fx.txt, replace fixed mlabels(, lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_csv.csv, replace csv mlabels(, lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_tab.txt, replace tab mlabels(, lhs("M_0") prefix("[") suffix("]"))
esttab matrix(M_10) using m10_et_mat_plsp.txt, replace plain mlabels("a_1" "b_2", lhs("M_0") prefix("P@span:") suffix(":S") span)
esttab matrix(M_10) using m10_et_mat_cs_sp.csv, replace csv mlabels(, lhs("M_0") prefix("P@span:") suffix(":S") span)
esttab matrix(M_10) using m10_et_mat_tb_sp.txt, replace tab mlabels(, lhs("M_0") prefix("P@span:") suffix(":S") span)

* 2. Untitled frmttable + addrows across statmat, replay, merge, append (TeX & RTF)
matrix MU = (1.25, 2.5 \ 3.75, 4.0)
matrix MT = (1.25, 2.5 \ 3.75, 4.0)
matrix rownames MT = alpha beta
frmttable using m10_ftu_ar2.doc, statmat(MU) addrows("Tot", "5") replace ctitles("C1", "C2")
frmttable using m10_ftu_ar3.doc, statmat(MU) addrows("Tot", "5", "6.5") replace ctitles("H0", "C1", "C2")
frmttable using m10_ftu_noct.doc, statmat(MU) addrows("Tot", "5", "6.5") replace

frmttable, statmat(MU) store(fu_r2) ctitles("C1", "C2")
frmttable using m10_ftu_rep2.tex, replay(fu_r2) addrows("Tot", "5") replace tex
frmttable, statmat(MU) store(fu_r3) ctitles("C1", "C2")
frmttable using m10_ftu_rep3.tex, replay(fu_r3) addrows("Tot", "5", "6.5") replace tex
frmttable, statmat(MU) store(fu_d2) ctitles("C1", "C2")
frmttable using m10_ftu_rep2.doc, replay(fu_d2) addrows("Tot", "5") replace
frmttable, statmat(MU) store(fu_d3) ctitles("C1", "C2")
frmttable using m10_ftu_rep3.doc, replay(fu_d3) addrows("Tot", "5", "6.5") replace

frmttable using m10_ftu_app.doc, statmat(MU) addrows("Tot", "5") replace ctitles("C1", "C2")
frmttable using m10_ftu_app.doc, statmat(MT) append
frmttable using m10_ftu_app.tex, statmat(MU) addrows("Tot", "5") replace tex ctitles("C1", "C2")
frmttable using m10_ftu_app.tex, statmat(MT) append tex
frmttable using m10_ftu_app3.doc, statmat(MU) addrows("Tot", "5", "6.5") replace ctitles("C1", "C2")
frmttable using m10_ftu_app3.doc, statmat(MT) append
frmttable using m10_ftu_app3.tex, statmat(MU) addrows("Tot", "5", "6.5") replace tex ctitles("C1", "C2")
frmttable using m10_ftu_app3.tex, statmat(MT) append tex
frmttable using m10_ftu_ta.doc, statmat(MT) replace ctitles("", "C1", "C2")
frmttable using m10_ftu_ta.doc, statmat(MU) addrows("Tot", "5") append
frmttable using m10_ftu_ta.tex, statmat(MT) replace tex ctitles("", "C1", "C2")
frmttable using m10_ftu_ta.tex, statmat(MU) addrows("Tot", "5") append tex
frmttable using m10_ftu_ss1.doc, statmat(MU) substat(1) addrows("Tot", "5") replace ctitles("C1")
frmttable using m10_ftu_ss1.tex, statmat(MU) substat(1) addrows("Tot", "5") replace tex ctitles("C1")

frmttable, statmat(MU) store(fu_m1) ctitles("C1", "C2")
frmttable, statmat(MU) store(fu_m2) ctitles("C3", "C4")
frmttable using m10_ftu_mrg.doc, replay(fu_m1) merge(fu_m2) addrows("Tot", "5", "6", "7") replace
frmttable, statmat(MU) store(fu_m3) ctitles("C1", "C2")
frmttable, statmat(MU) store(fu_m4) ctitles("C3", "C4")
frmttable using m10_ftu_mrg.tex, replay(fu_m3) merge(fu_m4) addrows("Tot", "5", "6", "7") replace tex

frmttable, statmat(MU) addrows("Tot", "5") store(fu_s1) ctitles("C1", "C2")
frmttable, statmat(MU) store(fu_s2) ctitles("C3", "C4")
frmttable using m10_ftu_sm_u2.tex, replay(fu_s1) merge(fu_s2) tex replace
frmttable, statmat(MU) addrows("Tot", "5") store(fu_s1d) ctitles("C1", "C2")
frmttable, statmat(MU) store(fu_s2d) ctitles("C3", "C4")
frmttable using m10_ftu_sm_u2.doc, replay(fu_s1d) merge(fu_s2d) replace
frmttable, statmat(MU) addrows("Tot", "5") store(fu_s3) ctitles("C1", "C2")
frmttable, statmat(MU) addrows("Tot", "8") store(fu_s4) ctitles("C3", "C4")
frmttable using m10_ftu_sm_uu.tex, replay(fu_s3) merge(fu_s4) tex replace
frmttable, statmat(MU) addrows("Tot", "5") store(fu_s3d) ctitles("C1", "C2")
frmttable, statmat(MU) addrows("Tot", "8") store(fu_s4d) ctitles("C3", "C4")
frmttable using m10_ftu_sm_uu.doc, replay(fu_s3d) merge(fu_s4d) replace
frmttable, statmat(MU) addrows("Tot", "5") store(fu_s5) ctitles("C1", "C2")
frmttable, statmat(MU) addrows("Sum", "8") store(fu_s6) ctitles("C3", "C4")
frmttable using m10_ftu_sm_ud.tex, replay(fu_s5) merge(fu_s6) tex replace
frmttable, statmat(MT) addrows("Tot", "5", "6") store(fu_t1) ctitles("", "C1", "C2")
frmttable, statmat(MU) addrows("Tot", "8") store(fu_u3) ctitles("C3", "C4")
frmttable using m10_ftu_sm_tu.tex, replay(fu_t1) merge(fu_u3) tex replace
frmttable, statmat(MU) addrows("Tot", "5", "6.5") store(fu_w1) ctitles("C1", "C2")
frmttable, statmat(MU) store(fu_w2) ctitles("C3", "C4")
frmttable using m10_ftu_sm_w3.tex, replay(fu_w1) merge(fu_w2) tex replace
quietly reg y x1
outreg using m10_ftu_or_app.tex, replace tex
frmttable using m10_ftu_or_app.tex, statmat(MU) addrows("Tot", "5", "6.5") append tex

* 3. outreg factor-variable bn. base-note suffix
quietly reg y i.g x1
outreg using m10_bn_i.doc, replace
outreg using m10_bn_vl.doc, replace varlabels
quietly reg y ib2.g x1
outreg using m10_bn_ib2.doc, replace
quietly reg y ib3.g x1
outreg using m10_bn_ib3.doc, replace
quietly reg y ibn.g x1, nocons
outreg using m10_bn_ibn.doc, replace
quietly reg y i.k2 x1
outreg using m10_bn_k2.doc, replace
quietly reg y i.g i.b x1
outreg using m10_bn_gh.doc, replace
quietly reg y i.g##i.b x1
outreg using m10_bn_gh_int.doc, replace
quietly reg y i.g##c.x1
outreg using m10_bn_gc_int.doc, replace
quietly reg y i.g x1
outreg using m10_bn_drop2.doc, replace drop(2.g)
quietly reg y i.g x1
outreg using m10_bn_merge.doc, replace
quietly reg y i.g x1 x2
outreg using m10_bn_merge.doc, merge
quietly reg y g2 i.g x1
outreg using m10_bn_omit.doc, replace
quietly reg y i.g#c.x1
outreg using m10_bn_intonly.doc, replace
quietly reg y i.g#i.h x1
outreg using m10_bn_ghonly.doc, replace
quietly reg y i.code x1
outreg using m10_bn_code.doc, replace
quietly reg y i.g x1, nocons
outreg using m10_bn_nocons.doc, replace
quietly reg y i.g x1
outreg using m10_bn_drop3.doc, replace drop(3.g)
outreg using m10_bn_keep2.doc, replace keep(2.g x1)
quietly reg y ib2.g x1
outreg using m10_bn_ib2_d3.doc, replace drop(3.g)
quietly reg y ib3.g x1
outreg using m10_bn_ib3_d2.doc, replace drop(2.g)
quietly reg y i.g4 x1
outreg using m10_bn_g4_d2.doc, replace drop(2.g4)
quietly reg y i.g##c.x1
outreg using m10_bn_int_d2.doc, replace drop(2.g)
outreg using m10_bn_int_k32.tex, replace keep(3.g 2.g#c.x1) tex
outreg using m10_bn_int_k33.doc, replace keep(3.g 3.g#c.x1)

* 4. outreg2 tex(...) landscape / fragment / pretty suboption abbreviations
quietly reg y x1 x2
outreg2 using m10_o2_land.tex, replace tex(land)
outreg2 using m10_o2_landscape.tex, replace tex(landscape)
outreg2 using m10_o2_la.tex, replace tex(la)
outreg2 using m10_o2_pr_land.tex, replace tex(pretty land)
outreg2 using m10_o2_fr_land.tex, replace tex(frag land)
outreg2 using m10_o2_pr_fr.tex, replace tex(pretty frag)
outreg2 using m10_o2_fr.tex, replace tex(fr)
outreg2 using m10_o2_pr.tex, replace tex(pr)
outreg2 using m10_o2_l.tex, replace tex(l)

file open _w2jm10done using "w2j_m10_done.ok", write replace
file write _w2jm10done "ok" _n
file close _w2jm10done
"#;

    let exact_files: &[&str] = &[
        // 1. esttab mlabels(, lhs/prefix/suffix/span)
        "m10_et_lhs.tex",
        "m10_et_lhs_u.tex",
        "m10_et_lhs_pf.tex",
        "m10_et_lhs_sp.tex",
        "m10_et_mc_sp.tex",
        "m10_et_pf_sp.tex",
        "m10_et_wd_pf.tex",
        "m10_et_wd_sp.tex",
        "m10_et_sp_nopf.tex",
        "m10_et_sp_lbl.tex",
        "m10_et_sp_wd.tex",
        "m10_eo_sp.tex",
        "m10_eo_pf_sp.tex",
        "m10_et_pf.rtf",
        "m10_et_lhs_pf.rtf",
        "m10_et_pl_ov.txt",
        "m10_et_pl_def.txt",
        "m10_et_pl_nt.txt",
        "m10_et_wd_ns.tex",
        "m10_et_wd_ns.rtf",
        "m10_et_wd_sp.rtf",
        "m10_et_wd_sp_pl.txt",
        "m10_et_wd_ns_pl.txt",
        "m10_et_wd_sp_fx.txt",
        "m10_et_wd_sp.csv",
        "m10_et_wd_sp_tb.txt",
        "m10_et_ab_pl.txt",
        "m10_et_ab_fx.txt",
        "m10_et_ab_tx.tex",
        "m10_et_noab_tx.tex",
        "m10_et_em.tex",
        "m10_et_em.rtf",
        "m10_et_em_pl.txt",
        "m10_et_em.csv",
        "m10_et_un_pf.tex",
        "m10_et_un_pf.rtf",
        "m10_et_un_sp.tex",
        "m10_et_un_sp_d.tex",
        "m10_et_un_ps_sp.tex",
        "m10_et_un_wd_sp.tex",
        "m10_eo_un_ps_sp.tex",
        "m10_et_un_ps_ns.tex",
        "m10_et_un_sp_ab.tex",
        "m10_et_un_sp.rtf",
        "m10_et_mat_lhs.tex",
        "m10_et_mat_ps.tex",
        "m10_et_mat_2l.tex",
        "m10_et_mat_sp.tex",
        "m10_et_mat_mosp.tex",
        "m10_et_mat_ns.tex",
        "m10_et_mat_mt.tex",
        "m10_et_mat_ps.rtf",
        "m10_et_mat_2l.rtf",
        "m10_et_mat_sp.rtf",
        "m10_et_mat_ns.rtf",
        "m10_et_mat_pl.txt",
        "m10_et_mat_fx.txt",
        "m10_et_mat_csv.csv",
        "m10_et_mat_tab.txt",
        "m10_et_mat_plsp.txt",
        "m10_et_mat_cs_sp.csv",
        "m10_et_mat_tb_sp.txt",
        // 2. untitled frmttable + addrows
        "m10_ftu_ar2.doc",
        "m10_ftu_ar3.doc",
        "m10_ftu_noct.doc",
        "m10_ftu_rep2.tex",
        "m10_ftu_rep3.tex",
        "m10_ftu_rep2.doc",
        "m10_ftu_rep3.doc",
        "m10_ftu_app.doc",
        "m10_ftu_app.tex",
        "m10_ftu_app3.doc",
        "m10_ftu_app3.tex",
        "m10_ftu_ta.doc",
        "m10_ftu_ta.tex",
        "m10_ftu_ss1.doc",
        "m10_ftu_ss1.tex",
        "m10_ftu_mrg.doc",
        "m10_ftu_mrg.tex",
        "m10_ftu_sm_u2.tex",
        "m10_ftu_sm_u2.doc",
        "m10_ftu_sm_uu.tex",
        "m10_ftu_sm_uu.doc",
        "m10_ftu_sm_ud.tex",
        "m10_ftu_sm_tu.tex",
        "m10_ftu_sm_w3.tex",
        "m10_ftu_or_app.tex",
        // 3. outreg factor bn.
        "m10_bn_i.doc",
        "m10_bn_vl.doc",
        "m10_bn_ib2.doc",
        "m10_bn_ib3.doc",
        "m10_bn_ibn.doc",
        "m10_bn_k2.doc",
        "m10_bn_gh.doc",
        "m10_bn_gh_int.doc",
        "m10_bn_gc_int.doc",
        "m10_bn_drop2.doc",
        "m10_bn_merge.doc",
        "m10_bn_omit.doc",
        "m10_bn_intonly.doc",
        "m10_bn_ghonly.doc",
        "m10_bn_code.doc",
        "m10_bn_nocons.doc",
        "m10_bn_drop3.doc",
        "m10_bn_keep2.doc",
        "m10_bn_ib2_d3.doc",
        "m10_bn_ib3_d2.doc",
        "m10_bn_g4_d2.doc",
        "m10_bn_int_d2.doc",
        "m10_bn_int_k32.tex",
        "m10_bn_int_k33.doc",
        // 4. outreg2 tex(...) suboptions
        "m10_o2_land.tex",
        "m10_o2_landscape.tex",
        "m10_o2_la.tex",
        "m10_o2_pr_land.tex",
        "m10_o2_fr_land.tex",
        "m10_o2_pr_fr.tex",
        "m10_o2_fr.tex",
        "m10_o2_pr.tex",
        "m10_o2_l.tex",
    ];

    assert_exact_files("m10", script, exact_files);
}

/// Table-export parity:
/// 1. `outreg` & `outreg2` zero / non-finite SE boundary-VCE parity (`p_value` returns `NaN` so
///    no spurious significance stars; blank vs `(.)` sub-cells for `tstat`/`pvalue` under auto vs
///    explicit `dec()`; omitted empty `outreg` sub-rows in single-model tables and padded empty
///    sub-cells in merged tables; `outreg, stats(b p)` 2-decimal default).
/// 2. `esttab matrix(M), tex` bare `mtitle` / `mtitles( )` `\multicolumn` header parity.
/// 3. `esttab, tex mlabels(, prefix(...) suffix(...))` literal `_` escaping with pre-escape visual
///    width padding across standard, `span`, `wide`, `unstack`, `matrix(...)`, and `substitute()`.
/// 4. `esttab` `addnotes(...)` unquoted leading/trailing whitespace preservation, `note(...)`
///    single-line token join & empty/whitespace behavior, TeX `_` escaping on `note`/`addnotes`,
///    and explicit `note`/`addnotes` rendering under `plain` and `nonotes` across TeX, RTF, CSV,
///    fixed, tab, plain, and `matrix(...)`.
#[test]
fn wave2j_m11_table_export_parity() {
    let script = r#"
clear all
set obs 40
gen double x1 = sin(_n * 0.7)
gen double x2 = cos(_n * 0.5)
gen double y = 1 + 2*x1 + 3*x2 + 1.5*sin(_n * 2.1)
gen double y2 = 0.5 - 0.8*x1 + 1.2*x2 + 0.4*cos(_n * 1.3)

program define w2jm11_post, eclass
    tempname b V
    matrix `b' = b_m11
    matrix `V' = V_m11
    ereturn post `b' `V', obs(40)
    ereturn local depvar "y"
    ereturn local cmd "regress"
end

quietly reg y x1 x2
matrix b_m11 = e(b)
matrix V_m11 = e(V)
matrix b_m11[1,1] = 2.5
matrix V_m11[1,1] = 0
matrix b_m11[1,2] = -1.25
matrix V_m11[2,2] = 0

* 1. outreg & outreg2 zero-SE boundary VCE parity
w2jm11_post
outreg2 using m11_o2_def.txt, replace
outreg2 using m11_o2_t.txt, replace tstat
outreg2 using m11_o2_p.txt, replace pvalue
outreg2 using m11_o2_ci.txt, replace ci
outreg2 using m11_o2_td2.txt, replace tstat dec(2)
outreg2 using m11_o2_pd2.txt, replace pvalue dec(2)
outreg2 using m11_o2_ase.txt, replace aster(se)
quietly reg y x1 x2
outreg2 using m11_o2_tmrg.txt, replace tstat
w2jm11_post
outreg2 using m11_o2_tmrg.txt, append tstat
outreg2 using m11_o2_swt.txt, replace sideway tstat
outreg2 using m11_o2_swtd2.txt, replace sideway tstat dec(2)

w2jm11_post
outreg using m11_or_def.doc, replace
outreg using m11_or_def.tex, replace tex
outreg using m11_or_rep.tex, replay replace tex
outreg using m11_or_se.tex, replace tex se
outreg using m11_or_p.tex, replace tex stats(b p)
outreg using m11_or_ci.tex, replace tex stats(b ci)
outreg using m11_or_s1.tex, replace tex starloc(1)
outreg using m11_or_ns.tex, replace tex nosubstat
outreg using m11_or_mrg.tex, replace tex
quietly reg y x1 x2
outreg using m11_or_mrg.tex, merge tex
outreg using m11_or_p2.tex, replace tex stats(b p)
outreg using m11_or_naar.tex, replace tex noautosumm addrows("A", "1")
outreg using m11_or_nant.tex, replace tex noautosumm note("my note")

* 2. esttab matrix(M), tex bare mtitle / mtitles( ) (M10 R2 P3-1)
matrix M_11 = (1.25, 2.5 \ 3.75, 4.0)
matrix rownames M_11 = r1 r2
matrix colnames M_11 = c1 c2
esttab matrix(M_11) using m11_mt_def.tex, replace tex
esttab matrix(M_11) using m11_mt_emp.tex, replace tex mtitles()
esttab matrix(M_11) using m11_mt_bare.tex, replace tex mtitle
esttab matrix(M_11) using m11_mt_sp.tex, replace tex mtitles( )
esttab matrix(M_11) using m11_mt_pl.tex, replace tex plain mtitle
esttab matrix(M_11) using m11_mt_nd.tex, replace tex nodepvars mtitle
esttab matrix(M_11) using m11_mt_lbl.tex, replace tex mtitles("a_1" "b_2")
esttab matrix(M_11) using m11_mt_mlt.tex, replace tex mlabels(, titles)
esttab matrix(M_11) using m11_mt_rtf.rtf, replace rtf mtitle

* 3. esttab, tex mlabels(, prefix/suffix) literal _ escaping (M10 R2 P3-2)
eststo clear
eststo m1: quietly reg y x1
eststo m2: quietly reg y x1 x2
esttab m1 m2 using m11_pf_u.tex, replace tex mlabels("a_1" "b_2", prefix("P_1:") suffix(":S_1"))
esttab m1 m2 using m11_pf_sp.tex, replace tex mlabels("a_1" "b_2", prefix("P_1:") suffix(":S_1") span)
esttab m1 m2 using m11_pf_wd.tex, replace tex wide mlabels("a_1" "b_2", prefix("P_1:") suffix(":S_1") span)
esttab m1 m2 using m11_pf_sub.tex, replace tex mlabels("a_1" "b_2", prefix("P_1:") suffix(":S_1")) substitute(_ -)
esttab m1 m2 using m11_pf_mc.tex, replace tex mlabels("a_1" "b_2", prefix(\multicolumn{@span}{c}{P_1:) suffix(}) span)
esttab matrix(M_11) using m11_pf_mat.tex, replace tex mlabels(, lhs("M_0") prefix("P_1:") suffix(":S_1"))
esttab matrix(M_11) using m11_pf_msp.tex, replace tex mlabels(, lhs("M_0") prefix("P_1:") suffix(":S_1") span)
estout matrix(M_11) using m11_pf_eo.tex, replace style(tex) mlabels(, prefix("P_1:") suffix(":S_1"))

eststo clear
eststo u1: quietly sureg (y x1) (y2 x1 x2)
eststo u2: quietly sureg (y x1 x2) (y2 x1)
esttab u1 u2 using m11_pf_un.tex, replace tex unstack mlabels("a_1" "b_2", prefix("P_1:") suffix(":S_1"))
esttab u1 u2 using m11_pf_usp.tex, replace tex unstack mlabels("a_1" "b_2", prefix("P_1:") suffix(":S_1") span)

* 4. esttab addnotes() unquoted whitespace & note() single-line join + plain/nonotes/matrix
eststo clear
eststo m1: quietly reg y x1
eststo m2: quietly reg y x1 x2
esttab m1 m2 using m11_an_unq.tex, replace tex addnotes(  two leading  )
esttab m1 m2 using m11_an_unq.rtf, replace rtf addnotes(  two leading  )
esttab m1 m2 using m11_an_unq.csv, replace csv addnotes(  two leading  )
esttab m1 m2 using m11_an_unq.txt, replace fixed addnotes(  two leading  )
esttab m1 m2 using m11_an_tab.txt, replace tab addnotes(  two leading  )
esttab m1 m2 using m11_an_pl.txt, replace plain addnotes(  two leading  )
esttab m1 m2 using m11_an_u.tex, replace tex addnotes( A_1 B_2 )
esttab m1 m2 using m11_an_emp.tex, replace tex addnotes()
esttab m1 m2 using m11_an_sp.tex, replace tex addnotes( )
esttab m1 m2 using m11_an_2q.tex, replace tex addnotes("First" " Second ")
esttab m1 m2 using m11_n_two.tex, replace tex note("Line one" "Line two")
esttab m1 m2 using m11_n_two.rtf, replace rtf note("Line one" "Line two")
esttab m1 m2 using m11_n_two.csv, replace csv note("Line one" "Line two")
esttab m1 m2 using m11_n_two.txt, replace fixed note("Line one" "Line two")
esttab m1 m2 using m11_n_tab.txt, replace tab note("Line one" "Line two")
esttab m1 m2 using m11_n_pl.txt, replace plain note("Line one" "Line two")
esttab m1 m2 using m11_n_unq.tex, replace tex note(  two leading  )
esttab m1 m2 using m11_n_emp.tex, replace tex note()
esttab m1 m2 using m11_n_sp.tex, replace tex note( )
esttab m1 m2 using m11_n_qemp.tex, replace tex note("")
esttab m1 m2 using m11_n_q2.tex, replace tex note("" "Second")
esttab m1 m2 using m11_n_u.tex, replace tex note("A_1" "B_2")
esttab m1 using m11_pn_tx_n.tex, replace tex plain note("N_1" "N_2")
esttab m1 using m11_pn_tx_a.tex, replace tex plain addnotes(  A_1  )
esttab m1 using m11_pn_rt_n.rtf, replace rtf plain note("N_1" "N_2")
esttab m1 using m11_pn_rt_a.rtf, replace rtf plain addnotes(  A_1  )
esttab m1 using m11_pn_cs_n.csv, replace csv plain note("N_1" "N_2")
esttab m1 using m11_pn_cs_a.csv, replace csv plain addnotes(  A_1  )
esttab m1 using m11_pn_nn.tex, replace tex nonotes note("N_1") addnotes(  A_1  )
esttab m1 using m11_pn_nn.txt, replace plain nonotes note("N_1") addnotes(  A_1  )
esttab matrix(M_11) using m11_mat_an.tex, replace tex addnotes( A_1 B_2 )
esttab matrix(M_11) using m11_mat_n.tex, replace tex note("A_1" "B_2")

* 5. M11 R2 locks: mixed unquoted/quoted addnotes()/note(), RTF margin_esttab_defaults, postfoot() + @note TeX escaping
esttab m1 using m11_r2_an_mix.txt, replace fixed addnotes(Note: "Line 1" "Line 2")
esttab m1 using m11_r2_an_mix.csv, replace csv addnotes(See "Panel A" here)
esttab m1 using m11_r2_an_cmp.txt, replace fixed addnotes(See `"Panel A"' here)
esttab m1 using m11_r2_an_apo.txt, replace fixed addnotes(  Author's note  )
esttab m1 using m11_r2_an_ws.txt, replace fixed addnotes(  hello   world  )
esttab m1 using m11_r2_an_midq.txt, replace fixed addnotes(  a"b"c  )
esttab m1 using m11_r2_an_par.txt, replace fixed addnotes(foo(bar "baz"))
esttab m1 using m11_r2_n_mix.txt, replace fixed note(See "Panel A" here)
esttab m1 using m11_r2_n_cmp.txt, replace fixed note(See `"Panel A"' here)
esttab m1 using m11_r2_n_ws.txt, replace fixed note(  hello   world  )
esttab m1 using m11_r2_n_par.txt, replace fixed note(foo(bar   baz))
esttab m1 using m11_r2_n_parq.txt, replace fixed note(foo(bar "baz"))
gen byte d_m11 = mod(_n, 2)
gen byte yb_m11 = (y > 1)
quietly probit yb_m11 x1 d_m11
quietly mfx
eststo mg1
esttab mg1 using m11_r2_mg_u.rtf, replace rtf margin() margin(u) note("Custom_N")
esttab mg1 using m11_r2_mg_d.rtf, replace rtf margin note("Custom_N")
esttab m1 using m11_r2_pf_pl.txt, replace plain postfoot("PF") note("N_1") addnotes("A_1")
esttab m1 using m11_r2_pf_tx.tex, replace tex postfoot("@note" "\end{tabular}") note("N_1" "N_2")
esttab m1 using m11_r2_pf_ts.tex, replace tex postfoot("@note" "\end{tabular}") note("N_1" "N_2") substitute(\_ _)
estout m1 using m11_r2_pf_eo.tex, replace style(tex) postfoot("@note" "\end{tabular}") note("N_1" "N_2")
esttab matrix(M_11) using m11_r2_pf_mt.tex, replace tex postfoot("@note" "\end{tabular}") note("N_1" "N_2")
esttab m1 using m11_r2_pf_sl.tex, replace tex postfoot("@note" "\end{tabular}") note("A_1 @starlegend")

file open _w2jm11done using "w2j_m11_done.ok", write replace
file write _w2jm11done "ok" _n
file close _w2jm11done
"#;

    let exact_files: &[&str] = &[
        // 1. outreg & outreg2 zero-SE boundary VCE
        "m11_o2_def.txt",
        "m11_o2_t.txt",
        "m11_o2_p.txt",
        "m11_o2_ci.txt",
        "m11_o2_td2.txt",
        "m11_o2_pd2.txt",
        "m11_o2_ase.txt",
        "m11_o2_tmrg.txt",
        "m11_o2_swt.txt",
        "m11_o2_swtd2.txt",
        "m11_or_def.doc",
        "m11_or_def.tex",
        "m11_or_rep.tex",
        "m11_or_se.tex",
        "m11_or_p.tex",
        "m11_or_ci.tex",
        "m11_or_s1.tex",
        "m11_or_ns.tex",
        "m11_or_mrg.tex",
        "m11_or_p2.tex",
        "m11_or_naar.tex",
        "m11_or_nant.tex",
        // 2. esttab matrix(M), tex bare mtitle / mtitles( )
        "m11_mt_def.tex",
        "m11_mt_emp.tex",
        "m11_mt_bare.tex",
        "m11_mt_sp.tex",
        "m11_mt_pl.tex",
        "m11_mt_nd.tex",
        "m11_mt_lbl.tex",
        "m11_mt_mlt.tex",
        "m11_mt_rtf.rtf",
        // 3. esttab, tex mlabels(, prefix/suffix) literal _ escaping
        "m11_pf_u.tex",
        "m11_pf_sp.tex",
        "m11_pf_wd.tex",
        "m11_pf_sub.tex",
        "m11_pf_mc.tex",
        "m11_pf_mat.tex",
        "m11_pf_msp.tex",
        "m11_pf_eo.tex",
        "m11_pf_un.tex",
        "m11_pf_usp.tex",
        // 4. esttab addnotes() & note()
        "m11_an_unq.tex",
        "m11_an_unq.rtf",
        "m11_an_unq.csv",
        "m11_an_unq.txt",
        "m11_an_tab.txt",
        "m11_an_pl.txt",
        "m11_an_u.tex",
        "m11_an_emp.tex",
        "m11_an_sp.tex",
        "m11_an_2q.tex",
        "m11_n_two.tex",
        "m11_n_two.rtf",
        "m11_n_two.csv",
        "m11_n_two.txt",
        "m11_n_tab.txt",
        "m11_n_pl.txt",
        "m11_n_unq.tex",
        "m11_n_emp.tex",
        "m11_n_sp.tex",
        "m11_n_qemp.tex",
        "m11_n_q2.tex",
        "m11_n_u.tex",
        "m11_pn_tx_n.tex",
        "m11_pn_tx_a.tex",
        "m11_pn_rt_n.rtf",
        "m11_pn_rt_a.rtf",
        "m11_pn_cs_n.csv",
        "m11_pn_cs_a.csv",
        "m11_pn_nn.tex",
        "m11_pn_nn.txt",
        "m11_mat_an.tex",
        "m11_mat_n.tex",
        // 5. Further cases
        "m11_r2_an_mix.txt",
        "m11_r2_an_mix.csv",
        "m11_r2_an_cmp.txt",
        "m11_r2_an_apo.txt",
        "m11_r2_an_ws.txt",
        "m11_r2_an_midq.txt",
        "m11_r2_an_par.txt",
        "m11_r2_n_mix.txt",
        "m11_r2_n_cmp.txt",
        "m11_r2_n_ws.txt",
        "m11_r2_n_par.txt",
        "m11_r2_n_parq.txt",
        "m11_r2_mg_u.rtf",
        "m11_r2_mg_d.rtf",
        "m11_r2_pf_pl.txt",
        "m11_r2_pf_tx.tex",
        "m11_r2_pf_ts.tex",
        "m11_r2_pf_eo.tex",
        "m11_r2_pf_mt.tex",
        "m11_r2_pf_sl.tex",
    ];

    assert_exact_files("m11", script, exact_files);
}

/// Table-export parity (live StataNow/SE 19.5 byte-exact):
/// 1. `esttab` `postfoot(...)` note suppression in non-`plain` `csv`/`tab`, empty `prehead()` /
///    `posthead()` / `prefoot()` / `postfoot()` no-op vs whitespace `opt( )` & quoted `opt("")`
///    across `tex`/`rtf`/`csv`/`tab`/`fixed`/`plain`, `plain` `prehead`/`posthead`/`prefoot`, and
///    `esttab, tab plain` parity.
/// 2. TeX `expand_meta` `@title` escaping in `render_tex` & `render_matrix_tex` + `@starlegend`
///    empty expansion in `render_matrix_tex`.
/// 3. `esttab, tex` `prehead()` / `page` / `postfoot()` / `longtable` / `title` / `plain` closing
///    `}` and `\end{document}` parity across estimation and `matrix(...)` tables.
/// 4. `outreg2` `auto(sig)` & `stat_auto_format` exact negative power-of-10 (`ln(|x|)/ln(10)`),
///    exact-integer (`|x| <= 1e6`), `|x| > 1e6` scientific threshold, and `auto(1)` scientific
///    formatting parity.
#[test]
fn wave2j_m12_table_export_parity() {
    let script = r#"
clear all
set obs 40
gen double x1 = sin(_n * 0.7)
gen double x2 = cos(_n * 0.5)
gen double y = 1 + 2*x1 - 0.5*x2 + 0.1*sin(_n * 1.3)
eststo clear
eststo m1: quietly reg y x1
eststo m2: quietly reg y x1 x2
matrix M12 = (1, 2 \ 3, 4)

* 1. esttab postfoot() suppression (csv/tab), empty vs space vs quoted prehead/postfoot, tab plain
esttab m1 using m12_pf_csv.csv, replace csv postfoot("PF") note("N_1") addnotes("A_1")
esttab m1 using m12_pf_csve.csv, replace csv postfoot("") note("N_1") addnotes("A_1")
esttab m1 using m12_pf_tab.tab, replace tab postfoot("PF") note("N_1") addnotes("A_1")
esttab m1 using m12_pf_tabe.tab, replace tab postfoot("") note("N_1") addnotes("A_1")
esttab m1 using m12_emp_tex.tex, replace tex prehead() posthead() prefoot() postfoot() note("N_1") addnotes("A_1")
esttab m1 using m12_emp_rtf.rtf, replace rtf prehead() posthead() prefoot() postfoot() note("N_1") addnotes("A_1")
esttab m1 using m12_emp_csv.csv, replace csv prehead() posthead() prefoot() postfoot() note("N_1") addnotes("A_1")
esttab m1 using m12_emp_tab.tab, replace tab prehead() posthead() prefoot() postfoot() note("N_1") addnotes("A_1")
esttab m1 using m12_emp_fix.txt, replace fixed prehead() posthead() prefoot() postfoot() note("N_1") addnotes("A_1")
esttab m1 using m12_emp_pl.txt, replace plain prehead() posthead() prefoot() postfoot() note("N_1") addnotes("A_1")
esttab m1 using m12_sp_tex.tex, replace tex postfoot( )
esttab m1 using m12_sp_ph.tex, replace tex prehead( )
esttab m1 using m12_sp_csv.csv, replace csv postfoot( )
esttab m1 using m12_sp_tab.tab, replace tab postfoot( )
esttab m1 using m12_sp_pl.txt, replace plain postfoot( )
esttab m1 using m12_sp_rtf.rtf, replace rtf postfoot( )
esttab m1 using m12_unq_tex.tex, replace tex prehead(  \begin{tabular}{lc}  ) postfoot(  \end{tabular}  )
esttab m1 using m12_mix_tex.tex, replace tex prehead(a "b" c) postfoot(d "e" f)
esttab m1 using m12_pl_all.txt, replace plain prehead(  PH  ) posthead(  POH  ) prefoot(  PRF  ) postfoot(  PF  )
esttab m1 m2 using m12_tp_def.tab, replace tab plain
esttab m1 m2 using m12_tp_mti.tab, replace tab plain mtitles("A" "B")
esttab m1 m2 using m12_tp_nmt.tab, replace tab plain nomtitles
esttab m1 m2 using m12_tp_num.tab, replace tab plain numbers
esttab m1 m2 using m12_tp_not.tab, replace tab plain note("N_1") addnotes("A_1")
esttab m1 m2 using m12_tp_pf.tab, replace tab plain postfoot("PF") note("N_1") addnotes("A_1")
esttab m1 m2 using m12_tp_se.tab, replace tab plain se
esttab m1 m2 using m12_tp_leg.tab, replace tab plain star legend
esttab m1 m2 using m12_tp_gap.tab, replace tab plain gaps
esttab m1 m2 using m12_tp_dep.tab, replace tab plain depvars
esttab m1 m2 using m12_tp_lbl.tab, replace tab plain label
esttab matrix(M12) using m12_mtp.tab, replace tab plain

* 2. TeX expand_meta @title escaping & matrix @starlegend expansion
esttab matrix(M12) using m12_msl1.tex, replace tex postfoot("@note" "\end{tabular}") note("A_1 @starlegend")
esttab matrix(M12) using m12_msl2.tex, replace tex postfoot("@starlegend" "\end{tabular}")
esttab matrix(M12) using m12_mti1.tex, replace tex title("T_1") prehead("% @title" "\begin{tabular}{l*{@M}{c}}") postfoot("\end{tabular}")
esttab matrix(M12) using m12_mti2.tex, replace tex title("T_1") prehead("% @title" "\begin{tabular}{l*{@M}{c}}") postfoot("\end{tabular}") substitute(\_ _)
estout matrix(M12) using m12_mti3.tex, replace style(tex) title("T_1") prehead("% @title" "\begin{tabular}{l*{@M}{c}}") postfoot("\end{tabular}")
esttab m1 using m12_eti1.tex, replace tex title("T_1") prehead("% @title" "\begin{tabular}{l*{@M}{c}}") postfoot("\end{tabular}")
esttab m1 using m12_eti2.tex, replace tex title("T_1") prehead("% @title" "\begin{tabular}{l*{@M}{c}}") postfoot("\end{tabular}") substitute(\_ _)
estout m1 using m12_eti3.tex, replace style(tex) title("T_1") prehead("% @title" "\begin{tabular}{l*{@M}{c}}") postfoot("\end{tabular}")

* 3. esttab, tex prehead() / page / postfoot() / longtable / plain / matrix
esttab m1 using m12_ph1.tex, replace tex prehead("\begin{tabular}{lc}")
esttab m1 using m12_ph2.tex, replace tex nostar prehead("\begin{tabular}{lc}")
esttab m1 using m12_ph3.tex, replace tex title("T_1") prehead("% @title" "\begin{tabular}{lc}")
esttab m1 using m12_ph4.tex, replace tex longtable prehead("\begin{longtable}{lc}")
esttab m1 using m12_ph5.tex, replace tex longtable nostar prehead("\begin{longtable}{lc}")
esttab m1 using m12_ph6.tex, replace tex plain prehead("\begin{tabular}{lc}")
esttab m1 using m12_ph7.tex, replace tex plain star prehead("\begin{tabular}{lc}")
esttab m1 using m12_pg1.tex, replace tex page
esttab m1 using m12_pg2.tex, replace tex page(amsmath)
esttab m1 using m12_pg3.tex, replace tex page prehead("\begin{tabular}{lc}")
esttab m1 using m12_pg4.tex, replace tex page postfoot("\end{tabular}")
esttab m1 using m12_pg5.tex, replace tex page title("T_1") prehead("% @title" "\begin{tabular}{lc}")
esttab m1 using m12_pg6.tex, replace tex page longtable prehead("\begin{longtable}{lc}")
esttab m1 using m12_pg7.tex, replace tex plain page
esttab matrix(M12) using m12_mpg1.tex, replace tex page
esttab matrix(M12) using m12_mpg2.tex, replace tex page(amsmath)
esttab matrix(M12) using m12_mpg3.tex, replace tex page longtable
esttab matrix(M12) using m12_mpg4.tex, replace tex page prehead("\begin{tabular}{lcc}")
esttab matrix(M12) using m12_mpg5.tex, replace tex page postfoot("\end{tabular}")
esttab matrix(M12) using m12_mpg6.tex, replace tex page title("T_1")
esttab matrix(M12) using m12_mpg7.tex, replace tex plain page

* 4. outreg2 auto(sig) & stat_auto_format boundaries
matrix b12 = (1, 1.0001, 1.5, 10, 100, 1000, 1000000, 1000000.4, -1000000.5, 10000000, 0.1, 0.01, 0.001, 0.0001, 0.00001, 0.000001, 1.234567e-7, -0.0001)
matrix colnames b12 = v1 v2 v3 v4 v5 v6 v7 v8 v9 v10 v11 v12 v13 v14 v15 v16 v17 v18
matrix V12 = diag((1, 0.0001^2, 0.00001^2, 0.000001^2, 0.001^2, 0.01^2, 0.1^2, 1, 10^2, 100^2, 1000^2, 10000^2, 100000^2, 1e-8, 1e-10, 1e-12, 1e-14, 1e-6))
matrix rownames V12 = v1 v2 v3 v4 v5 v6 v7 v8 v9 v10 v11 v12 v13 v14 v15 v16 v17 v18
matrix colnames V12 = v1 v2 v3 v4 v5 v6 v7 v8 v9 v10 v11 v12 v13 v14 v15 v16 v17 v18
program define w2jm12_post, eclass
    tempname bb VV
    matrix `bb' = b12
    matrix `VV' = V12
    ereturn post `bb' `VV', obs(40)
    ereturn local depvar "y"
    ereturn local cmd "regress"
end
foreach k in 1 2 3 4 5 {
    w2jm12_post
    outreg2 using m12_o2_a`k'.txt, replace auto(`k')
}
w2jm12_post
outreg2 using m12_o2_st.txt, replace addstat(s1, 0.0001, s2, 0.001, s3, 0.01, s4, 0.1, s5, 1, s6, 10, s7, 1.0001, s8, 1000000, s9, 10000000)

* 5. M12 R2 locks (P1-1 non-duplicated prefoot/posthead, P2-1 o.sig/underflow/cap5, P2-2 default footer & starless @starlegend, P3-1 plain title/legend & tab nonotes gap, P3-2 longtable+title {} & page(booktabs) booktabs)
esttab m1 using m12_r2_fix.txt, replace fixed prehead("PH") posthead("POH") prefoot("PRF") postfoot("PF")
esttab m1 using m12_r2_cel.txt, replace fixed cells(b se) posthead("POH") prefoot("PRF")
esttab m1 using m12_r2_tab.tab, replace tab prehead("PH") posthead("POH") prefoot("PRF") postfoot("PF")
esttab m1 using m12_r2_csv.csv, replace csv prehead("PH") posthead("POH") prefoot("PRF") postfoot("PF")
estout m1 using m12_r2_eo.txt, replace prehead("PH") posthead("POH") prefoot("PRF") postfoot("PF")
estout m1 using m12_r2_eof.txt, replace style(fixed) prehead("PH") posthead("POH") prefoot("PRF") postfoot("PF")
esttab m1 using m12_r2_plt.txt, replace plain title("My Title")
esttab m1 using m12_r2_plg.txt, replace plain star legend
esttab m1 using m12_r2_clg.csv, replace csv plain star legend
esttab m1 using m12_r2_tnn.tab, replace tab nonotes
esttab m1 using m12_r2_df1.tex, replace tex title("T_1") note("A_1 @starlegend") addnotes("B_1: @title | @starlegend")
esttab matrix(M12) using m12_r2_df2.tex, replace tex title("T_1") note("A_1 @starlegend") addnotes("B_1: @title | @starlegend")
esttab m1 using m12_r2_ns1.tex, replace tex nostar postfoot("% @starlegend" "\end{tabular}")
estout m1 using m12_r2_ns2.tex, replace style(tex) postfoot("% @starlegend" "\end{tabular}")
esttab m1 using m12_r2_ns3.tex, replace tex nostar note("A_1 @starlegend") addnotes("B_1: @starlegend")
esttab m1 using m12_r2_ltn.tex, replace tex longtable nostar title("T_1")
esttab m1 using m12_r2_ltp.tex, replace tex longtable nostar title("T_1") prehead("\begin{longtable}{lc}")
esttab matrix(M12) using m12_r2_mlt.tex, replace tex longtable title("T_1")
esttab matrix(M12) using m12_r2_pbk.tex, replace page(booktabs) booktabs
esttab m1 using m12_r2_epb.tex, replace page(booktabs) booktabs
program define w2jm12_es, eclass
    ereturn scalar s_p4 = 0.0001
    ereturn scalar s_tiny = 4.99e-11
    ereturn scalar s_ntiny = -4.99e-11
end
w2jm12_post
w2jm12_es
outreg2 using m12_r2_sa1.txt, replace auto(1) addstat(a_p4, 0.0001, a_p7, 1.23e-7, a_10m, 1e7, a_tiny, 4.99e-11, a_ntiny, -4.99e-11) e(s_p4 s_tiny s_ntiny)
w2jm12_post
w2jm12_es
outreg2 using m12_r2_sa4.txt, replace auto(4) addstat(a_p4, 0.0001, a_1p5, 1.5, a_10m, 1e7) e(s_p4)
w2jm12_post
outreg2 using m12_r2_sa6.txt, replace auto(6) addstat(a_10m, 1e7, a_p8, 1.234567e-8)

file open _w2jm12done using "w2j_m12_done.ok", write replace
file write _w2jm12done "ok" _n
file close _w2jm12done
"#;

    let exact_files: &[&str] = &[
        // 1. esttab postfoot() suppression, empty/space/quoted prehead/postfoot, tab plain
        "m12_pf_csv.csv",
        "m12_pf_csve.csv",
        "m12_pf_tab.tab",
        "m12_pf_tabe.tab",
        "m12_emp_tex.tex",
        "m12_emp_rtf.rtf",
        "m12_emp_csv.csv",
        "m12_emp_tab.tab",
        "m12_emp_fix.txt",
        "m12_emp_pl.txt",
        "m12_sp_tex.tex",
        "m12_sp_ph.tex",
        "m12_sp_csv.csv",
        "m12_sp_tab.tab",
        "m12_sp_pl.txt",
        "m12_sp_rtf.rtf",
        "m12_unq_tex.tex",
        "m12_mix_tex.tex",
        "m12_pl_all.txt",
        "m12_tp_def.tab",
        "m12_tp_mti.tab",
        "m12_tp_nmt.tab",
        "m12_tp_num.tab",
        "m12_tp_not.tab",
        "m12_tp_pf.tab",
        "m12_tp_se.tab",
        "m12_tp_leg.tab",
        "m12_tp_gap.tab",
        "m12_tp_dep.tab",
        "m12_tp_lbl.tab",
        "m12_mtp.tab",
        // 2. TeX expand_meta @title escaping & matrix @starlegend expansion
        "m12_msl1.tex",
        "m12_msl2.tex",
        "m12_mti1.tex",
        "m12_mti2.tex",
        "m12_mti3.tex",
        "m12_eti1.tex",
        "m12_eti2.tex",
        "m12_eti3.tex",
        // 3. esttab, tex prehead() / page / postfoot() / longtable / plain / matrix
        "m12_ph1.tex",
        "m12_ph2.tex",
        "m12_ph3.tex",
        "m12_ph4.tex",
        "m12_ph5.tex",
        "m12_ph6.tex",
        "m12_ph7.tex",
        "m12_pg1.tex",
        "m12_pg2.tex",
        "m12_pg3.tex",
        "m12_pg4.tex",
        "m12_pg5.tex",
        "m12_pg6.tex",
        "m12_pg7.tex",
        "m12_mpg1.tex",
        "m12_mpg2.tex",
        "m12_mpg3.tex",
        "m12_mpg4.tex",
        "m12_mpg5.tex",
        "m12_mpg6.tex",
        "m12_mpg7.tex",
        // 4. outreg2 auto(sig) & stat_auto_format boundaries
        "m12_o2_a1.txt",
        "m12_o2_a2.txt",
        "m12_o2_a3.txt",
        "m12_o2_a4.txt",
        "m12_o2_a5.txt",
        "m12_o2_st.txt",
        // 5. Further cases
        "m12_r2_fix.txt",
        "m12_r2_cel.txt",
        "m12_r2_tab.tab",
        "m12_r2_csv.csv",
        "m12_r2_eo.txt",
        "m12_r2_eof.txt",
        "m12_r2_plt.txt",
        "m12_r2_plg.txt",
        "m12_r2_clg.csv",
        "m12_r2_tnn.tab",
        "m12_r2_df1.tex",
        "m12_r2_df2.tex",
        "m12_r2_ns1.tex",
        "m12_r2_ns2.tex",
        "m12_r2_ns3.tex",
        "m12_r2_ltn.tex",
        "m12_r2_ltp.tex",
        "m12_r2_mlt.tex",
        "m12_r2_pbk.tex",
        "m12_r2_epb.tex",
        "m12_r2_sa1.txt",
        "m12_r2_sa4.txt",
        "m12_r2_sa6.txt",
    ];

    assert_exact_files("m12", script, exact_files);
}

/// Table-export parity (live StataNow/SE 19.5 byte-exact):
/// 1. `outreg2` `stat_auto_format`: `addstat()` values just above `1e6` whose `sig`-decimal sci
///    form rounds back to `1.00...0e+06` (`1000001` under `auto(1..6)`) render as plain `1000000`
///    (while `e()` uses scientific), and inclusive `-5e-11` underflow (`"0"` for `addstat()`,
///    `"-0"` for `e()`, plus `-5.01e-11` under `auto(2)` -> `"-0"` in `addstat()`). Closes M12
///    P3-1.
/// 2. `esttab_tex` (`render_tex` & `render_rtf_body`): `nostar` / `plain` / `cells(...)` combined
///    with `stats(..., star)` activates `@starlegend` and column star-width padding (raw `* p<...`
///    under `nostar`/`plain`, `\sym{*}` / `{\super *}` under `cells(...)`). Closes M12 R2
///    P3-2.
/// 3. `outreg2, tex` `addtext()` value escaping (`<` -> `$<$`, `>` -> `$>$`, `%` -> `$`, `#` ->
///    `\#`, `_` -> `\_` before `<`/`>`). Fixes `10.7910/dvn/cyxvlk` `table3.tex` & `table4.tex`.
/// 4. `outreg2, label` on combined factor + time-series terms (`0L.g`, `1bL.g`, `0bL2.g`, `1L2.g`,
///    `0F.g`) and case-insensitive / implicit-`1` TS matching in `keep()` / `drop()` / `sortvar()`
///    (`l.x1`, `l1.x1`, `d1.z1`, `l2.x2`). Fixes `10.7910/dvn/svyqrt` `decay`, `interaction`,
///    `altparty`, `diff`.
#[test]
fn wave2j_m13_table_export_parity() {
    let script = r##"
clear all
set obs 60
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen byte g = mod(_n, 3)
label var g "GOPhouse"
label define glbl13 0 "Zero" 1 "One" 2 "Two"
gen byte gv = g
label var gv "GOPval"
label values gv glbl13
gen double x1 = sin(_n * 0.7)
label var x1 "GOPseatHouse"
gen double x2 = cos(_n * 0.5)
label var x2 "GOPseatSen"
gen double z1 = sin(_n * 1.1)
gen double y = 1 + 2*x1 - 0.5*x2 + 0.3*g + 0.2*z1 + 0.1*sin(_n * 1.7)

* 1. outreg2 stat_auto_format 1e6 re-rounding & inclusive -5e-11 underflow (M12 Carbon R2 P3-1)
program define w2jm13_es, eclass
    ereturn scalar s_n5 = -5e-11
    ereturn scalar s_p5 = 5e-11
    ereturn scalar s_n501 = -5.01e-11
    ereturn scalar s_1m1 = 1000001
    ereturn scalar s_1m50 = 1000050
    ereturn scalar s_1m499 = 1000499
    ereturn scalar s_1m500 = 1000500
    ereturn scalar s_n1m1 = -1000001
end
quietly reg y x1 x2
w2jm13_es
foreach k in 1 2 3 4 5 6 {
    outreg2 using m13_o2_k`k'.txt, replace auto(`k') ///
        addstat(a_n5, -5e-11, a_p5, 5e-11, a_n501, -5.01e-11, a_p501, 5.01e-11, a_1m1, 1000001, a_1m50, 1000050, a_1m499, 1000499, a_1m500, 1000500, a_n1m1, -1000001) ///
        e(s_n5 s_p5 s_n501 s_1m1 s_1m50 s_1m499 s_1m500 s_n1m1)
}

* 2. esttab tex & rtf stats(..., star) with nostar / plain / wide (M12 Carbon R2 P3-2)
eststo clear
eststo m1: quietly reg y x1
esttab m1 using m13_st_tx1.tex, replace tex nostar stats(N F, star) note("N1 @starlegend") addnotes("A1 @starlegend")
esttab m1 using m13_st_tx2.tex, replace tex nostar stats(N F, star(F)) note("N1 @starlegend")
esttab m1 using m13_st_tx3.tex, replace tex nostar stats(N F, star) postfoot("% @starlegend" "\end{tabular}")
esttab m1 using m13_st_tx4.tex, replace tex nostar stats(N F, star) legend
esttab m1 using m13_st_tx5.tex, replace tex nostar stats(N F, star) nolegend
esttab m1 using m13_st_tx6.tex, replace tex plain stats(N F, star) note("N1 @starlegend")
esttab m1 using m13_st_tx7.tex, replace tex wide nostar stats(N F, star) note("N1 @starlegend")
esttab m1 using m13_st_tx8.tex, replace tex cells(b) stats(N F, star fmt(0 2)) note("N1 @starlegend")
esttab m1 using m13_st_tx9.tex, replace tex cells(b) stats(N F, star fmt(0 2)) legend
esttab m1 using m13_st_rt1.rtf, replace rtf nostar stats(N F, star) note("N1 @starlegend") addnotes("A1 @starlegend")
esttab m1 using m13_st_rt2.rtf, replace rtf nostar stats(N F, star) postfoot("@starlegend")
esttab m1 using m13_st_rt3.rtf, replace rtf stats(N F, star) note("N1 @starlegend") addnotes("A1 @starlegend")

* 3. outreg2 tex addtext() cell escaping (cyxvlk table3.tex / table4.tex)
quietly reg y x1 x2
outreg2 using m13_at_esc.tex, replace tex(frag) addtext(Delta, ">=0", Range, "<0", Leq, "<=1", Und, "a_b", Pct, "50%", Hash, "#1", Amp, "a&b", Both, "x_1 < 0 > 1")
outreg2 using m13_at_app.tex, replace tex addtext(Delta, ">=0")
quietly reg y x1
outreg2 using m13_at_app.tex, append tex addtext(Delta, "<0")
outreg2 using m13_at_lbl.tex, replace tex(frag) addtext("L_1 50% #1 <0 >1", "V_1 50% #1 <0 >1")
outreg2 using m13_at_lbl2.tex, replace tex(frag) addtext("L_1 50% #1 <0 >1", "V_1 <0 >1", "Tail_2 <0", "V_2 >=0")
quietly mlogit g x1
outreg2 using m13_at_eq.tex, replace tex(frag) onecol addtext("L_1 50% #1 <0 >1", "V_1 <0 >1")

* 4. outreg2 label on FV+TS terms & case-insensitive/implicit-1 TS keep/drop/sortvar (svyqrt)
quietly reg y ib1.L.g L.x1 L2.x2 D.z1
outreg2 using m13_fv_ts1.txt, replace label
outreg2 using m13_fv_ts1.tex, replace tex(frag) label
quietly reg y iL.g L.x1
outreg2 using m13_fv_ts2.txt, replace label
quietly reg y ib1.L2.g L2.x1
outreg2 using m13_fv_ts3.txt, replace label
quietly reg y ib1.F.g F2.x1
outreg2 using m13_fv_ts4.txt, replace label
quietly reg y ib1.L.gv
outreg2 using m13_fv_ts5.txt, replace label
quietly reg y ib1.gv
outreg2 using m13_fv_ts6.txt, replace label
quietly reg y z1 L.x1 L2.x2 D.z1
outreg2 using m13_ts_kp1.txt, replace keep(l.x1 l2.x2 d.z1)
outreg2 using m13_ts_kp2.txt, replace keep(l1.x1 d1.z1)
outreg2 using m13_ts_dr1.txt, replace drop(l.x1 d1.z1)
quietly reg y z1 L.x1
outreg2 using m13_ts_sv1.txt, replace label
quietly reg y z1 L.x2
outreg2 using m13_ts_sv1.txt, append label sortvar(l.x1 l.x2 z1)
quietly reg y z1 L.x1
outreg2 using m13_ts_sv2.txt, replace
quietly reg y z1 L2.x2
outreg2 using m13_ts_sv2.txt, append sortvar(l1.x1 l2.x2 z1)

* 5. Carbon R1 lock cases (P1-1, P1-2, P2-1, P2-2, P2-3, P3-1, P3-2)
* P1-1: outreg2 sortvar() does NOT normalize FV+TS, # interactions, or TS wildcards
quietly reg y ib1.L.g z1
outreg2 using m13_r2_sv_fvts1.txt, replace
quietly reg y ib1.L2.g z1
outreg2 using m13_r2_sv_fvts1.txt, append sortvar(2l.g z1)
quietly reg y ib1.L.g z1
outreg2 using m13_r2_sv_fvts2.txt, replace
quietly reg y ib1.L2.g z1
outreg2 using m13_r2_sv_fvts2.txt, append sortvar(1L.g z1)
quietly reg y z1
outreg2 using m13_r2_sv_int.txt, replace
quietly reg y i.g##c.L.x1 z1
outreg2 using m13_r2_sv_int.txt, append sortvar(2.g#cl.x1 z1)
quietly reg y z1 L.x1
outreg2 using m13_r2_sv_wild.txt, replace
quietly reg y z1 L.x2 L2.x1
outreg2 using m13_r2_sv_wild.txt, append sortvar(l.* z1)

* P1-2: outreg2 keep/drop TS wildcards with a string variable in dataset
gen str5 s_str = "hello"
quietly reg y z1 L.x1 L2.x2
outreg2 using m13_r2_str_dr1.txt, replace drop(l.*)
outreg2 using m13_r2_str_dr2.txt, replace drop(L.*)
outreg2 using m13_r2_str_dr3.txt, replace drop(l.x*)
outreg2 using m13_r2_str_kp3.txt, replace keep(l.x*)
capture outreg2 using m13_r2_str_kp1.txt, replace keep(l.*)
assert _rc == 109
capture outreg2 using m13_r2_str_kp2.txt, replace keep(L.*)
assert _rc == 109
drop s_str

* P2-1: esttab rtf stats(..., layout(...) star(...))
eststo clear
eststo m1: quietly reg y x1
eststo m2: quietly reg y x1 x2
esttab m1 m2 using m13_r2_rt_lay.rtf, replace rtf wide nostar stats(N F, layout("@ @") star(F)) note("N1 @starlegend")

* P2-2: outreg2 keep/drop continuous-TS interactions, commuted compound TS, dotted FV+TS
quietly reg y i.g##c.L.x1 z1
outreg2 using m13_r2_int_kp.txt, replace keep(1.g#cl.x1 2.g#cL1.x1 l.x1)
quietly reg y dl.x1 z1
outreg2 using m13_r2_dl_kp.txt, replace keep(dl.x1)
quietly reg y ib1.L.g z1
outreg2 using m13_r2_dot_kp1.txt, replace keep(0.L.g)
outreg2 using m13_r2_dot_kp2.txt, replace keep(ib1.L.g)
outreg2 using m13_r2_dot_dr1.txt, replace drop(0.L.g)
outreg2 using m13_r2_dot_dr2.txt, replace drop(ib1.L.g)

* P2-3: estout style(tex) legend & esttab plain + explicit legend (TeX & RTF)
estout m1 using m13_r2_eo_leg.tex, replace style(tex) stats(N F, star fmt(0 4)) legend
esttab m1 using m13_r2_pl_cb.tex, replace tex plain cells(b) stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r2_pl_cb.rtf, replace rtf plain cells(b) stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r2_pl_st.tex, replace tex plain star stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r2_pl_st.rtf, replace rtf plain star stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r2_pl_ns.tex, replace tex plain stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r2_pl_ns.rtf, replace rtf plain stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r3_pl_sa.tex, replace tex plain staraux legend
esttab m1 using m13_r3_pl_sa.rtf, replace rtf plain staraux legend
esttab m1 using m13_r3_pl_sas.tex, replace tex plain staraux stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r3_pl_sas.rtf, replace rtf plain staraux stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r3_pl_nsa.tex, replace tex plain not staraux legend
esttab m1 using m13_r3_pl_nsa.rtf, replace rtf plain not staraux legend
esttab m1 using m13_r3_cb_ns.tex, replace tex cells(b) nostar stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r3_cb_ns.rtf, replace rtf cells(b) nostar stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r3_pl_cb_ns.tex, replace tex plain cells(b) nostar stats(N F, star fmt(0 2)) legend
esttab m1 using m13_r3_pl_cb_ns.rtf, replace rtf plain cells(b) nostar stats(N F, star fmt(0 2)) legend

* P3-1: stat_auto_format underflow checked after %9.0g rounding
program define w2jm13_r2_es, eclass
    ereturn scalar s_p499999 = 4.999999e-11
    ereturn scalar s_p49994  = 4.9994e-11
    ereturn scalar s_p4994   = 4.994e-11
    ereturn scalar s_n5004   = -5.004e-11
    ereturn scalar s_n5006   = -5.006e-11
end
quietly reg y x1
w2jm13_r2_es
outreg2 using m13_r2_uf3.txt, replace auto(3) ///
    addstat(a_p499999, 4.999999e-11, a_p49994, 4.9994e-11, a_p4994, 4.994e-11, a_n5004, -5.004e-11, a_n5006, -5.006e-11) ///
    e(s_p499999 s_p49994 s_p4994 s_n5004 s_n5006)

* P3-2: outreg2 tex Column 2+ unconditional _ escaping inside $ ... $
quietly reg y x1
outreg2 using m13_r2_math_sp.tex, replace tex(frag) ///
    addtext("NL_m $ 1_a $", "$ 2_b $", "Last_m $ 3_c $", "$ 4_d < 5 $")
quietly mlogit g x1
outreg2 using m13_r2_eq_math.tex, replace tex(frag) onecol ///
    addtext("EQ_nl $ 1_a $", "$ 2_b $", "EQ_last $ 3_c $", "$ 4_d < 5 $")

file open _w2jm13done using "w2j_m13_done.ok", write replace
file write _w2jm13done "ok" _n
file close _w2jm13done
"##;

    let exact_files: &[&str] = &[
        // 1. outreg2 stat_auto_format boundaries
        "m13_o2_k1.txt",
        "m13_o2_k2.txt",
        "m13_o2_k3.txt",
        "m13_o2_k4.txt",
        "m13_o2_k5.txt",
        "m13_o2_k6.txt",
        // 2. esttab tex & rtf stats(..., star)
        "m13_st_tx1.tex",
        "m13_st_tx2.tex",
        "m13_st_tx3.tex",
        "m13_st_tx4.tex",
        "m13_st_tx5.tex",
        "m13_st_tx6.tex",
        "m13_st_tx7.tex",
        "m13_st_tx8.tex",
        "m13_st_tx9.tex",
        "m13_st_rt1.rtf",
        "m13_st_rt2.rtf",
        "m13_st_rt3.rtf",
        // 3. outreg2 tex addtext() escaping
        "m13_at_esc.tex",
        "m13_at_app.tex",
        "m13_at_lbl.tex",
        "m13_at_lbl2.tex",
        "m13_at_eq.tex",
        // 4. outreg2 label FV+TS & case-insensitive TS keep/drop/sortvar
        "m13_fv_ts1.txt",
        "m13_fv_ts1.tex",
        "m13_fv_ts2.txt",
        "m13_fv_ts3.txt",
        "m13_fv_ts4.txt",
        "m13_fv_ts5.txt",
        "m13_fv_ts6.txt",
        "m13_ts_kp1.txt",
        "m13_ts_kp2.txt",
        "m13_ts_dr1.txt",
        "m13_ts_sv1.txt",
        "m13_ts_sv2.txt",
        // 5. Lock cases
        "m13_r2_sv_fvts1.txt",
        "m13_r2_sv_fvts2.txt",
        "m13_r2_sv_int.txt",
        "m13_r2_sv_wild.txt",
        "m13_r2_str_dr1.txt",
        "m13_r2_str_dr2.txt",
        "m13_r2_str_dr3.txt",
        "m13_r2_str_kp3.txt",
        "m13_r2_rt_lay.rtf",
        "m13_r2_int_kp.txt",
        "m13_r2_dl_kp.txt",
        "m13_r2_dot_kp1.txt",
        "m13_r2_dot_kp2.txt",
        "m13_r2_dot_dr1.txt",
        "m13_r2_dot_dr2.txt",
        "m13_r2_eo_leg.tex",
        "m13_r2_pl_cb.tex",
        "m13_r2_pl_cb.rtf",
        "m13_r2_pl_st.tex",
        "m13_r2_pl_st.rtf",
        "m13_r2_pl_ns.tex",
        "m13_r2_pl_ns.rtf",
        "m13_r3_pl_sa.tex",
        "m13_r3_pl_sa.rtf",
        "m13_r3_pl_sas.tex",
        "m13_r3_pl_sas.rtf",
        "m13_r3_pl_nsa.tex",
        "m13_r3_pl_nsa.rtf",
        "m13_r3_cb_ns.tex",
        "m13_r3_cb_ns.rtf",
        "m13_r3_pl_cb_ns.tex",
        "m13_r3_pl_cb_ns.rtf",
        "m13_r2_uf3.txt",
        "m13_r2_math_sp.tex",
        "m13_r2_eq_math.tex",
    ];

    assert_exact_files("m13", script, exact_files);
}

/// Table-export parity (live StataNow/SE 19.5 byte-exact):
/// 1. `outreg2` `e(all)` canonical scalar ordering for `dprobit`, `logistic`, `ologit`,
///    `oprobit`, `mlogit`, `clogit`, and `tobit` across default, `vce(robust)`, and
///    `vce(cluster id)` (fixes `10.7910/dvn1/22636` `Table7_*`).
/// 2. `outreg2, label` on `bn.` factor stripes (`1bn.g`, `2bn.g`, `1bn.gv` with value labels)
///    rendering `<label> = <digits>b,` via the operator-prefix rule.
/// 3. `esttab` / `estout` parity across `.tex`, `.rtf`, `.txt`, `.csv`, `.tab`: `starlevels(...)`
///    does not override `plain`'s `nostar` (or `estout`'s
///    no-star default), `plain star notes` / `plain wide star notes` emit the `second row` /
///    `second column` note and legend, `plain brackets` wraps `[...]` while preserving `plain`
///    footnote semantics, and `estout.rs` renderers sync `any_stat_star`, per-column `wide` star
///    widths, `@starlegend`, `suppress_esttab_legend`, and `estout, style(fixed)` legend.
#[test]
fn wave2j_m14_table_export_parity() {
    let script = r##"
clear all
set obs 200
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen byte g = mod(_n, 3) + 1
label var g "GroupVar"
label define gl14 1 "One" 2 "Two" 3 "Three"
gen byte gv = g
label var gv "LabeledGroup"
label values gv gl14
gen double x1 = sin(_n * 0.7) + 0.2 * cos(_n * 3.1)
gen double x2 = cos(_n * 0.5) + 0.2 * sin(_n * 2.3)
gen double lin = 0.5 * x1 - 0.3 * x2 + 0.8 * sin(_n * 1.9)
gen byte yb = (lin > 0)
gen byte yo = cond(lin < -0.6, 1, cond(lin < 0.0, 2, cond(lin < 0.6, 3, 4)))
gen double y = 1 + 2 * x1 - 0.5 * x2 + 0.5 * g + 0.3 * sin(_n * 1.7)
gen double yc = max(0, y)

* 1. outreg2 e(all) canonical scalar order (dprobit, logistic, ologit, oprobit, mlogit, clogit, tobit)
quietly dprobit yb x1 x2
outreg2 using m14_ea_dprob_def.txt, replace e(all)
quietly dprobit yb x1 x2, vce(cluster id)
outreg2 using m14_ea_dprob_clu.txt, replace e(all)
quietly logistic yb x1 x2
outreg2 using m14_ea_lgtic_def.txt, replace e(all)
quietly logistic yb x1 x2, vce(cluster id)
outreg2 using m14_ea_lgtic_clu.txt, replace e(all)
quietly ologit yo x1 x2
outreg2 using m14_ea_olog_def.txt, replace e(all)
quietly ologit yo x1 x2, vce(cluster id)
outreg2 using m14_ea_olog_clu.txt, replace e(all)
quietly oprobit yo x1 x2
outreg2 using m14_ea_oprob_def.txt, replace e(all)
quietly oprobit yo x1 x2, vce(cluster id)
outreg2 using m14_ea_oprob_clu.txt, replace e(all)
quietly mlogit yo x1 x2
outreg2 using m14_ea_mlog_def.txt, replace e(all)
quietly mlogit yo x1 x2, vce(cluster id)
outreg2 using m14_ea_mlog_clu.txt, replace e(all)
quietly clogit yb x1 x2, group(id)
outreg2 using m14_ea_clog_def.txt, replace e(all)
quietly clogit yb x1 x2, group(id) vce(robust)
outreg2 using m14_ea_clog_rob.txt, replace e(all)
quietly clogit yb x1 x2, group(id) vce(cluster id)
outreg2 using m14_ea_clog_clu.txt, replace e(all)
quietly tobit yc x1 x2, ll(0)
outreg2 using m14_ea_tob_def.txt, replace e(all)
quietly tobit yc x1 x2, ll(0) vce(robust)
outreg2 using m14_ea_tob_rob.txt, replace e(all)
quietly tobit yc x1 x2, ll(0) vce(cluster id)
outreg2 using m14_ea_tob_clu.txt, replace e(all)

* 2. outreg2 label on bn. factor levels (with/without value labels, subsets, tex, append)
quietly reg y x1 ibn.g, nocons
outreg2 using m14_bn_nc.txt, replace label
outreg2 using m14_bn_nc.tex, replace tex(frag) label
quietly reg y x1 ibn.gv, nocons
outreg2 using m14_bn_vl.txt, replace label
quietly reg y x1 ibn.g
outreg2 using m14_bn_cons.txt, replace label
quietly reg y x1 ibn.g if g >= 2, nocons
outreg2 using m14_bn_sub.txt, replace label
quietly reg y x1 i.g
outreg2 using m14_bn_app.txt, replace label
quietly reg y x1 ibn.g, nocons
outreg2 using m14_bn_app.txt, append label

* 3. esttab / estout R3-P3-1 closure across tex, rtf, txt, csv, tab
eststo clear
eststo m1: quietly reg y x1 x2
foreach ext in tex rtf txt csv {
    local fmt = cond("`ext'"=="txt", "", "`ext'")
    esttab m1 using m14_pl_sl.`ext', replace `fmt' plain starlevels(* 0.1 ** 0.05)
    esttab m1 using m14_pl_sl_leg.`ext', replace `fmt' plain starlevels(* 0.1 ** 0.05) legend
    esttab m1 using m14_pl_st_sl.`ext', replace `fmt' plain star starlevels(* 0.1 ** 0.05)
    esttab m1 using m14_pl_st_sl_leg.`ext', replace `fmt' plain star starlevels(* 0.1 ** 0.05) legend
    esttab m1 using m14_pl_sl_st_n.`ext', replace `fmt' plain starlevels(* 0.1 ** 0.05) star notes
    esttab m1 using m14_pl_st_n.`ext', replace `fmt' plain star notes
    esttab m1 using m14_pl_st_not_n.`ext', replace `fmt' plain star not notes
    esttab m1 using m14_pl_w_st_n.`ext', replace `fmt' plain wide star notes
    esttab m1 using m14_pl_pa_st_n.`ext', replace `fmt' plain parentheses star notes
    esttab m1 using m14_pl_br_st_n.`ext', replace `fmt' plain brackets star notes
    esttab m1 using m14_pl_br_nopa.`ext', replace `fmt' plain brackets noparentheses
    esttab m1 using m14_pl_br_pa_n.`ext', replace `fmt' plain brackets parentheses notes
    esttab m1 using m14_pl_ci_n.`ext', replace `fmt' plain ci notes
    esttab m1 using m14_pl_ci_pa_n.`ext', replace `fmt' plain ci parentheses notes
    esttab m1 using m14_pl_se_st_n.`ext', replace `fmt' plain se star notes
    esttab m1 using m14_pl_n.`ext', replace `fmt' plain notes
    esttab m1 using m14_w_nopa_n.`ext', replace `fmt' wide noparentheses notes
    esttab m1 using m14_ns_st_meta.`ext', replace `fmt' nostar stats(N F, star fmt(0 2)) note("N1 @starlegend") addnotes("A1 @starlegend")
    esttab m1 using m14_pl_st_meta.`ext', replace `fmt' plain stats(N F, star fmt(0 2)) note("N1 @starlegend")
    esttab m1 using m14_pl_cb_leg.`ext', replace `fmt' plain cells(b) stats(N F, star fmt(0 2)) legend
    esttab m1 using m14_cb_ns_leg.`ext', replace `fmt' cells(b) nostar stats(N F, star fmt(0 2)) legend
    esttab m1 using m14_pl_sa_leg.`ext', replace `fmt' plain staraux legend
}
esttab m1 using m14_tab_ns_meta.txt, replace tab nostar stats(N F, star fmt(0 2)) note("N1 @starlegend") addnotes("A1 @starlegend")
esttab m1 using m14_tab_pl_meta.txt, replace tab plain stats(N F, star fmt(0 2)) note("N1 @starlegend")
esttab m1 using m14_tab_pl_st_n.txt, replace tab plain star notes
esttab m1 using m14_tab_pl_cb_leg.txt, replace tab plain cells(b) stats(N F, star fmt(0 2)) legend
esttab m1 using m14_txt_pl_pf.txt, replace plain stats(N F, star fmt(0 2)) postfoot("PF @starlegend")
estout m1 using m14_eo_sl.txt, replace starlevels(* 0.1 ** 0.05)
estout m1 using m14_eo_sl_c.txt, replace cells(b(star)) starlevels(* 0.1 ** 0.05)
estout m1 using m14_eo_sl.tex, replace style(tex) starlevels(* 0.1 ** 0.05)
estout m1 using m14_eo_sl_c.tex, replace style(tex) cells(b(star)) starlevels(* 0.1 ** 0.05)
estout m1 using m14_eo_tab_leg.txt, replace style(tab) stats(N F, star fmt(0 2)) legend
estout m1 using m14_eo_fix_leg.txt, replace style(fixed) stats(N F, star fmt(0 2)) legend

* 4. Carbon R1 findings closure (R1-P1-1, R1-P2-1, R1-P2-2, R1-P2-3, R1-P3-1)
gen double longvar10c = 0.3 * x1 + 0.2 * x2 + 0.1 * sin(_n * 2.1)
eststo m1_lv: quietly reg y x1 longvar10c
foreach pair in "tex tex" "rtf rtf" "txt fixed" "csv csv" {
    local ext : word 1 of `pair'
    local fmt : word 2 of `pair'
    esttab m1_lv using m14_r2_pl_ci_c.`ext', replace `fmt' plain ci compress notes
    esttab m1_lv using m14_r2_ci_w.`ext', replace `fmt' ci wide
    esttab m1_lv using m14_r2_ci_w_c.`ext', replace `fmt' ci wide compress
    esttab m1_lv using m14_r2_pl_ci_w.`ext', replace `fmt' plain ci wide notes
    esttab m1_lv using m14_r2_pl_ci_w_c.`ext', replace `fmt' plain ci wide compress notes
    esttab m1_lv using m14_r2_pl_ci_w_s.`ext', replace `fmt' plain ci wide star notes
    esttab m1_lv using m14_r2_br_nopa.`ext', replace `fmt' brackets noparentheses
    esttab m1_lv using m14_r2_ci_br_nopa.`ext', replace `fmt' ci brackets noparentheses
    esttab m1_lv using m14_r2_w_br_nopa.`ext', replace `fmt' wide brackets noparentheses
    esttab m1_lv using m14_r2_ci_oc.`ext', replace `fmt' ci onecell
    esttab m1_lv using m14_r2_ci_oc_c.`ext', replace `fmt' ci onecell compress
    esttab m1_lv using m14_r2_pl_oc.`ext', replace `fmt' plain onecell notes
    esttab m1_lv using m14_r2_pl_ci_oc.`ext', replace `fmt' plain ci onecell notes
}
esttab m1_lv using m14_r2_pl_c.txt, replace plain compress
esttab m1_lv using m14_r2_pl_ci_cl.txt, replace plain ci collabels("Est/95CI")
esttab m1_lv using m14_r2_pl_ci_cln.txt, replace plain ci collabels(none)
esttab m1_lv using m14_r2_pl_ci_w_cl.txt, replace plain ci wide collabels("Est" "95CI")

* 5. Carbon R2 findings closure (R2-P2-1 wide onecell cycling widths + R2-P3-1 collabels parity)
eststo m2_lv: quietly reg y x1 x2 longvar10c
eststo m3_lv: quietly reg y x2 longvar10c
foreach pair in "tex tex" "rtf rtf" "txt fixed" "csv csv" {
    local ext : word 1 of `pair'
    local fmt : word 2 of `pair'
    esttab m1_lv using m14_r3_cwo1.`ext', replace `fmt' ci wide onecell
    esttab m1_lv m2_lv m3_lv using m14_r3_cwo3.`ext', replace `fmt' ci wide onecell
    esttab m1_lv m2_lv m3_lv using m14_r3_cwo3c.`ext', replace `fmt' ci wide onecell compress
    esttab m1_lv m2_lv m3_lv using m14_r3_pcwo3.`ext', replace `fmt' plain ci wide onecell notes
    esttab m1_lv m2_lv using m14_r3_wo2.`ext', replace `fmt' wide onecell
    esttab m1_lv m2_lv using m14_r3_cl_part.`ext', replace `fmt' plain ci wide collabels("Est")
    esttab m1_lv m2_lv using m14_r3_cl_ps.`ext', replace `fmt' plain ci wide collabels("Est", prefix("[") suffix("]"))
    esttab m1_lv m2_lv using m14_r3_cl_psdef.`ext', replace `fmt' plain ci wide collabels(, prefix("[") suffix("]"))
    esttab m1_lv m2_lv using m14_r3_cl_np.`ext', replace `fmt' ci wide collabels("Est" "95CI")
    esttab m1_lv m2_lv using m14_r3_cl_npps.`ext', replace `fmt' ci wide collabels(, prefix("[") suffix("]"))
}
esttab m1_lv m2_lv using m14_r3_cl_tab.txt, replace tab plain ci wide collabels("Est", prefix("[") suffix("]"))
estout m1_lv m2_lv using m14_r3_eo_cln.txt, replace style(fixed) collabels(none)
estout m1_lv m2_lv using m14_r3_eo_clps.txt, replace style(tab) cells("b se") collabels("Est", prefix("[") suffix("]"))

file open _w2jm14done using "w2j_m14_done.ok", write replace
file write _w2jm14done "ok" _n
file close _w2jm14done
capture assert 1 == 1
"##;

    let exact_files: &[&str] = &[
        // 1. outreg2 e(all) byte-exact (logistic, mlogit)
        "m14_ea_lgtic_def.txt",
        "m14_ea_lgtic_clu.txt",
        "m14_ea_mlog_def.txt",
        "m14_ea_mlog_clu.txt",
        // 2. outreg2 label on bn. factor levels
        "m14_bn_nc.txt",
        "m14_bn_nc.tex",
        "m14_bn_vl.txt",
        "m14_bn_cons.txt",
        "m14_bn_sub.txt",
        "m14_bn_app.txt",
        // 3. esttab / estout R3-P3-1 closure across tex, rtf, txt, csv, tab
        "m14_pl_sl.tex",
        "m14_pl_sl.rtf",
        "m14_pl_sl.txt",
        "m14_pl_sl.csv",
        "m14_pl_sl_leg.tex",
        "m14_pl_sl_leg.rtf",
        "m14_pl_sl_leg.txt",
        "m14_pl_sl_leg.csv",
        "m14_pl_st_sl.tex",
        "m14_pl_st_sl.rtf",
        "m14_pl_st_sl.txt",
        "m14_pl_st_sl.csv",
        "m14_pl_st_sl_leg.tex",
        "m14_pl_st_sl_leg.rtf",
        "m14_pl_st_sl_leg.txt",
        "m14_pl_st_sl_leg.csv",
        "m14_pl_sl_st_n.tex",
        "m14_pl_sl_st_n.rtf",
        "m14_pl_sl_st_n.txt",
        "m14_pl_sl_st_n.csv",
        "m14_pl_st_n.tex",
        "m14_pl_st_n.rtf",
        "m14_pl_st_n.txt",
        "m14_pl_st_n.csv",
        "m14_pl_st_not_n.tex",
        "m14_pl_st_not_n.rtf",
        "m14_pl_st_not_n.txt",
        "m14_pl_st_not_n.csv",
        "m14_pl_w_st_n.tex",
        "m14_pl_w_st_n.rtf",
        "m14_pl_w_st_n.txt",
        "m14_pl_w_st_n.csv",
        "m14_pl_pa_st_n.tex",
        "m14_pl_pa_st_n.rtf",
        "m14_pl_pa_st_n.txt",
        "m14_pl_pa_st_n.csv",
        "m14_pl_br_st_n.tex",
        "m14_pl_br_st_n.rtf",
        "m14_pl_br_st_n.txt",
        "m14_pl_br_st_n.csv",
        "m14_pl_br_nopa.tex",
        "m14_pl_br_nopa.rtf",
        "m14_pl_br_nopa.txt",
        "m14_pl_br_nopa.csv",
        "m14_pl_br_pa_n.tex",
        "m14_pl_br_pa_n.rtf",
        "m14_pl_br_pa_n.txt",
        "m14_pl_br_pa_n.csv",
        "m14_pl_ci_n.tex",
        "m14_pl_ci_n.rtf",
        "m14_pl_ci_n.txt",
        "m14_pl_ci_n.csv",
        "m14_pl_ci_pa_n.tex",
        "m14_pl_ci_pa_n.rtf",
        "m14_pl_ci_pa_n.txt",
        "m14_pl_ci_pa_n.csv",
        "m14_pl_se_st_n.tex",
        "m14_pl_se_st_n.rtf",
        "m14_pl_se_st_n.txt",
        "m14_pl_se_st_n.csv",
        "m14_pl_n.tex",
        "m14_pl_n.rtf",
        "m14_pl_n.txt",
        "m14_pl_n.csv",
        "m14_w_nopa_n.tex",
        "m14_w_nopa_n.rtf",
        "m14_w_nopa_n.txt",
        "m14_w_nopa_n.csv",
        "m14_ns_st_meta.tex",
        "m14_ns_st_meta.rtf",
        "m14_ns_st_meta.txt",
        "m14_ns_st_meta.csv",
        "m14_pl_st_meta.tex",
        "m14_pl_st_meta.rtf",
        "m14_pl_st_meta.txt",
        "m14_pl_st_meta.csv",
        "m14_pl_cb_leg.tex",
        "m14_pl_cb_leg.rtf",
        "m14_pl_cb_leg.txt",
        "m14_pl_cb_leg.csv",
        "m14_cb_ns_leg.tex",
        "m14_cb_ns_leg.rtf",
        "m14_cb_ns_leg.txt",
        "m14_cb_ns_leg.csv",
        "m14_pl_sa_leg.tex",
        "m14_pl_sa_leg.rtf",
        "m14_pl_sa_leg.txt",
        "m14_pl_sa_leg.csv",
        "m14_tab_ns_meta.txt",
        "m14_tab_pl_meta.txt",
        "m14_tab_pl_st_n.txt",
        "m14_tab_pl_cb_leg.txt",
        "m14_txt_pl_pf.txt",
        "m14_eo_sl.txt",
        "m14_eo_sl_c.txt",
        "m14_eo_sl.tex",
        "m14_eo_sl_c.tex",
        "m14_eo_tab_leg.txt",
        "m14_eo_fix_leg.txt",
        // 4. Further cases
        "m14_r2_pl_ci_c.tex",
        "m14_r2_pl_ci_c.rtf",
        "m14_r2_pl_ci_c.txt",
        "m14_r2_pl_ci_c.csv",
        "m14_r2_ci_w.tex",
        "m14_r2_ci_w.rtf",
        "m14_r2_ci_w.txt",
        "m14_r2_ci_w.csv",
        "m14_r2_ci_w_c.tex",
        "m14_r2_ci_w_c.rtf",
        "m14_r2_ci_w_c.txt",
        "m14_r2_ci_w_c.csv",
        "m14_r2_pl_ci_w.tex",
        "m14_r2_pl_ci_w.rtf",
        "m14_r2_pl_ci_w.txt",
        "m14_r2_pl_ci_w.csv",
        "m14_r2_pl_ci_w_c.tex",
        "m14_r2_pl_ci_w_c.rtf",
        "m14_r2_pl_ci_w_c.txt",
        "m14_r2_pl_ci_w_c.csv",
        "m14_r2_pl_ci_w_s.tex",
        "m14_r2_pl_ci_w_s.rtf",
        "m14_r2_pl_ci_w_s.txt",
        "m14_r2_pl_ci_w_s.csv",
        "m14_r2_br_nopa.tex",
        "m14_r2_br_nopa.rtf",
        "m14_r2_br_nopa.txt",
        "m14_r2_br_nopa.csv",
        "m14_r2_ci_br_nopa.tex",
        "m14_r2_ci_br_nopa.rtf",
        "m14_r2_ci_br_nopa.txt",
        "m14_r2_ci_br_nopa.csv",
        "m14_r2_w_br_nopa.tex",
        "m14_r2_w_br_nopa.rtf",
        "m14_r2_w_br_nopa.txt",
        "m14_r2_w_br_nopa.csv",
        "m14_r2_ci_oc.tex",
        "m14_r2_ci_oc.rtf",
        "m14_r2_ci_oc.txt",
        "m14_r2_ci_oc.csv",
        "m14_r2_ci_oc_c.tex",
        "m14_r2_ci_oc_c.rtf",
        "m14_r2_ci_oc_c.txt",
        "m14_r2_ci_oc_c.csv",
        "m14_r2_pl_oc.tex",
        "m14_r2_pl_oc.rtf",
        "m14_r2_pl_oc.txt",
        "m14_r2_pl_oc.csv",
        "m14_r2_pl_ci_oc.tex",
        "m14_r2_pl_ci_oc.rtf",
        "m14_r2_pl_ci_oc.txt",
        "m14_r2_pl_ci_oc.csv",
        "m14_r2_pl_c.txt",
        "m14_r2_pl_ci_cl.txt",
        "m14_r2_pl_ci_cln.txt",
        "m14_r2_pl_ci_w_cl.txt",
        // 5. Further cases
        "m14_r3_cwo1.tex",
        "m14_r3_cwo1.rtf",
        "m14_r3_cwo1.txt",
        "m14_r3_cwo1.csv",
        "m14_r3_cwo3.tex",
        "m14_r3_cwo3.rtf",
        "m14_r3_cwo3.txt",
        "m14_r3_cwo3.csv",
        "m14_r3_cwo3c.tex",
        "m14_r3_cwo3c.rtf",
        "m14_r3_cwo3c.txt",
        "m14_r3_cwo3c.csv",
        "m14_r3_pcwo3.tex",
        "m14_r3_pcwo3.rtf",
        "m14_r3_pcwo3.txt",
        "m14_r3_pcwo3.csv",
        "m14_r3_wo2.tex",
        "m14_r3_wo2.rtf",
        "m14_r3_wo2.txt",
        "m14_r3_wo2.csv",
        "m14_r3_cl_part.tex",
        "m14_r3_cl_part.rtf",
        "m14_r3_cl_part.txt",
        "m14_r3_cl_part.csv",
        "m14_r3_cl_ps.tex",
        "m14_r3_cl_ps.rtf",
        "m14_r3_cl_ps.txt",
        "m14_r3_cl_ps.csv",
        "m14_r3_cl_psdef.tex",
        "m14_r3_cl_psdef.rtf",
        "m14_r3_cl_psdef.txt",
        "m14_r3_cl_psdef.csv",
        "m14_r3_cl_np.tex",
        "m14_r3_cl_np.rtf",
        "m14_r3_cl_np.txt",
        "m14_r3_cl_np.csv",
        "m14_r3_cl_npps.tex",
        "m14_r3_cl_npps.rtf",
        "m14_r3_cl_npps.txt",
        "m14_r3_cl_npps.csv",
        "m14_r3_cl_tab.txt",
        "m14_r3_eo_cln.txt",
        "m14_r3_eo_clps.txt",
    ];
    // Estimators whose `outreg2, e(all)` canonical scalar order is verified verbatim across all
    // shared scalars (separate from estimator-side scalar set/value gaps).
    let eall_order_files: &[&str] = &[
        "m14_ea_dprob_def.txt",
        "m14_ea_dprob_clu.txt",
        "m14_ea_olog_def.txt",
        "m14_ea_olog_clu.txt",
        "m14_ea_oprob_def.txt",
        "m14_ea_oprob_clu.txt",
        "m14_ea_clog_def.txt",
        "m14_ea_clog_rob.txt",
        "m14_ea_clog_clu.txt",
        "m14_ea_tob_def.txt",
        "m14_ea_tob_rob.txt",
        "m14_ea_tob_clu.txt",
    ];
    let extract_eall_scalars = |txt: &str| -> Vec<String> {
        let lines: Vec<&str> = txt.lines().collect();
        let Some(obs_idx) = lines.iter().position(|l| l.starts_with("Observations\t")) else {
            return Vec::new();
        };
        lines[obs_idx + 1..]
            .iter()
            .filter_map(|l| {
                let lbl = l.split('\t').next().unwrap_or("");
                if lbl.is_empty()
                    || lbl.starts_with("Standard ")
                    || lbl.starts_with("Robust ")
                    || lbl.starts_with("***")
                {
                    None
                } else {
                    Some(lbl.to_string())
                }
            })
            .collect()
    };

    let rdir = tempfile::tempdir().unwrap();
    let mut sess = StataSession::new(rdir.path());
    let res = sess.run_script(script).expect("wave2j m14 parity script");
    assert_eq!(
        res.rc, 0,
        "wave2j m14 parity script failed:\n{}",
        res.output
    );
    assert!(
        rdir.path().join("w2j_m14_done.ok").is_file(),
        "Rustata wave2j m14 script did not reach w2j_m14_done.ok"
    );

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/differential/golden/wave2j_m14_refs.json");
    let live_dir: Option<tempfile::TempDir> = if std::env::var("RUSTATA_STATA_MODE").ok().as_deref()
        == Some("live")
    {
        let sdir = tempfile::tempdir().unwrap();
        if let Some(ado_root) = stage_temp_plus(
            sdir.path(),
            &[
                "e/eststo.ado",
                "_/_eststo.ado",
                "e/estout.ado",
                "e/esttab.ado",
                "e/estpost.ado",
                "o/outreg2.ado",
                "o/outreg.ado",
                "f/frmttable.ado",
                "l/l_cfrmt.mlib",
            ],
        ) {
            std::fs::write(
                sdir.path().join("run.do"),
                format!(
                    "sysdir set PLUS \"{}\"\nadopath ++ \"{}\"\ncapture mata: mata mlib index\n{script}",
                    ado_root.display(),
                    ado_root.display()
                ),
            )
            .unwrap();
            let status = std::process::Command::new("stata-se")
                .args(["-b", "do", "run.do"])
                .current_dir(sdir.path())
                .status()
                .expect("launch stata-se");
            let _ = std::fs::remove_file(sdir.path().join("run.log"));
            assert!(
                status.success() && sdir.path().join("w2j_m14_done.ok").is_file(),
                "live stata-se wave2j m14 parity failed (exit={status})"
            );
            if rustata_stata_test::should_update_golden() {
                let mut str_map: BTreeMap<String, String> = BTreeMap::new();
                for &f in exact_files.iter().chain(eall_order_files.iter()) {
                    let raw = norm_table_bytes(
                        f,
                        &std::fs::read(sdir.path().join(f))
                            .unwrap_or_else(|e| panic!("missing Stata output {f}: {e}")),
                    );
                    str_map.insert(f.to_string(), String::from_utf8_lossy(&raw).into_owned());
                }
                std::fs::write(
                    &golden_path,
                    serde_json::to_string_pretty(&str_map).unwrap() + "\n",
                )
                .expect("write wave2j_m14_refs.json");
            }
            Some(sdir)
        } else {
            panic!("RUSTATA_STATA_MODE=live requires staged SSC/native ado files");
        }
    } else {
        None
    };

    let refs: BTreeMap<String, String> = serde_json::from_str(
        &std::fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", golden_path.display())),
    )
    .unwrap();
    let mut failures = Vec::new();
    for file in exact_files {
        let actual = norm_table_bytes(file, &std::fs::read(rdir.path().join(file)).expect(file));
        let expected = refs
            .get(*file)
            .unwrap_or_else(|| panic!("missing golden {file}"));
        let actual_s = String::from_utf8_lossy(&actual);
        if actual_s.as_ref() != expected.as_str() {
            let al: Vec<&str> = actual_s.lines().collect();
            let el: Vec<&str> = expected.lines().collect();
            let first = (0..al.len().max(el.len()))
                .find(|&i| al.get(i) != el.get(i))
                .map(|i| {
                    format!(
                        "L{}:\n  actual:   {:?}\n  expected: {:?}",
                        i + 1,
                        al.get(i),
                        el.get(i)
                    )
                })
                .unwrap_or_else(|| "trailing newline diff".to_string());
            failures.push(format!("{file} golden mismatch ({first})"));
        }
        if let Some(ref sdir) = live_dir {
            let live_expected =
                norm_table_bytes(file, &std::fs::read(sdir.path().join(file)).expect(file));
            let live_s = String::from_utf8_lossy(&live_expected);
            if actual_s.as_ref() != live_s.as_ref() {
                failures.push(format!("{file} live Stata 19.5 mismatch"));
            }
        }
    }
    for file in eall_order_files {
        let actual = norm_table_bytes(file, &std::fs::read(rdir.path().join(file)).expect(file));
        let expected = refs
            .get(*file)
            .unwrap_or_else(|| panic!("missing golden {file}"));
        let actual_s = String::from_utf8_lossy(&actual);
        let got_order = extract_eall_scalars(&actual_s);
        let exp_order = extract_eall_scalars(expected);
        let got_common: Vec<&String> = got_order.iter().filter(|s| exp_order.contains(s)).collect();
        let exp_common: Vec<&String> = exp_order.iter().filter(|s| got_order.contains(s)).collect();
        assert!(
            got_common.len() >= 8,
            "{file}: too few shared e(all) scalars ({:?})",
            got_common
        );
        if got_common != exp_common {
            failures.push(format!(
                "{file} e(all) scalar order mismatch:\n  actual:   {:?}\n  expected: {:?}",
                got_common, exp_common
            ));
        }
        if let Some(ref sdir) = live_dir {
            let live_expected =
                norm_table_bytes(file, &std::fs::read(sdir.path().join(file)).expect(file));
            let live_s = String::from_utf8_lossy(&live_expected);
            let live_order = extract_eall_scalars(&live_s);
            let live_common: Vec<&String> = live_order
                .iter()
                .filter(|s| got_order.contains(s))
                .collect();
            let got_live_common: Vec<&String> = got_order
                .iter()
                .filter(|s| live_order.contains(s))
                .collect();
            if got_live_common != live_common {
                failures.push(format!(
                    "{file} live Stata 19.5 e(all) scalar order mismatch:\n  actual:   {:?}\n  expected: {:?}",
                    got_live_common, live_common
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} parity mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Black-box table-export parity (live StataNow/SE 19.5 goldens):
/// 1. `outreg` / `frmttable` `basefont(...)` RTF font-family/size scaling and TeX preamble tokens
///    (non-persistent across `store`/`merge`/`append`, skipped under `tex fragment`, strict token
///    validation at write time).
/// 2. `outreg` `summstat(...)` + `summtitle(...)` parity (`r2`/`N` custom overrides, partial and
///    over-long `summtitle`, default `proper(name) + " "` titles when `summtitle` is omitted,
///    `plain` stat-label stripping).
/// 3. `outreg` / `frmttable` Stata option prefix abbreviations (`sig`..`sigsymbols`,
///    `starlev`..`starlevels`, `starloc`, `nostar`..`nostars`, `nosub`..`nosubstat`,
///    `summst`..`summstat`, `summt`..`summtitle`, `summd`..`summdec`, `basef`..`basefont`,
///    `noau`..`noautosumm`, `varl`..`varlabels`).
/// 4. `outreg2` `auto(sig)` near-integer snapping at the `5e-11` tolerance boundary (matching
///    exact-integer and `±1e6` threshold formatting across `auto(2)`, `auto(3)`, `auto(4)`, `dec(3)`).
#[test]
fn wave2j_m15_table_export_parity() {
    let script = r##"
clear all
set more off
set obs 60
gen int grp = mod(_n, 6)
gen double x1 = sin(_n * 0.7) + 0.3 * cos(_n * 1.9)
gen double x2 = cos(_n * 0.5) - 0.4 * sin(_n * 1.3)
gen double y = 2.0 + 4.5*x1 - 0.4*x2 + 0.3*sin(_n * 2.9)
label var x1 "First Predictor"
label var y "Outcome"
reg y x1 x2

* 1. outreg RTF basefont sizes, families, landscape, merge/append/replay, and frmttable basefont
foreach sz in 7 8 9 10 11 12 14 18 20 {
    outreg using m15_bf_fs`sz'.doc, replace basefont(fs`sz') title("My Title") note("My Note")
}
outreg using m15_bf_roman.doc, replace basefont(roman)
outreg using m15_bf_arial.doc, replace basefont(arial)
outreg using m15_bf_courier.doc, replace basefont(courier)
outreg using m15_bf_ar9.doc, replace basefont(arial fs9)
outreg using m15_bf_9ar.doc, replace basefont(fs9 arial)
outreg using m15_bf_co10.doc, replace basefont(courier fs10)
outreg using m15_bf_pl9.doc, replace basefont(plain fs9)
outreg using m15_bf_sc9.doc, replace basefont(scaps fs9)
outreg using m15_bf_9_10.doc, replace basefont(fs9 fs10)
outreg using m15_bf_land.doc, replace landscape basefont(arial fs9)
outreg using m15_bf_long9.doc, replace ctitles("" "VeryLongColumnHeaderTitle") basefont(fs9)
outreg using m15_bf_empty.doc, replace basefont()

outreg, clear
reg y x1
outreg, basefont(fs9) store(m15_s1)
reg y x1 x2
outreg, merge(m15_s1) store(m15_s1)
outreg using m15_bf_mkeep.doc, replay(m15_s1) replace
outreg using m15_bf_mov.doc, replay(m15_s1) replace basefont(fs10)
outreg, clear
reg y x1
outreg, basefont(fs9) store(m15_a1)
reg y x1 x2
outreg, append(m15_a1) store(m15_a1)
outreg using m15_bf_akeep.doc, replay(m15_a1) replace

matrix M15 = (1.23, 4.56 \ 7.89, 0.12)
frmttable using m15_ft_bf9.doc, statmat(M15) replace basefont(fs9) title("FT") note("FN")
frmttable using m15_ft_ar10.doc, statmat(M15) replace basef(arial fs10)

* 2. outreg & frmttable TeX basefont
outreg using m15_tex_sm.tex, replace tex basefont(small)
outreg using m15_tex_fn.tex, replace tex basefont(footnotesize)
outreg using m15_tex_lg.tex, replace tex basefont(Large)
outreg using m15_tex_rmsm.tex, replace tex basefont(rm small)
outreg using m15_tex_land.tex, replace tex landscape basefont(small)
outreg using m15_tex_frag.tex, replace tex fragment basefont(small)
outreg using m15_tex_fragfs9.tex, replace tex fragment basefont(fs9)
frmttable using m15_ft_tex_bf.tex, statmat(M15) replace tex basefont(footnotesize)
frmttable using m15_ft_tex_frag.tex, statmat(M15) replace tex fragment basefont(fs9)

* 3. summstat + summtitle + nosubstat + sigsymbol + merge
reg y x1 x2, vce(cluster grp)
outreg using m15_st_cust.doc, replace nosubstat summstat(r2 \ N) summtitle("R2 " \ N) sigsymbol(+,*,**) starlevels(10 5 1) basefont(fs9)
outreg using m15_st_cust2.doc, replace nosubstat summstat(r2 \ N) summtitle("R-sq" \ "Obs")
outreg using m15_st_def.doc, replace nosubstat summstat(r2 \ N)
outreg using m15_st_sub.doc, replace summstat(r2 \ N) summtitle("R2 " \ N)
outreg using m15_st_r2n.doc, replace summstat(r2 \ N) summtitle("R2" \ "N")
outreg using m15_st_part.doc, replace nosubstat summstat(r2 \ N) summtitle("R2 ")
outreg using m15_st_extra.doc, replace summstat(r2 \ N) summtitle("A" \ "B" \ "C")
outreg using m15_st_more.doc, replace summstat(r2 \ r2_a \ df_m \ rmse \ ll \ N_clust \ N)
outreg using m15_st_bare.doc, replace nosubstat basefont(fs9) sigsymbol(+,*,**) starlevels(10 5 1)
outreg using m15_st_tex1.tex, replace tex nosubstat summstat(r2 \ N) summtitle("R2 " \ N)
outreg using m15_st_tex2.tex, replace tex nosubstat summstat(r2 \ N) summtitle("R-sq" \ "Obs")
outreg using m15_st_texdef.tex, replace tex summstat(r2 \ r2_a \ F \ N)
outreg using m15_st_texpl.tex, replace tex plain summstat(r2 \ N) summtitle("R2" \ "N")

outreg, clear
reg y x1
outreg, nosubstat summstat(r2 \ N) summtitle("R2 " \ N) sigsymbol(+,*,**) starlevels(10 5 1) basefont(fs9) ctitles("" "M1" "t1") store(m15_g1)
reg y x1 x2
outreg using m15_st_merged.doc, merge(m15_g1) nosubstat summstat(r2 \ N) summtitle("R2 " \ N) sigsymbol(+,*,**) starlevels(10 5 1) basefont(fs9) ctitles("" "M2" "t2") replace

* 4. Option prefix abbreviations and error-code parity
file open _m15rc using "m15_rcs.txt", write replace
foreach opt in sig sigs sigsy sigsym sigsymb sigsymbo sigsymbol sigsymbols {
    capture outreg using "m15_tmp_sig.doc", replace `opt'(+,*,**) starlevels(10 5 1)
    file write _m15rc "SIG_`opt'=" (_rc) _n
}
foreach opt in starl starle starlev starleve starlevel starlevels {
    capture outreg using "m15_tmp_stl.doc", replace `opt'(10 5 1)
    file write _m15rc "STL_`opt'=" (_rc) _n
}
foreach spec in "starlo(1)" "starloc(1)" "nosta" "nostar" "nostars" "nosu" "nosub" "nosubs" "nosubst" "nosubsta" "nosubstat" "summst(r2)" "summsta(r2)" "summstat(r2)" "summd(2)" "summde(2)" "summdec(2)" "noau" "noaut" "noauto" "noautos" "noautosumm" "varl" "varla" "varlab" "varlabe" "varlabel" "varlabels" {
    capture outreg using "m15_tmp_pfx.doc", replace `spec'
    file write _m15rc "PFX_`spec'=" (_rc) _n
}
foreach opt in summt summti summtit summtitl summtitle {
    capture outreg using "m15_tmp_smt.doc", replace summstat(r2 \ N) `opt'("A" \ "B")
    file write _m15rc "SMT_`opt'=" (_rc) _n
}
foreach opt in basef basefo basefon basefont {
    capture outreg using "m15_tmp_bf.doc", replace `opt'(fs9)
    file write _m15rc "OR_BF_`opt'=" (_rc) _n
    capture frmttable using "m15_tmp_ftbf.doc", statmat(M15) replace `opt'(fs9)
    file write _m15rc "FT_BF_`opt'=" (_rc) _n
}
capture outreg using "m15_tmp_bad.doc", replace basefont
file write _m15rc "BF_BARE=" (_rc) _n
capture outreg using "m15_tmp_bad.doc", replace basefont(times)
file write _m15rc "BF_TIMES=" (_rc) _n
capture outreg using "m15_tmp_bad.doc", replace basefont(bold)
file write _m15rc "BF_BOLD=" (_rc) _n
capture outreg using "m15_tmp_bad.doc", replace basefont(fs0)
file write _m15rc "BF_FS0=" (_rc) _n
capture outreg using "m15_tmp_bad.doc", replace basefont(FS9)
file write _m15rc "BF_UPPER=" (_rc) _n
capture outreg using "m15_tmp_bad.tex", replace tex basefont(fs9)
file write _m15rc "BF_TEX_FS9=" (_rc) _n
capture frmttable using "m15_tmp_bad.tex", statmat(M15) replace tex basefont(fs9)
file write _m15rc "FT_TEX_FS9=" (_rc) _n
capture outreg, basefont(badtok) store(m15_badst)
file write _m15rc "BF_STORE_BAD=" (_rc) _n
* 4b. Carbon R1 findings closure (P1-1..P1-5 + P2-1)
foreach opt in b ba bas base {
    capture outreg using "m15_tmp_bf.doc", replace `opt'(fs9)
    file write _m15rc "OR_BF_`opt'=" (_rc) _n
    capture frmttable using "m15_tmp_ftbf.doc", statmat(M15) replace `opt'(fs9)
    file write _m15rc "FT_BF_`opt'=" (_rc) _n
}
foreach opt in s si {
    capture outreg using "m15_tmp_sig.doc", replace `opt'(+,*) starlevels(10 5)
    file write _m15rc "SIG_`opt'=" (_rc) _n
}
foreach opt in summ summs {
    capture outreg using "m15_tmp_pfx.doc", replace `opt'(r2)
    file write _m15rc "SMST_`opt'=" (_rc) _n
}
foreach opt in no noa {
    capture outreg using "m15_tmp_pfx.doc", replace `opt'
    file write _m15rc "NOA_`opt'=" (_rc) _n
}
foreach opt in v va var varl varla varlab varlabe varlabel varlabels {
    capture frmttable using "m15_tmp_ftbf.doc", statmat(M15) replace `opt'
    file write _m15rc "FT_VL_`opt'=" (_rc) _n
}
foreach tok in fs0.5 fs0.74 fs0.75 fs.8 fs+9 fs-9 {
    capture outreg using "m15_tmp_bad.doc", replace basefont(`tok')
    file write _m15rc "BF_FRAC_`tok'=" (_rc) _n
}
capture outreg using "m15_tmp_bad.doc", replace basefont("arial")
file write _m15rc "BF_Q1=" (_rc) _n
capture outreg using "m15_tmp_bad.doc", replace basefont("arial fs9")
file write _m15rc "BF_Q2=" (_rc) _n
capture outreg using "m15_tmp_bad.doc", replace basefont("arial" "fs9")
file write _m15rc "BF_Q3=" (_rc) _n
capture outreg using "m15_tmp_bad.tex", replace tex basefont("small em")
file write _m15rc "BF_TQ2=" (_rc) _n
capture outreg using "m15_tmp_bad.tex", replace basefont(small)
file write _m15rc "NOTEX_SM=" (_rc) _n
capture frmttable using "m15_tmp_bad.tex", statmat(M15) replace basefont(small)
file write _m15rc "FT_NOTEX_SM=" (_rc) _n
file close _m15rc

* P1-1: RTF style tokens + fractional point sizes + TeX a4paper/fs11/fs12/em
outreg using m15_r2_rtf_style.doc, replace basefont(b i ul uldb ulw fs9.5) title("T") note("N")
outreg using m15_r2_rtf_f102.doc, replace basefont(fs10.2) title("T") note("N")
outreg using m15_r2_rtf_f105.doc, replace basefont(fs10.5) title("T") note("N")
outreg using m15_r2_rtf_f108.doc, replace basefont(fs10.8) title("T") note("N")
outreg using m15_r2_rtf_f125.doc, replace basefont(fs12.5) title("T") note("N")
outreg using m15_r2_tex_a4.tex, replace tex basefont(a4paper)
outreg using m15_r2_tex_f11.tex, replace tex basefont(fs11)
outreg using m15_r2_tex_f12.tex, replace tex basefont(fs12)
outreg using m15_r2_tex_combo.tex, replace tex landscape basefont(small a4paper fs12 em)
outreg using m15_r2_tex_ord1.tex, replace tex basefont(fs12 a4paper small)
outreg using m15_r2_tex_ord2.tex, replace tex basefont(fs11 a4paper fs12)
outreg using m15_r2_tex_dup.tex, replace tex landscape basefont(fs11 fs12 a4paper)
* P1-2: .tex filename without tex option writes RTF
outreg using m15_r2_notex.tex, replace basefont(fs9)
frmttable using m15_r2_ft_notex.tex, statmat(M15) replace basefont(fs9)
* P1-3: summtitle suppressed under noautosumm / nosubstat, active under auto
outreg using m15_r2_noauto_st.doc, replace noautosumm summtitle("Ghost1" \ "Ghost2")
outreg using m15_r2_nosub_st.doc, replace nosubstat summtitle("Ghost1" \ "Ghost2")
outreg using m15_r2_auto3_st.doc, replace summtitle("A" \ "B" \ "C")
* P1-4: plain + nocenter + nolegend RTF parity
outreg using m15_r2_pl_def.doc, replace plain title("PT") note("PN")
outreg using m15_r2_pl_bf9.doc, replace plain basefont(fs9) title("PT") note("PN")
outreg using m15_r2_pl_noc.doc, replace plain nocenter basefont(fs9) title("PT") note("PN")
outreg using m15_r2_pl_noleg.doc, replace plain nolegend basefont(fs9)
outreg using m15_r2_npl_noc.doc, replace nocenter basefont(fs9) title("NT") note("NN")
outreg using m15_r2_npl_noleg.doc, replace nolegend basefont(fs9)
matrix M15S = (1.23, 0.11, 4.56, 0.22 \ 7.89, 0.33, 0.12, 0.44)
frmttable using m15_r2_ft_pl0.doc, statmat(M15) replace plain basefont(fs9) rtitles("N" \ "R2") title("FT") note("FN")
frmttable using m15_r2_ft_pl1.doc, statmat(M15S) substat(1) replace plain basefont(fs9) rtitles("N" \ "" \ "R2" \ "") title("FT") note("FN")
* P1-5: var activates varlabels
outreg using m15_r2_var.doc, replace var
* P2-1: summtitle raw RTF markup, TeX # escaping, 2D comma summstat/summtitle, tight vs spaced summstat
outreg using m15_r2_st_rtf.doc, replace summstat(r2 \ N) summtitle("{\i Custom R}{\super 2}" \ "{\b Obs}")
outreg using m15_r2_st_tex.tex, replace tex summstat(r2 \ N) summtitle("R2" \ "Obs #1 & 100% _a")
outreg using m15_r2_st_row.doc, replace summstat(r2, N) summtitle("R2 ", "N ")
outreg using m15_r2_st_row.tex, replace tex summstat(r2, N) summtitle("R2 ", "N ")
outreg using m15_r2_st_2x2.doc, replace summstat(r2, F \ N, df_m) summtitle("R2 ", "F " \ "N", "df")
outreg using m15_r2_st_rowns.doc, replace nosubstat summstat(r2, N) summtitle("R2 ", "N ")
outreg using m15_r2_st_rowpl.doc, replace plain summstat(r2, N) summtitle("R2", "N")
outreg using m15_r2_st_rowpl.tex, replace tex plain summstat(r2, N) summtitle("R2", "N")
outreg using m15_r2_st_tight.doc, replace summstat(r2\N)
outreg using m15_r2_st_nfirst.doc, replace summstat(N \ r2)
* 4c. Carbon R2 findings closure (P1-1 nocenter/nolegend chains, P1-2 quoted/spaced summstat, P2-1 TeX a4paper)
outreg, clear
reg y x1
outreg, nocenter store(m15_nc1)
outreg using m15_r3_nc_rep.doc, replay(m15_nc1) replace
outreg using m15_r3_nc_rep.tex, replay(m15_nc1) tex replace
reg y x1 x2
outreg using m15_r3_nc_mrg.doc, merge(m15_nc1) replace
outreg using m15_r3_nc_mrg.tex, merge(m15_nc1) tex replace
outreg using m15_r3_nc_app.doc, append(m15_nc1) replace
outreg, clear
reg y x1
outreg, nocenter nosubstat store(m15_nc2)
reg y x1 x2
outreg using m15_r3_nc_app.tex, append(m15_nc2) nosubstat tex replace

outreg, clear
reg y x1
outreg, store(m15_nl1)
outreg using m15_r3_nl_rep.doc, replay(m15_nl1) nolegend replace
outreg using m15_r3_nl_rep.tex, replay(m15_nl1) nolegend tex replace
reg y x1 x2
outreg using m15_r3_nl_mrg_rhs.doc, merge(m15_nl1) nolegend replace
outreg, clear
reg y x1
outreg, nolegend store(m15_nl2)
reg y x1 x2
outreg using m15_r3_nl_mrg_lhs.doc, merge(m15_nl2) replace

frmttable, clear
frmttable, statmat(M15) nocenter store(m15_ftnc)
frmttable using m15_r3_ft_ncrep.doc, replay(m15_ftnc) replace
frmttable using m15_r3_ft_ncmrg.doc, statmat(M15) merge(m15_ftnc) replace

reg y x1 x2
outreg using m15_r3_ss_q1.doc, replace summstat("r2")
outreg using m15_r3_ss_q2.doc, replace summstat("r2" \ "N")
outreg using m15_r3_ss_q4.doc, replace summstat("r2   " \ N)
outreg using m15_r3_ss_q6.doc, replace summstat(r2   \   N)
outreg using m15_r3_ss_q7.doc, replace summstat(r2   ,   N)
outreg using m15_r3_ss_q8.doc, replace summstat("r2", "N")
outreg using m15_r3_ss_q9.doc, replace summstat(`"r2"' \ `"N"')
outreg using m15_r3_tex_a4dup1.tex, replace tex basefont(fs11 a4paper a4paper)
outreg using m15_r3_tex_a4dup2.tex, replace tex basefont(a4paper fs11 a4paper)
outreg using m15_r3_tex_a4dup3.tex, replace tex basefont(a4paper fs11 a4paper a4paper)
outreg using m15_r3_tex_a4dup4.tex, replace tex basefont(a4paper fs11 a4paper fs12)
outreg using m15_r3_tex_a4dup5.tex, replace tex basefont(fs11 a4paper a4paper fs12)
* 4d. Carbon R3 findings closure (whole-quoted multi-stat & leading-space summstat)
outreg using m15_r4_ss_qbs.doc, replace summstat("r2\N")
outreg using m15_r4_ss_qbssp.tex, replace tex summstat("r2 \ N")
outreg using m15_r4_ss_qbssp3.doc, replace summstat("r2   \   N")
outreg using m15_r4_ss_qcm.tex, replace tex summstat("r2, N")
outreg using m15_r4_ss_q2x2.doc, replace summstat("r2, F \ N, df_m")
outreg using m15_r4_ss_qcomp.doc, replace summstat(`"r2 \ N"')
outreg using m15_r4_ss_qlead.doc, replace summstat(" r2")
outreg using m15_r4_ss_qleadn.doc, replace summstat("   N")
outreg using m15_r4_ss_qlead2.doc, replace summstat(" r2" \ " N")
outreg using m15_r4_ss_qboth.doc, replace summstat("   r2   ")

* 5. outreg2 auto(sig) near-integer boundary parity
clear all
set obs 40
forvalues k = 1/16 {
    gen double v`k' = (_n == `k')
}
gen double y = (-1 + 1e-11)*v1 + (-1 + 4e-11)*v2 + (-1 + 6e-11)*v3 + (-1 - 4e-11)*v4 + (-1 - 6e-11)*v5 + (1 + 5e-11)*v6 + (100 + 4e-11)*v7 + (100 + 6e-11)*v8 + (1e6 + 4e-11)*v9 + (1e6 + 6e-11)*v10 + (-1e6 - 4e-11)*v11 + (-1e6 - 6e-11)*v12 + (4e-11)*v13 + (-4e-11)*v14 + (5e-11)*v15 + (6e-11)*v16
reg y v1-v16, nocons
outreg2 using m15_o2_a3.txt, replace
outreg2 using m15_o2_a2.txt, replace auto(2)
outreg2 using m15_o2_a4.txt, replace auto(4)
outreg2 using m15_o2_d3.txt, replace dec(3) keep(v1 v2 v3 v4 v5 v6 v7 v8 v13 v14 v15 v16)

clear all
set obs 30
gen double a = _n <= 15
gen double b = _n > 15
gen double y = -1*a + 2*b + 1e-14*sin(_n)
reg y a b, nocons
outreg2 using m15_o2_ols_near.txt, replace

file open _w2jm15done using "w2j_m15_done.ok", write replace
file write _w2jm15done "ok" _n
file close _w2jm15done
capture assert 1 == 1
"##;

    let exact_files: &[&str] = &[
        // 1. outreg & frmttable RTF basefont
        "m15_bf_fs7.doc",
        "m15_bf_fs8.doc",
        "m15_bf_fs9.doc",
        "m15_bf_fs10.doc",
        "m15_bf_fs11.doc",
        "m15_bf_fs12.doc",
        "m15_bf_fs14.doc",
        "m15_bf_fs18.doc",
        "m15_bf_fs20.doc",
        "m15_bf_roman.doc",
        "m15_bf_arial.doc",
        "m15_bf_courier.doc",
        "m15_bf_ar9.doc",
        "m15_bf_9ar.doc",
        "m15_bf_co10.doc",
        "m15_bf_pl9.doc",
        "m15_bf_sc9.doc",
        "m15_bf_9_10.doc",
        "m15_bf_land.doc",
        "m15_bf_long9.doc",
        "m15_bf_empty.doc",
        "m15_bf_mkeep.doc",
        "m15_bf_mov.doc",
        "m15_bf_akeep.doc",
        "m15_ft_bf9.doc",
        "m15_ft_ar10.doc",
        // 2. outreg & frmttable TeX basefont
        "m15_tex_sm.tex",
        "m15_tex_fn.tex",
        "m15_tex_lg.tex",
        "m15_tex_rmsm.tex",
        "m15_tex_land.tex",
        "m15_tex_frag.tex",
        "m15_tex_fragfs9.tex",
        "m15_ft_tex_bf.tex",
        "m15_ft_tex_frag.tex",
        // 3. summstat + summtitle + nosubstat + sigsymbol + merge
        "m15_st_cust.doc",
        "m15_st_cust2.doc",
        "m15_st_def.doc",
        "m15_st_sub.doc",
        "m15_st_r2n.doc",
        "m15_st_part.doc",
        "m15_st_extra.doc",
        "m15_st_more.doc",
        "m15_st_bare.doc",
        "m15_st_tex1.tex",
        "m15_st_tex2.tex",
        "m15_st_texdef.tex",
        "m15_st_texpl.tex",
        "m15_st_merged.doc",
        // 4. Option prefix & validation return codes
        "m15_rcs.txt",
        // 4b. Further cases
        "m15_r2_rtf_style.doc",
        "m15_r2_rtf_f102.doc",
        "m15_r2_rtf_f105.doc",
        "m15_r2_rtf_f108.doc",
        "m15_r2_rtf_f125.doc",
        "m15_r2_tex_a4.tex",
        "m15_r2_tex_f11.tex",
        "m15_r2_tex_f12.tex",
        "m15_r2_tex_combo.tex",
        "m15_r2_tex_ord1.tex",
        "m15_r2_tex_ord2.tex",
        "m15_r2_tex_dup.tex",
        "m15_r2_notex.tex",
        "m15_r2_ft_notex.tex",
        "m15_r2_noauto_st.doc",
        "m15_r2_nosub_st.doc",
        "m15_r2_auto3_st.doc",
        "m15_r2_pl_def.doc",
        "m15_r2_pl_bf9.doc",
        "m15_r2_pl_noc.doc",
        "m15_r2_pl_noleg.doc",
        "m15_r2_npl_noc.doc",
        "m15_r2_npl_noleg.doc",
        "m15_r2_ft_pl0.doc",
        "m15_r2_ft_pl1.doc",
        "m15_r2_var.doc",
        "m15_r2_st_rtf.doc",
        "m15_r2_st_tex.tex",
        "m15_r2_st_row.doc",
        "m15_r2_st_row.tex",
        "m15_r2_st_2x2.doc",
        "m15_r2_st_rowns.doc",
        "m15_r2_st_rowpl.doc",
        "m15_r2_st_rowpl.tex",
        "m15_r2_st_tight.doc",
        "m15_r2_st_nfirst.doc",
        // 4c. Further cases
        "m15_r3_nc_rep.doc",
        "m15_r3_nc_rep.tex",
        "m15_r3_nc_mrg.doc",
        "m15_r3_nc_mrg.tex",
        "m15_r3_nc_app.doc",
        "m15_r3_nc_app.tex",
        "m15_r3_nl_rep.doc",
        "m15_r3_nl_rep.tex",
        "m15_r3_nl_mrg_rhs.doc",
        "m15_r3_nl_mrg_lhs.doc",
        "m15_r3_ft_ncrep.doc",
        "m15_r3_ft_ncmrg.doc",
        "m15_r3_ss_q1.doc",
        "m15_r3_ss_q2.doc",
        "m15_r3_ss_q4.doc",
        "m15_r3_ss_q6.doc",
        "m15_r3_ss_q7.doc",
        "m15_r3_ss_q8.doc",
        "m15_r3_ss_q9.doc",
        "m15_r3_tex_a4dup1.tex",
        "m15_r3_tex_a4dup2.tex",
        "m15_r3_tex_a4dup3.tex",
        "m15_r3_tex_a4dup4.tex",
        "m15_r3_tex_a4dup5.tex",
        // 4d. Further cases (whole-quoted & leading-space summstat)
        "m15_r4_ss_qbs.doc",
        "m15_r4_ss_qbssp.tex",
        "m15_r4_ss_qbssp3.doc",
        "m15_r4_ss_qcm.tex",
        "m15_r4_ss_q2x2.doc",
        "m15_r4_ss_qcomp.doc",
        "m15_r4_ss_qlead.doc",
        "m15_r4_ss_qleadn.doc",
        "m15_r4_ss_qlead2.doc",
        "m15_r4_ss_qboth.doc",
        // 5. outreg2 auto(sig) near-integer snapping
        "m15_o2_a3.txt",
        "m15_o2_a2.txt",
        "m15_o2_a4.txt",
        "m15_o2_d3.txt",
        "m15_o2_ols_near.txt",
    ];

    let rdir = tempfile::tempdir().unwrap();
    let mut sess = StataSession::new(rdir.path());
    let res = sess.run_script(script).expect("wave2j m15 parity script");
    assert_eq!(
        res.rc, 0,
        "wave2j m15 parity script failed:\n{}",
        res.output
    );
    assert!(
        rdir.path().join("w2j_m15_done.ok").is_file(),
        "Rustata wave2j m15 script did not reach w2j_m15_done.ok"
    );

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/differential/golden/wave2j_m15_refs.json");
    let live_dir: Option<tempfile::TempDir> = if std::env::var("RUSTATA_STATA_MODE").ok().as_deref()
        == Some("live")
    {
        let sdir = tempfile::tempdir().unwrap();
        if let Some(ado_root) = stage_temp_plus(
            sdir.path(),
            &[
                "o/outreg2.ado",
                "o/outreg.ado",
                "f/frmttable.ado",
                "l/l_cfrmt.mlib",
            ],
        ) {
            std::fs::write(
                sdir.path().join("run.do"),
                format!(
                    "sysdir set PLUS \"{}\"\nadopath ++ \"{}\"\ncapture mata: mata mlib index\n{script}",
                    ado_root.display(),
                    ado_root.display()
                ),
            )
            .unwrap();
            let status = std::process::Command::new("stata-se")
                .args(["-b", "do", "run.do"])
                .current_dir(sdir.path())
                .status()
                .expect("launch stata-se");
            let _ = std::fs::remove_file(sdir.path().join("run.log"));
            assert!(
                status.success() && sdir.path().join("w2j_m15_done.ok").is_file(),
                "live stata-se wave2j m15 parity failed (exit={status})"
            );
            if rustata_stata_test::should_update_golden() {
                let mut str_map: BTreeMap<String, String> = BTreeMap::new();
                for &f in exact_files {
                    let raw = norm_table_bytes(
                        f,
                        &std::fs::read(sdir.path().join(f))
                            .unwrap_or_else(|e| panic!("missing Stata output {f}: {e}")),
                    );
                    str_map.insert(f.to_string(), String::from_utf8_lossy(&raw).into_owned());
                }
                std::fs::write(
                    &golden_path,
                    serde_json::to_string_pretty(&str_map).unwrap() + "\n",
                )
                .expect("write wave2j_m15_refs.json");
            }
            Some(sdir)
        } else {
            panic!("RUSTATA_STATA_MODE=live requires staged SSC/native ado files");
        }
    } else {
        None
    };

    let refs: BTreeMap<String, String> = serde_json::from_str(
        &std::fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", golden_path.display())),
    )
    .unwrap();
    let mut failures = Vec::new();
    for file in exact_files {
        let actual = norm_table_bytes(file, &std::fs::read(rdir.path().join(file)).expect(file));
        let expected = refs
            .get(*file)
            .unwrap_or_else(|| panic!("missing golden {file}"));
        let actual_s = String::from_utf8_lossy(&actual);
        if actual_s.as_ref() != expected.as_str() {
            let al: Vec<&str> = actual_s.lines().collect();
            let el: Vec<&str> = expected.lines().collect();
            let first = (0..al.len().max(el.len()))
                .find(|&i| al.get(i) != el.get(i))
                .map(|i| {
                    format!(
                        "L{}:\n  actual:   {:?}\n  expected: {:?}",
                        i + 1,
                        al.get(i),
                        el.get(i)
                    )
                })
                .unwrap_or_else(|| "trailing newline diff".to_string());
            failures.push(format!("{file} golden mismatch ({first})"));
        }
        if let Some(ref sdir) = live_dir {
            let live_expected =
                norm_table_bytes(file, &std::fs::read(sdir.path().join(file)).expect(file));
            let live_s = String::from_utf8_lossy(&live_expected);
            if actual_s.as_ref() != live_s.as_ref() {
                failures.push(format!("{file} live Stata 19.5 mismatch"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} parity mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Run a synthetic `outreg2` do-script in Rustata, and in live `stata-se` when
/// `RUSTATA_STATA_MODE=live`, and compare every `m16_*` file it writes (tables and return-code
/// logs) with the golden bytes. The set of files has to agree too, so a call that Stata refuses
/// must not leave a table behind.
fn assert_m16_parity(golden: &str, script: &str) {
    const DATA: &str = r#"clear all
set more off
set obs 300
gen id = ceil(_n/10)
bysort id: gen t = _n
xtset id t
gen inst = sin(_n*0.7) + 0.3*cos(_n*1.9)
gen gdp = cos(_n*0.5) - 0.4*sin(_n*1.3)
gen pol = sin(_n*1.1) + 0.2*cos(_n*2.3)
gen poly = sin(_n*1.7) + 0.2*cos(_n*2.1)
gen urban = cos(_n*2.7)
gen str3 s = "a"
gen byte g = mod(_n, 3)
gen byte h = mod(_n, 4) + 1
gen y = 1 + inst - gdp + 0.5*pol + 0.3*inst*gdp + sin(_n*3.1) + 0.2*g
gen y2 = 2 - inst + 0.3*gdp + cos(_n*2.1)
gen byte yb = y > 1
gen byte o3 = 1 + (pol + 0.5*sin(_n*2.7) > 0) + (pol + 0.5*sin(_n*2.7) > 0.6)
gen byte m3 = (gdp > 0) + (inst > 0.4)
gen double big = 3000000*y + 12000000
label variable y "Outcome, in logs"
label variable y2 "Second"
label variable pol "Political viol"
label variable o3 "Rating, scale"
label define hl 1 "one" 2 "two" 3 "three" 4 "four"
label values h hl
file open f using m16_rc.txt, write replace
program define tk
    gettoken name rest : 0
    capture noisily outreg2 `rest'
    file write f `"`name' "' (_rc) _n
end
program define addscalar, eclass
    args name value
    ereturn scalar `name' = `value'
end
program define postmany, eclass
    tempname b
    matrix `b' = (1)
    matrix colnames `b' = pol
    matrix rownames `b' = pol
    matrix V = `b'
    ereturn post `b' V, obs(40)
    forvalues i = 1/`1' {
        ereturn scalar a`i' = `i'
    }
    ereturn local cmd "postmany"
end
program define listing
    local names : e(scalars)
    quietly ds _est*
    file write f `"[`0'] `e(_estimates_name)' :: `names' :: `r(varlist)'"' _n
end
"#;
    let script = format!("{DATA}{script}\nfile close f\n");
    let written = |dir: &Path| -> BTreeMap<String, String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("m16_"))
            .map(|name| {
                let raw = norm_table_bytes(&name, &std::fs::read(dir.join(&name)).unwrap());
                (name, String::from_utf8_lossy(&raw).into_owned())
            })
            .collect()
    };

    let rustata_dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(rustata_dir.path());
    let res = session.run_script(&script).expect("wave2j m16 script");
    assert_eq!(res.rc, 0, "wave2j m16 script failed:\n{}", res.output);
    let actual = written(rustata_dir.path());

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/differential/golden")
        .join(golden);
    if std::env::var("RUSTATA_STATA_MODE").ok().as_deref() == Some("live") {
        let stata_dir = tempfile::tempdir().unwrap();
        let ado_root = stage_temp_plus(
            stata_dir.path(),
            &[
                "o/outreg2.ado",
                "e/estadd.ado",
                "e/estout.ado",
                "e/eststo.ado",
                "e/estpost.ado",
                "e/esttab.ado",
                "_/_eststo.ado",
            ],
        )
        .expect("RUSTATA_STATA_MODE=live requires the staged outreg2.ado and estout package");
        let plus = ado_root.display();
        std::fs::write(
            stata_dir.path().join("run.do"),
            format!(
                "sysdir set PLUS \"{plus}\"\nadopath ++ \"{plus}\"\n{script}\
                 file open ok using done.ok, write replace\nfile close ok\n"
            ),
        )
        .unwrap();
        let status = std::process::Command::new("stata-se")
            .args(["-b", "do", "run.do"])
            .current_dir(stata_dir.path())
            .status()
            .expect("launch stata-se");
        let _ = std::fs::remove_file(stata_dir.path().join("run.log"));
        assert!(
            status.success() && stata_dir.path().join("done.ok").is_file(),
            "live stata-se run for {golden} failed (exit={status})"
        );
        let live = written(stata_dir.path());
        if rustata_stata_test::should_update_golden() {
            std::fs::write(
                &golden_path,
                serde_json::to_string_pretty(&live).unwrap() + "\n",
            )
            .expect("write golden");
        }
        assert_same_files(&format!("{golden} (live Stata 19.5)"), &actual, &live);
    }
    let refs: BTreeMap<String, String> = serde_json::from_str(
        &std::fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", golden_path.display())),
    )
    .unwrap();
    assert_same_files(golden, &actual, &refs);
}

fn assert_same_files(
    what: &str,
    actual: &BTreeMap<String, String>,
    expected: &BTreeMap<String, String>,
) {
    let mut failures = Vec::new();
    for (name, want) in expected {
        let Some(got) = actual.get(name) else {
            failures.push(format!("{name}: not written"));
            continue;
        };
        let (got, want): (Vec<&str>, Vec<&str>) =
            (got.split('\n').collect(), want.split('\n').collect());
        if let Some(i) = (0..got.len().max(want.len())).find(|&i| got.get(i) != want.get(i)) {
            failures.push(format!(
                "{name} L{}:\n  actual:   {:?}\n  expected: {:?}",
                i + 1,
                got.get(i),
                want.get(i)
            ));
        }
    }
    failures.extend(
        actual
            .keys()
            .filter(|name| !expected.contains_key(*name))
            .map(|name| format!("{name}: only Rustata writes it")),
    );
    assert!(
        failures.is_empty(),
        "{what}: {} mismatches\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Milestone 16: `outreg2` `keep()` / `drop()` / `sortvar()` lists expand term by term over the
/// data in memory and then match whole coefficient names; `[estlist]` follows the `_est_*`
/// variables.
#[test]
fn wave2j_m16_name_lists_parity() {
    assert_m16_parity(
        "wave2j_m16_name_lists.json",
        r###"
* 1. keep() / drop() terms against factor-variable, interaction and time-series coefficients
local m1 "c.pol##c.inst i.g##i.h"
local m2 "ib3.h i.g##c.pol L(0/2).urban cL.pol#c.inst"
local k 0
forvalues m = 1/2 {
    quietly regress y `m`m''
    foreach term in "pol#inst" "c.pol#c.(inst gdp)" "inst|" "urb" "po" "nonexist" "pol nonexist" "_cons" "*" "pol*" "?ol" "i.h" "ib2.h" "ib3.h" "2.h 3.h" "1b.h" "i(2 3).h" "ibn.h" "i.h#i.g" "g#h" "h#g" "i.g##i.h" "c.pol#i.g" "1.g#c.pol" "c.pol##c.pol" "L.urban" "l1.urban" "L(1/2).urban" "L.p*" "cL.pol#c.inst" "c.inst#cL.pol pol" "i.(g h)" "*.h" "s" "pol s" "L.s" "pol-inst" "inst-pol" "inst - pol" "eq:pol" "y:pol" "2" "i.nonexist" "o.pol" "POL" "pol pol" {
        local ++k
        tk k`k' using m16_k`k', replace keep(`term')
        tk d`k' using m16_d`k', replace drop(`term')
    }
}

* 2. The header row and the omitted terms follow the same lists
gen dup = 2*pol
quietly regress y pol dup gdp i.g
local k 0
foreach term in "dup" "o.dup" "pol dup" "*" "o.*" "i.g o.dup" {
    local ++k
    tk om`k' using m16_om`k', replace keep(`term')
    tk od`k' using m16_od`k', replace drop(`term')
}
quietly logit yb pol i.h
local k 0
foreach term in "yb pol" "pol" "i.h" "*" "y*" {
    local ++k
    tk ek`k' using m16_ek`k', replace eform keep(`term')
    tk ed`k' using m16_ed`k', replace stats(coef tstat) drop(`term')
}
gen é = pol + 0.1*inst
quietly regress y é gdp i.g
tk u1 using m16_u1, replace keep(é i.g)
tk u2 using m16_u2, replace drop(é)
gen corrupção = mod(_n, 3) + 1
gen corrupção2 = mod(_n, 4) + 1
gen str2 texté = "a"
quietly regress y i.corrupção i.corrupção2 c.é##c.pol i.g#c.é L.é
local i 0
foreach k in "i.corrupção" "i.corrup*" "i.corrupção2 pol" "2.corrupção" "ib2.corrupção" ///
    "é" "c.é##c.pol" "i.g#c.é" "l.é" "L(0/1).é" "i.(corrupção g)" "corrupçã?" "*ção2" "é-pol" ///
    "nosuché" "i.texté" "é." "ç.é" "é#" {
    local ++i
    tk uk`i' using m16_uk`i', replace keep(`k')
    tk ud`i' using m16_ud`i', replace drop(`k')
}
foreach k in "2.corrupção" "c.é##c.pol" "l.é" "L(0/1).é" "i.texté" {
    capture noisily fvexpand `k'
    file write f "fvexpand `k' (" (_rc) ") `r(varlist)'" _n
}
foreach k in "i.corrupção" "i.corrup*" "i.corrupção2 pol" "ib2.corrupção" "é" "i.g#c.é" ///
    "i.(corrupção g)" "corrupçã?" "*ção2" "nosuché" "é." "ç.é" "é#" {
    capture noisily fvexpand `k'
    file write f "fvexpand `k' (" (_rc) ") `r(varlist)'" _n
    local out
    capture noisily fvunab out : `k'
    file write f "fvunab `k' (" (_rc) ") `out'" _n
}
drop é corrupção corrupção2 texté
tk sum1 using m16_sum1, replace sum(log) keep(pol i.g inst*)
tk sum2 using m16_sum2, replace sum(log) drop(_est* id t dup i.h)

* 3. sortvar() reorders tables of two or more columns only
quietly regress y urban c.pol##c.inst L.gdp
estimates store a1
quietly regress y inst gdp urban
estimates store b2
quietly regress y pol gdp
estimates store c3
local k 0
foreach term in "inst pol" "p*" "L.gdp inst" "gdp-pol" "c.pol#c.inst inst" "i.h pol" "nonexist gdp" "urb" "c.inst" "_all" {
    local ++k
    tk v`k' [a1 b2] using m16_v`k', replace sortvar(`term')
    tk w`k' [a1] using m16_w`k', replace sortvar(`term')
}

* 4. [estlist]: dataset order of the _est_* variables, which the call itself moves
listing start
tk l1 [*] using m16_l1, replace
listing all
tk l2 [*] using m16_l2, replace
listing all again
tk l3 [b2 a1] using m16_l3, replace
listing b2 a1
tk l4 [a] using m16_l4, replace
tk l5 [a1-c3] using m16_l5, replace
tk l6 [nosuch] using m16_l6, replace
tk l7 [a1 a1 c3] using m16_l7, replace
drop _est_c3
tk l8 [c3] using m16_l8, replace
tk l9 [b2 c3] using m16_l9, replace
listing dropped

* 5. The lists of a table built column by column
quietly xtreg y pol inst c.pol#c.inst i.t, fe
tk t1 using m16_t1, replace keep(c.pol##c.inst) label dec(3) addtext(Year FE, YES) ctitle(FE)
quietly regress y c.pol##c.inst##c.gdp i.h, vce(robust)
tk t2 using m16_t1, append drop(i.h) label dec(3) addtext(Year FE, NO) ctitle(OLS)
quietly regress y L.pol L2.pol D.inst i.h
tk t3 using m16_t1, append keep(L(1/2).pol D.inst) label dec(3) tex excel word sortvar(L.pol gdp inst)
preserve
drop if h == 1
tk t4 using m16_t4, replace keep(i.h)
restore

* 6. Operator arguments, `~`, reserved words and terms that are no varlist
quietly regress y c.pol##c.inst i.g##i.h L(0/2).urban
estimates store d4
gen double frac = pol/3
local k 0
foreach term in "i(1,2).h" "i(1.5).h" "i(-1).h" "i(a).h" "i(1 2 to 3).h" "i().h" "L(-1/1).urban" "L-1.urban" "L(a).urban" "ib(#2).h" "ib(# 2).h" "ib(#9).h" "pol ib(#9).h" "frac#h" "frac#h pol" "ib(none).h" "ib(last).h" "ib(LAST).h" "ib-1.h" "ib.h" "ic.pol" "io.h" "1o.h" "po~" "p~y" "in~t" "~" "~*" "gd~ in~" "in*" "if*" "in#h" "h#in~t" "using" "h# g" "h #g" "()" "() pol" "(pol inst)" "i.()" "((pol))" "(pol)" "pol," "pol, inst" "[pol]" "pol[" "pol[1]" "pol=1" "pol==1" "pol-" "-pol" "p*-inst" "inst-po*" "2pol" ".pol" "pol." "pol#" "#pol" "pol##" {
    local ++k
    tk ak`k' using m16_ak`k', replace keep(`term')
    tk ad`k' using m16_ad`k', replace drop(`term')
    tk as`k' [a1 b2] using m16_as`k', replace sortvar(`term')
}
capture fvexpand pol i.h
tk ar1 using m16_ar1, replace keep(frac#h)
capture fvexpand pol i.h
tk ar2 using m16_ar2, replace keep((pol inst))
tk ar3 [~] using m16_ar3, replace
tk ar4 [d~] using m16_ar4, replace
"###,
    );
}

/// Milestone 16: `outreg2` `e()` and `addstat()` rows (missing results, macros, `e(all)` order
/// across calls, thousands separators under `adec()`) and the results each call reads.
#[test]
fn wave2j_m16_stat_rows_parity() {
    assert_m16_parity(
        "wave2j_m16_stat_rows.json",
        r###"
* 1. e() items: absent, macro, matrix, sample, invalid names, all
quietly regress y pol inst
local k 0
foreach item in "r2_p" "r2_p r2" "cmd" "depvar rmse" "b" "sample" "r2, F" "r2 all" "all, r2" "r2,all" "r2*" "r2 2x" "nosuch" "r2 r2" "N ll" {
    local ++k
    tk e`k' using m16_e`k', replace e(`item')
}
quietly logit yb pol inst
tk e20 using m16_e20, replace e(r2_p r2) addtext(FE, yes) ctitle(A)
quietly regress y gdp
tk e21 using m16_e20, append e(r2_p r2) addtext(FE, no) ctitle(B)

* 2. addstat() is computed once, from the results active at the call; r() ends with the table
quietly regress y pol inst
estimates store m1
quietly regress y gdp
estimates store m2
quietly mlogit m3 pol, base(0)
estimates store ml
quietly regress y2 pol if _n <= 200
tk s1 [m1 m2] using m16_s1, replace addstat(F, e(F), Obs, e(N)) adec(3) tex excel word
tk s2 [ml m1] using m16_s2, replace addstat(F, e(F))
tk s3 [m2 m1] using m16_s3, replace addstat(Slope, _b[pol]) label e(r2)
tk s4 [m1 m2] using m16_s4, replace addstat(Slope, _b[gdp])
estimates restore m1
tk s5 [m2 m1] using m16_s5, replace addstat(F, e(F)) sideway
quietly summarize y
tk s6 using m16_s6, replace addstat(Mean, r(mean), "SD, y", r(sd))
tk s7 using m16_s6, append addstat(Mean, r(mean))
foreach value in "." "e(nosuch)" "1/0" "e(cmd)" "nosuchvar" "0" {
    local ++k
    tk s`k' using m16_s`k', replace addstat(A, `value')
}
tk s90 using m16_s90, replace addstat(A, 3
ereturn clear
tk s91 [m1 m2] using m16_s91, replace
tk s92 using m16_s92, replace

* 3. Wide values: %12.#fc loses its separators, and a separator splits the pair list
quietly regress y pol inst
local k 0
foreach value in 999.96 1234.5678 123456.78 1234567.8 123456789.1 12345678901 1.5e12 -1234567.8 {
    local ++k
    addscalar v`k' `value'
    foreach d in 0 2 3 5 {
        tk w`k'_`d' using m16_w`k'_`d', replace addstat(A, `value') adec(`d')
        tk x`k'_`d' using m16_x`k'_`d', replace e(v`k') adec(`d')
    }
    tk w`k' using m16_w`k', replace addstat(A, `value') e(v`k')
}
tk y1 using m16_y1, replace e(v2 rmse) adec(2)
tk y2 using m16_y2, replace e(v2 v4 rmse) adec(0) tex word
tk y3 using m16_y3, replace addstat(Mean, 1234567, SD, 5) adec(0) addtext(FE, yes) e(rmse)
tk y4 using m16_y4, replace addstat(Mean, 1234.5, SD, 5) adec(2)
tk y5 using m16_y5, replace addstat(Mean, 5, SD, 1234.5) adec(2)
program define addnote, eclass
    ereturn local note "a, b"
end
addnote
tk y6 using m16_y6, replace e(note rmse)
tk y7 using m16_y7, replace e(v2 rmse) adec(0)
quietly regress y gdp
tk y8 using m16_y7, append e(rmse) adec(0)

* 4. e(all): every call turns the list round, estimates restore too
quietly regress y pol inst
listing fresh
tk o1 using m16_o1, replace e(all)
listing once
tk o2 using m16_o2, replace e(all)
listing twice
estimates store m1
tk o3 using m16_o3, replace e(all)
tk o4 [m1] using m16_o4, replace e(all)
capture outreg2 using m16_o5, replace keep(nosuch)
tk o5 using m16_o5, replace e(all)
quietly regress y gdp
estimates store m2
quietly regress y gdp pol
estimates restore m1
tk o6 using m16_o6, replace e(all)
estimates restore m2
estimates restore m1
tk o7 using m16_o7, replace e(all)
estimates restore m1
tk o8 using m16_o8, replace e(all)
tk o9 [m1 m2] using m16_o9, replace e(all)
tk o10 [m1 m2] using m16_o10, replace e(all)
quietly logit yb pol, vce(cluster id)
addscalar extra 7
tk o11 using m16_o11, replace e(all)
quietly xtreg y pol inst, re
tk o12 using m16_o12, replace e(sigma_u N theta)

* 5. The first 20 scalars of a fresh list print first, later ones behind them
quietly regress y pol inst
forvalues i = 1/9 {
    addscalar more`i' `i'
}
tk o13 using m16_o13, replace e(all)
tk o14 using m16_o14, replace e(all)
addscalar last 10
tk o15 using m16_o15, replace e(all)
quietly areg y pol inst, absorb(id)
addscalar more1 1
addscalar more2 2
tk o16 using m16_o16, replace e(all)
foreach k in 19 20 45 {
    postmany `k'
    tk p`k' using m16_p`k', replace e(all)
}
local iv "y gdp (pol = poly inst urban)"
quietly ivregress 2sls `iv'
tk i1 using m16_i1, replace e(all)
quietly ivregress 2sls `iv', vce(robust) small
addscalar more1 1
tk i2 using m16_i2, replace e(all)
quietly ivregress 2sls `iv', vce(cluster id) small
tk i3 using m16_i3, replace e(all)
quietly ivregress liml `iv', small
tk i4 using m16_i4, replace e(all)
quietly ivregress gmm `iv', wmatrix(cluster id)
tk i5 using m16_i5, replace e(all)

* 6. e(sample) is the first observation of the result's own sample
quietly regress y pol if _n > 1
estimates store late
quietly regress y pol
estimates store full
tk q1 [late full] using m16_q1, replace e(sample)
tk q2 [full late] using m16_q2, replace e(sample rmse) adec(2)
tk q3 using m16_q3, replace e(sample)

* 7. adec() reaches e() unless the first item is no number; alone it is an error
ereturn clear
quietly regress y pol inst
addscalar big 2345678.9
local k 0
foreach item in "rmse big" "cmd rmse big" "nosuch rmse big" "rmse cmd nosuch big" "depvar" "N big" {
    local ++k
    foreach d in 0 2 5 {
        tk u`k'_`d' using m16_u`k'_`d', replace e(`item') adec(`d')
        tk v`k'_`d' using m16_v`k'_`d', replace addstat(A, 1.23456) e(`item') adec(`d')
    }
}
tk u9 using m16_u9, replace adec(3)

* 8. Decimals, and which failures end r()
foreach o in dec bdec sdec tdec pdec cdec rdec auto {
    local k 0
    foreach d in 0 11 12 -1 1.5 a "" "2 3" 3.0 1e1 {
        local ++k
        tk d_`o'`k' using m16_d_`o'`k', replace `o'(`d')
    }
}
foreach opts in "keep(nosuch)" "drop(nosuch)" "keep(in*)" "keep(s#h)" "badopt" "dec(99)" "adec(2)" "e(b)" "addstat(A, .)" "symbol(a,b) alpha(1)" "alpha(a)" "stats(foo)" "sum(log) keep(nosuch)" "sortvar(nosuch)" "eqkeep(nosuch)" {
    quietly summarize y
    capture outreg2 using m16_r, replace `opts'
    file write f `"r() `opts' (`=_rc') "' (r(N)) _n
}
"###,
    );
}

/// Milestone 16: `outreg2` fixed-decimal cells of large estimates (`%12.#fc`), `float` estimates
/// in the `stats()` / `sideway` layouts, and the column titles of `[m1 m2]` lists.
#[test]
fn wave2j_m16_wide_cells_and_titles_parity() {
    assert_m16_parity(
        "wave2j_m16_wide_cells_and_titles.json",
        r###"
* 1. Coefficients in the millions under fixed decimals
quietly regress big pol inst
estimates store b1
foreach d in 0 1 2 3 4 6 {
    tk a`d' using m16_a`d', replace dec(`d')
    tk b`d' using m16_b`d', replace dec(`d') stats(coef ci)
    tk c`d' using m16_c`d', replace dec(`d') stats(coef tstat) noaster
    tk d`d' using m16_d`d', replace dec(`d') sideway stats(coef se)
}
tk e1 using m16_e1, replace bdec(3) sdec(1) bracket
tk e2 using m16_e2, replace dec(3) tstat
tk e3 using m16_e3, replace dec(3) ci tex word excel
tk e4 using m16_e4, replace dec(3) ctitle(Levels)
quietly regress y pol inst
tk e5 using m16_e4, append dec(3) ctitle(Logs)
quietly xtreg big pol inst, fe
tk e6 using m16_e4, append dec(3) ctitle(FE) addtext(FE, yes) e(rmse) adec(1)
gen double huge = 1000*big
foreach d in 0 2 3 {
    tk s`d' using m16_s`d', replace sum(log) keep(y big huge id) dec(`d')
}
tk s4 using m16_s4, replace sum(log) keep(y big) noni
tk s5 using m16_s4, append sum(log) keep(id y)
tk s6 using m16_s6 if t > 100, replace sum(log) keep(y)
quietly mixed y pol || id:
tk s7 using m16_s7, replace sum(log) keep(y pol)
bysort g: outreg2 using m16_s8, replace sum(log) keep(y pol) eqkeep(N mean)
quietly regress y t poly
foreach d in 7 9 {
    tk t`d' using m16_t`d', replace stats(coef tstat) dec(`d')
    tk p`d' using m16_p`d', replace stats(coef pval) dec(`d')
}

* 2. Titles of listed results: sideway repeats the first, a split model leaves its equation
quietly regress y pol inst
estimates store m1
quietly regress y2 gdp pol
estimates store m2
quietly mlogit m3 pol inst
estimates store ml
quietly sureg (y pol) (y2 inst)
estimates store su
quietly ologit o3 pol inst
estimates store ol
foreach active in regress ologit {
    if "`active'" == "regress" quietly regress y pol
    else quietly ologit o3 pol
    local a = substr("`active'", 1, 1)
    tk f1 [m1 m2] using m16_`a'1, replace sideway nodepvar
    tk f2 [m1] using m16_`a'2, replace sideway label
    tk f3 [m2 m1] using m16_`a'3, replace sideway nodepvar label tex excel word
    tk f4 [m1 ol] using m16_`a'4, replace sideway
    tk f5 [ol m1] using m16_`a'5, replace sideway label
    tk f6 [m1 m2] using m16_`a'6, replace sideway nodepvar ctitle(abc, def)
    tk f7 [m1 m2] using m16_`a'7, replace label cttop(top)
    tk f8 [ol m1] using m16_`a'8, replace label
    tk f9 using m16_`a'9, replace sideway ctitle(abc)
    tk f10 using m16_`a'10, replace sideway onecol label
    tk f11 using m16_`a'11, replace sideway cttop(top)
}
quietly regress y pol
tk g1 [ml m1 m2] using m16_g1, replace tex word
tk g2 [ml su m1] using m16_g2, replace label
tk g3 [su m1] using m16_g3, replace cttop(top)
tk g4 [ml] using m16_g4, replace sideway
tk g5 [su m1] using m16_g5, replace sideway
tk g6 [ml m1] using m16_g6, replace ctitle(abc)
tk g7 [m1] using m16_g7, replace sideway
tk g8 [m2] using m16_g7, append sideway
tk g9 using m16_g7, append sideway

quietly regress y2 poly pol
tk g10 using m16_g10, replace sideway onecol
quietly regress y gdp pol inst
tk g11 using m16_g10, append sideway onecol
quietly regress y2 urban pol
tk g12 using m16_g10, append sideway onecol

* 3. Results posted without e(N) or e(V)
program define post_bv, eclass
    tempname b V
    matrix `b' = (1, 2)
    matrix colnames `b' = pol inst
    matrix `V' = (1, 0 \ 0, 2)
    matrix colnames `V' = pol inst
    matrix rownames `V' = pol inst
    if "`1'" == "V" ereturn post `b' `V'
    else ereturn post `b'
end
post_bv V
tk p1 using m16_p1, replace
post_bv
tk p2 using m16_p2, replace
tk p3 [m1] using m16_p3, replace

* 4. Results without a dependent variable, and values a cell cannot hold
program define post_wide, eclass
    tempname b V
    matrix `b' = (87.5, 700, 710, -87, -750, 1e39)
    matrix `V' = I(6)
    matrix `V'[4,4] = 1e10
    matrix colnames `b' = pol inst gdp poly urban id
    matrix colnames `V' = pol inst gdp poly urban id
    matrix rownames `V' = pol inst gdp poly urban id
    ereturn post `b' `V', obs(40)
    ereturn local cmd "post_wide"
    if "`1'" != "" ereturn local depvar "`1'"
end
foreach dep in "" y {
    post_wide `dep'
    local k 0
    foreach o in "" "sideway" "eform" "sideway eform" "stats(coef ci)" "stats(coef tstat)" "stats(coef pval)" "eform nodepvar" "eform ci" "eform noparen" "eform keep(gdp)" {
        local ++k
        tk w`dep'`k' using m16_w`dep'`k', replace `o'
        tk x`dep'`k' using m16_x`dep'`k', replace `o' dec(2)
    }
}
quietly regress y pol inst
foreach d in 0 2 8 12 13 99 {
    tk y`d' using m16_y`d', replace auto(`d') e(rmse)
}
gen double twice = 2*pol
quietly regress y pol twice inst
tk z1 using m16_z1, replace noparen
tk z2 using m16_z2, replace noparen sideway
tk z3 using m16_z3, replace noparen stats(coef ci) dec(3)

* 5. Results posted by margins have no dependent-variable row and keep their doubles
program define set_depvar, eclass
    ereturn local depvar "`1'"
end
quietly regress big pol inst
quietly margins, dydx(*) post
estimates store me
foreach dep in "" y {
    if "`dep'" != "" set_depvar `dep'
    local k 0
    foreach o in "sideway" "eform" "stats(coef)" "stats(coef tstat) label" "stats(coef ci)" "sideway nodepvar" {
        local ++k
        tk me`dep'`k' using m16_me`dep'`k', replace `o' dec(3)
    }
}
quietly regress y pol inst
tk me7 [me m1] using m16_me7, replace sideway dec(3)
tk me8 [m1 me] using m16_me8, replace stats(coef tstat) dec(3)
tk me9 using m16_me9, replace sideway dec(3)
estimates restore me
tk me10 using m16_me9, append sideway dec(3)
"###,
    );
}

/// Milestone 16: `[m1 m2]` lists in which a result with several equations takes one column, with
/// an ordered model active at the call and under `onecol`.
#[test]
fn wave2j_m16_equation_lists_parity() {
    assert_m16_parity(
        "wave2j_m16_equation_lists.json",
        r###"
quietly regress y pol inst
estimates store m1
quietly regress y pol
estimates store m2
quietly mlogit m3 pol, base(0)
estimates store ml
quietly sureg (y pol) (y2 inst)
estimates store su
quietly ologit o3 pol
estimates store ol
quietly heckman y pol, select(yb = pol inst) twostep
estimates store hk
program define lists
    args p
    local j 0
    foreach l in "ml" "ml m1" "su m1" "ml m1 m2" "ol" "ol m1" "m1 ol" "ml ol" "hk m1" "hk m1 m2" "m1 ml" "m1 su" "m1 ml m2" "ol ml" "m1 hk" {
        local ++j
        local i 0
        foreach o in "" "onecol" "label" "eform" "stats(coef)" "keep(pol)" "sortvar(inst)" {
            local ++i
            tk `p'`j'_`i' [`l'] using m16_`p'`j'_`i', replace `o'
        }
        if `j' > 10 continue
        foreach o in "sideway" "sideway onecol" "onecol label sortvar(gdp pol)" {
            local ++i
            tk `p'`j'_`i' [`l'] using m16_`p'`j'_`i', replace `o'
        }
    }
    tk `p'late [su m1] using m16_`p'late, replace tex excel word
end
quietly ologit o3 pol inst
lists o
quietly regress y2 pol
lists r
tk a1 [m1 ml] using m16_a1, replace
tk a2 using m16_a1, append
tk a3 using m16_a3, replace
tk a4 [m1 ml] using m16_a3, append tex
"###,
    );
}

/// Milestone 16: `eqkeep()` / `eqdrop()` in `[m1 m2]` lists and for the active result, which of two
/// results leads the rows, titles without a dependent variable, listed results appended to an
/// existing table, lists that fail or drop a result half way, and negative or missing R-squared.
#[test]
fn wave2j_m16_equation_choice_parity() {
    assert_m16_parity(
        "wave2j_m16_equation_choice.json",
        r###"
quietly regress y pol inst gdp urban
estimates store m1
quietly regress y pol gdp
estimates store m2
quietly sureg (y pol) (y2 gdp)
estimates store su
quietly sureg (y pol) (y2 gdp) (urban inst)
estimates store su3
quietly sureg (y pol inst gdp) (y2 pol inst gdp)
estimates store wide
quietly mlogit m3 pol inst, base(0)
estimates store ml
quietly margins, dydx(pol inst) post
estimates store me
quietly heckman y pol, select(yb = pol inst) twostep
estimates store hk

* 1. Two results: the one with more rows of its own leads
quietly regress y pol
local k 0
foreach l in "m1 wide" "m1 me" "m2 su" "m2 wide" "m1 su3" "m2 hk" "wide m1" "me m1" "m1 hk" {
    local ++k
    tk a`k' [`l'] using m16_a`k', replace
    tk b`k' [`l'] using m16_b`k', replace label ctitle(abc, def)
}
tk a20 [me m1] using m16_a20, replace sideway
tk a21 [me] using m16_a21, replace
tk a22 [me] using m16_a22, replace label onecol

* 2. Equation choice, with a linear and with an ordered model active
program define choices
    args p
    local j 0
    foreach l in "[su m2]" "[m2 su3]" "[su3 m2]" "[ml m2]" "[m2 ml]" "[su]" {
        local ++j
        local i 0
        foreach o in "eqkeep(y)" "eqkeep(y y2)" "eqdrop(y2)" "eqdrop(y)" "eqkeep(nosuch)" "eqkeep(1)" "eqkeep(1 2)" "eqkeep()" "eqdrop(y y2 urban)" "eqdrop(nosuch)" "eqkeep(y) label" "eqkeep(y) sortvar(gdp)" "eqkeep(y) nodepvar" {
            local ++i
            if "`p'" == "o" & inlist(`i', 2, 7) continue
            tk `p'`j'_`i' `l' using m16_`p'`j'_`i', replace `o'
        }
    }
end
choices c
tk d1 [su m2] using m16_d1, replace onecol eqkeep(y)
tk d2 [su3 m2] using m16_d2, replace onecol eqdrop(y y2)
tk d4 [m2 su3] using m16_d4, replace eqkeep(y2 y) tex excel word
quietly ologit o3 pol
choices o
tk o9 [su m2] using m16_o9, replace eqkeep(y) tex

* 3. The active result
quietly sureg (y pol) (y2 gdp) (urban inst)
local k 0
foreach o in "eqkeep(y)" "eqkeep(y2 y)" "eqkeep(y y)" "eqdrop(y)" "eqdrop(y y2)" "eqdrop(y y2 urban)" "eqkeep(nosuch)" "eqkeep(y nosuch)" "onecol" "onecol eqkeep(y)" "onecol eqdrop(y)" "eqkeep(y) label" "eqkeep(y y2) sideway" "eqdrop(y) cttop(top)" "cttop(top)" "ctitle(abc)" "eqkeep(y) ctitle(abc)" {
    local ++k
    tk e`k' using m16_e`k', replace `o'
}
quietly mlogit m3 pol inst, base(0)
local k 0
foreach o in "eqkeep(1)" "eqkeep(2)" "eqdrop(0)" "eqdrop(0 1)" "eqkeep(1 2)" "onecol eqkeep(1)" "eqkeep(1) eform" "eqdrop(1) label" "eqkeep(0 1 2) ctitle(abc)" {
    local ++k
    tk f`k' using m16_f`k', replace `o'
}

* 4. Lists appended to a table
foreach o in "onecol" "" "onecol label" "onecol eqkeep(1)" {
    local ++k
    quietly regress y pol gdp
    tk g`k'_1 using m16_g`k', replace
    tk g`k'_2 [ml m1] using m16_g`k', append `o'
    if !inlist("`o'", "onecol", "onecol label") continue
    quietly sureg (y pol) (y2 gdp)
    tk h`k'_1 using m16_h`k', replace onecol
    tk h`k'_2 [su m1] using m16_h`k', append `o'
}
quietly regress y pol gdp
tk i1 using m16_i1, replace
quietly ologit o3 pol
tk i2 [ml m1] using m16_i1, append
quietly regress y pol gdp
tk i3 using m16_i1, append

* 5. R-squared keeps the sign of a value that rounds to zero
program define set_r2, eclass
    ereturn scalar r2 = `1'
    ereturn scalar r2_a = `1'
end
quietly regress y pol
foreach v in -0.0004 -0.0006 -1e-20 -0.4 {
    local ++k
    set_r2 `v'
    tk r`k'_1 using m16_r`k'_1, replace
    tk r`k'_2 using m16_r`k'_2, replace adjr2 rdec(1)
}

* 6. adjr2 needs e(r2_a), except for systems of equations
foreach act in m1 ml su {
    foreach o in "adjr2" "adjr2 nor2" "adjr2 sideway" "adjr2 keep(pol)" "adjr2 keep(nosuch)" "adjr2 e(b)" "adjr2 addstat(A, 1)" {
        local ++k
        quietly estimates restore `act'
        quietly summarize y
        tk q`k' using m16_q`k', replace `o'
        file write f "r(N) `r(N)'" _n
    }
    foreach l in "[m1 `act' m2]" "[`act' m1]" "[`act']" {
        local ++k
        quietly estimates restore m2
        tk q`k' `l' using m16_q`k', replace adjr2 label tex
    }
}

* 7. A list that fails or drops a result leaves what came before it
tk j2 [m1 su m2] using m16_j2, replace eqkeep(nosuch)
tk j3 [su m1] using m16_j3, replace eqdrop(y y2)
tk j4 using m16_j4, replace ctitle(old)
tk j5 [su m1] using m16_j4, replace eqdrop(y y2)
tk j6 using m16_j6, replace ctitle(old)
tk j7 [su] using m16_j6, replace eqdrop(y y2)
tk j8 [su] using m16_j8, replace eqdrop(y y2)
tk j1 [m1 su] using m16_j1, replace eqkeep(nosuch)
"###,
    );
}

/// Milestone 16: the order in which `outreg2` checks its options and what a failure leaves in
/// `r()`, integer options, `sortvar(in?t)`, the sign of rounded `e()` rows, `float` missing values,
/// and names followed by characters that no varlist has.
#[test]
fn wave2j_m16_option_checks_parity() {
    assert_m16_parity(
        "wave2j_m16_option_checks.json",
        r###"
quietly regress y pol inst
estimates store m1
quietly sureg (y pol) (y2 gdp)
estimates store su
quietly regress y urban inst pol
estimates store m2

* 1. Two failing options at a time: which code wins, and is r() left alone
local k 0
local bad1 "keep(pol)"
local bad2 "keep(nosuch)"
local bad3 "addstat(A, .)"
local bad4 "addstat(A, nosuch)"
local bad5 "alpha(a)"
local bad6 "e(b)"
local bad7 "e(1x)"
local bad8 "adec(2)"
local bad9 "stats(foo)"
local bad10 "dec(99)"
local bad11 "badopt"
local bad12 "symbol(a) alpha(.1, .2)"
local bad13 "eqkeep(nosuch)"
local bad14 "drop(pol)"
local bad15 "tstat ci"
local bad16 "level(5)"
local bad17 "2aster 10pct"
local bad18 "sortvar(nosuch)"
forvalues i = 1/18 {
    forvalues j = 1/18 {
        if `i' == `j' continue
        local ++k
        quietly summarize y
        capture outreg2 using m16_p, replace `bad`i'' `bad`j''
        file write f `"`k' `bad`i'' `bad`j'' ("' (_rc) `") `r(N)'"' _n
    }
}
foreach l in "[nosuch]" "[m1 nosuch]" "[m1 m2]" {
    forvalues i = 1/18 {
        quietly summarize y
        capture outreg2 `l' using m16_p, replace `bad`i''
        file write f `"`l' `bad`i'' ("' (_rc) `") `r(N)'"' _n
    }
}
quietly ologit o3 pol
quietly summarize y
capture outreg2 [su m1] using m16_q, replace
file write f "ordered (" (_rc) ") `r(N)'" _n

* 2. Integer options
quietly regress y pol inst
local k 0
foreach o in "auto(-1e20)" "auto(1e20)" "auto(2147483620)" "auto(2147483621)" "auto(2147483622)" "auto(-2147483648)" "auto(-2147483649)" "auto(-40)" "level(90)" "level(90.5)" "level(9)" "level(100)" "level(a)" "dec(3.0)" "dec(1e0)" {
    local ++k
    tk i`k' using m16_i`k', replace `o'
}

* 3. Patterns that begin like a reserved word
gen double iff = sin(_n * 0.33)
gen double usingx = sin(_n * 0.41)
quietly regress y urban iff inst pol usingx
estimates store m3
local k 0
foreach term in "in?t" "if?" "using?" "in?" "in??" "in*" "if" "in" "using" "i?st" "in~t" "pol in?t" {
    local ++k
    tk s`k' [m3 m2] using m16_s`k', replace sortvar(`term')
    tk t`k' using m16_t`k', replace keep(`term')
    tk u`k' using m16_u`k', replace drop(`term')
}

* 4. e() keeps the sign of a value that rounds to zero, addstat() does not
quietly regress y pol inst
addscalar small -0.0004
addscalar tiny -1e-30
foreach d in 0 1 2 3 5 {
    tk n`d' using m16_n`d', replace e(small tiny rmse) adec(`d')
    tk o`d' using m16_o`d', replace addstat(A, e(small), B, -0.0004) adec(`d')
}
tk n9 using m16_n9, replace e(small tiny) addstat(A, e(small))

* 5. Values above c(maxfloat) are missing
program define post_large, eclass
    tempname b V
    matrix `b' = (3.3e38, 1.70141173e38, 1.7014118e38, -3.3e38)
    matrix colnames `b' = pol inst gdp urban
    matrix `V' = I(4)
    matrix colnames `V' = pol inst gdp urban
    matrix rownames `V' = pol inst gdp urban
    ereturn post `b' `V', obs(40)
    ereturn local depvar "y"
    ereturn local cmd "post_large"
end
post_large
local k 0
foreach o in "" "eform" "stats(coef tstat)" "stats(coef ci)" "sideway" "sideway eform" {
    local ++k
    tk x`k' using m16_x`k', replace `o' dec(2)
    tk y`k' using m16_y`k', replace `o'
}

* 6. Names followed by a group or by a character that no varlist has
quietly regress y pol urban L(1/2)D.inst i.g
local k 0
foreach term in "pol(1)" "pol(1/2)" "pol()" "pol( )" "pol(urban)" "pol(urban)gdp" "pol(nosuch)" "urban()" "urban(pol)" "gdp()" "gdp(pol)inst" "big(pol)" "(pol)urban" "(pol)(urban)" "nosuch(pol)" "pol(1) nosuch" "urb~|" "pol|" "nosuch|" "pol| nosuch" "pol[1]" "pol&urban" "pol+urban" "i.g()" "i.g(pol)" "D(1/2)L.inst" "D(1/2)L(1).inst" "L(1/2)D.inst" "D(1/2)L.inst pol" "pol D(1/2)L.inst#c.pol" "(pol)L(1/2)D.inst" "(pol" "pol)" "*(1)" {
    local ++k
    capture noisily fvexpand `term'
    file write f `"fvexpand `term' ("' (_rc) `") `r(varlist)'"' _n
    tk k`k' using m16_k`k', replace keep(`term')
    tk l`k' using m16_l`k', replace drop(`term')
}

* 7. alpha() and symbol()
quietly regress y pol inst urban
local k 0
foreach o in "alpha(.1)" "alpha(.1, .2)" "alpha(.1, .2, .3, .4)" "symbol(a)" "symbol(a, b)" "symbol(a, b, c, d)" "alpha(.3, .5) symbol(a, b)" "alpha(.3, .5) symbol(a)" "alpha(.3) symbol(a, b)" "alpha(a) symbol(x, y)" "2aster alpha(.5)" "10pct alpha(.5)" "10pct symbol(a)" "symbol(+, *)" "alpha(0.050)" "alpha(1e-3)" "alpha(a) 10pct" "alpha(a) symbol(x) 10pct" "alpha(.1) 2aster 10pct" "symbol(x) 2aster 10pct" "alpha(a) noaster" "10pct noaster" "symbol(a, b) alpha(.1, .2) noaster" "10pct symbol(x) keep(nosuch)" "10pct symbol(x) e(b)" "10pct alpha(.1) e(b)" "10pct symbol(x) dec(99)" "2aster 10pct alpha()" "addstat( )" "addstat() e(rmse)" `"symbol("a", b)"' `"symbol("+", "a_1")"' `"symbol("*", b)"' `"symbol(" a", b)"' `"symbol("a b", c)"' "2aster noaster" {
    local ++k
    quietly summarize y
    tk z`k' using m16_z`k', replace `o'
    file write f "r(N) `r(N)'" _n
}
"###,
    );
}

/// Milestone 16: `[estlist]` with `onecol`. Results with equations next to each other merge under
/// `<equation>:<name>`, one-equation results join them by the number of their own lines, and
/// ancillary parameters stay in the column of their result.
#[test]
fn wave2j_m16_onecol_lists_parity() {
    assert_m16_parity(
        "wave2j_m16_onecol_lists.json",
        r###"
set seed 77
gen double u1 = rnormal()
gen double u2 = 0.6*u1 + 0.8*rnormal()
gen byte sel = 0.3 + 0.7*pol + 0.8*gdp - 0.4*poly + u2 > 0
gen double yh = 1 + pol + 0.5*poly + u1 if sel
gen int c = floor(exp(0.4*pol - 0.3*poly + 0.9*rnormal())*2)
gen byte m4 = (pol + 0.6*sin(_n*3.1) > 0) + (gdp + 0.7*cos(_n*2.9) > 0.25)
quietly sureg (y pol) (y2 gdp)
estimates store su
quietly sureg (y pol gdp) (y2 gdp pol)
estimates store sv
quietly mlogit m4 pol gdp, base(0)
estimates store m1
quietly mlogit m4 pol gdp poly, base(0)
estimates store m2
quietly heckman yh pol, select(sel = pol gdp)
estimates store h1
quietly heckman yh pol poly, select(sel = gdp poly)
estimates store h2
quietly nbreg c pol gdp
estimates store n1
quietly nbreg c poly pol
estimates store n2
quietly regress y pol
estimates store a1
quietly regress y pol gdp poly
estimates store a3
quietly regress y2 urban inst poly gdp pol
estimates store a5
quietly regress y inst t id g
estimates store b4
quietly regress y inst t id g urban h
estimates store b6
quietly regress y inst t, noconstant
estimates store c2

* 1. One result with equations first, then results of different length
local k 0
foreach list in "su a1 b6" "su a3 b6" "su a5 b4" "su a1 b4 b6" "su b4 a3 b6" "su c2 b6" "su b6 c2 a5" "sv a1 c2 b6" "m1 a5 b6" "h1 a1 b6" {
    local ++k
    tk a`k' [`list'] using m16_a`k', replace onecol
    tk b`k' [`list'] using m16_b`k', replace onecol label stats(coef)
}

* 2. Results with equations next to each other
local k 0
foreach list in "su sv" "sv su" "su m1" "m1 m2" "m2 m1 a3" "h1 h2" "h2 h1 a1" "h1 su" "n1 n2 a3" "su sv su" "su m2 h1 a3" {
    local ++k
    tk c`k' [`list'] using m16_c`k', replace onecol
    tk d`k' [`list'] using m16_d`k', replace onecol label sortvar(gdp pol)
    tk e`k' [`list'] using m16_e`k', replace onecol keep(pol) nocons
}

* 3. The same joins one call at a time, and a list added to a table
local k 0
foreach list in "su sv" "h1 h2" "su a1 b6" "a1 su" "h1 a3" {
    local ++k
    local how replace
    foreach m of local list {
        quietly estimates restore `m'
        tk f`k' using m16_f`k', `how' onecol
        local how append
    }
}
foreach before in "a1" "su" "h1" {
    foreach list in "su sv" "h1 h2" "su h1 a1" "sv" {
        local ++k
        tk g`k' [`before'] using m16_g`k', replace onecol
        tk g`k' [`list'] using m16_g`k', append onecol
    }
}

* 4. Ancillary parameters of side by side equations
local k 0
foreach m in h1 n1 {
    foreach o in "" "stats(coef)" "nocons" "eform" {
        local ++k
        quietly estimates restore `m'
        tk h`k' using m16_h`k', replace onecol sideway `o'
        foreach other in h2 n2 {
            tk i`k'`other' [`m' `other'] using m16_i`k'`other', replace onecol sideway `o'
        }
        quietly estimates restore h2
        tk h`k' using m16_h`k', append onecol sideway `o'
    }
}

* 5. adjr2 fails for the logit: the results before it are left under `<equation>:<name>`
quietly logit sel pol
estimates store lo
local k 0
foreach list in "su lo a1" "su a1 lo" "a1 su lo" "su a5 b4 lo" {
    foreach o in "" "label title(T)" "keep(pol)" "stats(coef)" {
        local ++k
        tk j`k' [`list'] using m16_j`k', replace onecol adjr2 `o'
        tk l`k' [`list'] using m16_l`k', replace onecol adjr2 `o'
        tk l`k' [a1 a3] using m16_l`k', append onecol
    }
}
"###,
    );
}

/// Milestone 16: titles and labels. Results without a dependent variable, several dependent
/// variables in one column, labels and titles in `onecol` exports, and lists that lose a result.
#[test]
fn wave2j_m16_titles_and_exports_parity() {
    assert_m16_parity(
        "wave2j_m16_titles_and_exports.json",
        r###"
rename (y y2) (y1 y3)
label variable y1 "First, outcome"
program define posted, eclass
    args equations depvar cmd derivatives
    tempname b V
    matrix `b' = (1, 2, 3, 4)
    matrix `V' = I(4)
    local names pol inst gdp _cons
    if `equations' local names e1:pol e1:_cons e2:gdp e2:_cons
    matrix colnames `b' = `names'
    matrix rownames `V' = `names'
    matrix colnames `V' = `names'
    ereturn post `b' `V', obs(50)
    ereturn local cmd `=cond("`cmd'" == "", "posted", "`cmd'")'
    if "`depvar'" != "" ereturn local depvar "`depvar'"
    if "`derivatives'" != "" ereturn local derivatives "`derivatives'"
end

* 1. Dependent variables of posted results
local k 0
foreach equations in 0 1 {
    foreach depvar in "" "y1" "y1 y3" "bb aa" "e1 e2" {
        foreach o in "" "label" "sideway" "stats(coef) sideway" "eform" "cttop(q)" "onecol" {
            if "`o'" == "onecol" & !`equations' & wordcount("`depvar'") > 1 continue
            local ++k
            quietly posted `equations' "`depvar'"
            tk a`k' using m16_a`k', replace `o'
        }
    }
    foreach o in "" "label" "sideway" "onecol" "ctitle(q)" "eqkeep(e1)" {
        local ++k
        quietly posted `equations' "" margins "dy/dx"
        tk b`k' using m16_b`k', replace `o'
    }
}

* 2. One equation left of several
quietly mlogit m3 pol urban, base(0)
estimates store ml
local k 0
foreach o in "" "label" "label cttop(top)" "label ctitle(own)" "label onecol" "stats(coef) label" {
    local ++k
    tk c`k' using m16_c`k', replace eqkeep(1) `o'
}

* The results of margins for several outcomes: one equation for each variable
estimates store full
local k 0
foreach kind in dydx eyex dyex eydx {
    foreach o in "" "label" "cttop(top)" "onecol label" {
        local ++k
        quietly estimates restore full
        quietly margins, `kind'(pol urban) post
        tk l`k' using m16_l`k', replace eqkeep(pol) `o'
    }
}

* 3. Labels and titles of onecol exports
quietly regress y1 pol urban
estimates store m1
quietly sureg (y1 pol) (y3 gdp)
estimates store su
quietly ologit o3 pol urban
estimates store ol
local k 0
foreach active in m1 ol {
    foreach list in "[m1]" "[su]" "[m1 su]" "" {
        foreach form in "word" "excel" "tex" {
            foreach o in "label" "title(A title)" "label title(A title)" {
                local ++k
                quietly estimates restore `active'
                tk d`k' `list' using m16_d`k', replace `form' onecol `o'
            }
        }
    }
}
quietly estimates restore m1
foreach form in "word" "excel" "tex" "tex(pretty)" "excel word" {
    foreach o in "" "label" "title(A title)" {
        local ++k
        tk e`k' using m16_e`k', replace `form' `o'
    }
}

* 4. Lists that lose their later results keep neither title nor labels
quietly regress y3 pol
estimates store m2
local k 0
foreach list in "m1 su m2" "m1 su" "su m1" "m1 m2" {
    foreach o in "title(My Title)" `"title("My Title")"' "title(My Title) label" "label" "title(My Title) tex" "title(My Title) onecol" {
        local ++k
        tk f`k' [`list'] using m16_f`k', replace adjr2 `o'
        tk g`k' [`list'] using m16_g`k', replace eqkeep(nosuch) `o'
    }
}

* 5. A title is a list as well: one line for each item, blank ones included
quietly estimates restore m1
local k 0
foreach title in `"A title, second"' `""A title, second""' `""A title", "second""' `"A title, "second""' "A, B, C" "A,, C" "A," `""A, B", C"' `""A" "B""' "Table (1)" `""Table (1)", "b (2)""' `""", "B""' "A   b,  c" "Table 1: a_b & 5%" {
    foreach form in "" "tex" "tex(pretty)" "word" "excel" {
        local ++k
        tk h`k' using m16_h`k', replace `form' title(`title')
        if "`form'" != "" tk i`k' [su] using m16_i`k', replace `form' onecol title(`title')
    }
    foreach o in "" sideway {
        tk n`k'`o' using m16_n`k'`o', replace ctitle(`title') `o'
        tk o`k'`o' using m16_o`k'`o', replace cttop(`title') `o'
    }
}
foreach title in `""A","B, C""' `""A", "B, C""' `"A, "B, C", D"' `"A,"B, C",D"' `"A "B, C""' `"A,`"B, C"', D"' {
    local ++k
    tk n`k' using m16_n`k', replace ctitle(`title') cttop(`title')
    tk o`k' [m1 su] using m16_o`k', replace title(`title')
}
tk j1 [m1] using m16_j1, replace title(A, B)
tk j1 [m2] using m16_j1, append tex
tk j1 [ol] using m16_j1, append word title(C, D, E)

* 6. Word columns are as wide as their longest text in bytes; the title counts in the second
* column where it is not shown
label variable pol "Política, é ü"
label variable gdp "Très long libellé d'une variable à accents"
local k 0
foreach list in m1 su "m1 su" ol {
    foreach o in "label" "onecol label" "onecol" "ctitle(é accented títle)" "addtext(é accented títle, é accented títle)" "addnote(é accented títle)" "cttop(é accented títle)" "title(é accented títle that is long)" "onecol title(é accented títle that is long)" "onecol title(Short, é accented títle that is long)" {
        local ++k
        tk k`k' [`list'] using m16_k`k', replace word `o'
    }
}
* A byte that is not UTF-8 counts once
local e = char(233)
label variable pol "Tr`e's long libell`e' de la variable `e'`e'`e'"
foreach form in word excel {
    foreach list in m1 su {
        foreach o in "label" "onecol label" "onecol title(R`e'sultat d`e'taill`e' tr`e's long)" "addtext(`e'`e'`e'`e'`e'`e'`e'`e'`e'`e'`e'`e'`e'`e', `e'`e'`e'`e'`e'`e'`e'`e'`e'`e')" {
            local ++k
            tk k`k' [`list'] using m16_k`k', replace `form' `o'
        }
    }
}
"###,
    );
}

/// Milestone 16: `symbol()` as an expression list, characters that TeX, XML and RTF treat
/// specially, `e()` macros that hold numbers, and reserved words inside lists.
#[test]
fn wave2j_m16_symbols_and_text_parity() {
    assert_m16_parity(
        "wave2j_m16_symbols_and_text.json",
        r###"
quietly regress y pol inst urban i.g

* 1. Quoted and bare symbols; r() shows which check failed first
local k 0
foreach o in `""‡", "†""' `""++", "+""' `""#", "+""' `""#", "‡""' `""1", "b""' `""b", "1""' `""1.5", "b""' `"".", "b""' `"".a", "b""' `""1a", "b""' `""a1", "b""' `""-", "+""' `""(a)", "(b)""' `""a b", "c""' `""", "b""' `"" ", "b""' `""if", "in""' `""*", "**""' `""a""' `""a", b"' `"a, "b""' `""a" , "b""' `""", "b", """' `""a", "", "c""' "a, , c" "a," ", b" "1, 2" "a, 1" "1, a" "1.5, b" "., b" ".a, b" "1a, b" "a1, b" "+, *" "++, +" "+ +, b" "-, --" "#, ##" "a b, c" "(a), b" "a|b, c" "if, in" "_n, b" "pol, b" "y1x, b" "&, b" "†, ‡" {
    local ++k
    quietly summarize y
    tk a`k' using m16_a`k', replace symbol(`o') alpha(0.01, 0.05)
    file write f "r(N) `r(N)'" _n
    tk b`k' using m16_b`k', replace symbol(`o')
}

* 2. Characters with a meaning in TeX, XML or RTF
local k 0
foreach s in "#" "%" "&" "_" "^" "~" "{" "}" "|" "<" ">" "[" "a&b" "a_b" "\dag" {
    local ++k
    foreach form in tex word excel "tex(pretty)" {
        tk c`k' using m16_c`k'`=substr("`form'", 1, 1)'`=strlen("`form'")', replace `form' symbol("`s'", "b", "c")
    }
}
local k 0
foreach s in "R&D" "a{b" "a}b" "a<b" "a|b" "50% x" "a^b" "a~b" "a_b" "a = b" {
    local ++k
    label variable pol `"`s'"'
    label variable y `"`s'"'
    foreach form in tex word excel {
        tk d`k' using m16_d`k'`form', replace `form' label
        tk e`k' using m16_e`k'`form', replace `form' title("`s'") ctitle("`s'") addnote("`s'") addtext("`s'", "`s'")
    }
}

* 3. e() macros that hold a number, a list or a text
quietly regress y pol inst urban i.g
estimates store plain
program define addmacro, eclass
    ereturn local mac `"`0'"'
end
local k 0
foreach value in "1.23456" "-0.0004" "1234.5" "1e3" ".5" "-3" "." " 7.5" "12 34" "abc" "1,234" {
    local ++k
    addmacro `value'
    tk g`k' using m16_g`k', replace addstat(M, e(mac)) adec(4)
    tk h`k' using m16_h`k', replace addstat(M, e(mac), R, e(rmse)) adec(1)
    tk i`k' using m16_i`k', replace addstat(R, e(rmse), M, e(mac))
    tk j`k' using m16_j`k', replace e(mac rmse) adec(3)
    tk k`k' using m16_k`k', replace addstat(M, e(mac) + 1) adec(3)
}
quietly estimates restore plain
foreach value in "1,234" "1,234.5" "1,2,3" "a,b" "Yes" "2" {
    foreach o in "" "adec(2)" {
        local ++k
        addmacro `value'
        tk g`k' using m16_g`k', replace addstat(M, e(mac), R, 2) `o'
        tk h`k' using m16_h`k', replace addstat(R, 2, M, e(mac)) `o'
        tk i`k' [plain] using m16_i`k', replace addstat(M, e(mac)) `o'
    }
}

* 4. Reserved words and lone operators in lists
local k 0
foreach term in "pol-in" "pol-if" "in-pol" "(in)" "(pol in)" "(in pol)" "(in-pol)" "(pol-in)" "(in*)" "(using)" "(if)" "i.(in)" "i.in" "pol (in)" "(pol) in" "in#pol" "(in#pol)" "d()" "l()" "ld()" "pol d()" "d()d()" "(d())" "di()" "h()" "d()#pol" "i.d()" "pol(inst)(urban)" "nosuch(pol)(inst)" {
    local ++k
    capture noisily fvexpand `term'
    file write f `"fvexpand `term' ("' (_rc) `") `r(varlist)'"' _n
    tk m`k' using m16_m`k', replace keep(`term')
    tk n`k' using m16_n`k', replace drop(`term')
}

* 5. Lists read token by token: missing items, parentheses, runs of blanks
local k 0
foreach items in "FE, , B, Yes" "FE" "FE," ", Yes" "FE, Yes, B" `""FE", "", "B", "Yes""' `""FE","","B","Yes""' `""FE" "Yes""' `""FE", Yes, B, "No""' "Firm (all), Yes" `""Firm (all)", "Yes""' `""Firm (all)","Yes (b)""' "FE, Yes (b), C, D" `""  FE  ", " a  b ""' "a < b, a<b_c d" "p<x, q<y" {
    foreach form in "" "tex" "tex(pretty)" {
        local ++k
        tk q`k' using m16_q`k', replace `form' addtext(`items')
        tk r`k' using m16_r`k', replace `form' addnote(`items')
        tk s`k' using m16_s`k', replace `form' cttop(`items')
    }
}

* 6. A blank note makes rows of the notes above it
local k 0
foreach notes in `""", "B""' `""A", "", "B""' `""", "", "B""' `""A", "", "B", "", "C < d""' `""B", """' {
    foreach form in tex "tex(pretty)" word excel {
        foreach o in "" nonotes "nor2 noobs" "addtext(FE, Yes)" {
            local ++k
            tk t`k' using m16_t`k', replace `form' addnote(`notes') `o'
        }
    }
}

* 7. Options that are blank only inside a quoted string
local k 0
foreach o in `"ctitle("addstat( )") addstat()"' `"title("addstat( )")"' `"addnote("alpha( )", "symbol()")"' `"ctitle("keep( )") keep(pol)"' "ctitle(addstat( ))" "addstat( ) label" "addstat() title(T)" {
    local ++k
    tk p`k' using m16_p`k', replace `o'
}

* 8. estadd turns the scalar list of stored results round before it posts
local k 0
foreach flow in one two replace local fail named both unnamed eststo restored after {
    foreach list in "[m1]" "[m1 m2]" "" {
        local ++k
        capture estimates drop _all
        quietly regress y inst
        estimates store m2
        if "`flow'" == "eststo" quietly eststo m1: regress y pol inst
        else quietly regress y pol inst
        if "`flow'" == "unnamed" quietly estadd scalar sa = 7
        if "`flow'" != "eststo" estimates store m1
        if inlist("`flow'", "one", "two", "replace", "eststo", "after") quietly estadd scalar sa = 7
        if inlist("`flow'", "two", "eststo") quietly estadd scalar sb = 8
        if "`flow'" == "replace" quietly estadd scalar sa = 9, replace
        if "`flow'" == "local" quietly estadd local mac "Yes"
        if "`flow'" == "fail" capture estadd scalar sa = nosuch
        if inlist("`flow'", "named", "both") quietly estadd scalar sa = 7 : m1
        if "`flow'" == "both" quietly estadd scalar sb = 8 : m1 m2
        if "`flow'" == "restored" {
            quietly estimates restore m2
            quietly estimates restore m1
            quietly estadd scalar sa = 7
        }
        if "`flow'" == "after" {
            tk u`k' [m1] using m16_u`k', replace e(all)
            quietly estadd scalar sb = 8
        }
        tk v`k' `list' using m16_v`k', replace e(all)
        tk w`k' `list' using m16_w`k', replace e(all)
    }
}
"###,
    );
}

/// Milestone 16: compound-quoted strings in option lists, stored results behind active ones that
/// `ereturn` changed, `estadd ... : names`, and exports of an equation table that a call without
/// `onecol` appended to.
#[test]
fn wave2j_m16_quotes_and_changed_results_parity() {
    assert_m16_parity(
        "wave2j_m16_quotes_and_changed_results.json",
        r###"
quietly regress y pol inst urban i.g

* 1. symbol(): compound quotes are plain ones, blanks around an operator go
local k 0
foreach o in `"`"‡"', `"†"'"' `"`"a"',`"b"'"' `"`"a"', "b""' `""a", `"b"'"' `"a, `"b"'"' `"`"a"', b"' `"`"a"'"' `"`"a"' `"b"'"' `"`"a'b"', `"c"'"' `"`"a, b"', `"c"'"' `"`" a "', `" b"'"' `"`""', "b", "c""' `"`"++"', `"+"'"' `"`"1"', `"b"'"' `"`"-"', `"b"'"' `"`"if"', `"in"'"' `""a'", "b""' `"" + ", " ++ ""' `"" +", "++""' `""+ ", "++""' `"" * ""' `""( a )", "b""' `"" † ", " ‡ ""' `"`"a"', `"b"', `"c"'"' `" `"a"', "b""' {
    local ++k
    tk a`k' using m16_a`k', replace symbol(`o')
    tk b`k' using m16_b`k', replace symbol(`o') alpha(0.01, 0.05)
}
tk c1 using m16_c1, replace symbol("'a", "b")
tk c2 using m16_c2, replace symbol("a", "'b")
tk c3 using m16_c3, replace symbol(`"'a"', `"'b"')
tk c4 using m16_c4, replace symbol("'a", "b") alpha(0.01, 0.05)

* 2. Titles, notes and rows: strings beside each other, runs of blanks, commas and parentheses
local k 0
foreach o in `"`"T, a"', `"T, b"'"' `"A, `"T, b"'"' `"`"T, a"',`"T, b"'"' `"`"T, a"' , `"T, b"'"' `"A,`"B, C"', D"' `"A,`"B, C"',D"' `"`"A"' `"B"'"' `"`"A"', `"B"', `"C"'"' `"D,`"a "b" c"'"' `"`"a"'`"b"'"' `"`"a"'b"' `"`"it's"', B"' `"`"R&D"', `"50%"'"' `"`"a (b)"', C"' `"A, `"b (c)"',D"' `""a""b""' `""a"b"' `""a"  "b""' `""a  b", c"' `"a  b, c  d"' `"a, "b  c""' `"a,"b  c""' `"A, "T  x, y  z", "U  v""' `""T  x, y  z" D  E"' `"A,"B", C"' `"A,"B","""' `","B""' {
    local ++k
    foreach form in "" tex word {
        tk d`k' using m16_d`k'`form', replace `form' title(`o')
        tk e`k' using m16_e`k'`form', replace `form' ctitle(`o') cttop(`o')
        tk f`k' using m16_f`k'`form', replace `form' addtext(`o')
        tk g`k' using m16_g`k'`form', replace `form' addnote(`o')
    }
}
local k 0
foreach o in `"ctitle(`"a " b"') addstat( )"' `"ctitle(`"a " b"') alpha( )"' `"addtext(`"a " b"', c)"' `"ctitle(`"a"') addstat( )"' `"title(`"addstat( )"')"' `"title(`"(a"') addstat( )"' `"addstat( ) title(`"a ( b"')"' `"addstat(`"A"', 1, `"B, C"', 2)"' `"addstat("A", 1, `"B"', 2) adec(2)"' `"addnote(a "b")"' `"addnote(a "b"c, D)"' {
    local ++k
    tk h`k' using m16_h`k', replace `o'
}

* 3. ereturn makes the active results differ from the stored ones
program define change, eclass
    if "`1'" == "b" {
        tempname b V
        matrix `b' = 10 * e(b)
        matrix `V' = 100 * e(V)
        ereturn repost b = `b' V = `V'
    }
    if "`1'" == "matrix" {
        tempname M
        matrix `M' = (1, 2)
        ereturn matrix M = `M'
    }
    if "`1'" == "scalar" ereturn scalar extra = 5
    if "`1'" == "local" ereturn local depvar "gdp"
end
local k 0
foreach kind in b matrix scalar local {
    foreach then in "" "estadd scalar sa = 7" "estadd scalar sa = 7 : m1" "estadd local mac Yes" "estimates restore m1" "estimates store m1" {
        foreach list in "[m1]" "[m2 m1]" "" {
            local ++k
            capture estimates drop _all
            quietly regress y inst
            estimates store m2
            quietly regress y pol inst
            estimates store m1
            change `kind'
            capture `then'
            file write f "`k' `kind' `then' " (_rc) _n
            tk i`k' `list' using m16_i`k', replace e(rmse r2 sa mac extra)
            quietly estimates restore m1
            tk j`k' using m16_j`k', replace e(rmse r2 sa mac extra)
        }
    }
}

* 4. estadd on named results, and calls that fail
local k 0
foreach flow in "sa = nosuch" "sa = nosuch : m1" "sa = nosuch : m2" "sa = nosuch : m1 m2" "sa = nosuch : m2 m1" "sa = 7 : m1" "sa = 7 : m2" "sa = 7 : m1 m2" "sa = 7 : m2 m1" "sa = 7 : *" "sa = 7 : nosuch" {
    foreach then in "quietly regress y gdp" "quietly estimates restore m1" "quietly estimates restore m2" {
        foreach list in "[m1]" "[m2 m1]" "" {
            local ++k
            capture estimates drop _all
            quietly regress y inst
            estimates store m2
            quietly regress y pol inst
            estimates store m1
            capture estadd scalar `flow'
            file write f "`k' `flow' " (_rc) _n
            `then'
            tk k`k' `list' using m16_k`k', replace e(all)
            tk l`k' `list' using m16_l`k', replace e(all)
        }
    }
}

* 5. A call without onecol appends to a table with an EQUATION column
quietly regress y pol inst
estimates store m1
quietly sureg (y pol) (y2 inst)
estimates store su
local k 0
foreach first in `"onecol title("A Very Long Title Over the Second Column")"' "onecol title(One, Two)" "onecol" {
    foreach second in "" "title(New)" "onecol" "keep(pol)" "addtext(FE, Yes)" {
        foreach name in m1 su {
            local ++k
            quietly estimates restore su
            tk m`k' using m16_m`k', replace `first'
            quietly estimates restore `name'
            tk n`k' using m16_m`k', append word excel tex `second'
        }
    }
}
"###,
    );
}

/// Milestone 16: options with nothing or only blanks between their parentheses, strings in the
/// values of `addstat()`, stored results whose sample `ereturn` changed, and a factor operator in
/// front of a time-series one.
#[test]
fn wave2j_m16_blank_options_and_values_parity() {
    assert_m16_parity(
        "wave2j_m16_blank_options_and_values.json",
        r###"
quietly regress y inst
estimates store m0
quietly regress y pol inst urban
estimates store m1

* 1. Options without a value, as a wrapper with empty macros types them
local none ""
local k 0
foreach name in title ctitle cttop addnote addtext alpha symbol keep drop e {
    foreach arg in "`none'" " " "   " {
        foreach form in "" "tex" "word excel" "addtext(FE, Yes) label" {
            if "`name'" == "addtext" & "`form'" == "addtext(FE, Yes) label" continue
            local ++k
            tk a`k' using m16_a`k', replace `name'(`arg') `form'
        }
        local ++k
        tk b`k' using m16_b`k', replace title("Table 1: Main (all) Results") addnote(N) ctitle(One)
        tk c`k' using m16_b`k', append `name'(`arg')
        tk d`k' [m0 m1] using m16_d`k', replace `name'(`arg')
        tk e`k' using m16_e`k', replace label ctitle("A (b) ( ) c") `name' (`arg')
    }
}

* 2. symbol(): an apostrophe in front, marks inside of strings, items without text
tk f1 using m16_f1, replace symbol("'*", "b")
tk f2 using m16_f2, replace symbol("'*", "b") alpha(0.01, 0.05)
tk f3 using m16_f3, replace symbol("'*", "b") tex
tk f4 using m16_f4, replace symbol("'a")
tk f5 using m16_f5, replace symbol("'a") alpha(0.01, 0.05)
tk f6 using m16_f6, replace symbol("'a") tex
tk f7 using m16_f7, replace symbol("'a", "'b", "'c")
tk f8 using m16_f8, replace symbol("'a", "'b", "'c") alpha(0.01, 0.05)
tk f9 using m16_f9, replace symbol("'a", "'b", "'c") tex
tk f10 using m16_f10, replace symbol('a, b)
tk f11 using m16_f11, replace symbol('a, b) alpha(0.01, 0.05)
tk f12 using m16_f12, replace symbol('a, b) tex
tk f13 using m16_f13, replace symbol('a)
tk f14 using m16_f14, replace symbol('a) alpha(0.01, 0.05)
tk f15 using m16_f15, replace symbol('a) tex
tk f16 using m16_f16, replace symbol(a, 'b)
tk f17 using m16_f17, replace symbol(a, 'b) alpha(0.01, 0.05)
tk f18 using m16_f18, replace symbol(a, 'b) tex
tk f19 using m16_f19, replace symbol("a", " 'b")
tk f20 using m16_f20, replace symbol("a", " 'b") alpha(0.01, 0.05)
tk f21 using m16_f21, replace symbol("a", " 'b") tex
tk f22 using m16_f22, replace symbol("a"")
tk f23 using m16_f23, replace symbol("a"") alpha(0.01, 0.05)
tk f24 using m16_f24, replace symbol("a"") tex
tk f25 using m16_f25, replace symbol("a"" "b")
tk f26 using m16_f26, replace symbol("a"" "b") alpha(0.01, 0.05)
tk f27 using m16_f27, replace symbol("a"" "b") tex
tk f28 using m16_f28, replace symbol("a"b", "c")
tk f29 using m16_f29, replace symbol("a"b", "c") alpha(0.01, 0.05)
tk f30 using m16_f30, replace symbol("a"b", "c") tex
tk f31 using m16_f31, replace symbol("a", "b"c")
tk f32 using m16_f32, replace symbol("a", "b"c") alpha(0.01, 0.05)
tk f33 using m16_f33, replace symbol("a", "b"c") tex
tk f34 using m16_f34, replace symbol("a" b, c)
tk f35 using m16_f35, replace symbol("a" b, c) alpha(0.01, 0.05)
tk f36 using m16_f36, replace symbol("a" b, c) tex
tk f37 using m16_f37, replace symbol(a, , b)
tk f38 using m16_f38, replace symbol(a, , b) alpha(0.01, 0.05)
tk f39 using m16_f39, replace symbol(a, , b) tex
tk f40 using m16_f40, replace symbol("a", "", "b")
tk f41 using m16_f41, replace symbol("a", "", "b") alpha(0.01, 0.05)
tk f42 using m16_f42, replace symbol("a", "", "b") tex
tk f43 using m16_f43, replace symbol(`"'a"', b)
tk f44 using m16_f44, replace symbol(`"'a"', b) alpha(0.01, 0.05)
tk f45 using m16_f45, replace symbol(`"'a"', b) tex

* 3. addstat(): strings in values, quoted labels, blank items, parentheses
scalar sc = 4
local k 0
foreach o in `"Same, s == "s""' `"Same, s == "a""' `"Is y, e(depvar) == "y""' `"Is OLS, e(cmd) == "regress", N, e(N)"' `""Mean", 1, , 2"' `""Mean", 1"' `""Mean, all", 1, "SD", 2"' `""a (b) c", 3"' `""100% [x]", e(r2)"' `"A, cond("a" == "a", 2, 3)"' `"A, length("a,c")"' `"A, length("a)c")"' `"A, real("3") + 1"' `"A, sc, "B", sc"' `"A, Ftail(2, 10, 3.5)"' `"F, Ftail(e(df_m), e(df_r), e(F))"' `"A, ((1)"' `"A, (1 + 2) * 3"' `"A, 1,"' `"A 1"' `""A" 1"' `""A", 1, "B""' `""A""' `"A, nosuch"' `"A, "", B, 1"' `"it's, 1"' `""it's", 1"' `"`"A, B"', 1, `"C"', 2"' {
    foreach more in "" "e(rmse)" "adec(2) tex" "sideway" {
        local ++k
        tk g`k' using m16_g`k', replace addstat(`o') `more'
    }
    tk h`k' [m0 m1] using m16_h`k', replace addstat(`o')
}

tk t1 using m16_t1, replace addstat("a (b", 3)
tk t2 using m16_t2, replace addstat("a) b", 3, c, 4) tex
tk t3 [m0 m1] using m16_t3, replace addstat("a) b", 3, "((", 4)

* 4. ereturn gives the active results another sample than the stored ones
program define widen, eclass
    tempvar all
    gen byte `all' = `0'
    ereturn repost, esample(`all')
end
local k 0
foreach sample in "1" "pol > 0" "_n > 150" {
    foreach then in "" "estadd ysumm" "estadd scalar sa = 7" "estadd scalar sa = 7 : m1" "estimates restore m1" "estimates store m1" {
        foreach list in "[m1]" "[m2 m1]" "" {
            local ++k
            capture estimates drop _all
            quietly regress y inst
            estimates store m2
            quietly regress y pol inst if _n > 200
            estimates store m1
            widen `sample'
            capture `then'
            file write f "`k' `then' " (_rc)
            quietly count if e(sample)
            file write f " " (r(N)) _n
            tk i`k' `list' using m16_i`k', replace e(rmse ymean sa sample)
            quietly estimates restore m1
            quietly count if e(sample)
            file write f "restored " (r(N)) _n
            tk j`k' using m16_j`k', replace e(rmse ymean sa sample)
        }
    }
}

* 5. Names that match twice in estadd, and results that estimates store takes over
local k 0
foreach names in "m1 m*" "m* m1" "m1 m1" "m2 m1 m2" "*" "m2 m*" {
    foreach new in "scalar sa = 7" "local mac Yes" "scalar sa = nosuch" {
        foreach after in "quietly regress y gdp" "quietly estimates restore m1" {
            local ++k
            capture estimates drop _all
            quietly regress y inst
            estimates store m2
            quietly regress y pol inst
            estimates store m1
            `after'
            capture estadd `new' : `names'
            file write f "`k' `new' : `names' " (_rc) _n
            tk l`k' [m1 m2] using m16_l`k', replace e(sa mac)
            tk n`k' [m1] using m16_n`k', replace e(all)
        }
    }
}
local k 0
foreach how in "" ", nocopy" {
    foreach then in "" "quietly regress y gdp" "quietly estimates restore m1" "quietly estadd scalar sa = 7 : m1" {
        local ++k
        capture estimates drop _all
        quietly regress y pol inst
        quietly estadd scalar extra = 5
        estimates store m1`how'
        capture `then'
        tk o`k' [m1] using m16_o`k', replace e(all)
        tk p`k' [m1] using m16_p`k', replace e(all)
    }
}

* 6. A base operator in front of a time-series operator, and a varlist that starts with a group
quietly regress y pol inst i.g L.pol
local k 0
foreach term in "ib(first)L.g" "ib(last)L.g" "ib(freq)L.g" "ib(none)L.g" "ib(#2)L.g" "ib2L.g" "ibnL.g" "b(first)L.g" "ib(first).L.g" "i(1 2)L.g" "ib(first)L(1/2).g" "ib(first)D.g" "ib(nosuch)L.g" "ib()L.g" "L.ib(first).g" "ib(first)L.(g h)" "ib(first)L.g#h" "c.L.pol" "cL.pol" "coL.pol" {
    local ++k
    capture noisily fvexpand `term'
    file write f `"fvexpand `term' ("' (_rc) `") `r(varlist)'"' _n
    tk q`k' using m16_q`k', replace keep(`term')
    tk r`k' using m16_r`k', replace drop(`term' inst)
}
* (a varlist that starts with a group writes no file of its own but repeats the last call)
tk s0 pol inst using other, replace
tk s1 (pol inst) using m16_s1, replace keep(nosuch)
tk s2 () using m16_s2, replace
tk s3 (pol, inst) using m16_s3, replace
tk s4 pol inst using m16_s4, replace
"###,
    );
}

/// Milestone 16: chains of factor and time-series operators, string results in `addstat()`, stored
/// results whose `_est_<name>` changed, abbreviated and contrary options, and tabs in options.
#[test]
fn wave2j_m16_operator_chains_and_abbreviations_parity() {
    assert_m16_parity(
        "wave2j_m16_operator_chains_and_abbreviations.json",
        r###"
quietly regress y pol inst L(1/2)D.pol i.L2.g i.h
estimates store m0

* 1. Chains of operators in front of one name, as fvexpand and the lists of outreg2 read them
local k 0
foreach term in "c.L(1/2)D.pol" "L(1/2)D.pol" "c.L(1/2).D.pol" "D.L(1/2).pol" "L(1/2)L.pol" "i.L(1/2)L.g" "i.L(1/2).L.g" "ib(first).L(1/2)L.g" "ib(last)L(1/2)L.g" "i(1 2)L(1/2).g" "c.1.g" "c1.g" "1.c.g" "1.2.g" "ib2.1.g" "i.2.g" "i2.L.g" "2.L2.g" "2L2.g" "ibn.L2.g" "bn.L2.g" "o.L2.g" "o2.L2.g" "2o.L2.g" "co.pol" "c.o.pol" "oc.pol" "L.c.pol" "LcD.pol" "i.c.g" "L(1/2)i.g" "S.D.pol" "D(1/2)D.pol" "L(-1/1).pol" "F(1/2)L.pol" "ib(#2)i.g" "ib(freq)1.g" "c.L(1/2)D.(pol inst)" "i(0 1 2)o(2).g" "L().pol" {
    local ++k
    capture noisily fvexpand `term'
    file write f `"fvexpand `term' ("' (_rc) `") `r(varlist)'"' _n
    tk a`k' using m16_a`k', replace keep(`term')
    tk b`k' using m16_b`k', replace drop(`term' inst)
}

* 2. addstat(): string results are read as numbers, or else as what their macro says
gen str6 depvar = "strcol"
gen str6 outcome = "strout"
gen str4 num = "12"
program define texts, eclass
    ereturn local outcome "y"
    ereturn local myvar "s"
    ereturn local list "A, 1, B"
    ereturn local digits "42"
    ereturn local empty " "
end
quietly regress y pol inst
texts
estimates store m1
local k 0
foreach o in `"S, strofreal((s == "a") * 5)"' `"S, string(2.5)"' "Y, e(depvar), O, e(outcome)" "V, e(myvar)" `"B, " ""' `"B, "", C, 3"' "L, e(list)" "L, e(list), 2" "D, e(digits)" "D, e(digits) + 1" "D, real(e(digits)) + 1" "N, num" "N, num, M, 1" "C, e(cmd)" "C, e(cmd), N, e(N)" "E, e(empty)" "E, e(nosuch)" "U, c(os)" "Q, e(N)/0" "Q, e(N) * e(nosuch), N, 1" "Q, 1-e(nosuch)" `"Y, e(depvar)+"x", N, 1"' `"Y, e(depvar)+"a,b""' `"Y, e(depvar)+"a b", N, 1"' `"N, 1, Y, e(outcome)+"x""' "Y, e(depvar) + 1" `"Y, e(depvar) + "x""' `"Y, substr("y12", 2, 2)"' `"Y, "7""' `"Y, "7" + "8""' "R, r(nosuch)" {
    tk c`++k' using m16_c`k', replace addstat(`o')
    tk d`k' using m16_d`k', replace addstat(`o') adec(2)
    tk e`k' [m1 m0] using m16_e`k', replace addstat(`o') adec(1) e(rmse)
}

* 3. estadd takes the sample from _est_<name>, and where that variable goes decides [m*]
program define placed
    quietly ds _est_*
    file write f `"`0': `r(varlist)' / `e(_estimates_name)'"' _n
end
local k 0
foreach change in "" "_n <= 20" "0" "." {
    foreach then in "estadd scalar sa = 7 : m1" "estadd ysumm : m1" "estadd ysumm" "estadd scalar sa = 7" "estadd scalar sa = nosuch : m1 m2" "estadd ysumm, replace : m*" {
        foreach active in m1 m2 "" {
            local ++k
            capture estimates drop _all
            quietly regress y pol inst if _n > 200
            estimates store m1
            quietly regress y inst
            estimates store m2
            if "`change'" != "" quietly replace _est_m1 = `change'
            if "`active'" == "" quietly regress y gdp
            else quietly estimates restore `active'
            capture `then'
            file write f "`k' `active' `change' `then' " (_rc)
            quietly count if e(sample)
            file write f " " (r(N)) _n
            placed `k'
            tk g`k' [m*] using m16_g`k', replace e(ymean sa)
            tk h`k' using m16_h`k', replace e(ymean sa)
        }
    }
}
local k 0
foreach step in "estimates store m1" "estimates store m2, title(T)" "eststo m2" "estimates restore m1" "outreg2 [m2 m1] using other, replace" "outreg2 [m1 m2] using other, replace addstat(Q, nosuch)" "outreg2 [m1 m2] using other, replace addstat(C, e(cmd))" "outreg2 [m1 m2] using other, replace keep(nosuch)" "outreg2 [m1] using other, replace tstat ci" "outreg2 [m1] using other, replace label nolabel" "outreg2 [m1 m2] using other, replace symbol(*) alpha(0.1, 0.05)" "estadd scalar sb = 1, replace" {
    foreach active in m2 "" {
        local ++k
        capture estimates drop _all
        foreach name in m1 m2 m3 {
            quietly regress y pol inst if _n > 10 * real(substr("`name'", 2, 1))
            estimates store `name'
        }
        if "`active'" == "" quietly regress y gdp
        else quietly estimates restore `active'
        capture `step'
        file write f "`step' " (_rc) " "
        placed `active'
        tk i`k' [m*] using m16_i`k', replace
    }
}

* 4. Options by their shortest names, one letter less, and contrary ones together
capture estimates drop _all
quietly logit yb pol inst
estimates store lo
quietly regress y pol inst urban
estimates store m1
local k 0
foreach o in "addn(N)" "adds(N, e(N))" "addt(FE, Yes)" "adds(R, 2.345) ad(1)" "aster(se)" "aste(se)" "bd(2)" "b(2)" "ct(One)" "c(One)" "cd(2) ci" "l(90) ci" "pd(2) p" "rd(2)" "sd(2)" "s(2)" "st(coef pval)" "sta(coef ci)" "sym(a, b)" "sy(a, b)" "t(2) tstat" "ti(Main)" "adj" "ad" "as" "a" "br" "b" "coe" "co" "ef" "e" "lab" "la" "noas" "noa" "nocon" "noco" "nolab" "nola" "nonot" "nono" "nopa" "nor" "no" "o" "p" "r" "side" "sid" "brackets" "noasterisk" "nostar" "nonotes2" "groupvar" "TI(Main) SYM(a, b)" {
    tk j`++k' using m16_j`k', replace `o'
}
tk j0 using m16_j1, ap addn(again)
local k 0
foreach o in "label nolabel" "aster noaster" "noaster asterisk(se)" "noaster asterisk()" "r2 nor2" "adjr2 r2" "r2 adjr2" "adjr2 nor2" "depvar nodepvar" "nodepvar depvars" "aster asterisk(se)" "aster coefastr" "sortvar(inst) groupvar(pol)" "noparen bracket" "stats(coef t)" "stats(coef p)" {
    tk l`++k' using m16_l`k', replace `o'
    tk m`k' [lo m1] using m16_m`k', replace `o'
}

* 5. asterisk() names the statistics with stars, and alpha() with 10pct or 2aster
local k 0
foreach stars in "se" "coef" "coef se" "se, coef" "tstat" "coef tstat" "pval" "ci coef" "SE" "t" "b" "nosuch" " " "" {
    foreach shown in "" "tstat" "pvalue" "ci" "stats(coef)" "stats(coef tstat)" "sideway" {
        tk n`++k' using m16_n`k', replace asterisk(`stars') `shown'
    }
}
local k 0
foreach levels in "0.05" "0.01, 0.05" "0.01, 0.05, 0.1" "0.1, 0.05, 0.01" "0.001, 0.01, 0.05, 0.1" {
    foreach stars in "10pct" "2aster" "2aster 10pct" "2aster symbol(a, b)" "symbol(a, b, c)" {
        tk o`++k' using m16_o`k', replace alpha(`levels') `stars'
        tk p`k' [m1 lo] using m16_p`k', replace `stars' alpha(`levels') tex
    }
}

* 6. Tabs that come from a macro are text, and a blank behind a title stays
local tab = char(9)
local k 0
foreach o in "title(A`tab'B)" "title(`tab'A)" "ctitle(A`tab'B)" "ctitle(A`tab'B, C)" "addnote(A`tab'B)" "addnote(A`tab'`tab'B)" "addtext(A`tab'B, C)" "addtext(A, B`tab'C)" "title(A`tab'B) addnote(C`tab'D)" "addnote(`tab')" "title(A )" "title(A  B )" "title( A)" "title(it's )" "ctitle(A )" "addnote(A )" {
    foreach form in "" tex word excel {
        capture noisily outreg2 using m16_q`++k', replace `form' `o'
        file write f "q`k' " (_rc) _n
    }
}

* 7. A call that stops after the first result was restored still turns its scalar list around,
*    and a listed variable without results only stops the call when its turn comes
local k 0
foreach first in "[lo m1], replace e(all)" "[lo m1], replace e(b)" "[lo m1], replace addstat(A, e(nosuch))" "[lo m1], replace keep(nosuch)" "[lo m1], replace addstat(A, nosuch)" "[lo m1], replace nosuch" "[lo fake m1], replace" "[lo fake m1], replace e(b)" "[fake lo m1], replace" "[lo nosuch m1], replace" "[lo m1 fake], replace title(T) label" "[*], replace" {
    foreach active in lo m1 "" {
        local ++k
        capture estimates drop _all
        capture drop _est_fake
        quietly logit yb pol inst
        estimates store lo
        quietly regress y pol inst urban
        estimates store m1
        quietly generate byte _est_fake = 1
        if "`active'" == "" quietly regress y gdp
        else quietly estimates restore `active'
        gettoken list options : first, parse(",")
        capture outreg2 `list' using m16_t`k' `options'
        file write f "`list' `options' `active' " (_rc) " "
        placed `active'
        capture drop _est_fake
        tk u`k' [lo m1] using m16_u`k', replace e(all)
        tk v`k' [m1 lo] using m16_v`k', replace e(all r2)
    }
}
tk s1 using m16_s1, replace
"###,
    );
}

/// Milestone 17: `addstat()` text that `adec()` computes again for every column, names of `e()` that
/// only fail when the turn of their column comes, and empty `sortvar()` / `groupvar()`.
// Good test, 2026-12-23: a rewrite of addstat() evaluation order made an existing expression case
// return r(509) instead of Stata's r(111).
#[test]
fn wave2j_m17_addstat_columns_and_empty_lists_parity() {
    assert_m16_parity(
        "wave2j_m17_addstat_columns_and_empty_lists.json",
        r###"
program define addtyped, eclass
    args kind
    if "`kind'" == "number" ereturn scalar s = 5
    if "`kind'" == "big" ereturn scalar s = 54321.5
    if "`kind'" == "missing" ereturn scalar s = .a
    if "`kind'" == "text" ereturn local s "txt"
    if "`kind'" == "digits" ereturn local s "7"
    if "`kind'" == "matrix" {
        matrix S = (1, 2)
        ereturn matrix s = S
    }
end
foreach kind in number big missing none text digits matrix {
    quietly regress y pol inst
    addtyped `kind'
    estimates store `kind'
}
quietly regress y pol inst, vce(robust)
estimates store rob

* 1. What a column shows for a value that was no number in the results of the call
local k 0
foreach value in "e(s)" "e(s)+1" "1+e(s)" "(e(s))" `"e(s)+"x""' {
    foreach active in number missing none text digits matrix {
        foreach list in "" "[number none]" "[none number]" "[big text]" "[missing digits]" "[text matrix]" {
            quietly estimates restore `active'
            local ++k
            tk a`k' `list' using m16_a`k', replace addstat(Q, `value', Obs, e(N)) adec(3)
            if mod(`k', 3) == 0 tk b`k' `list' using m16_b`k', replace addstat(Obs, e(N), Q, `value') adec(1) e(rmse)
            if mod(`k', 3) == 1 tk c`k' `list' using m16_c`k', replace addstat(Q, `value')
        }
    }
}

* A thousands separator shifts the pairs. A number of the call is formatted again after that, but
* not a number that only the column has
local k 0
foreach list in "" "[text]" "[none number]" "[big none]" {
    quietly estimates restore text
    local ++k
    tk f`k' `list' using m16_f`k', replace addstat(A, 1e7, B, e(s), C, 5) adec(1)
    tk g`k' `list' using m16_g`k', replace addstat(A, 1234567, B, 2*e(s), C, 5, D, e(N)) adec(0)
}

* The call rounds its numbers for good. A number in front of text counts as an argument while the
* call has that many words. A matrix fails, with a return code by its place, but variables, their
* abbreviations and scalars come first. A list clears r()
matrix ins = (1, 2)
matrix M = (10, 0 \ 20, 30)
local k 0
foreach value in "e(s)" "e(s), R2, e(r2)" "e(s)+1, Big, 1234567.891" "7*e(s)" "8*e(s)" "10*e(s)" "11*e(s)" "e(s)+1e2" "ln(e(s))" "e(s)^2" "!e(s)" "rowsof(e(s))" "e(s)+ins" "ln(ins+9)" "pol[e(s)]" "1+pol[e(s)+1]" "r(mean)" "r(mean)+e(s)" "c(max_memory)" "c(max_memory)+e(s)" {
    foreach active in number missing text matrix {
        foreach list in "" "[none number]" "[missing matrix]" {
            quietly estimates restore `active'
            quietly summarize gdp
            local ++k
            tk h`k' `list' using m16_h`k', replace addstat(Q, `value', Obs, e(N)) adec(4)
        }
    }
}
foreach value in "c(tmpdir)" "c(nosuch)" "c(nosuch)+1" {
    capture outreg2 using m16_refused, replace addstat(Q, `value') adec(2)
    file write f "refused " (_rc != 0) _n
}
quietly estimates restore matrix
tk el1 using m16_el1, replace addstat(Q, "el(M, e(s), 1)", Obs, e(N)) adec(4)
tk el2 using m16_el2, replace addstat(Q, "el(M, e(s)+1, 1)", Obs, e(N)) adec(4)
tk el3 using m16_el3, replace addstat(Q, "el(M, 2, 1)", Obs, e(N)) adec(4)

* A label or a text in the place of a value is an expression for each column. An empty value stays
* one until the columns print
local k 0
foreach value in "pol" "ins" "Mean y" "Chi2 (2)" "1x" "M" "e(s)+1" "-e(s)" "e(N)/0" "r(mean)" "r(mean)+1" "c(max_memory)" {
    foreach list in "" "[none number]" "[missing matrix]" {
        quietly estimates restore missing
        quietly summarize gdp
        local ++k
        tk i`k' `list' using m16_i`k', replace addstat(A, 1234, `value', 5678.9) adec(2)
        if `k' <= 9 tk l`k' `list' using m16_l`k', replace addstat(A, 1234, `value', 5) adec(1)
    }
}
tk j1 using m16_j1, replace addstat(A, 1234, ., 5678) adec(1)
tk j2 using m16_j2, replace addstat(A, 1234567, B, e(nosuch), C, 5) adec(1)
tk j3 [none number] using m16_j3, replace addstat(A, 1234567, B, e(nosuch), C, 5) adec(1)
tk j4 using m16_j4, replace addstat(B, e(nosuch), C, 5, A, 1234567) adec(1)

* In the place of a label, an empty value is a point and a zero keeps its sign, while the label ""
* stays empty. What is left over fails beside e(), and so does what is computed from a matrix, in
* the order in which Stata reads an expression
scalar sca = 4
local k 0
foreach call in "A, 1234, pol, e(nosuch), inst, 5678" "A, 1234, pol, -0.0001, inst, 5678" "B, -0.0001, A, 1234, pol, -e(s), inst, 5678" "A, 1234, R-sq., 5678" "A, 1234, x., 5678" `"A, 1234, "A, B", 5678"' `"A, 1234, "pol , B", 5678"' `"A, 1234, "nosuch,", 5678"' "A, 1234, N/T., 5678" "A, 1234, +pol, 5678" "A, 1234, ln (2), 5678" "A, 2*rowsof(string(e(s))), B, 2" "A, 2*rowsof(string(e(s)+1)), B, 2" "A, rowsof(pol[e(s)]), B, 2" "A, sca[e(s)+1], B, 2" `"A, "1+diag0cnt(M)", B, 2"' `"A, "max(e(s), nosuch)", B, 2"' `"A, "el(M, e(s), nosuch)", B, 2"' `"A, "max(e(s))", B, 2"' "A, ln(e(cmd))+e(s), B, 2" "A, e(s)+ln(e(cmd)), B, 2" "A, e(s)+1-nosuch, B, 2" {
    foreach list in "" "[none number]" "[missing matrix]" {
        foreach active in missing matrix {
            quietly estimates restore `active'
            local ++k
            tk n`k' `list' using m16_n`k', replace addstat(`call') adec(2)
        }
    }
}
quietly estimates restore missing
tk o1 using m16_o1, replace addstat(A, 1234567, "", 5, B, e(nosuch), C, 7) adec(2) tex word
tk o2 using m16_o2, replace addstat(A, 1234, "", 5678) adec(2)
tk o3 using m16_o3, replace addstat(A, e(s), B, e(cmd))
tk o4 using m16_o4, replace addstat(A, e(s)+1, B, e(cmd))
foreach name in "pol" "gd" "sca" "nosuch" "pol nosuch" "pol inst" {
    tk o5 [none number] using m16_o5, replace addstat(A, 1234) adec(0) e(`name')
}
foreach call in "A, e(cmd)" "A, e(s)" `""Mean y", 5"' `""Mean y", e(cmd)"' {
    foreach name in "V" "1x" "rmse" {
        tk o6 using m16_o6, replace addstat(`call') e(`name')
    }
}

* A missing number fails behind the other values and in front of the restore of the first result,
* which turns the list of its e() round. Other failures come behind that restore
local k 0
foreach call in "A, 1-r(none)" "A, e(nosuch)" "A, e(cmd)" "A, 1-r(none), B, ins" "A, 1-r(none), B, nosuch" "A, e(nosuch)+1, B, 5" "A, 5" {
    foreach options in "" "adec(2)" {
        quietly estimates restore missing
        local ++k
        tk q`k' [none number] using m16_q`k', replace addstat(`call') `options'
        quietly estimates restore none
        listing q`k'
    }
}

* 2. A matrix among the names of e() stops the call when its column comes, after other failures of
*    the columns in front of it
local k 0
foreach list in "" "[none rob]" "[rob none]" "[none fake rob]" "[rob fake none]" "[none number rob]" {
    foreach options in "e(V_modelbased)" "e(rmse V_modelbased)" "e(V_modelbased) addstat(A, e(nosuch))" "e(rmse 1x)" "e(V_modelbased) adjr2" "e(all V_modelbased)" "e(V_modelbased) keep(nosuch)" {
        quietly estimates restore none
        capture drop _est_fake
        quietly generate byte _est_fake = 1
        local ++k
        tk d`k' `list' using m16_d`k', replace `options'
    }
}

* 3. Empty lists are no contrary options
local none ""
local k 0
foreach options in "sortvar(inst) groupvar()" "sortvar() groupvar(pol)" "sortvar() groupvar()" "sortvar(`none') groupvar(pol)" "sortvar(inst) groupvar( )" "sortvar(inst) groupvar(pol)" "groupvar()" "sortvar()" "keep() drop(pol)" {
    foreach list in "" "[none rob]" {
        quietly estimates restore none
        local ++k
        tk e`k' `list' using m16_e`k', replace `options'
        tk e`k' `list' using m16_e`k', append `options' ctitle(Again)
    }
}
"###,
    );
}

/// Milestone 17: results that tables pick up from other commands. Text behind the parenthesis of
/// `` `e(N))' ``, the number of iterations of `nbreg`, and the temporary name that `clogit` and
/// `ivprobit, twostep` leave in `e(depvar)` for an outcome with a time-series operator.
#[test]
fn wave2j_m17_results_behind_tables_parity() {
    assert_m16_parity(
        "wave2j_m17_results_behind_tables.json",
        r###"
* 1. Text behind the closing parenthesis
program define rr, rclass
    return scalar a = 5
    return local b "two words"
    return scalar mis = .
    matrix M = 1, 2
    return matrix M = M
    file write f "pending [`return(a)'] [`return(a)x'] [`return(b))'] [`return(M)z'] [`return(no)z']" _n
end
program define ss, sclass
    sreturn local q "sval"
end
program define reader
    args a b
    file write f "reader [`a'] [`b'] [`e(N)z'] [`r(a))']" _n
    local e inner
    file write f "reader [`e(N)z'] [`e'] [`e(no)z']" _n
end
quietly regress y pol inst
rr
ss
local n N
local what e
foreach result in "e(N" "e(cmd" "e(b" "e(sample" "e(no" "r(a" "r(b" "r(mis" "r(M" "r(no" "s(q" "s(no" "c(level" "c(N" {
    file write f "`result'"
    foreach tail in "" ")" "]" "a" " x y" "(1)" "[1,1]" "+1" "e(N)" "," "." {
        file write f " [``result')`tail'']"
    }
    file write f _n
}
file write f "missing setting [`c(max_memory)'] unknown [`c(no)z'] [`c(no))']" _n
file write f "inside [`e((N))'] [`e()N'] [`e(N x)'] [`e( N )z'] [`e(N'] [`E(N)z'] [`ee(N)z']" _n
file write f "nested [`e(`n'))'] [``what'(N)z'] [`=`e(N)z'+1'] [`: di `e(N))''] [`macval(e(N)z)']" _n
global shown "`r(b)z'"
local sum = `e(N))' + `r(a)z'
file write f "stored [$shown] [`sum']" _n
program define words
    foreach word in `r(b)z' `e(N))' {
        file write f "word [`word']" _n
    }
end
words
reader `e(N)z' `r(a))'
reader "`r(b)z'" x
quietly outreg2 using m16_tail, replace addstat(Observations, `e(N))', R2, `e(r2) ') addtext(Command, `e(cmd))')

* 2. Iterations of nbreg
gen fw = 1 + mod(_n, 3)
gen double pw = 0.5 + mod(_n, 5) / 4
gen double time = exp(urban) * (1 + mod(_n, 4))
gen count = floor(exp(1 + 0.6*inst - 0.3*pol + 1.1*sin(_n*2.9) + 0.8*cos(_n*4.7)))
gen many = floor(exp(3 + 0.3*pol + 1.3*cos(_n*3.3) + 0.6*sin(_n*5.9)))
local k 0
foreach dep in count many {
    foreach model in "" "pol" "pol inst" "pol inst i.g" "c.pol##c.inst i.h" {
        foreach options in "" ", vce(robust)" ", vce(cluster id)" "[fw=fw]" "[pw=pw]" "[iw=pw], offset(urban)" ", exposure(time)" ", offset(gdp) vce(robust)" ", iterate(1)" ", iterate(2)" "if t > 3" ", irr" {
            local ++k
            quietly nbreg `dep' `model' `options'
            file write f "nbreg `k' " (e(ic)) " " (e(N)) _n
            if inlist(mod(`k', 12), 4, 8) estimates store nb`k'
        }
    }
}
esttab nb* using m16_nbreg.csv, replace b(5) se(5) scalars(ic ll ll_0)
outreg2 [nb4 nb16 nb32] using m16_nbreg, replace addstat(Iterations, e(ic))

* 3. The outcome of clogit and of the two-step ivprobit
xtset id t
gen double other = gdp + 0.3*sin(_n*2.9)
program define nested
    tempvar one two
    quietly clogit F.yb pol, group(id)
    file write f "nested [`e(depvar)']" _n
end
local k 0
foreach dep in yb F.yb L.yb L2.yb D.yb {
    foreach command in "clogit `dep' pol, group(id)" "clogit `dep' pol L.inst i.g if t > 2, group(id) or" "clogit `dep' pol, group(id) vce(robust)" "clogit `dep' pol inst, group(id) robust" "clogit `dep' pol [iw=pw], group(id) vce(oim)" "xtlogit `dep' pol, fe" "ivprobit `dep' pol (other = gdp), twostep" "ivprobit `dep' (L.other = L.gdp inst) if t > 1, twostep" {
        local ++k
        capture `command'
        local rc = _rc
        local eq : coleq e(b)
        local eq : list uniq eq
        file write f "outcome `k' `rc' [`e(depvar)'] [`eq'] [`e(instd)'] " (e(N)) _n
        estimates store c`k'
        if mod(`k', 5) == 1 tk c`k' using m16_c`k', replace
    }
}
esttab c9 c11 c1 c15 using m16_outcome.csv, replace
esttab c9 c11 c1 c15 using m16_outcome.tex, replace mtitles
estout c17 c19 c23 using m16_outcome.txt, replace
tk many [c9 c11 c15 c1] using m16_outcomes, replace excel
foreach dep in F.yb D.yb {
    quietly ivprobit `dep' pol (other = gdp) [fw=fw], twostep
    file write f "weighted [`e(depvar)']" _n
}
estimates restore c11
file write f "restored [`e(depvar)']" _n
tempvar live
quietly gen `live' = 1
nested
quietly clogit F.yb pol, group(id) vce(robust)
file write f "live [`live'] [`e(depvar)']" _n
tempname next
file write f "next [`next']" _n
"###,
    );
}

/// `tt NAME COMMAND` for the Milestone 18 scripts: runs the command and lists its return code.
const M18_CALL: &str = r#"
program define tt
    gettoken name rest : 0
    capture `rest'
    file write f `"`name' "' (_rc) _n
end
"#;

/// Milestone 18: `cells()` of `estout` and `esttab` with its rows, joined cells, options of a cell
/// and `pattern()`. Each call goes to a text table and to a TeX table.
#[test]
fn wave2j_m18_cells_and_patterns_parity() {
    // Rows in parentheses and in quotes, joined cells, empty places
    const LAYOUT: &[&str] = &[
        "(b(star fmt(3)) se(par fmt(2)))",
        "(b(fmt(3)) se(par fmt(2))) t(fmt(1))",
        "b (se t)",
        "b(fmt(2)) (se t) p(fmt(3))",
        "(b(fmt(2)) se(par)) (t(fmt(1)) p(fmt(2)))",
        "\"(b se)\"",
        "((b se) t)",
        "\"b(fmt(2)) se\" (t(fmt(1)) p)",
        "(b(fmt(2))) \"se\"",
        "(b(fmt(2)))(se)",
        "\"b(fmt(2))\"(se)",
        "b(fmt(2))(t p)",
        "(b(fmt(2)) & se(par))",
        "b(fmt(2))&se",
        "\"b(fmt(2)) & se(par) & t\"",
        "b(fmt(2)) & se(par) t(fmt(1))",
        "\"b(fmt(2) star label(A)) & se(label(B)) t(label(C))\" \"p & . & p\"",
        "\"b(fmt(2)) .\" \". se\"",
        ". b(fmt(2))",
        "none",
        "",
        "() b(fmt(2))",
        "\"\" b(fmt(2))",
        "b(fmt(2)) \"\" se",
        "b(fmt(2)) nosuch",
        "nosuch",
    ];
    // Options of a cell and their abbreviations
    const OPTIONS: &[&str] = &[
        "b(f(2)) t(fmt(1))",
        "b(fmt(2) s) se(fmt(2) par)",
        "b(fmt(2) star) se(fmt(2) star par([ ]))",
        "b(fmt(2) nos) se(p)",
        "b(fmt(2) nopar) se(fmt(2) par(\"<\" \">\"))",
        "b(par fmt(2)) se(par(`\"(\"' `\")\"') fmt(2))",
        "b(par(`\"\"' `\")\"') fmt(2))",
        "b(abs fmt(2)) t(abs par fmt(1))",
        "b(ab)",
        "b(fmt(2) l(Est)) se(label(\"S E\"))",
        "b(fmt(2) label(\"A & B\"))",
        "b(fmt(2) v(--)) se(fmt(2) vacant(n/a) par)",
        "b(fmt(2) vacant(\"\"))",
        "b(fmt(2) transpose) t(fmt(1))",
        "b(t(@*2) fmt(2))",
        "b(pvalue(p) star fmt(2))",
        "b(fmt(%9.3f)) se(fmt(%9.1fc))",
        "b(fmt(a2)) se(fmt(2 3))",
        "b(nofmt)",
        "b(nosuch)",
        "b(fmt(2) nosuch(2))",
        "\"b(fmt(2)) ci_l ci_u\"",
        "\"b(fmt(2)) ci_l(par([ ])) & ci_u(par([ ]))\"",
        "b(fmt(2)) ci(par fmt(2))",
        "b(fmt(2) keep(gdp)) se(fmt(2) keep(inst))",
        "b(fmt(2) drop(inst)) se(fmt(2) d(gdp))",
        "b(fmt(2)) se(fmt(2) keep(inst gdp) drop(inst))",
        "b(fmt(2)) se(fmt(2) keep(nosuch))",
        "b(fmt(2)) se(fmt(2) keep(\"inst\" \"gdp\"))",
        "\"b(fmt(2)) & se(fmt(2) keep(inst) par vacant(..))\" t(keep(inst))",
    ];
    // pattern()
    const PATTERNS: &[&str] = &[
        "\"b(fmt(2)) se(fmt(2) pattern(1 0 1))\"",
        "\"b(fmt(2) pattern(1 0 1)) se(fmt(2) pattern(1 0 1))\"",
        "\"b(fmt(2)) se(fmt(2) pattern(0 1))\"",
        "\"b(fmt(2)) se(fmt(2) pattern(0 0 0))\"",
        "\"b(fmt(2)) se(fmt(2) pattern(1 0 1 0 1))\"",
        "\"b(fmt(2)) se(fmt(2) pattern())\"",
        "\"b(fmt(2)) se(fmt(2) pattern)\"",
        "\"b(fmt(2)) se(fmt(2) pattern(2 0 1))\"",
        "\"b(fmt(2)) se(fmt(2) pattern(101))\"",
        "\"b(fmt(2)) se(fmt(2) pa(1 0 1))\"",
        "\"b(fmt(2)) se(fmt(2) pat(1 0 1))\"",
        "\"b(fmt(2) pattern(1 0 0)) se(fmt(2) pattern(0 1 1))\"",
        "b(fmt(2)) se(fmt(2) pattern(1 0 1))",
        "b(fmt(2) star pattern(1 0 1)) se(fmt(2) par pattern(0 1 0))",
        "(b(star fmt(2) pattern(1 1 0)) se(par fmt(2) pattern(1 1 0)))",
        "\"b(fmt(2) star) se(fmt(2) par pattern(1 0 1))\" \"t(pattern(0 1 0) fmt(1)) p(pattern(1 0 1))\"",
        "\"b(fmt(2) star) & se(fmt(2) par pattern(0 1 1))\"",
        "\"b(fmt(2))\" \"se(fmt(2) drop(gdp) pattern(0 1 1)) t(drop(inst) pattern(0 0 1))\"",
        "b(fmt(2) pattern(0 0 0)) se(fmt(2))",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        "quietly regress y inst\nestimates store o1\n\
         quietly regress y inst gdp\nestimates store o2\n\
         quietly regress y2 gdp pol\nestimates store o3\n",
    );
    for (group, cells) in [("a", LAYOUT), ("b", OPTIONS), ("c", PATTERNS)] {
        for (k, cells) in cells.iter().enumerate() {
            script.push_str(&format!(
                "tt {group}{k} estout o1 o2 o3 using m16_{group}.txt, cells({cells}) append\n\
                 tt {group}{k}t esttab o1 o2 o3 using m16_{group}.tex, cells({cells}) append\n"
            ));
        }
    }
    script.push_str(
        r###"
* Options of the table beside cells with pattern()
local k 0
foreach options in "stats(N r2)" "unstack" "collabels(none)" `"collabels("Coef" "SE")"' "eform" "nostar" "legend" "label" "plain" "mlabels(A B C, span)" "keep(inst)" "order(gdp)" "prehead(a@span) postfoot(b@M @E)" "nolz" "wide" "nolz label" {
    local ++k
    foreach type in txt csv tex rtf {
        tt d`k'`type' esttab o1 o2 o3 using m16_d`k'.`type', cells("b(fmt(2) star) se(fmt(2) par pattern(0 1 1))") `options' replace
    }
}
foreach type in txt csv rtf {
    tt e1`type' esttab o1 o2 o3 using m16_e1.`type', cells(b(star fmt(3)) (se(par fmt(2) pattern(1 0 1)) t(fmt(1))) . p) replace
    tt e2`type' esttab o1 o2 o3 using m16_e2.`type', cells("b(fmt(2)) & se(par) ." "ci(fmt(2) par) & .") replace
}
quietly mlogit m3 inst
estimates store o4
gen int count = floor(exp(1 + inst + sin(_n*5.3)))
quietly nbreg count inst gdp
estimates store o5
tt g1 estout o4 o5 o1 using m16_g.txt, cells("b(fmt(2)) se(fmt(2) pattern(1 0 1))") append
tt g2 estout o4 o5 o1 using m16_g.txt, cells("b(fmt(2)) se(fmt(2) pattern(1 0 1))") unstack append
tt g3 esttab o4 o5 o1 using m16_g.tex, cells(b(fmt(2) star) se(fmt(2) par pattern(0 1 0))) unstack append
tt g4 esttab o4 o1 using m16_g.tex, cells("b(fmt(2)) se(fmt(2) keep(1:inst))") append
tt g5 esttab o4 o1 using m16_g.tex, cells(b(fmt(2)) se(fmt(2) keep(2:))) append
"###,
    );
    assert_m16_parity("wave2j_m18_cells_and_patterns.json", &script);
}

/// Milestone 18: names and labels of rows, equations and statistics in `esttab` tables, in all
/// formats.
#[test]
fn wave2j_m18_rows_labels_and_statistics_parity() {
    const CALLS: &[&str] = &[
        // Statistics: formats in short names, missing numbers, computed ones, their labels
        "o1 o2|ar(2)",
        "o1 o2|r2() ar2() aic()",
        "o1 o2|pr(2) r(3)",
        "o1 o2|a(2)",
        "o1 o2|ar(2) ar2",
        "o1 o2|aic(0) bic(1) r2 label",
        "o1 o2|scalars(\"aic AIC\" bic) sfmt(0) plain",
        "o1 o2 o3|stats(N p lost lostz kept, fmt(0 3))",
        "o1 o2 o3|stats(p, star(p) fmt(4))",
        "o1 o2 o3|scalars(lost kept) label",
        "o4 o5 o6|stats(N p rank df_m F chi2 aic bic, fmt(0 3 0 0 3 3 3 3))",
        "o1 o2|stats(N r2, labels(\"\" \"R-sq.\") fmt(0 3))",
        // Names of coefficients
        "o1 o2|drop(_cons nosuch, relax)",
        "o1 o2|drop(_cons nosuch)",
        "o1 o2|keep(nosuch, relax)",
        "o1 o2|keep(inst nosuch, rel)",
        "o1 o2|keep(inst) drop(_cons)",
        "o1 o2|keep(inst gdp) drop(gdp)",
        "o1 o2|keep(inst) indicate(G = gdp)",
        "o1 o2|keep(gdp) indicate(G = gdp)",
        "o1 o2|noconstant drop(_cons)",
        "o1 o2|noconstant keep(_cons)",
        "o1 o2|eform const",
        "o1 o2|beta cells(b(star fmt(2)) t(par fmt(2))) nostar",
        "o1 o2|cells(beta(fmt(3)))",
        "o1 o2|cells() se",
        "o1 o2|order(nosuch gdp other)",
        "o1 o2|order(nosuch gdp) keep(gdp nosuch)",
        "o1 o2|order(nosuch) coeflabels(nosuch \"No such\") label",
        "o1 o2|order(b.gdp gdp)",
        "o5 o4|order(nosuch gdp)",
        "o5 o4|order(eq:nosuch gdp)",
        "o5 o4|order(nosuch: gdp)",
        "o5 o4|order(gdp inst)",
        "o7|drop(1b.h)",
        "o7|drop(1.h) label",
        "o7|keep(2.h 3.h)",
        "o7|indicate(\"H = *.h\")",
        "o7|nobaselevels drop(1.h)",
        // Labels
        "o1 o2|varlabels(inst \"Institutions\")",
        "o1 o2|varlabels(inst \"\" _cons \"C\") label",
        "o1 o2|varlabels(gdp \"G D P\") coeflabels(inst \"I\")",
        "o1 o2|varlabels()",
        "o1 o2|coeflabels(inst \"\" gdp \"Income\")",
        "o7 o8|label",
        "o7 o8|label nobaselevels noobs",
        // Titles of equations
        "o5 o6|label",
        "o5 o6|eqlabels(\"A\" \"B\")",
        "o5 o6|eqlabels(\"\" \"B\") label",
        "o5 o6|eqlabels(none)",
        "o6|eqlabels(\"First\" \"Second one\" \"Third\") unstack",
        "o6|eqlabels(\"\" \"B_1\")",
        "o6|noeqlines",
        "o1 o6|keep(1: inst)",
        "o6|drop(1:)",
        // Notes
        "o4|margin addnotes(\"My note\")",
        "o4|margin nonotes",
        "o4 o4|margin discrete(\" (x)\" \"is discrete\") mtitles(A B)",
        // Lines, gaps and texts of the whole table
        "o1 o2|nolines",
        "o1 o5|nolines varlabels(inst \"I\")",
        "o1 o2|nolines booktabs cells(b se)",
        "o1 o2|nolines nogaps booktabs",
        "o1 o2|starlevels(+ 0.1 * 0.05) star(* 0.1 ** 0.05)",
        "o1 o2|starlevels() star(+ 0.1)",
        "o1 o2|type notype",
        // `margin`, `eform`, `beta` and `noconstant`: the constant, and the note
        "o4|margin drop(inst)",
        "o4|margin legend cells(b)",
        "o4|margin nolegend",
        "o4|margin nonotes legend",
        "o1 o2|noconstant drop(gdp)",
        "o1 o2|noconstant keep(inst _cons)",
        "o1 o2|eform drop(gdp) label",
        "o1 o2|margin eform",
        "o1 o2|margin eform cells(b)",
        "o1 o2|beta eform",
        "o1 o2|main(b 3) aux(se 3) eform",
        "o1 o2|main(beta 3) aux(se 3)",
        "o5 o6|varlabels(inst \"I\") noeqlines",
        "o1 o2|substitute(inst INST 1. ONE) title(\"inst\")",
        // Matrices
        "matrix(R)|nomtitles",
        "matrix(R)|coeflabels(A \"First\" C \"\")",
        "matrix(R)|eqlabels(\"Q\") varlabels(A \"First\")",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
gen byte part = mod(_n, 3) + 1
label variable part "Party"
label values part undefined_label
gen byte some = part
label variable some "Some"
label define somel 1 "one" 2 "two & more"
label values some somel
gen byte dum = mod(_n, 2)
label variable gdp "GDP"
quietly regress y inst
estadd scalar p = .
estadd scalar lost = .a
estadd scalar lostz = .z
estadd scalar kept = 2.5
estimates store o1
quietly regress y inst gdp
estadd scalar aic = 1
estimates store o2
quietly regress y inst, vce(cluster id)
estadd scalar kept = .
estimates store o3
quietly logit yb inst dum
estimates store o4
quietly ologit o3 inst gdp
estimates store o5
quietly mlogit m3 inst
estimates store o6
quietly regress y i.h inst
estimates store o7
quietly regress y i.part i.some
estimates store o8
matrix R = (1, 2 \ 3, 4 \ 5, 6)
matrix rownames R = A "" C
matrix colnames R = one ""
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        let (models, options) = call.split_once('|').unwrap();
        for kind in ["txt", "csv", "tex", "rtf"] {
            script.push_str(&format!(
                "tt {k}{kind} esttab {models} using m16_{k}.{kind}, {options} replace\n"
            ));
        }
    }
    script.push_str(
        r###"
* Behind the file name comes a comma, but in front of it there need not be a blank
tt u1 esttab o1 using"m16_u1.txt", se replace
tt u2 esttab o1 using m16_u2.txt se
tt u3 esttab o1 using m16_u3.tex replace
* `estout` has no options for the constant
tt v1 estout o1 o2 using m16_v.txt, noconstant append
tt v2 estout o1 o2 using m16_v.txt, constant append
tt v3 estout o1 o2 using m16_v.txt, drop(_cons nosuch, relax) append
tt v4 estout o5 o6 using m16_v.tex, style(tex) label append
tt v5 estout o5 o6 using m16_v.txt, label varlabels(inst "I") append
* `e(beta)` has no constant, and only `regress` has it, until the option `beta` writes it
quietly regress y inst gdp
estimates store n1
quietly logit yb inst
estimates store n2
foreach use in 0 1 {
    foreach m in n1 n2 {
        tt y1`use'`m' esttab `m' using m16_y1`use'`m'.txt, cells(beta)
        tt y2`use'`m' esttab `m' using m16_y2`use'`m'.tex, cells("b beta(star)")
        tt y3`use'`m' estout `m' using m16_y3`use'`m'.txt, cells(beta)
        tt y4`use'`m' esttab `m' using m16_y4`use'`m'.rtf, cells(beta) keep(_cons)
        tt y5`use'`m' esttab `m' using m16_y5`use'`m'.tex, cells(beta) order(_cons inst)
    }
    tt y6`use' esttab n1 n2 using m16_y6`use'.csv, beta
}
* Options of `esttab` that `estout` does not have
foreach option in nonotes addnotes(A) alignment(c) "coeflabels(inst I)" obslast onecell main(b) aux(se) fixed tab csv tex rtf sfmt(2) width(5) noisily notype {
    tt `option' estout o1 o2 using m16_x.txt, `option' append
}
foreach style in tab fixed tex {
    tt w1`style' estout o1 o2 using m16_w.txt, style(`style') title("A title") append
    tt w2`style' estout o1 o2 using m16_w.txt, style(`style') title("A title") postfoot(End) append
    tt w3`style' estout o1 o2 using m16_w.txt, style(`style') title("A title") prehead("Table: @title") append
}
"###,
    );
    assert_m16_parity("wave2j_m18_rows_labels_and_statistics.json", &script);
}

/// Milestone 18: names in `order()` that are not those of a coefficient, `plain` with lines or gaps,
/// what the option `beta` leaves in `e(beta)`, and options that are absent, doubled or refused.
#[test]
fn wave2j_m18_order_names_plain_and_beta_parity() {
    const CALLS: &[&str] = &[
        // `order()`: the name that a matrix makes of what is typed
        "k1|order(bn.gdp)",
        "k1|order(c.gdp inst c.nosuch) label",
        "k2|order(i2.h inst)",
        "k2|order(01.h 1bno.h inst)",
        "k2|order(2b.h) label",
        "k2|order(1b.nosuch 1b.h) drop(3.h)",
        "k2 k1|order(3b.h gdp) keep(*.h)",
        "k1 k2|order(1b.h)",
        "k1 k2|order(1b.gdp 2.h)",
        "k2|order(1b.h 2b.h)",
        "k2|order(1bo.h)",
        "k2|order(2n.h)",
        "k1|order(i.gdp)",
        "k1|order(LL.gdp cL.inst L0.pol) label",
        "k1|order(o.gdp) coeflabels(o.gdp \"Omitted\")",
        "k1 k2|order(o.gdp) keep(gdp)",
        "k1 k2|order(o.gdp) drop(gdp)",
        "k1|order(o.zz) keep(zz)",
        "k2|order(2o.h) drop(2.h)",
        "k2 k1|order(2o.h) keep(2.h)",
        "k3|order(o.gdp#o.inst) drop(c.gdp#c.inst)",
        "k3|order(o.inst#o.gdp) keep(c.inst#c.gdp)",
        "k2|order(2oL.h) drop(2.h)",
        "k1 k2|order(o.gdp) indicate(\"Both = gdp inst\")",
        "k2 k1|order(o.inst) indicate(\"Inst = inst*\")",
        "k1|order(inst o.inst) indicate(\"Inst = inst\")",
        "k2|order(2o.h) indicate(\"Two = 2.h\" \"Three = 3.h\")",
        "k3|order(o.gdp#o.inst) indicate(\"Cross = c.inst#c.gdp\")",
        "k2|order(j2vs1.h ar3vs2.h 3vs1.h)",
        "k2|order(ar2v1.h#c.pol j(3)vs(2).h r2vs1vs1.h 2vs2.h)",
        "k2|order(j1vs2.h)",
        "k2|order(ar2vs3.h)",
        "k2|order(a2vs1.h)",
        "k3|order(c.gdp#c.inst)",
        "k3|order(2.h#c.pol c.pol#o.inst o.pol#o.inst)",
        "k3|order(2.h#3.h)",
        "k1|order(nosuch nosuch inst)",
        "k1|order(name_of_thirty_three_characters_a)",
        "k2|order(q.c.h r2vs1.h i(2).h)",
        "k2|order(c.q.h)",
        "k2|order(é.h)",
        "k2|order(SS.inst S2S2.inst S2S.inst D0S.inst)",
        "k2|order(L9000000000000000000L9000000000000000000.inst)",
        "k2|order(4294967297.h i(1/3).h)",
        "k3|order(r2vs1.h#c.pol c.q.h#c.pol 2o.h#c.pol)",
        "k3|order(a2oL.h r02v1.h#1.h r2vs2.h)",
        "k3|order(p.h#c.pol Le.h L2e.h#c.pol)",
        "k2|order(a1vs2.h h1vs3.h 1vs2.a.h a(1)vs(2).h a1vs2vs2.h)",
        "k3|order(a1v2.h#c.pol h1vs2bn.h a0vs1o.h a1vs2L.h)",
        "k2|order(1vs2b.h 1.h 1o.h 2.vs1.h)",
        "k2|order(2vs1b.h 2.h) drop(2.h)",
        "k2|order(r2vs1(4).h)",
        "k2|order(r2vs(-1).h)",
        // Several rows of one name: marks of base levels, omitted ones, the first row counts
        "k2|order(2b.h 2o.h) drop(2b.h)",
        "k2|order(2b.h 2o.h) drop(2.h)",
        "k2 k1|order(1o.h 2.h 1b.h 1.h) indicate(\"One = 1b.h\")",
        "k3|order(o.gdp#o.inst inst) keep(*inst*)",
        "k1|order(_:o.gdp) keep(:gdp)",
        "k1|order(:o.gdp c.gdp) drop(_:gdp)",
        "k1|order(o.gdp) keep(o.gdp)",
        "ks|order(o.gdp) drop(gdp)",
        "ks|order(o.gdp) keep(o.gdp)",
        "ks|order(o.gdp) drop(_:gdp)",
        "ks|order(y2:o.gdp) drop(y2:gdp)",
        "ks|order(y2:o.inst) drop(y2:inst)",
        "ks|order(y2:o.inst) keep(:inst)",
        "ks|order(y:o.inst) indicate(\"Inst = y2:inst\" \"Pol = pol\")",
        "ks|order(y2:o.inst) indicate(\"Inst = y2:inst\")",
        "ks|order(y2:o.gdp) indicate(\"Inst = y2:inst\")",
        "ks|unstack order(o.inst) indicate(\"Inst = inst\")",
        "ks|unstack order(y:o.inst) indicate(\"Inst = inst\")",
        "ks|unstack order(o.gdp) drop(_:gdp)",
        "k4|unstack order(o.inst) indicate(\"Inst = inst\")",
        "k1|unstack order(o.gdp) indicate(\"GDP = gdp\")",
        "kt|order(oL.inst) indicate(\"Lag = :L.inst\")",
        "kt k1|order(inst oL.inst) drop(L.inst)",
        "kt|order(L2.inst) indicate(\"Lag = L*.inst\")",
        "k7 k2|order(1b.h)",
        "k2 k7|order(1b.h)",
        "k7 k2|order(3b.h)",
        "k1 k4|order(c.inst nosuch)",
        "k1|unstack order(bn.gdp inst)",
        "k1 k2|unstack order(bn.nosuch gdp 2.h)",
        "k4|unstack order(bn._cons inst)",
        // `*` in the order of the first rows, `:name` in any equation, `:` for nothing
        "k4 k1|order(*)",
        "k4|order(:_cons)",
        "k4 k1|keep(:inst)",
        "k1|keep(:)",
        "k4|drop(: :_cons)",
        "k4|rename(:inst zz)",
        "k4 k1|indicate(\"Inst = :inst\")",
        "k1|indicate(\"Inst = :\")",
        "k4 k1|refcat(inst Head :inst A 2:inst B ins* C, nolabel)",
        "k4|cells(b(fmt(2)) se(fmt(2) drop(:)))",
        "k4 k1|cells(b(fmt(2)) se(fmt(2) keep(:inst)))",
        // `plain`
        "k1 k2|plain lines",
        "k4 k1|plain lines gaps",
        "k4 k1|plain gaps",
        "k4|plain lines noeqlines numbers",
        "k1|plain lines gaps posthead(H) prefoot(P)",
        "k1 k2|plain mtitles",
        "k1|mtitles depvars plain",
        "k1|mtitles nodepvars",
        "k1 k2|plain onecell",
        "k1|plain cells(none)",
        "k1|plain cells(b(fmt(3))) scalars(F r2_a)",
        // The format of `scalars()`
        "k1 k2|main(b 4) scalars(F rank)",
        "k1|b(3) cells(b(fmt(1))) scalars(F) aic",
        "k1|main(b 3) b(1) scalars(F)",
        "k1|beta(2) scalars(F)",
        // Cells
        "k1 k2|cells(b(pattern(0 1) fmt(2)) & se(pattern(0 1) fmt(2)))",
        "k1|cells(b(fmt(2)) & se(fmt(2) vacant(-)) .)",
        "k1|cells(. & . b)",
        "k1|cells(b & . & .)",
        "k1|cells(ci(fmt(2) par(\"(\" \")\")))",
        "k1|cells(ci(fmt(2) par(\"<\" \" to \" \">\")))",
        "k1|cells(b(label(\"\") fmt(2)) se(fmt(2)))",
        "k1|cells(b(pvalue() star fmt(2)))",
        "k1|cells(b) se p",
        "k1|cells(\"beta .\")",
        "k1|cells(\"beta & .\")",
        "k1|cells(\"beta & beta\")",
        "k1|cells(beta) keep(_cons)",
        "k1|cells(b])",
        "k1|cells(b.x)",
        // `cells(none)` keeps only column labels that are given
        "k1 k2|cells(none) collabels(A)",
        "k1 k2|cells(none) collabels(A, prefix([) suffix(])) plain",
        "k1|cells(none) collabels(, prefix([) suffix(]))",
        "k1|cells(none) collabels(\"\")",
        "k1|cells(none) gaps",
        "k1|cells(none) plain gaps",
        // Notes and `substitute()`
        "k1 k2|title(Main) addnotes(\"@title: @M models, @E equations, @span columns\")",
        "k4 k1|addnotes(\"@note\" \"@M & @E\")",
        "k1|substitute(ansi ANSI gdp GDP par PAR)",
        "k5|margin discrete(\" (d)\" \"for 0 & 1\")",
        "k1|prehead(\"@starlegend|@discrete|@E\")",
        "k5|margin title(\"@discrete @M\") note(\"@starlegend @M\")",
        "k5|margin title(T) note(\"@starlegend\") prehead(\"@title\") posthead(\"@discrete\") postfoot(\"@note\")",
        "k1|nostar title(\"[@starlegend]\")",
        "k1|title(\"T1\" \"T2\"T3) substitute()",
        // Absent, doubled and refused options
        "k1|starlevels() starlevels()",
        "k1|star star(* 0.1)",
        "k1|star star",
        "k1|star() nostar",
        "k1|main() aux()",
        "k1|aux() se",
        "k1|beta()",
        "k1|beta main(b)",
        "k1|beta main(b) cells(b)",
        "k1|beta() beta",
        "k1|beta(2) beta",
        "k1|beta beta",
        "k1|stats()",
        "k1|s()",
        "k1|stat() plain",
        "k1|stats( )",
        "k1|sta( ) gaps nolines",
        "k1|title(\"stats()\") stats( )",
        "k1|st(, fmt(2)) r2",
        "k1|note",
        "k1|note note(N)",
        "k1|mlabels",
        "k1|mlabels() mlabels(A)",
        "k1|collabels",
        "k1|eqlabels",
        // An underscore in LaTeX, unless `substitute()` says something
        "k1|prehead(a_1) posthead(b_1) prefoot(c_1) postfoot(d_1)",
        "k1 k2|title(\"T \\label{t_1}\") mtitles(m_1 m_2)",
        "k1|coeflabels(gdp x_1) stats(N, labels(n_1)) addnotes(u_1) booktabs",
        "k1|prefoot(c_1) substitute( )",
        "k1|prefoot(c_1 c\\_1) substitute(gdp GDP)",
        "k1|prefoot(c_1) substitute()",
        // A blank between the parentheses is not nothing
        "k1 k2|collabels( )",
        "k1 k2|collabels(,)",
        "k1|cells( )",
        "k1|starlevels( )",
        "k1|starlevels( ) star(+ 0.1) legend",
        "k1|starlevels(\"\")",
        "k1|star( ) nostar",
        "k1 k2|keep( )",
        "k1|keep(, relax)",
        "k1|keep(\"\")",
        "k1|keep()",
        "k1|drop( )",
        "k1|drop(\"\")",
        "k1 k2|varlabels( )",
        "k1|title( )",
        "k1|title(\"\")",
        "k1|title(\"@note\") note(N)",
        "k1|title(T) note(\"@title\")",
        "k1|z",
        "k1|z(1) plain",
        "k1|latex",
        "k1|nomlabels",
        "k1|nocollabels",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
label variable gdp "GDP"
quietly regress y inst gdp
estimates store k1
quietly regress y2 i.h inst
estimates store k2
quietly regress y c.inst#c.gdp pol i.h
estimates store k3
quietly mlogit m3 inst
estimates store k4
gen byte dum = mod(_n, 2)
quietly logit yb inst dum
estimates store k5
quietly regress y2 i.h inst if h < 3
estimates store k7
quietly sureg (y inst gdp) (y2 inst pol)
estimates store ks
quietly regress y L.inst gdp
estimates store kt
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        let (models, options) = call.split_once('|').unwrap();
        for kind in ["txt", "csv", "tex", "rtf"] {
            script.push_str(&format!(
                "tt {k}{kind} esttab {models} using m16_{k}.{kind}, {options} replace\n"
            ));
        }
    }
    script.push_str(
        r###"
foreach option in nonote latex nomlabels nocollabels "star()" "starlevels() starlevels()" {
    tt "`option'" estout k1 using m16_x.txt, `option' append
}
* The title and the note of `estout` give way to any other text; the legend is the last line
local k 0
foreach option in "title(T) note(N)" `"title("@M @E") note("@span")"' "note(N) cells(b(star)) legend" "cells(b(star)) legend postfoot(P)" `"note("") title("")"' "note(N) prefoot(P)" `"title(T) note(N) postfoot("@note" "@title")"' "stats( )" "cells(none) collabels(A)" {
    foreach style in "" "style(tex)" "style(fixed)" {
        local ++k
        tt "`option' `style'" estout k1 k2 using m16_e`k'.txt, `option' `style' replace
    }
}
* Rows that `order()` adds to a matrix, .z and .y, names of a row in any equation
matrix MQ = (1, .a \ 3, .z \ .y, 6 \ 7, 8)
matrix rownames MQ = p:a p:b q:b c
matrix MD = (1, 2 \ 3, 4 \ 5, 6)
matrix rownames MD = a b a
local k 0
foreach option in nonotes "order(*)" "order(c.b nosuch)" "order(o.a) drop(a)" "order(o.b) keep(b)" "order(p:o.a) keep(a)" "order(c 2o.h 2.h) keep(2.h)" "order(j2vs1.h)" "order(q:nosuch) drop(a)" "order(b a) keep(:a)" "order(1b.h) rename(b 1.h)" "order(1bo.h)" "order(z:)" "drop(:)" "mlabels() mlabels(A)" "mlabels(A) mlabels()" "refcat(p:b X b Y)" {
    local ++k
    foreach matrix in MQ MD {
        foreach kind in txt csv tex rtf {
            tt "`matrix' `option' `kind'" esttab matrix(`matrix') using m16_`matrix'`k'.`kind', `option' replace
        }
    }
}
* A base level in the matrix, and names that only look like operators
matrix MB = (1, 2 \ 3, 4 \ 5, 6 \ 7, 8)
matrix rownames MB = 1b.h 2.h q.c.a qo.c.a
local k 0
foreach option in "order(1o.h 2.h 1.h) drop(2.h)" "order(1.h) keep(1.h)" "order(1o.h) drop(1b.h)" "order(2b.h)" "order(q.c.a qo.c.a) drop(q.c.a)" "order(oq.c.a) keep(q.c.a)" "order(1.h#o.a 1vs2.h)" {
    local ++k
    foreach kind in txt csv tex rtf {
        tt "MB `option' `kind'" esttab matrix(MB) using m16_MB`k'.`kind', `option' replace
    }
}
* r(stats) has what the table computes; the option without arguments gives the default
program define showstats
    args name
    if "`name'" == "" local name stats
    capture matrix S = r(`name')
    if _rc exit
    local names : rownames S
    file write f "    `names':"
    forvalues i = 1 / `=rowsof(S)' {
        forvalues j = 1 / `=colsof(S)' {
            file write f " " %12.0g (S[`i', `j'])
        }
    }
    file write f _n
    matrix drop S
end
quietly regress y inst, vce(cluster id)
estadd local remark "text"
estimates store k6
foreach m in k1 k5 k6 {
    foreach options in "stats(p aic bic)" "stats(p p remark)" "stats()" "scalars(p) aic" {
        foreach use in "" "using m16_r.tex" "using m16_r.rtf" {
            tt "`m' `options'" esttab `m' `use', `options' replace
            showstats
        }
    }
}
* Missing results keep their code; what a model lacks is .z, a text .y
quietly regress y inst
estadd scalar none = .
estadd scalar coded = .a
estadd local remark "text"
estimates store k8
quietly regress y gdp in 1/2
estimates store k9
foreach call in "esttab k8 k9" "esttab k8 k9 using m16_r.tex" "estout k8 k9" "estout k8 k9 using m16_r.txt" {
    foreach options in "stats(none coded remark nosuch)" "cells(b se)" "stats( )" "keep(gdp)" {
        local comma = cond(strpos("`call'", "using"), "replace", "")
        tt "`call' `options'" `call', `options' `comma'
        showstats
        capture `call', `options' `comma'
        showstats coefs
    }
}
* The option `beta` writes e(beta) of a stored model and of the active results that are the same
* model, before `estout` refuses other options but after `esttab` does
program define showbeta
    args name
    capture confirm matrix e(beta)
    if _rc {
        file write f "    `name' none" _n
        exit
    }
    tempname B
    matrix `B' = e(beta)
    local names : colnames `B'
    file write f "    `name' `names'" _n
end
foreach how in stored other restored noted {
    foreach call in "b1, beta" "., beta" ". b1 using m16_b.tex, beta replace" "b1 using m16_b.rtf, bet replace" "b1, beta cells(b(nosuch))" "b1, beta nosuchopt" "b1, starlevels(bad) beta" "b1, beta keep(nosuch)" "b1, beta varwidth(x)" "b1, beta tex tex" "b1, beta se p" "b1, beta cells(b) se p" "b1, beta gaps nogaps" "b1, beta level(5)" "b1, beta csv tex" "b1, beta main(b)" "b1 nosuch, beta" "b1, beta()" "b1, main(beta)" {
        quietly regress y inst gdp
        estimates store b1
        if "`how'" == "other" quietly regress y2 pol
        if "`how'" == "noted" estadd scalar own = 5
        if "`how'" == "restored" {
            quietly logit yb pol
            estimates store b2
            quietly estimates restore b1
        }
        tt "`how' `call'" esttab `call'
        showbeta active
        foreach m in b1 b2 {
            capture estimates restore `m'
            if !_rc showbeta `m'
        }
        capture estimates drop b2
        capture estimates drop b1
    }
}
"###,
    );
    assert_m16_parity("wave2j_m18_order_names_plain_and_beta.json", &script);
}

/// Milestone 18: missing results in `outreg2, addstat()`, in one model and in a list of models, and
/// labels that are typed alike.
#[test]
fn wave2j_m18_addstat_missing_results_parity() {
    let script = String::from(
        r###"
program define addtyped, eclass
    args kind
    if "`kind'" == "number" ereturn scalar s = 2
    if "`kind'" == "missing" ereturn scalar s = .a
    if "`kind'" == "text" ereturn local s "12 fine"
end
foreach kind in none number missing text {
    quietly regress y pol inst
    addtyped `kind'
    estimates store `kind'
}
quietly regress y pol inst, vce(robust)
estimates store rob
matrix MZ = (0, 5 \ 5, 0)
* A missing number that no e() gives fails under adec() before the names in e() are read
local k 0
foreach value in "1-r(none)" "r(none)" "." ".a" "e(nosuch)" "e(s)" "5" "1/0" {
    foreach names in "" "e(V_modelbased)" "e(1x)" "e(rmse)" {
        foreach options in "" "adec(2)" {
            foreach list in "" "[none rob]" "[rob none]" {
                quietly estimates restore missing
                local ++k
                tk y`k' `list' using m16_y`k', replace addstat(A, `value') `options' `names'
            }
        }
    }
}
* The number in front of text counts as an argument while the call has that many words. The labels
* count as typed, the values as the call prints them
local k 0
foreach value in "7*e(s)" "8*e(s)" "9*e(s)" "10*e(s)" "11*e(s)" "2*e(s)" {
    foreach call in "A, `value'" "A, `value', Obs, e(N)" "A, e(N), B, `value'" "Obs in all, e(N) + 1 + 2, B, `value'" "A, 1234567, B, `value'" `"A, "el(MZ, 1, 2)", B, `value'"' "B, `value', A, 2 + 3 + 4 + 5" {
        foreach list in "[none text]" "[text]" "[none number]" {
            quietly estimates restore text
            local ++k
            tk z`k' `list' using m16_z`k', replace addstat(`call') adec(2)
        }
    }
}
* Labels that are typed alike or with quotes
local k 0
foreach call in `"A, 1, "A", 9*e(s)"' `"A, 11*e(s), "A", 1"' `"A b, 1234567, "A b", 2, A b, 9*e(s)"' `""A", 1, A, 2, B, 11*e(s)"' {
    foreach model in text number {
        quietly estimates restore `model'
        local ++k
        tk q`k' using m16_q`k', replace addstat(`call') adec(2)
    }
}
"###,
    );
    assert_m16_parity("wave2j_m18_addstat_missing_results.json", &script);
}

/// Milestone 18: marks of base levels and omitted ones in `order()`, and what `keep()`, `drop()` and
/// `indicate()` then find, in tables, with `unstack` and in `esttab matrix()`.
#[test]
fn wave2j_m18_order_marks_and_unstack_parity() {
    const CALLS: &[&str] = &[
        // An omitted interaction finds only rows that are omitted
        "a3|order(1b.h#o.gdp) drop(1b.h#co.gdp)",
        "a3|order(1b.h#o.gdp) keep(1b.h#co.gdp)",
        "a3|order(2o.h#c.gdp) drop(2.h#c.gdp)",
        "a4|order(1b.h#2o.g) drop(1b.h#2o.g)",
        "a4|order(1b.h#2o.g) keep(1b.h#2.g)",
        "a5|order(1b.h#1b.g) drop(1b.h#1b.g)",
        "a5|order(1b.h 1b.g) drop(1b.h#1b.g)",
        "a5|order(1b.h#1b.g) indicate(\"Cross = 1.h#1.g\")",
        // `h`, `L.h` and `L2.h` have a base level each
        "b1|order(1b.h)",
        "b1|order(2b.h)",
        "b1|order(1bL2.h) drop(2L.h)",
        "b1|order(1.h 1b.h)",
        "b1|order(2bL.h)",
        "b1|order(1bL.h#c.gdp)",
        "b2|order(2b.h)",
        "b2|order(1bL.h 1b.h) keep(*h)",
        "a1|order(1b.h 2bL.h)",
        "a1|order(1b.h#2bL.h)",
        "a1|order(1b.h 2b.h)",
        "a1 a7|order(1bL.h)",
        // `unstack`: the rows of all equations are picked, then put side by side
        "a1|unstack order(3b.h)",
        "a1|unstack order(2b.h)",
        "a1|unstack order(2o.h 2b.h) indicate(\"Two = 2b.h\")",
        "a1|unstack order(2b.h 2o.h) drop(2o.h)",
        "ss|unstack order(y:2o.h y:2b.h) indicate(\"Two = 2b.h\")",
        "ss|unstack order(y2:2o.h) indicate(\"Two = 2.h\")",
        "ss|unstack order(2b.h inst)",
        "ss|unstack order(1.h y:o.gdp)",
        "ss|unstack order(y:o.gdp gdp)",
        "ss|unstack order(y:o.gdp gdp) drop(o.gdp)",
        "ss|unstack order(y2:inst)",
        "ss|unstack order(o.inst) keep(inst gdp)",
        "ss|unstack keep(inst)",
        "ss|unstack drop(y2:)",
        "ss|unstack drop(y:gdp y2:_cons)",
        "ss|unstack keep(y:gdp y2:inst) order(y2:)",
        "a1 ss|unstack order(y:2o.h)",
        "a1 ss|unstack order(y2:2.h y2:o.inst) drop(_:gdp)",
        "sw ss|unstack order(y2:gdp) mtitles(A B)",
        "ss sw|unstack order(y2:gdp) eqlabels(Q R) scalars(r2_1) drop(_cons)",
        "b2|unstack order(2L.h) drop(gdp)",
        // The heading `_` goes with the last row of a named equation
        "sw|order(o.inst) keep(o.inst _cons) noconstant",
        "sw|order(o.inst) keep(o.inst _cons) eform",
        "sw|order(o.inst) keep(o.inst _cons)",
        "sw|order(o.inst) drop(gdp pol y:)",
        // A name with a side missing, and what is no name
        "a1|order(#gdp 2.h)",
        "a1|order(gdp#)",
        "a1|order(..h)",
        "a1|order(gdp##inst)",
        // Matrices: rows of one name keep their values, `keep()` comes before `drop()`
        "matrix(MD)|order(2b.h)",
        "matrix(MD)|order(2o.h 2b.h)",
        "matrix(MD)|order(2b.h) drop(2b.h)",
        "matrix(MD)|order(1b.h) keep(2o.h)",
        "matrix(MD)|keep(3.h) drop(2.h)",
        "matrix(MD)|keep(3.h 2.h) drop(2o.h)",
        "matrix(MC)|keep(1b.h#co.gdp)",
        "matrix(MC)|drop(1b.h#co.gdp)",
        "matrix(MC)|order(2.h#c.gdp 1b.h#co.gdp)",
        "matrix(MF)|order(1b.h)",
        "matrix(MF)|order(2b.h gdp)",
        "matrix(MF)|order(2bL.h)",
        "matrix(MG)|order(1b.h#1b.g) drop(1b.h#1b.g)",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
quietly regress y 2.h 3.h gdp
estimates store a1
quietly regress y i.h#c.gdp gdp
estimates store a3
quietly regress y i.h#i.g gdp
estimates store a4
quietly regress y 1.h#1.g gdp
estimates store a5
quietly regress y 2.h 1.h gdp
estimates store a7
quietly regress y iL.h gdp
estimates store b1
quietly regress y i.h iL.h gdp
estimates store b2
quietly sureg (y 1.h 2.h gdp) (y2 1.h 2.h inst)
estimates store ss
quietly sureg (y gdp pol) (y2 inst gdp)
estimates store sw
matrix MC = (1, 2 \ 3, 4 \ 5, 6)
matrix rownames MC = 1b.h#c.gdp 1b.h#co.gdp 2.h#c.gdp
matrix MD = (10, 11 \ 20, 21 \ 30, 31)
matrix rownames MD = 2.h 2o.h 3.h
matrix MF = (10 \ 20 \ 30)
matrix rownames MF = 1bL.h 2L.h gdp
matrix MG = (10 \ 20 \ 30)
matrix rownames MG = 1.h#1.g 2.h#1.g gdp
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        let (models, options) = call.split_once('|').unwrap();
        for kind in ["txt", "csv", "tex", "rtf"] {
            script.push_str(&format!(
                "tt {k}{kind} esttab {models} using m16_{k}.{kind}, {options} replace\n"
            ));
        }
    }
    assert_m16_parity("wave2j_m18_order_marks_and_unstack.json", &script);
}

/// Milestone 18: rows that `order()` adds in named equations (their heading, `eqlabels()`, equal
/// names in two equations), and names with odd dots and `#`.
// Good test, 2026-12-24: a new rule for signs and points in addstat() accepted a value that Stata
// rejects with r(133).
#[test]
fn wave2j_m18_added_equations_and_names_parity() {
    const CALLS: &[&str] = &[
        // A row of one equation gets the name that a row of the other one has
        "sl|order(2bL.h)",
        "sl|order(2bL.h) keep(y:2bL.h)",
        "sl|order(y:2bL.h) label",
        "sl|order(2bL.h) unstack",
        "c1 c2|order(2bL.h)",
        "c1 c2|order(y2:2bL.h) coeflabels(2bL.h Base)",
        // The line of equations and `eqlabels()` follow the rows, added ones too
        "a1|unstack order(y2:inst)",
        "a1|unstack order(inst)",
        "a1|unstack order(y2:inst) eqlabels(E1 E2)",
        "a1 a1|unstack order(y2:inst) eqlabels(E1 E2)",
        "sw|unstack order(y3:urban) eqlabels(E1 E2 E3)",
        "sw|unstack order(y2:urban) eqlabels(E1 E2 E3)",
        "sw|unstack order(y3:urban y2:gdp) eqlabels(E1 E2 E3) drop(pol)",
        "sw|order(y3:urban) eqlabels(E1 E2 E3)",
        "sw|unstack order(y3:urban) eqlabels(none)",
        // An equation in two blocks has two headings and two labels
        "sw|order(y2:inst) eqlabels(E1 E2 E3)",
        "sw|order(y2:inst y:pol) eqlabels(E1 E2)",
        "a1 sw|order(y2:inst) eqlabels(E1) label",
        "sw|unstack order(y2:inst) eqlabels(E1 E2 E3)",
        "a1 sw|unstack order(y3:urban) eqlabels(E1 E2 E3)",
        "sw|unstack order(y2:g* y:pol)",
        "sw|unstack order(y2:*d* y2:_cons)",
        // A wildcard stands for the names that it finds before rows are removed
        "sw|unstack order(y2:*) keep(y:)",
        "sw|unstack order(y2:i* y2:g*) drop(y2:gdp)",
        "sw|unstack order(y:p* y2:*_cons) indicate(\"P = y:pol\")",
        "sh|unstack order(*h 1b.h)",
        "sh|unstack order(y2:*h 3.h) drop(y2:2.h)",
        // Names
        "a1|order(..)",
        "a1|order(...h 2.h)",
        "a1|order(..h)",
        "a1|order(.2b.h 2b.h)",
        "a1|order(.c.gdp)",
        "a1|order(.o.gdp gdp)",
        "a1|order(.2.h#c.gdp)",
        "a1|order(#gdp#inst)",
        "a1|order(gdp#inst#)",
        "a1|order(##)",
        "a1|order(##gdp)",
        "a1|order(gdp###inst)",
        "a1|order(##2.h)",
        "a1|order(gdp.#inst)",
        "a1|order(1.#gdp)",
        "a1|order(c.#gdp)",
        "a1|order(.gdp#inst)",
        "a1|order(#a2345678901234567890123456789012)",
        "a1|order(#a234567890123456789012345678901)",
        "a1|order(gdp)",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
quietly regress y 2.h 3.h gdp
estimates store a1
quietly regress y 2L.h gdp
estimates store c1
quietly sureg (y gdp) (y2 2oL.h inst)
estimates store c2
quietly sureg (y 2L.h gdp) (y2 2oL.h inst)
estimates store sl
quietly sureg (y gdp pol) (y2 inst gdp)
estimates store sw
quietly sureg (y i.h gdp) (y2 i.h inst)
estimates store sh
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        let (models, options) = call.split_once('|').unwrap();
        for kind in ["txt", "csv", "tex", "rtf"] {
            script.push_str(&format!(
                "tt {k}{kind} esttab {models} using m16_{k}.{kind}, {options} replace\n"
            ));
        }
    }
    assert_m16_parity("wave2j_m18_added_equations_and_names.json", &script);
}

/// Milestone 18: wildcards in `order()` beside the rows that it adds.
#[test]
fn wave2j_m18_order_wildcards_parity() {
    const CALLS: &[&str] = &[
        // A wildcard does not see the rows that `order()` adds
        "m0|order(g* inst g1)",
        "m0|order(q* inst q1)",
        "m0|order(q1 inst q*)",
        "m0|order(*1 inst a1 b1)",
        "m0|order(g* inst c.gdp g1)",
        "a1|order(*h gdp 5.h)",
        "a1|order(*#* gdp 2.h#c.gdp)",
        "matrix(MW)|order(g* inst g1)",
        "sw|order(y2:g* y2:inst y2:g1)",
        "sw|order(y2:q* gdp y2:q1)",
        "sw|unstack order(i* pol i1)",
        "sw|unstack order(q1 pol q*)",
        "sw|unstack order(y2:g* y2:inst y2:g1)",
        "sw m0|unstack order(g* inst g1)",
        // A whole equation has them
        "sw|order(y2: y:gdp y2:q1)",
        "sw|order(y2: gdp y2:q1)",
        "sw|order(y2:* y:gdp y2:q1)",
        "sw|order(y*: y2:q1 y:q1)",
        // The unnamed equation is `_`
        "sw m0|unstack order(y:gdp _:i*)",
        "sw m0|unstack order(_:i*) drop(_:inst)",
        "sw m0|unstack order(y:gdp _:q*)",
        "sw m0|unstack order(_:*) keep(y2: _:gdp)",
        "sw m0|unstack order(_:q* inst _:q1)",
        // A row that is called `q*` is all that `q*` stands for, but not `eq:q*`
        "m0|order(q* inst q1) drop(q*)",
        "m0|order(q* inst q1) keep(q* gdp)",
        "m0|order(q? q1 g*) drop(q?)",
        "m0|order(q* inst q1) indicate(\"Q = q*\")",
        "m0|order(q1 *1 inst) keep(*)",
        "sw|order(y2:q* y2:q1 y:q1) drop(q*)",
        "sw|order(y2:q* y2:q1 y:q1) drop(y2:q*)",
        "sw|order(y:i* gdp) drop(i*)",
        // Behind two dots, a name is refused if it is a Stata name
        "m0|order(..-)",
        "m0|order(..@a)",
        "m0|order(..gdp-)",
        "m0|order(../gdp)",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
quietly regress y inst gdp
estimates store m0
quietly regress y 2.h 3.h gdp
estimates store a1
quietly sureg (y gdp pol) (y2 inst gdp)
estimates store sw
matrix MW = (1, 2 \ 3, 4 \ 5, 6)
matrix rownames MW = inst gdp pol
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        let (models, options) = call.split_once('|').unwrap();
        for kind in ["txt", "csv", "tex", "rtf"] {
            script.push_str(&format!(
                "tt {k}{kind} esttab {models} using m16_{k}.{kind}, {options} replace\n"
            ));
        }
    }
    assert_m16_parity("wave2j_m18_order_wildcards.json", &script);
}

/// Milestone 18: rows and equations with a wildcard in their name, and the unnamed equation.
// Good test, 2026-12-24: a stricter addstat() number check refused a value that Stata accepts
// (r(198) instead of 0).
#[test]
fn wave2j_m18_literal_rows_parity() {
    const CALLS: &[&str] = &[
        // A row that is called `q*` is all that `q*` and `:q*` stand for, but not `eq:q*`
        "m0|order(q* inst q1) drop(:q*)",
        "m0|order(q* inst q1) keep(:q* gdp)",
        "m0|order(q? inst q1) indicate(\"Q = :q?\")",
        "m0|order(q* inst q1) cells(b se(drop(q*)))",
        "m0|order(q* inst q1) cells(b se(keep(:q*)))",
        "m0|rename(inst q*) order(gdp) cells(b se(drop(q*)))",
        "sw|order(y2:q* y:gdp y2:q1) drop(:q*)",
        "sw|order(y2:q* y:gdp y2:q1) cells(b se(drop(q*)))",
        "sw|order(y2:q* y:gdp y2:q1) cells(b se(keep(q*)))",
        "sw|order(y2:q* y:gdp y2:q1) cells(b se(drop(y2:q*)))",
        "sw|unstack rename(gdp q*) order(q* pol)",
        "sw|unstack rename(gdp q* pol q1) order(q* inst)",
        "sw|unstack rename(gdp q* pol q1) cells(b se(drop(q*)))",
        "sw|unstack rename(gdp q* pol q1) cells(b se(keep(q*)))",
        // `keep()`/`drop()` of a cell see the rows before `unstack`
        "sw|unstack cells(b se(drop(y2:inst)))",
        "sw|unstack cells(b se(drop(y2:pol)))",
        "sw|unstack order(q1) cells(b se(drop(_:q*)))",
        "sw m0|unstack cells(b se(drop(y:gdp)))",
        // The unnamed equation is `__`, or `_` for short
        "m0|drop(?:inst)",
        "m0|drop(__:inst)",
        "m0|drop(_?:inst)",
        "m0|drop(_:inst)",
        "m0|keep(??:)",
        "m0|order(__:gdp)",
        "m0|order(__:)",
        "m0|cells(b se(drop(__:inst)))",
        "m0|cells(b se(drop(?:inst)))",
        "m0|indicate(\"I = _*:inst\")",
        "sw m0|unstack drop(?:inst)",
        "sw m0|unstack drop(__:inst)",
        "sw m0|unstack order(?:g*)",
        "sw m0|unstack order(__:g*)",
        "sw|order(__:q1)",
        // An equation that is called `y*` is all that `y*:` stands for
        "sw|order(y*:q1) drop(y*:)",
        "sw|order(y*:q1) keep(y*: y:gdp)",
        "sw|order(y*:q1) drop(y*:gdp)",
        "sw|order(y*:q1) drop(?*:gdp)",
        // An equation of added rows only is not one that `??:` or `y?:` moves
        "sw|order(??: q1)",
        "sw|order(y?: q1 y3:q2 gdp)",
        // Nor has `rename()` wildcards
        "matrix(MW)|rename(g* new)",
        "matrix(MW)|rename(gdp new)",
        "matrix(ME)|rename(p:gdp new)",
        "matrix(ME)|rename(*:gdp new)",
        "matrix(ME)|rename(p:* new)",
        // Of stacked models it sees the equation `main`
        "lg m0|rename(yb:inst new)",
        "lg m0|rename(main:inst new)",
        "lg m0|rename(_:inst new)",
        "lg m0|unstack rename(yb:inst new)",
        "sw m0|rename(main:gdp new y2:inst old)",
        "lg|rename(yb:inst new)",
        // There is one only if a later model lacks the first equation of the first one
        "ly sw|rename(main:inst new)",
        "ly sw|rename(y2:inst new)",
        "ly sw|rename(y:gdp new)",
        "sw ly|rename(main:gdp new)",
        "ws sw|rename(main:inst new y2:gdp old)",
        "sw ws|rename(y:gdp new)",
        "sw ws|keep(y:)",
        // Then it is the first equation of every model
        "ly sw m0|",
        "ly sw m0|rename(main:gdp new)",
        "ly sw m0|rename(y2:gdp new)",
        "ly m0 sw|drop(main:)",
        "sw ws ly|",
        "sw ws ly|rename(y:gdp new)",
        "sw ws ly|transform(main: 2*@ 2)",
        "ly sw ws|coeflabels(inst Rate)",
        // A model without coefficients lacks it too, but not in the first place
        "sw sm|",
        "sm sw|",
        "ly sw sm|keep(main:gdp y2:)",
        "sm ly sw|rename(y2:gdp new)",
        "sm sm ly sw|drop(main:)",
        "ly sm|",
        // What `noomitted` takes away counts as the first equation of its model only
        "zw ly|noomitted",
        "zw ly|noomitted rename(y2:inst new)",
        "zw ly|noomitted rename(main:inst new)",
        "ly zw sw|noomitted",
        "zw sw|noomitted drop(main:)",
        "ml zw|noomitted",
        "ml zw|noomitted nobaselevels transform(main: 2*@ 2)",
        "lg ml zw|noomitted label",
        // Its own row shows nothing where another equation estimates the regressor
        "sw om|noomitted transform(y: 2*@ 2)",
        "sw om|noomitted transform(y: 2*@ 2 y2: 3*@ 3)",
        "sw om|noomitted dropped",
        "sw om|noomitted eform",
        "bs|nobaselevels rename(y2:1.zk 0.zk) dropped",
        "bs|nobaselevels rename(y2:1.zk 0.zk) transform(y: 2*@ 2 y2: 3*@ 3)",
        // Of a list that names a model twice, as many models count as it has names
        "sw sw ly|",
        "sw ly sw|",
        "sm sw sm|",
        "sm sw sm|drop(main:)",
        "sw ly ly|rename(main:gdp new)",
        "ly m0 ly sm|",
        // Rows `q*` and an equation `y*` in a matrix
        "matrix(MQ)|drop(:q*)",
        "matrix(MQ)|keep(:q*)",
        "matrix(MQ)|drop(q*)",
        "matrix(MQ)|order(q1 q*)",
        "matrix(MY)|drop(y*:)",
        "matrix(MY)|keep(y*:)",
        "matrix(MY)|drop(y*:gdp)",
        "matrix(MY)|drop(:q*)",
        "matrix(MY)|keep(:q*)",
        "matrix(MY)|order(y2:)",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
quietly regress y inst gdp
estimates store m0
quietly sureg (y gdp pol) (y2 inst gdp)
estimates store sw
quietly logit yb inst gdp
estimates store lg
matrix MW = (1, 2 \ 3, 4 \ 5, 6)
matrix rownames MW = inst gdp pol
matrix ME = (1, 2 \ 3, 4 \ 5, 6)
matrix rownames ME = p:inst p:gdp q:gdp
quietly sureg (y2 inst gdp) (y gdp pol)
estimates store ws
rename (y2 yb) (y3 y2)
quietly logit y2 inst gdp
estimates store ly
rename (y2 y3) (yb y2)
quietly estpost summarize inst gdp
estimates store sm
generate byte zz = 0
quietly sureg (y zz, noconstant) (y2 inst gdp)
estimates store zw
generate byte zk = mod(_n, 3)
quietly mlogit zk inst, baseoutcome(0)
estimates store ml
generate double gdpd = gdp
quietly sureg (y gdpd gdp pol) (y2 gdp inst)
estimates store om
quietly sureg (y i.zk gdp) (y2 1.zk inst)
estimates store bs
matrix MQ = (1, 2 \ 3, 4 \ 5, 6)
matrix rownames MQ = q* q1 gdp
matrix MY = (1, 2 \ 3, 4 \ 5, 6 \ 7, 8)
matrix rownames MY = y*:q* y*:gdp y2:q* y2:q1
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        let (models, options) = call.split_once('|').unwrap();
        for kind in ["txt", "csv", "tex", "rtf"] {
            script.push_str(&format!(
                "tt {k}{kind} esttab {models} using m16_{k}.{kind}, {options} replace\n"
            ));
        }
    }
    assert_m16_parity("wave2j_m18_literal_rows.json", &script);
}

/// Milestone 19: `outreg2, sum(detail)` and `sum(log)`: the statistics that `eqkeep()` and `eqdrop()`
/// leave, qualifiers, titles, notes and formats, `by` and appended tables. `stats()` does nothing.
#[test]
fn wave2j_m19_outreg2_sum_detail_parity() {
    let script = String::from(
        r###"
label variable gdp "Income & growth, in 1,000"
generate double part = pol if _n > 40
generate byte allmis = .
generate byte five = 5
quietly regress y pol inst
local k 0
foreach o in "" "keep(y pol part)" "keep(part y five allmis)" "drop(id t s big)" "eqkeep(N mean p50)" "eqkeep(p50 N mean)" "eqkeep(N mean nosuch p99)" "eqkeep(nosuch N)" "eqkeep(N mean mean)" "eqdrop(sum_w Var skewness kurtosis sum p1 p5 p10 p90 p95 p99)" "eqkeep(N mean sd p25 p75) label" "eqkeep(N mean sd) dec(2)" "eqkeep(N mean sd) bdec(1)" "eqkeep(N mean sd) auto(2)" "eqkeep(N mean sd) sortvar(pol y)" "eqkeep(N mean) ctitle(A, B)" "eqkeep(N mean) ctitle(All)" "eqkeep(N mean) title(Table 1)" "eqkeep(N mean) addnote(One, Two)" "eqkeep(N mean) stats(coef se)" "eqkeep(N mean) stats(nosuch N)" "eqkeep(N mean) nocons noobs nor2 nonotes" {
    local ++k
    local keep = cond(strpos(" `o'", " keep(") | strpos("`o'", "drop(id"), "", "keep(y pol part gdp)")
    tk a`k' using m16_a`k', replace sum(detail) `keep' `o'
    tk b`k' using m16_b`k', replace sum(log) `keep' `o'
}
foreach form in "tex" "tex(frag)" "tex(frag pretty) label" "excel" "word label" {
    local ++k
    tk c`k' using m16_c`k', replace sum(detail) keep(y part) eqkeep(N mean sd p10 p90) `form'
    tk d`k' using m16_d`k', replace sum(detail) keep(y part) eqkeep(N mean) `form' addnote(A note) title(T)
}
* Qualifiers before `using` and behind the file name, words that are no options here
tk e1 if g == 1 using m16_e1, replace sum(detail) keep(y pol)
tk e2 using m16_e2 in 5/60 if inst < 0, replace sum(detail) keep(y pol)
tk e3 y pol if h == 2 using m16_e3, replace sum(detail)
tk e4 if y > 1000 using m16_e4, replace sum(detail) keep(y pol)
tk e5 using m16_e5, replace sum(details) keep(y)
tk e6 using m16_e6, replace sum(detail) keep(nosuch)
* A row for each group
sort h id t
foreach o in "keep(y pol)" "keep(y h pol) eqkeep(N mean p50) label" "keep(y) eqkeep(N mean) ctitle(A, B)" "drop(s)" {
    local ++k
    capture noisily by h: outreg2 using m16_g`k', replace sum(detail) `o'
    file write f "g`k' " (_rc) _n
}
sort id t
* Summary tables beside each other and beside estimation tables
local k 0
foreach first in "sum(detail) keep(y pol) eqkeep(N mean p50)" "sum(log) keep(pol gdp)" "" {
    foreach second in "sum(detail) keep(y inst) eqkeep(N mean p50)" "sum(log) keep(y pol) addnote(B)" "" {
        local ++k
        quietly regress y pol inst
        tk h`k' using m16_h`k', replace `first'
        tk i`k' using m16_h`k', append `second'
    }
}
"###,
    );
    assert_m16_parity("wave2j_m19_outreg2_sum_detail.json", &script);
}

/// Milestone 19: `outreg2, stats()` with one statistic, several and the ends of the interval, in any
/// order. Every second one stands in parentheses, and the note names those.
#[test]
fn wave2j_m19_outreg2_stats_lists_parity() {
    let script = String::from(
        r###"
generate byte five = 5
quietly regress y pol inst
estimates store ols
quietly regress y pol inst five, vce(robust)
estimates store rob
quietly logit yb pol i.g
estimates store lo
quietly mlogit o3 pol inst
estimates store ml
quietly regress y pol inst
quietly margins, dydx(*) post
estimates store mg
local lists `""se" "ci" "ci_low" "blank" "se coef" "tstat coef pval" "coef ci_low" "coef ci_high" "coef ci_low ci_high" "coef se ci_low ci_high" "coef se tstat pval" "coef se pval" "coef pval ci" "coef blank se" "coef se blank ci_low ci_high""'
local k 0
foreach list of local lists {
    foreach m in ols rob lo ml mg {
        quietly estimates restore `m'
        local ++k
        tk a`k' using m16_a`k', replace stats(`list')
    }
}
quietly estimates restore rob
local k 0
foreach o in "dec(2)" "bdec(2)" "sdec(1) pdec(4)" "cdec(1)" "noparen" "bracket" "noaster" "aster(se)" "aster(coef ci_low)" "eform" "eform dec(2)" "level(90)" "label" "keep(pol)" "nocons" "nodepvar" "nonotes" "noobs nor2 nonotes" "auto(4)" "adjr2 addtext(FE, Yes)" "10pct ctitle(A)" "onecol" "sortvar(inst)" "tex" "tex(frag pretty)" "word" "excel" {
    local ++k
    tk b`k' using m16_b`k', replace stats(coef se ci_low ci_high) `o'
    if `k' < 14 tk c`k' using m16_c`k', replace stats(ci coef pval) `o'
}
* Lists beside others: the longer table leads, by its lines
local k 0
foreach pair in "coef se pval|coef se pval" "coef se pval|" "|coef ci_low ci_high" "coef blank se|coef ci_low" "coef|coef se tstat pval" "ci|coef ci" {
    gettoken one two : pair, parse("|")
    if `"`one'"' == "|" local one ""
    else gettoken bar two : two, parse("|")
    foreach models in "ols rob" "lo ols" "rob mg lo" {
        local ++k
        local how replace
        foreach m of local models {
            quietly estimates restore `m'
            local list = cond("`how'" == "replace", `"`one'"', `"`two'"')
            tk d`k'`m' using m16_d`k', `how' `=cond(`"`list'"' == "", "", "stats(`list')")'
            local how append
        }
    }
}
* Names that stats() does not have
quietly estimates restore ols
tk e1 using m16_e1, replace stats(Coef Se)
tk e2 using m16_e2, replace stats(coef nosuch)
tk e3 using m16_e3, replace stats(coef se ci_low) tstat
tk e4 using m16_e4, replace stats()
"###,
    );
    assert_m16_parity("wave2j_m19_outreg2_stats_lists.json", &script);
}

/// Milestone 19: `eststo` with `addscalars()`, and `eststo dir`, `drop` and names that it refuses.
/// Each call leaves its return code, the sets, and what the last one holds.
#[test]
fn wave2j_m19_eststo_scalars_and_lists_parity() {
    const CALLS: &[&str] = &[
        "eststo a1, addscalars(mean 3.5 share 0.25)",
        "eststo a2, add(half e(r2)/2 n1 e(N)-1): quietly regress y pol",
        "eststo, add(big max(1, 2) ratio (_b[pol] / 2)) title(\"A, title\")",
        "eststo, addsc(N 5)",
        "eststo, add(N 5 mine 2, replace)",
        "eststo, add(mine 1 mine 2)",
        "eststo, add(mine 1 mine 2, replace)",
        "eststo, add(cmd 1)",
        "eststo, add(b 1, replace)",
        "eststo, add(one 1 two)",
        "eststo, add(one nosuch)",
        "eststo, add(one .)",
        "eststo, add(1one 1)",
        "eststo, add(one 1, other)",
        "eststo, add(one \"text\")",
        "eststo, ad(one 1)",
        "eststo, noesample add(one 1)",
        "eststo a1 a2",
        "eststo a1 a2: quietly regress y pol",
        "eststo dir",
        "eststo dir a1",
        "eststo drop a1",
        "eststo drop nosuch",
        "eststo drop 1 a*",
        "eststo drop",
        "eststo clear a1",
        "eststo drop: quietly regress y pol",
        "eststo dir: quietly regress y pol",
        "eststo drop *",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
program define state
    args name
    local held : e(scalars)
    local held : list sort held
    file write f "`name' [$eststo] [$eststo_counter] `e(cmdline)' : `held' :"
    foreach s in mean share half n1 big ratio N mine one {
        capture local value = string(e(`s'), "%9.0g")
        file write f " `value'"
    }
    file write f _n
end
quietly regress y pol inst
estimates store kept
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        script.push_str(&format!(
            "eststo clear\nquietly estimates restore kept\nquietly eststo a1\nquietly eststo b1\n\
             quietly eststo\ntt {k} {call}\nstate {k}\ntt {k}x eststo\nstate {k}x\n"
        ));
    }
    script.push_str(
        r###"
eststo clear
quietly eststo, addscalars(share 0.25 mean 3.5): regress y pol
quietly eststo named, add(share 1): regress y pol inst
tt table esttab using m16_table.tex, replace scalars(share mean) se
tt named esttab named using m16_named.csv, replace stats(share N)
"###,
    );
    assert_m16_parity("wave2j_m19_eststo_scalars_and_lists.json", &script);
}

/// Milestone 19: `esttab, html` and tables in `.html` and `.htm` files.
#[test]
fn wave2j_m19_esttab_html_parity() {
    const CALLS: &[&str] = &[
        "m1|",
        "m1 m2|label",
        "m1 m2|label title(A & B_1) se r2 ar2",
        "m1 lo|label pr2 aic bic",
        "m1 lo|p nonumbers mtitles(\"One <i>x</i>\" Two)",
        "m1 m2|ci nomtitles nogaps",
        "m1 m2|wide",
        "m1 m2|plain",
        "m1 m2|nostar not compress",
        "m1 m2|b(3) t(2) star(+ 0.1 * 0.05)",
        "m1 m2|starlevels(* .1 ** .05) noparentheses",
        "m1 m2|brackets nonotes addnotes(First \"Second_2 < 3\")",
        "m1 m2|note(\"Own note\") legend nolines",
        "m1 m2|nolines nogaps nostar",
        "m1 m2|fragment",
        "m1 m2|scalars(\"F F value\" rmse) sfmt(2) noobs",
        "m1 m2|stats(N r2, labels(\"Obs.\" \"R2\") fmt(0 3) star(r2))",
        "m1 m2|cells(b(star fmt(3)) se(par fmt(2)))",
        "m1 m2|cells(\"b(star) se(par)\") collabels(\"Est.\" \"S.E.\")",
        "m1 m2|cells(b & se)",
        "m1 m2|keep(pol 1.g) order(1.g) varlabels(pol \"Pol & co\")",
        "m1 m2|coeflabels(_cons Intercept) varwidth(20) modelwidth(9)",
        "m1 m2|indicate(\"Inst = inst\") refcat(pol \"Main\")",
        "m1 m2|prehead(<b>@title @span @M</b>) posthead(<hr>) prefoot(<p>) postfoot(\"@starlegend\" \"@note\")",
        "m1 m2|mlabels(, prefix(<i>) suffix(</i>)) delimiter(|)",
        "m1 m2|main(b 2) aux(se 4) staraux",
        "lo|eform",
        "ml|",
        "ml|label unstack",
        "su m1|se nolines",
        "su m1|eqlabels(One Two) nogaps",
        "su m1|eqlabels(none)",
        "ix|interaction(\" x \")",
        "ix|label interaction(\" x \")",
        "ix|label",
        "sm|cells(\"mean sd(par) count(fmt(0))\") label",
        "sm|cells(\"mean(fmt(2) label(Mean)) sd(fmt(2) label(SD))\") noobs nonumbers nomtitles",
        "tt|cells(\"mu_1 mu_2 b(star) p(fmt(3))\")",
        "m1|substitute(pol POL)",
        "m1|booktabs",
        "m1|csv",
        "m1|smcl",
        "m1|html",
        "m1|html(x)",
    ];
    let mut script = String::from(M18_CALL);
    script.push_str(
        r###"
quietly regress y pol inst
estimates store m1
quietly regress y2 pol i.g, vce(robust)
estimates store m2, title("A <b>title</b>")
quietly logit yb pol inst
estimates store lo
quietly mlogit o3 pol
estimates store ml
quietly sureg (y pol inst) (y2 pol)
estimates store su
quietly regress y c.pol##i.g
estimates store ix
quietly estpost summarize y pol inst
estimates store sm
quietly estpost ttest y pol, by(yb)
estimates store tt
"###,
    );
    for (k, call) in CALLS.iter().enumerate() {
        let (models, options) = call.split_once('|').unwrap();
        script.push_str(&format!(
            "tt {k} esttab {models} using m16_{k}.html, {options} html replace\n"
        ));
    }
    // What the name of the file alone says
    script.push_str(
        r###"
tt f1 esttab m1 using m16_f1.html, replace
tt f2 esttab m1 using m16_f2.htm, replace label
tt f3 esttab m1 using m16_f3.html, replace style(tab)
tt f4 esttab m1 using m16_f4.html, replace csv
tt f5 esttab m1 using m16_f5.html, replace tex
tt f6 esttab m1 using m16_f6, replace html
tt f7 esttab m1 using m16_f7.txt, replace html
tt f8 esttab m1 using m16_f7.txt, append html
tt f9 esttab m1 using m16_f7.txt, html
tt f10 esttab m1, html
tt f11 esttab m1 using m16_f11.HTML, replace
"###,
    );
    assert_m16_parity("wave2j_m19_esttab_html.json", &script);
}

/// Milestone 20: SMCL directives in `display`, `display _asis` and Mata's `printf()` / `display()`.
/// The calls run inside a program, so that the recorded text is only what they print.
fn assert_m20_printed(case_id: &str, calls: &str) {
    let program = format!("program show\nset linesize 80\n{calls}\nset linesize 255\nend\n");
    let case = rustata_stata_test::DiffCase::new(case_id, "run show.do\nshow\n* @OBSERVE\n")
        .with_input_file("show.do", program.into_bytes())
        .compare_stdout(true);
    let store = rustata_stata_test::GoldenStore::workspace_default();
    rustata_stata_test::run_case_from_env(&case, &store)
        .unwrap_or_else(|err| panic!("{case_id}: Stata and Rustata must print the same: {err}"));
}

#[test]
fn wave2j_m20_display_smcl_parity() {
    assert_m20_printed(
        "wave2j_m20_display_smcl",
        r###"
di "{c |}{c -}{c +}{c TT}{c BT}{c LT}{c RT}{c TLC}{c TRC}{c BLC}{c BRC}{c S|}{c -(}{c e'}{c 65}"
di "{hline}" _n "abc{hline 5}{hline -9}|" _n "{hline 256}{hline x}{space 3}|{col 40}x{col 3}{tab}y"
di "{dup 3:{c -}}{dup 2:ab}|{dup 1000:a}|{right:end}"
di "{center 9:abcd}|{rcenter 9:abcd}|{ralign 9:{bf:a}{c |}}|{lalign 5:a}|{ralign 2:abc}|{center:mid}"
di "{txt}a{res:b}{err}{error:c}{inp:d}{hi:e}{ul:f}{ul on}g{ul off}{bf:h{it:i}}{sf}{smcl}|{* note}j"
di `"{help regress##x:a}|{help regress}|{browse "a b.csv"}|{stata `"di "5""':b}|{cmdab:reg:ress}|{opt b:w(#)}"'
di "a{break}{break}b{...}"
di "c{.-}d"
di "{title:Two {c |}}"
di "{x{c |}} {bf:a {b} { } {} {C |} {txt x} \textbf{x}{lcc} {bf:open" _n "} é{c |}é{ {hline 3"
di as txt "ab" _col(9) "{txt}x" _col(13) as res %5.1f 2.25 _skip(2) _dup(2) "{c |}" _c
di _col(30) "{col 35}y" _n(2) "日本" _col(9) "|"
di _asis "{c |}" _col(9) "x" as txt "{hline 3}"
di "{c |}" 3 _asis -1 "{c |}" in smcl "{c |}" _asis +2 "{c |}`: di _asis -(1+2) "{c |}"'"
di "{asis}" _n "{c |}{hline 3}"
quietly di "{smcl}"
di "x{smcl}y" _n "{smcl}"
di "{c |}"
di "{p 4 8 2}The quick brown {bf:fox jumps} over the lazy dog.  It runs away from the angry bear who sleeps."
di "{c |}  no   more." _n "Then, {bind:one two}{break}three {hline 2} four{p_end}"
di "{p 0 4 2}" _n "option {bf:foo} not allowed" _n "{p_end}"
di "{p 4 8 2}one" _n "{txt}" _n "two" _n "{break}" _n "{* note}" _n "{ul on}three{ul off}{p_end}"
di "{p}a" _n(2) "{phang}The quick brown fox jumps over the lazy dog and then runs away from it.{p_end}"
di "{p 0 0 78}twenty columns at least{p_end}{p_end}"
local kept : di "{c |}" _col(9) "x"
di _asis "`kept'" _n "`: di _asis "ab" _col(5) "c"'"
file open raw using raw.txt, write text
file write raw "{c |}{hline 3}" _col(9) "{bf:x}{...}" _n "{asis}"
file close raw
mata: display(cat("raw.txt"), 1)
scalar tag = "{bf:x}{c |}"
di tag %12s "{c |}" "|"
foreach size in 40 19 90.5 256 100 {
capture set linesize `size'
di _rc " " c(linesize)
}
di "{hline 80}" _n "{ralign `=c(linesize)-30':x}" _n "`: set linesize'"
"###,
    );
}

#[test]
fn wave2j_m20_mata_smcl_parity() {
    assert_m20_printed(
        "wave2j_m20_mata_smcl",
        r###"
mata: printf("{txt}%12s {c |}{res}{space 2}%9.0g{col 40}%s\n", "{bf:ab}", 1.5, "{hline 3}")
mata: printf("a\tb {c -(}%%\n{hline")
mata: printf(" 5}"); errprintf("{c |}{err:x}\n")
mata: display("{c |}{hline 3}"); display(("{c |}" \ "{hline 2}")); display("{c |}", 0)
mata: display("{c |}", 1); display("{c |}", .); display("a{...}"); display("b")
mata: "{c |}"
mata: displayas("err"); printf("{ralign 9:x}|"); displayas("txt")
di _col(20) "{c |}" _c
mata: printf("{col 30}x\n{asis}")
mata: printf("{c |}\n"); display("{smcl}"); display("{c |}")
mata: printf("{p 0 4 50}one two three four five six seven eight{p_end}\n")
mata: st_local("s", sprintf("{c |}%s", "{hline 2}"))
di _asis "`s'" _n "{c |}"
"###,
    );
}

/// Milestone 28: `calls` inside a program, so that the recorded text is only what they print;
/// `helpers` are the programs that they use.
fn assert_m28_printed(case_id: &str, helpers: &str, calls: &str) {
    let program = format!("{helpers}\nprogram show\nversion 19\n{calls}\nend\n");
    let case = rustata_stata_test::DiffCase::new(case_id, "run show.do\nshow\n* @OBSERVE\n")
        .with_input_file("show.do", program.into_bytes())
        .with_reference_ssc_packages(["outreg2"])
        .compare_stdout(true);
    let case = match std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        Some(dir) => case.with_reference_plus_dir(dir),
        None => case,
    };
    let store = rustata_stata_test::GoldenStore::workspace_default();
    rustata_stata_test::run_case_from_env(&case, &store)
        .unwrap_or_else(|err| panic!("{case_id}: Stata and Rustata must print the same: {err}"));
}

/// Milestone 28: targets of `putexcel` in parentheses, with the cells that each call leaves.
#[test]
fn wave2j_m28_putexcel_targets_parity() {
    assert_m28_printed(
        "wave2j_m28_putexcel_targets",
        r###"
program cells
    quietly drop _all
    capture quietly import excel using cells.xlsx, clear allstring
    if _rc display "   no file"
    else foreach v of varlist _all {
        forvalues i = 1/`=_N' {
            if `v'[`i'] != "" display _asis "   `v'`i' " `v'[`i']
        }
    }
    capture erase cells.xlsx
end
program px
    quietly putexcel set cells.xlsx, replace
    capture quietly putexcel `0'
    display _asis `"`0' : "' _rc
    capture putexcel clear
    cells
end
"###,
        r###"
matrix M = (1, 2 \ 3, 4)
matrix rownames M = a b
matrix colnames M = c d
scalar s = 7
px (C3)="x"
px (C3)=("x")
px (c3) = 5
px (A1)=("a") (B2)=("b") C3=("c") (D4)=(4)
px A1="a" (C3)="x"
px (A1:C3)=("x"), bold
px (A1 :B2)=(s * 2) (C3 )=s
px A1:B2=1 (C3:D4)=2
px (C3)=matrix(M), names
px (A1)=matrix(M') (A4)=matrix(M) (D1)=(M[2, 2])
px (A1)=("Table (A)") (A2)=("(B2)=x") (A3)=(`"a "q" b"')
px (A1)=(1 + (3 == 3)) (B2)=(-5)
px (A1)=(1)(B1)=(2)C1=(3)
px A1="a"(B1)="b"C1=matrix(M)(E1)=5
px (AA10)=1, nformat(0.00)
* No targets
px ( C3)="x"
px ((C3))="x"
px (A1 C3)="x"
px (A1,C3)="x"
px (3C)="x"
px (C)="x"
px ()="x"
px (C3
px (C3)
px (C3)="x" (D4)
px (A1):(C3)="x"
px (A1) (C3)="x"
px (A1:B2:C3)="x"
px (A0)="x"
px (C3)==5
px (C3)=
px (C3:A1)=3
px (A3:C1)=3
px C3:A1=3
px A3:C1=3
px (A1:B2)=matrix(M)
px A1:B2=matrix(M)
px (C3), nosuch
* Formats only
quietly putexcel set cells.xlsx, replace
quietly putexcel (A1)="t" (B2:C3)=1
foreach target in "(A1:C1)" "(A1 :C3)" "(A1) (B2:C3)" "A1 (B2)" "(A1:C3) D4" "((A1))" "(C3:A1)" "(A1 B2)" "(nope)" {
    capture quietly putexcel `target', bold hcenter
    display "`target' : " _rc
}
putexcel clear
cells
* Several calls, an open file and the syntax of old versions
quietly putexcel set cells.xlsx, replace
forvalues i = 1/3 {
    quietly putexcel (A`i')=("r`i'") (B`i')=(`i' * 2)
}
capture quietly putexcel (C1)="lost" (nope)="c"
display _rc
putexcel clear
cells
quietly putexcel set cells.xlsx, replace open
quietly putexcel (A1)="a" (B2:C3)=4
quietly putexcel save
putexcel clear
cells
foreach old in 13 14 {
    version `old': quietly putexcel (A1)=("a") (C3)=(5) (A5)=matrix(M, names) using cells.xlsx, replace
    cells
}
"###,
    );
}

/// Milestone 28: the model test of `ivregress` when the robust variance does not have full rank, and
/// the `e(p)` that `outreg2` computes from it.
#[test]
fn wave2j_m28_ivregress_reduced_rank_parity() {
    assert_m28_printed(
        "wave2j_m28_ivregress_reduced_rank",
        r###"
program iv
    capture quietly `0'
    display _asis `"`0' : "' _rc
    foreach name in chi2 F df_m df_r rank N_clust {
        if e(`name') < . display "   `name' " %9.4g e(`name')
    }
    capture quietly outreg2 using iv, replace noaster addstat(Prob, e(p)) adec(4) keep(x)
    display "   outreg2 " _rc
    if _rc exit
    file open table using iv.txt, read
    file read table line
    while r(eof) == 0 {
        display subinstr("   `line'", char(9), "|", .)
        file read table line
    }
    file close table
    erase iv.txt
end
"###,
        r###"
quietly set obs 60
gen x = 20 + mod(_n * 37, 23)
gen w = 15 + mod(_n * 11, 17) / 2
gen double noise = mod(_n * 13 + floor(_n * _n / 7), 19) / 19
gen z = x + 4 * noise
gen z2 = w + mod(_n * _n, 11)
gen y = 45 - x / 2 + mod(_n * 7, 5) - 2 + w / 9
gen byte cat = 1 + mod(floor(_n / 2), 3)
gen byte g3 = mod(_n, 3)
gen byte g7 = 1 + mod(_n, 7)
gen byte g9 = 1 + mod(_n * 5, 9)
gen lone = _n == 4
gen double large = y * 1e6
* Few clusters, or a dummy with one observation
iv ivregress 2sls y i.cat (x = z), vce(cluster g3)
iv ivregress 2sls y i.cat (x = z), vce(cluster g3) small
iv ivregress 2sls y i.g9 w (x = z), vce(cluster g7)
iv ivregress 2sls y i.g9 w (x = z), vce(cluster g7) small
iv ivregress 2sls y lone (x = z), vce(robust)
iv ivregress 2sls y lone (x w = z z2), vce(robust) small
iv ivregress 2sls large i.cat (x = z), vce(cluster g3)
iv ivregress 2sls y i.cat (x = z) [aw=w], vce(cluster g3)
iv ivregress 2sls y i.cat (x = z) if w < 21, vce(cluster cat)
iv ivregress 2sls y i.g3 w (x = z), vce(cluster g3) noconstant
iv ivregress liml y i.cat (x = z), vce(cluster g3)
iv ivregress gmm y i.cat (x = z z2), wmatrix(unadjusted) vce(cluster g3)
iv ivregress 2sls y i.cat x, vce(cluster g3)
iv xi: ivregress 2sls y i.g9 (x = z), vce(cluster g3)
* Full rank, and no slopes
iv ivregress 2sls y i.cat (x = z), vce(cluster g9)
iv ivregress 2sls y i.cat (x = z), vce(robust) small
iv ivregress 2sls y w (x = z)
iv ivregress 2sls y, vce(cluster g3)
* The old command has a missing test
quietly ivreg y lone (x = z), robust
display e(F) " " e(df_m) " " e(df_r)
"###,
    );
}
