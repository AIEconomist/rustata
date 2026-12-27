//! Surface-2 Survival (`stset` / `stcox`) parity regression suite, black-box
//! verified against StataNow/SE 19.5 covering all 4 P1 root-cause classes:
//!
//! 1. **S2-P1-1 (`stset` validation rules):** `id()` without `failure()` (`_rc = 198`), empty
//!    options, variable type/existence/count checks (`_rc = 101/103/109/111/121/122/198`),
//!    `origin()`/`enter()`/`exit()`/`scale()`/`time0()`/`clear` contracts, and multi-record setups.
//! 2. **S2-P1-2 (`stcox` within-stratum collinearity):** `strata(grp)` with `i.grp`, stratum
//!    constants (`grp * 10`), string/decimal/multi-variable strata (`strata(s1 s2)` with
//!    `i.s1#i.s2`), zero-failure strata, and all-collinear models across Breslow/Efron and
//!    OIM/robust/cluster VCEs.
//! 3. **S2-P1-3 (`stcox` monotone likelihood / flat Hessians):** zero-event binary & factor levels,
//!    covariates outside every risk set, zero-failure datasets, and positive/negative separation
//!    without negative diagonal variance (`V_ii < 0`), `1e8` blow-up, or spurious `_rc = 430`.
//! 4. **S2-P1-4 (`stcox` rank-deficient clustered VCE Wald):** `N_clust <= active_params` across
//!    integer/string/decimal clusters, factor variables, column permutations, stratified/Efron
//!    fits, and multi-record `stset, id()` subject-clustered `vce(robust)`, matching Stata's
//!    complete-diagonal-pivoted `invsym(V)` Wald `e(chi2)`, `e(df_m)`, and `e(rank)`.

use rustata_kernel::session::{MatrixCell, StataSession};
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, run_workflow_from_env};

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn run_bundle(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

/// Pack multiple independent commands sharing one `fixture` into a single multi-checkpoint
/// workflow (`preserve` / `restore` + `estimates clear` around each subcase) so every subcase
/// is still verified as its own `* @OBSERVE` checkpoint with one sandbox spawn and one golden.
fn packed_script(fixture: &str, bodies: &[&str]) -> String {
    let mut script = format!("{fixture}\n");
    for body in bodies {
        script.push_str("estimates clear\nscalar drop _all\npreserve\n");
        script.push_str(body);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

const COX_REQUIRED: &[&str] = &[
    "e(N)",
    "e(ll)",
    "e(ll_0)",
    "e(df_m)",
    "e(rank)",
    "e(converged)",
    "e(N_sub)",
    "e(N_fail)",
    "e(risk)",
    "e(cmd)",
    "e(cmd2)",
    "e(vce)",
    "e(chi2type)",
    "e(crittype)",
    "e(method)",
    "e(ties)",
    "e(t0)",
    "e(depvar)",
    "e(predict)",
];

const COX_OPTIONAL: &[&str] = &[
    "e(chi2)",
    "e(r2_p)",
    "e(N_strata)",
    "e(N_clust)",
    "e(vcetype)",
    "e(strata)",
    "e(clustvar)",
];

const STSET_REQUIRED_KEYS: &[&str] = &["r(N)", "r(sum_w)", "r(sum)"];
const STSET_OPTIONAL_KEYS: &[&str] = &["r(mean)", "r(min)", "r(max)"];

const STSET_FIXTURE: &str = r#"
clear all
set obs 20
gen int id = ceil(_n/2)
gen int uid = _n
gen double t = _n
gen double t0 = _n - 1
gen byte d = mod(_n, 3)
gen str4 sid = "p" + string(id)
gen str3 stime = "abc"
gen double x = _n * 0.5
gen double org = cond(mod(_n,2)==1, 0, 1)
gen double ent = cond(mod(_n,4)==0, 2, 0)
gen double ex = cond(mod(_n,3)==0, 15, .)
gen double negt = -_n
gen double w = 1
"#;

const COX_FIXTURE: &str = r#"
clear all
set obs 40
gen int id = ceil(_n/2)
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double x3 = mod(3 * _n, 13) * 0.15 - 0.9
gen double x4 = mod(11 * _n, 17) * 0.1 - 0.8
gen double x5 = mod(13 * _n, 19) * 0.1 - 0.9
gen double x6 = mod(17 * _n, 23) * 0.1 - 1.1
gen byte grp = mod(_n, 2)
gen byte grp3 = mod(_n, 3) + 1
gen str4 sgrp = "s" + string(grp3)
gen double dgrp = grp3 + 0.25
gen double g10 = grp * 10
gen byte s1 = mod(_n, 2) + 1
gen byte s2 = mod(floor((_n - 1) / 2), 2) + 1
gen byte sep = (_n > 32)
gen byte cat = cond(_n <= 15, 1, cond(_n <= 30, 2, 3))
gen double time = ceil(10 * exp(-0.4*x1 + 0.2*x2) * (0.3 + mod(13*_n, 11)/10))
gen byte died = mod(_n, 4) != 0
gen byte died_sep = died & (sep == 0)
gen byte died_cat = died & (cat != 3)
gen byte died_z = cond(grp3 == 3, 0, died)
gen double only_s3 = cond(grp3 == 3, x1, 0)
gen byte cl5 = mod(_n, 5) + 1
gen byte cl4 = mod(_n, 4) + 1
gen byte cl3 = mod(_n, 3) + 1
gen byte cl2 = mod(_n, 2) + 1
gen byte cl1 = 1
gen str5 scl3 = "c_" + string(cl3)
gen double dcl4 = cl4 + 0.375
"#;

fn rc_case(id: &str, fixture: &str, cmds: &[&str]) -> DiffCase {
    let mut script = format!("{fixture}\n");
    let mut keys = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        script.push_str(&format!("capture {cmd}\nscalar rc{i} = _rc\n"));
        keys.push(format!("scalar(rc{i})"));
    }
    script.push_str("* @OBSERVE\n");
    DiffCase::new(format!("fuzz_s2_{id}"), script).require_scalars(keys)
}

fn cox_full_bundle(id: &str, fixture: &str, cmds: &[&str]) -> DiffCase {
    DiffCase::workflow(format!("fuzz_s2_{id}"), packed_script(fixture, cmds))
        .require_scalars(strings(COX_REQUIRED))
        .optional_scalars(strings(COX_OPTIONAL))
        .require_matrices(["e(b)", "e(V)"])
        .optional_matrices(["e(V_modelbased)"])
        .require_sample(true)
        .tolerances(1e-7, 1e-6)
}

fn cox_v_and_identified_bundle(
    id: &str,
    fixture: &str,
    cmds: &[&str],
    required_scalars: &[&str],
    optional_identified: &[&str],
) -> DiffCase {
    let mut required = strings(COX_REQUIRED);
    for s in required_scalars {
        required.push(format!("scalar({s})"));
    }
    let mut optional = strings(COX_OPTIONAL);
    for s in optional_identified {
        optional.push(format!("scalar({s})"));
    }
    DiffCase::workflow(format!("fuzz_s2_{id}"), packed_script(fixture, cmds))
        .require_scalars(required)
        .optional_scalars(optional)
        .require_matrices(["e(V)"])
        .optional_matrices(["e(V_modelbased)"])
        .require_sample(true)
        .tolerances(1e-7, 1e-6)
}

// ---------------------------------------------------------------------------------------------
// stset validation & multi-record/option rules
// ---------------------------------------------------------------------------------------------

#[test]
fn s2_p1_1_stset_validation_return_codes() {
    run(&rc_case(
        "stset_validation_rc",
        STSET_FIXTURE,
        &[
            "stset",
            "stset, clear",
            "stset t, clear",
            "stset t, id(id)",
            "stset t, id(uid)",
            "stset t, id(sid)",
            "stset t, id(id) failure()",
            "stset t, id(id) exit(time 10)",
            "stset t, id(id) enter(time 0)",
            "stset t, id(id) origin(time 0)",
            "stset t, id(id) time0(t0)",
            "stset t, id(nonexist)",
            "stset t, id(nonexist) failure(d)",
            "stset t, id(id x) failure(d)",
            "stset t, failure(nonexist)",
            "stset t, failure(sid)",
            "stset t, failure(d x)",
            "stset t, failure(d==)",
            "stset t, failure(d==abc)",
            "stset stime, failure(d)",
            "stset stime, id(id)",
            "stset nonexist, failure(d)",
            "stset t x, failure(d)",
            "stset t in 1/10, failure(d)",
            "stset t, origin(0)",
            "stset t, enter(0)",
            "stset t, exit(0)",
            "stset t, origin(stime)",
            "stset t, enter(stime)",
            "stset t, exit(stime)",
            "stset t, origin(time stime)",
            "stset t, origin(nonexist)",
            "stset t, origin(time nonexist)",
            "stset t, origin(time)",
            "stset t, scale()",
            "stset t, scale(abc)",
            "stset t, failure(d) noshow show",
            "stset t [aw=w], failure(d)",
            "stset t, failure(d) time0(stime)",
            "stset t, failure(d) time0(nonexist)",
            "stset t, failure(d) time0(t0 x)",
            "stset t, id(id) failure(d)",
            "stset, clear",
            "stset, clear",
        ],
    ));
}

#[test]
fn s2_p1_1_stset_edge_options_and_multirecord() {
    let cmds: &[&str] = &[
        "stset t, id() failure() origin() enter() exit() time0()",
        "stset t, failure(d==1/2)",
        "stset t, failure(d=1)",
        "stset t, failure(d) origin(time .)",
        "stset t, failure(d) enter(time .)",
        "stset t, failure(d) scale(0)",
        "stset t, failure(d) scale(.)",
        "stset negt, failure(d) scale(-1)",
        "stset t if x > 2, id(sid) failure(d==1 2) origin(org) enter(ent) exit(ex) scale(2)",
        "stset t, id(id) failure(d==1) exit(time .)",
    ];
    run_bundle(
        &DiffCase::workflow(
            "fuzz_s2_stset_edge_options",
            packed_script(STSET_FIXTURE, cmds),
        )
        .require_scalars(strings(STSET_REQUIRED_KEYS))
        .optional_scalars(strings(STSET_OPTIONAL_KEYS))
        .compare_dataset(true)
        .tolerances(1e-9, 1e-9),
    );
}

// ---------------------------------------------------------------------------------------------
// stcox within-stratum collinearity
// ---------------------------------------------------------------------------------------------

#[test]
fn s2_p1_2_stcox_within_stratum_collinearity() {
    let full_cmds: &[&str] = &[
        "stset time, failure(died)\nstcox x1 i.grp x2, strata(grp)",
        "stset time, failure(died)\nstcox x1 i.grp x2, strata(grp) efron",
        "stset time, failure(died)\nstcox x1 i.grp x2, strata(grp) vce(robust)",
        "stset time, failure(died)\nstcox x1 i.grp x2, strata(grp) vce(cluster cl5) efron",
        "stset time, failure(died)\nstcox x1 i.s1#i.s2 x2, strata(s1 s2) efron vce(robust)",
        "stset time, failure(died_z)\nstcox x1 only_s3 x2, strata(grp3) vce(robust)",
        "stset time, failure(died)\nstcox grp, strata(grp)",
        "stset time, failure(died)\nstcox grp, strata(grp) vce(robust)",
    ];
    run_bundle(&cox_full_bundle(
        "strata_collinear_full",
        COX_FIXTURE,
        full_cmds,
    ));

    // Continuous within-stratum constant (`g10 = grp * 10`) across numeric/string/decimal strata:
    // Stata zeroes V[g10, g10] while allowing 1-ULP drift in the unidentified _b[g10]; verify
    // exact full e(V), e(V_modelbased), e(ll), e(chi2), e(df_m), e(rank), and identified _b[x1]/[x2].
    let const_cmds: &[&str] = &[
        "stset time, failure(died)\nstcox x1 g10 x2, strata(grp)\nscalar b_x1 = _b[x1]\nscalar b_x2 = _b[x2]",
        "stset time, failure(died)\nstcox x1 g10 x2, strata(grp) vce(robust)\nscalar b_x1 = _b[x1]\nscalar b_x2 = _b[x2]",
        "stset time, failure(died)\nstcox x1 g10 x2, strata(grp) efron vce(cluster cl5)\nscalar b_x1 = _b[x1]\nscalar b_x2 = _b[x2]",
        "stset time, failure(died)\ngen double z3 = grp3 * 10\nstcox x1 z3 x2, strata(sgrp) vce(robust)\nscalar b_x1 = _b[x1]\nscalar b_x2 = _b[x2]",
        "stset time, failure(died)\ngen double z3 = grp3 * 10\nstcox x1 z3 x2, strata(dgrp) efron\nscalar b_x1 = _b[x1]\nscalar b_x2 = _b[x2]",
    ];
    run_bundle(&cox_v_and_identified_bundle(
        "strata_collinear_const",
        COX_FIXTURE,
        const_cmds,
        &["b_x1", "b_x2"],
        &[],
    ));
}

// ---------------------------------------------------------------------------------------------
// stcox monotone likelihood / zero-event levels / flat Hessians
// ---------------------------------------------------------------------------------------------

#[test]
fn s2_p1_3_stcox_monotone_and_flat_hessian() {
    let mono_cmds: &[&str] = &[
        "stset time, failure(died_sep)\nstcox x1 sep\nscalar b_x1 = _b[x1]",
        "stset time, failure(died_sep)\nstcox x1 sep, vce(robust)\nscalar b_x1 = _b[x1]",
        "stset time, failure(died_sep)\nstcox x1 sep, vce(cluster cl5)\nscalar b_x1 = _b[x1]",
        "stset time, failure(died_sep)\nstcox x1 sep, strata(grp) efron\nscalar b_x1 = _b[x1]",
        "stset time, failure(died_cat)\nstcox x1 i.cat\nscalar b_x1 = _b[x1]\nscalar b_c2 = _b[2.cat]",
        "stset time, failure(died_cat)\nstcox x1 i.cat, efron\nscalar b_x1 = _b[x1]\nscalar b_c2 = _b[2.cat]",
        "stset time, failure(died_cat)\nstcox x1 i.cat, vce(robust)\nscalar b_x1 = _b[x1]\nscalar b_c2 = _b[2.cat]",
    ];
    run_bundle(&cox_v_and_identified_bundle(
        "monotone_identified",
        COX_FIXTURE,
        mono_cmds,
        &["b_x1"],
        &["b_c2"],
    ));

    // Zero failures & covariate outside all risk sets: full exact parity on e(b) and e(V)!
    let flat_full_cmds: &[&str] = &[
        "gen byte d0 = 0\nstset time, failure(d0)\nstcox x1 x2",
        "gen byte d0 = 0\nstset time, failure(d0)\nstcox x1 x2, vce(robust)",
        "gen double t_early = cond(sep == 1, 1, 10 + _n)\ngen byte d_early = (sep == 0) & (mod(_n, 3) != 0)\nstset t_early, failure(d_early)\nstcox x1 sep",
        "gen double t_early = cond(sep == 1, 1, 10 + _n)\ngen byte d_early = (sep == 0) & (mod(_n, 3) != 0)\nstset t_early, failure(d_early)\nstcox x1 sep, vce(robust)",
    ];
    run_bundle(&cox_full_bundle(
        "flat_hessian_full",
        COX_FIXTURE,
        flat_full_cmds,
    ));
}

#[test]
fn s2_p1_3_rustata_monotone_invariants_never_negative_variance_or_rc430() {
    let cases: &[(&str, &str)] = &[
        (
            "positive_separation",
            "gen double tpos = cond(sep == 1, _n - 32, 20 + _n)\ngen byte dpos = 1\nstset tpos, failure(dpos)\nstcox x1 sep, efron vce(robust)",
        ),
        (
            "negative_separation_stratified",
            "stset time, failure(died_sep)\nstcox x1 x2 sep, strata(grp) vce(robust)",
        ),
        (
            "two_separated_factor_levels",
            "gen byte cat4 = mod(_n, 4) + 1\ngen byte d4 = died & (cat4 <= 2)\nstset time, failure(d4)\nstcox x1 i.cat4, strata(grp) efron vce(cluster cl5)",
        ),
        (
            "combined_stratum_col_monotone_cluster",
            "stset time, failure(died_sep)\nstcox x1 x2 x3 x4 i.grp sep, strata(grp) efron vce(cluster cl3)",
        ),
    ];
    for &(label, body) in cases {
        let mut session = StataSession::new(".");
        let script = format!("{COX_FIXTURE}\n{body}\n");
        let res = session
            .run_script(&script)
            .unwrap_or_else(|e| panic!("{label} failed: {e}"));
        assert_eq!(res.rc, 0, "{label}: expected rc=0, got {}", res.rc);
        let conv = match session.e_returns().get_scalar("converged") {
            Some(rustata_kernel::session::StataScalar::Float(v)) => *v,
            _ => 0.0,
        };
        assert_eq!(conv, 1.0, "{label}: expected converged=1");
        let v = session
            .e_returns()
            .get_matrix("V")
            .unwrap_or_else(|| panic!("{label}: missing e(V)"));
        for j in 0..v.rows {
            let cell = v.values[j * v.cols + j];
            match cell {
                MatrixCell::Finite(val) => {
                    assert!(
                        val >= 0.0,
                        "{label}: negative diagonal variance V[{j},{j}] = {val}"
                    );
                    assert!(val < 1e12, "{label}: variance blow-up V[{j},{j}] = {val}");
                }
                MatrixCell::Missing(_) => panic!("{label}: missing V[{j},{j}]"),
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// stcox rank-deficient clustered VCE Wald e(chi2) / e(df_m) / e(rank)
// ---------------------------------------------------------------------------------------------

#[test]
fn s2_p1_4_stcox_rank_deficient_cluster_wald() {
    let cmds: &[&str] = &[
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, vce(cluster cl5)",
        "stset time, failure(died)\nstcox x6 x5 x4 x3 x2 x1, vce(cluster cl5)",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, vce(cluster cl4)",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, vce(cluster cl3)",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, vce(cluster cl2)",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, vce(cluster cl1)",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, efron vce(cluster cl5)",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, strata(grp) vce(cluster cl5)",
        "stset time, failure(died)\nstcox x1 x2 x3 i.grp3, vce(cluster scl3) efron",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5, vce(cluster dcl4)",
        "gen int sid4 = mod(_n, 4) + 1\ngen int _ord = _n\nbysort sid4 (_ord): gen double t_id = _n * 2\ngen byte d_id = mod(_n, 3) == 0\nstset t_id, id(sid4) failure(d_id) exit(time .)\nstcox x1 x2 x3 x4 x5, vce(robust) efron",
    ];
    run_bundle(&cox_full_bundle("cluster_rank_def", COX_FIXTURE, cmds));
}

#[test]
fn s2_predict_after_hardened_stcox_fits() {
    let cmds: Vec<String> = [
        "stset time, failure(died)\nstcox x1 i.grp x2, strata(grp) efron vce(robust)",
        "stset time, failure(died)\nstcox x1 x2 x3 x4 x5 x6, vce(cluster cl5) nohr",
    ]
    .iter()
    .map(|cmd| {
        format!(
            "{cmd}\npredict double phr, hr\npredict double pxb, xb\n\
             predict double pse, stdp\npredict double pch, basechazard\n\
             predict double pbs, basesurv"
        )
    })
    .collect();
    let refs: Vec<&str> = cmds.iter().map(String::as_str).collect();
    run_bundle(
        &DiffCase::workflow("fuzz_s2_predict_stcox", packed_script(COX_FIXTURE, &refs))
            .require_matrices(["e(b)", "e(V)"])
            .compare_dataset(true)
            .tolerances(1e-7, 1e-6),
    );
}
