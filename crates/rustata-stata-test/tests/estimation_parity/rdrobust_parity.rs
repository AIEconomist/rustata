//! Differential parity for the clean-room native `rdrobust`, `rdbwselect` and `rdplot`.
//!
//! Reference oracle: the SSC/GitHub `rdrobust` package, `Distribution-Date: 20261207`
//! (net-installed 2026-12-09 into a private `PLUS` tree), run as a black box under
//! StataNow/SE 19.5. Only returned scalars, matrices, macros, return codes, `e(sample)` and
//! generated variables are compared.
//!
//! Live runs stage the package from `$HOME/ado/plus` (see
//! [`rustata_stata_test::driver::host_reference_plus_dir`]). When that tree does not hold a
//! verified `rdrobust` install, the private reference install under
//! `$RUSTATA_RDROBUST_REFERENCE_HOME` (default `$HOME/.cache/rustata-wave2-ado/rdrobust`) is
//! used instead; live mode fails closed when no verified reference install is present (never
//! falling back silently to goldens).
//!
//! All data are generated in-script from `set seed` draws, so no fixture file is staged.

use std::env;
use std::path::PathBuf;
use std::sync::OnceLock;

use rustata_stata_test::driver::host_reference_plus_dir;
use rustata_stata_test::{
    DiffCase, ENV_STATA_MODE, ExecutionMode, GoldenStore, run_case_from_env, scalar_key,
    verify_tracked_package,
};

const REFERENCE_HOME_ENV: &str = "RUSTATA_RDROBUST_REFERENCE_HOME";
const REFERENCE_HOME_DEFAULT: &str = ".cache/rustata-wave2-ado/rdrobust";

/// Head Start-style design (Ludwig-Miller): county poverty rate with the 59.1968 cutoff.
const HEADSTART: &str = r#"
clear
set seed 19
set obs 1500
gen double x = 15 + 70*runiform()
gen double z1 = rnormal()
gen double z2 = runiform()
gen double z3 = (runiform() < 0.3)
gen double y = 4 - 0.04*(x-59.1968) + 0.0006*(x-59.1968)^2 - 1.5*(x>=59.1968) + 0.5*z1 + 0.8*z2 + 0.3*z3 + rnormal()*1.5
gen double t = (runiform() < 0.15 + 0.6*(x>=59.1968))
gen int g = ceil(runiform()*60)
gen double xr = round(x, 0.5)
gen int fw = 1 + floor(runiform()*3)
"#;

/// Centred design on [-1, 1] used by the error-code sweep.
const CENTRED: &str = r#"
clear
set seed 12345
set obs 1000
gen double x = runiform()*2 - 1
gen double z1 = rnormal()
gen double z2 = runiform()
gen double y = 0.5 + 1.2*x - 0.8*x^2 + 0.3*(x>=0) + 0.4*z1 + 0.2*z2 + rnormal()*0.5
gen double t = (runiform() < 0.2 + 0.6*(x>=0))
gen int g = ceil(runiform()*40)
gen str5 ys = "a"
gen double wneg = -1
"#;

const RD_SCALARS: &[&str] = &[
    "N",
    "N_l",
    "N_r",
    "N_h_l",
    "N_h_r",
    "N_b_l",
    "N_b_r",
    "c",
    "p",
    "q",
    "h_l",
    "h_r",
    "b_l",
    "b_r",
    "tau_cl",
    "tau_cl_l",
    "tau_cl_r",
    "tau_bc",
    "tau_bc_l",
    "tau_bc_r",
    "pv_rb",
    "pv_bc",
    "pv_cl",
    "ci_r_rb",
    "ci_l_rb",
    "ci_r_cl",
    "ci_l_cl",
    "level",
    "se_tau_rb",
    "se_tau_cl",
    "bias_r",
    "bias_l",
];
const RD_FUZZY_SCALARS: &[&str] = &[
    "tau_T_bc_r",
    "tau_T_bc_l",
    "tau_T_cl_r",
    "tau_T_cl_l",
    "se_tau_T_rb",
    "se_tau_T_cl",
    "tau_T_bc",
    "tau_T_cl",
];
const RD_MACROS: &[&str] = &[
    "cmd",
    "cmdline",
    "title",
    "depvar",
    "runningvar",
    "vce_type",
    "vce_select",
    "bwselect",
    "kernel",
    "ci_rb",
    "properties",
    "precision",
];
const RD_MATRICES: &[&str] = &[
    "b",
    "V",
    "ci",
    "V_rb_r",
    "V_rb_l",
    "V_cl_r",
    "V_cl_l",
    "beta_Y_p_l",
    "beta_Y_p_r",
    "bws",
];

/// Every `rdbwselect, all` scalar.
const BW_ALL_SCALARS: &[&str] = &[
    "h_mserd",
    "b_mserd",
    "h_msesum",
    "b_msesum",
    "h_msetwo_l",
    "h_msetwo_r",
    "b_msetwo_l",
    "b_msetwo_r",
    "h_msecomb1",
    "b_msecomb1",
    "h_msecomb2_l",
    "h_msecomb2_r",
    "b_msecomb2_l",
    "b_msecomb2_r",
    "h_cerrd",
    "b_cerrd",
    "h_cersum",
    "b_cersum",
    "h_certwo_l",
    "h_certwo_r",
    "b_certwo_l",
    "b_certwo_r",
    "h_cercomb1",
    "b_cercomb1",
    "h_cercomb2_l",
    "h_cercomb2_r",
    "b_cercomb2_l",
    "b_cercomb2_r",
];

const RDPLOT_SCALARS: &[&str] = &[
    "N", "N_l", "N_r", "N_h_l", "N_h_r", "c", "p", "J_star_l", "J_star_r",
];
const RDPLOT_MACROS: &[&str] = &[
    "eq_r",
    "eq_l",
    "precision",
    "cmd",
    "title",
    "cmdline",
    "runningvar",
    "depvar",
    "binselect",
];

fn e_keys(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::e(n)).collect()
}

fn user_scalars(prefix: &str, count: usize) -> Vec<String> {
    (1..=count)
        .map(|i| scalar_key::scalar(&format!("{prefix}{i}")))
        .collect()
}

#[derive(Debug)]
enum RdrobustReference {
    Ready(PathBuf),
    Absent(String),
    ExplicitInvalid(String),
}

/// Resolves the `rdrobust` reference `ado/plus` directory once without mutating process `HOME`.
fn reference_state() -> &'static RdrobustReference {
    static STATE: OnceLock<RdrobustReference> = OnceLock::new();
    STATE.get_or_init(|| {
        if let Some(explicit) = env::var_os(REFERENCE_HOME_ENV) {
            if explicit.is_empty() {
                return RdrobustReference::ExplicitInvalid(format!(
                    "{REFERENCE_HOME_ENV} is set but empty (fail closed)"
                ));
            }
            let home = PathBuf::from(explicit);
            let plus = home.join("ado").join("plus");
            return match verify_tracked_package(&plus, "rdrobust") {
                Ok(()) => RdrobustReference::Ready(plus),
                Err(why) => RdrobustReference::ExplicitInvalid(format!(
                    "{REFERENCE_HOME_ENV}={} is not a complete rdrobust install: ado/plus {why} (fail closed)",
                    home.display()
                )),
            };
        }
        if let Some(plus) = host_reference_plus_dir()
            && verify_tracked_package(&plus, "rdrobust").is_ok()
        {
            return RdrobustReference::Ready(plus);
        }
        let Some(home) = env::var_os("HOME").filter(|h| !h.is_empty()) else {
            return RdrobustReference::Absent(format!(
                "HOME is unset and {REFERENCE_HOME_ENV} is not set"
            ));
        };
        let default_home = PathBuf::from(home).join(REFERENCE_HOME_DEFAULT);
        let plus = default_home.join("ado").join("plus");
        match verify_tracked_package(&plus, "rdrobust") {
            Ok(()) => RdrobustReference::Ready(plus),
            Err(why) => RdrobustReference::Absent(format!(
                "default rdrobust reference install {} {why} (set {REFERENCE_HOME_ENV})",
                default_home.display()
            )),
        }
    })
}

fn run(case: DiffCase) {
    let mut case = case.with_reference_ssc_packages(["rdrobust"]);
    let store = GoldenStore::workspace_default();
    let reference = reference_state();
    if let RdrobustReference::ExplicitInvalid(why) = reference {
        panic!("{}: {why}", case.case_id);
    }
    let mode = ExecutionMode::from_env()
        .unwrap_or_else(|err| panic!("{}: invalid {ENV_STATA_MODE}: {err}", case.case_id));
    if mode == ExecutionMode::Live {
        match reference {
            RdrobustReference::Ready(plus) => {
                case = case.with_reference_plus_dir(plus.clone());
            }
            RdrobustReference::Absent(why) => {
                panic!(
                    "{}: {ENV_STATA_MODE}=live requires a complete rdrobust reference install, \
                     but {why} (fail closed; never silently falls back to goldens)",
                    case.case_id
                );
            }
            RdrobustReference::ExplicitInvalid(_) => unreachable!("checked above"),
        }
    }
    if let Err(err) = run_case_from_env(&case, &store) {
        panic!("{} failed: {err}", case.case_id);
    }
}

/// One `rdrobust` call with its complete `e()` footprint and `e(sample)`.
fn rdrobust_case(id: &str, preamble: &str, cmd: &str, extra: &[&str], matrices: &[&str]) {
    let script = format!("{HEADSTART}{preamble}\n{cmd}\n* @OBSERVE\n");
    let mut scalars = e_keys(RD_SCALARS);
    scalars.extend(e_keys(RD_MACROS));
    scalars.extend(e_keys(extra));
    let mut mats = e_keys(RD_MATRICES);
    mats.extend(e_keys(matrices));
    run(DiffCase::new(id, script)
        .require_scalars(scalars)
        .require_matrices(mats)
        .require_sample(true)
        .tolerances(1e-8, 1e-6));
}

#[test]
fn rdrobust_headstart_slot19_specs() {
    let covs: &[&str] = &["covs"];
    let coef_covs: &[&str] = &["coef_covs"];
    let specs: &[(&str, &str, &[&str], &[&str])] = &[
        (
            "rdrobust_headstart_default",
            "rdrobust y x, c(59.1968)",
            &[],
            &[],
        ),
        (
            "rdrobust_headstart_covs",
            "rdrobust y x, c(59.1968) covs(z1 z2 z3)",
            covs,
            coef_covs,
        ),
        (
            "rdrobust_headstart_h9",
            "rdrobust y x, c(59.1968) h(9)",
            &[],
            &[],
        ),
        (
            "rdrobust_headstart_h9_b18",
            "rdrobust y x, c(59.1968) h(9) b(18)",
            &[],
            &[],
        ),
        (
            "rdrobust_headstart_rho1",
            "rdrobust y x, c(59.1968) rho(1)",
            &[],
            &[],
        ),
        (
            "rdrobust_headstart_covs_rho1",
            "rdrobust y x, c(59.1968) covs(z1 z2 z3) rho(1)",
            covs,
            coef_covs,
        ),
    ];
    for &(id, cmd, extra, mats) in specs {
        rdrobust_case(id, "", cmd, extra, mats);
    }
}

#[test]
fn rdrobust_fuzzy_cluster_covs_sample() {
    let mut extra: Vec<&str> = RD_FUZZY_SCALARS.to_vec();
    extra.extend(["n_clust", "clustvar", "covs"]);
    rdrobust_case(
        "rdrobust_fuzzy_cluster_covs_sample",
        "replace y = . in 1/7\nreplace z1 = . in 20/22",
        "rdrobust y x if z2 > 0.1, c(59.1968) fuzzy(t) covs(z1 z3) vce(cluster g)",
        &extra,
        &["coef_covs", "beta_T_p_l", "beta_T_p_r"],
    );
}

/// Run each `rdrobust` spec in turn, copying its key results into `r<i>` (numbers),
/// `m<i>` (macros), `f<i>` (fuzzy first stage) and `k<i>` (covariate coefficients).
fn rdrobust_grid(id: &str, specs: &[&str]) {
    let mut script = String::from(HEADSTART);
    let mut matrices = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        let i = i + 1;
        script.push_str(&format!(
            "quietly rdrobust {spec}\n\
             matrix r{i} = (e(N_h_l), e(N_h_r), e(N_b_l), e(N_b_r), e(h_l), e(h_r), e(b_l), e(b_r), e(tau_cl), e(tau_bc), e(se_tau_cl), e(se_tau_rb), e(bias_l), e(bias_r), e(pv_rb), e(ci_l_rb), e(ci_r_rb))\n\
             scalar m{i} = \"`e(bwselect)'|`e(vce_type)'|`e(kernel)'|`e(title)'|`e(ci_rb)'\"\n"
        ));
        matrices.push(format!("r{i}"));
        if spec.contains("fuzzy(") {
            script.push_str(&format!(
                "matrix f{i} = (e(tau_T_cl), e(tau_T_bc), e(se_tau_T_cl), e(se_tau_T_rb), e(tau_T_cl_l), e(tau_T_cl_r))\n"
            ));
            matrices.push(format!("f{i}"));
        }
        if spec.contains("covs(") {
            script.push_str(&format!("matrix k{i} = e(coef_covs)\n"));
            matrices.push(format!("k{i}"));
        }
    }
    script.push_str("* @OBSERVE\n");
    run(DiffCase::new(id, script)
        .require_scalars(user_scalars("m", specs.len()))
        .require_matrices(matrices)
        .tolerances(1e-8, 1e-6)
        .timeout_secs(600));
}

#[test]
fn rdrobust_kernel_order_vce_grid() {
    rdrobust_grid(
        "rdrobust_kernel_order_vce_grid",
        &[
            "y x, c(59.1968) kernel(epanechnikov)",
            "y x, c(59.1968) kernel(uniform)",
            "y x, c(59.1968) p(2)",
            "y x, c(59.1968) p(2) q(4)",
            "y x, c(59.1968) p(0)",
            "y x, c(59.1968) deriv(1)",
            "y x, c(59.1968) deriv(1) p(2)",
            "y x, c(59.1968) vce(hc0)",
            "y x, c(59.1968) vce(hc1)",
            "y x, c(59.1968) vce(hc2)",
            "y x, c(59.1968) vce(hc3)",
            "y x, c(59.1968) vce(nn 5)",
            "y x, c(59.1968) vce(cluster g)",
            "y x, c(59.1968) vce(nncluster g)",
            "y x, c(59.1968) vce(hc1) covs(z1 z2)",
            "y x, c(59.1968) level(90) scalepar(2)",
            "y x, c(59.1968) h(5 8) b(10 12)",
            "y x, c(59.1968) h(9) rho(0.5)",
            "y x if z3 == 0, c(59.1968) kernel(uniform) vce(hc2)",
            "y x in 1/1200, c(59.1968)",
        ],
    );
}

#[test]
fn rdrobust_bwselect_grid() {
    rdrobust_grid(
        "rdrobust_bwselect_grid",
        &[
            "y x, c(59.1968) bwselect(msetwo)",
            "y x, c(59.1968) bwselect(msesum)",
            "y x, c(59.1968) bwselect(msecomb1)",
            "y x, c(59.1968) bwselect(msecomb2)",
            "y x, c(59.1968) bwselect(cerrd)",
            "y x, c(59.1968) bwselect(cersum)",
            "y x, c(59.1968) bwselect(certwo)",
            "y x, c(59.1968) bwselect(cercomb1)",
            "y x, c(59.1968) bwselect(cercomb2)",
            "y x, c(59.1968) bwselect(cerrd) vce(cluster g)",
            "y x, c(59.1968) weights(fw)",
            "y x, c(59.1968) stdvars(on)",
            "y x, c(59.1968) bwrestrict(off)",
            "y x, c(59.1968) bwcheck(50)",
            "y x, c(59.1968) scaleregul(0)",
            "y x, c(59.1968) covs(z1 z2 z3) bwselect(msetwo) kernel(epanechnikov)",
        ],
    );
}

#[test]
fn rdrobust_fuzzy_grid() {
    rdrobust_grid(
        "rdrobust_fuzzy_grid",
        &[
            "y x, c(59.1968) fuzzy(t)",
            "y x, c(59.1968) fuzzy(t sharpbw)",
            "y x, c(59.1968) fuzzy(t) covs(z1 z2)",
            "y x, c(59.1968) fuzzy(t) vce(hc2)",
            "y x, c(59.1968) fuzzy(t) kernel(uniform) bwselect(certwo)",
            "y x, c(59.1968) fuzzy(t) h(10)",
            "y x, c(59.1968) fuzzy(t) vce(nncluster g) covs(z3)",
        ],
    );
}

#[test]
fn rdrobust_mass_points_grid() {
    rdrobust_grid(
        "rdrobust_mass_points_grid",
        &[
            "y xr, c(59.1968)",
            "y xr, c(59.1968) masspoints(off)",
            "y xr, c(59.1968) masspoints(check)",
            "y xr, c(59.1968) bwcheck(30)",
            "y xr, c(59.1968) bwselect(certwo) vce(hc3)",
            "y xr, c(59.1968) vce(cluster g) covs(z1)",
            "y xr, c(59.5)",
            "y xr, c(59.1968) fuzzy(t)",
        ],
    );
}

#[test]
fn rdrobust_rdbwselect_all_full() {
    let script = format!("{HEADSTART}\nrdbwselect y x, c(59.1968) all\n* @OBSERVE\n");
    let mut scalars = e_keys(&["N", "N_l", "N_r", "c", "p", "q"]);
    scalars.extend(e_keys(BW_ALL_SCALARS));
    scalars.extend(e_keys(&[
        "cmd",
        "cmdline",
        "title",
        "depvar",
        "runningvar",
        "vce_type",
        "vce_select",
        "kernel",
        "precision",
    ]));
    run(DiffCase::new("rdrobust_rdbwselect_all_full", script)
        .require_scalars(scalars)
        .require_matrices(e_keys(&["mat_h", "mat_b"]))
        .tolerances(1e-8, 1e-6));
}

#[test]
fn rdrobust_rdbwselect_single_full() {
    let script = format!(
        "{HEADSTART}\nrdbwselect y x, c(59.1968) bwselect(msetwo) covs(z1 z2) vce(hc1)\n* @OBSERVE\n"
    );
    let mut scalars = e_keys(&["N", "N_l", "N_r", "c", "p", "q"]);
    scalars.extend(e_keys(&[
        "h_msetwo_l",
        "h_msetwo_r",
        "b_msetwo_l",
        "b_msetwo_r",
    ]));
    scalars.extend(e_keys(&[
        "cmd",
        "cmdline",
        "title",
        "depvar",
        "runningvar",
        "vce_type",
        "vce_select",
        "kernel",
        "precision",
        "bwselect",
        "covs",
    ]));
    run(DiffCase::new("rdrobust_rdbwselect_single_full", script)
        .require_scalars(scalars)
        .require_matrices(e_keys(&["mat_h", "mat_b"]))
        .tolerances(1e-8, 1e-6));
}

#[test]
fn rdrobust_rdbwselect_all_grid() {
    let specs = [
        "y x, c(59.1968) all covs(z1 z2 z3)",
        "y x, c(59.1968) all fuzzy(t)",
        "y x, c(59.1968) all vce(hc3)",
        "y x, c(59.1968) all vce(cluster g)",
        "y x, c(59.1968) all kernel(uniform)",
        "y x, c(59.1968) all kernel(epanechnikov) p(2)",
        "y x, c(59.1968) all weights(fw)",
        "y xr, c(59.1968) all",
        "y xr, c(59.1968) all masspoints(off) vce(nn 4)",
        "y x if z3 == 1, c(59.1968) all",
    ];
    let row = BW_ALL_SCALARS
        .iter()
        .map(|s| format!("e({s})"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut script = String::from(HEADSTART);
    for (i, spec) in specs.iter().enumerate() {
        let i = i + 1;
        script.push_str(&format!(
            "quietly rdbwselect {spec}\nmatrix w{i} = ({row})\nmatrix n{i} = (e(N), e(N_l), e(N_r))\n"
        ));
    }
    script.push_str("quietly rdbwselect y x, c(59.1968) bwselect(cercomb2) vce(hc2)\n");
    script.push_str(
        "matrix s1 = (e(h_cercomb2_l), e(h_cercomb2_r), e(b_cercomb2_l), e(b_cercomb2_r))\n",
    );
    script.push_str("quietly rdbwselect y x, c(59.1968) bwselect(cersum) fuzzy(t sharpbw)\n");
    script.push_str("matrix s2 = (e(h_cersum), e(b_cersum))\nmatrix s3 = e(mat_h)\n");
    script.push_str("* @OBSERVE\n");
    let mut matrices: Vec<String> = (1..=specs.len())
        .flat_map(|i| [format!("w{i}"), format!("n{i}")])
        .collect();
    matrices.extend(["s1".to_string(), "s2".to_string(), "s3".to_string()]);
    run(DiffCase::new("rdrobust_rdbwselect_all_grid", script)
        .require_matrices(matrices)
        .tolerances(1e-8, 1e-6)
        .timeout_secs(600));
}

/// One `rdplot` call with its complete `e()` footprint and its generated variables: the
/// per-observation fit `rdplot_hat_y` is summarised over every observation, and the compared
/// dataset keeps one row per bin (every bin-level variable plus the fit at the bin's first `x`).
fn rdplot_case(id: &str, opts: &str, covs: bool, abs_tol: f64) {
    let script = format!(
        r#"{HEADSTART}
rdplot y x, c(59.1968) genvars hide {opts}
quietly summarize rdplot_hat_y
scalar hat_sum = r(sum)
scalar hat_min = r(min)
scalar hat_max = r(max)
scalar hat_n = r(N)
keep x rdplot_*
sort rdplot_id x
by rdplot_id: keep if _n == 1
* @OBSERVE
"#
    );
    let mut scalars = e_keys(RDPLOT_SCALARS);
    scalars.extend(e_keys(RDPLOT_MACROS));
    scalars.extend(["hat_sum", "hat_min", "hat_max", "hat_n"].map(scalar_key::scalar));
    let mut matrices = e_keys(&["coef_l", "coef_r"]);
    if covs {
        matrices.push(scalar_key::e("coef_covs"));
    }
    run(DiffCase::new(id, script)
        .require_scalars(scalars)
        .require_matrices(matrices)
        .compare_dataset(true)
        .tolerances(abs_tol, 1e-6));
}

#[test]
fn rdrobust_rdplot_binselect_genvars() {
    let specs = [
        ("rdrobust_rdplot_es", "binselect(es)"),
        ("rdrobust_rdplot_espr", "binselect(espr)"),
        ("rdrobust_rdplot_esmv", "binselect(esmv)"),
        ("rdrobust_rdplot_esmvpr", "binselect(esmvpr)"),
        ("rdrobust_rdplot_qs", "binselect(qs)"),
        ("rdrobust_rdplot_qspr", "binselect(qspr)"),
        ("rdrobust_rdplot_qsmv", "binselect(qsmv)"),
        ("rdrobust_rdplot_qsmvpr", "binselect(qsmvpr)"),
    ];
    for (id, opts) in specs {
        rdplot_case(id, opts, false, 1e-8);
    }
}

#[test]
fn rdrobust_rdplot_options_genvars() {
    rdplot_case(
        "rdrobust_rdplot_nbins_ci_p2",
        "nbins(15 12) ci(90) p(2)",
        false,
        1e-8,
    );
    rdplot_case("rdrobust_rdplot_covs_ci", "covs(z1 z2) ci(95)", true, 1e-8);
    rdplot_case(
        "rdrobust_rdplot_scale_support_weights",
        "binselect(qs) scale(2 3) support(10 90) weights(fw)",
        false,
        1e-8,
    );
    // The triangular-kernel polynomial fit is an ill-conditioned weighted solve: the reference
    // and the native port agree to ~1e-7 relative in the coefficients.
    rdplot_case(
        "rdrobust_rdplot_triangular_h",
        "kernel(triangular) h(12 15) p(2) nbins(10 10)",
        false,
        1e-5,
    );
}

#[test]
fn rdrobust_rdplot_graph_and_sample() {
    // Without `hide` the plot is drawn; `rdplot` and `rdbwselect` leave `e(sample)` unset.
    let script = format!(
        r#"{HEADSTART}
rdplot y x, c(59.1968) nbins(10 10) graph_options(title("Head Start"))
matrix cl = e(coef_l)
matrix cr = e(coef_r)
scalar j1 = e(J_star_l) + 100*e(J_star_r)
quietly count if e(sample)
scalar s1 = r(N)
quietly rdbwselect y x, c(59.1968)
quietly count if e(sample)
scalar s2 = r(N)
quietly rdrobust y x, c(59.1968)
quietly count if e(sample)
scalar s3 = r(N)
* @OBSERVE
"#
    );
    run(DiffCase::new("rdrobust_rdplot_graph_and_sample", script)
        .require_scalars(
            user_scalars("s", 3)
                .into_iter()
                .chain([scalar_key::scalar("j1")]),
        )
        .require_matrices(["cl", "cr"])
        .tolerances(1e-8, 1e-6));
}

#[test]
fn rdrobust_error_return_codes() {
    let cmds = [
        "rdrobust y",
        "rdrobust y x z1",
        "rdrobust y x, c(5)",
        "rdrobust y x, c(-1.5)",
        "rdrobust y x, p(-1)",
        "rdrobust y x, deriv(3) p(1)",
        "rdrobust y x, deriv(2)",
        "rdrobust y x, q(1) p(1)",
        "rdrobust y x, q(1) p(2)",
        "rdrobust y x, kernel(foo)",
        "rdrobust y x, vce(foo)",
        "rdrobust y x, h(-1)",
        "rdrobust y x, h(0)",
        "rdrobust y x, level(120)",
        "rdrobust y x, level(5)",
        "rdrobust y x, bwselect(foo)",
        "rdrobust y x if x < 0",
        "rdrobust ys x",
        "rdrobust y ys",
        "rdrobust y x, masspoints(foo)",
        "rdrobust y x, fuzzy(t foo)",
        "rdrobust y nonexist",
        "rdrobust y x, covs(z1 nonexist)",
        "rdrobust y x, weights(wneg)",
        "rdrobust y x, h(0.3) b(0.5) rho(2)",
        "rdrobust y x, h(0.005)",
        "rdrobust y x, vce(nn 0)",
        "rdrobust y x, vce(cluster)",
        "rdrobust y x, vce(hc0 g)",
        "rdrobust y x, scaleregul(-1)",
        "rdrobust y x, rho(0)",
        "rdrobust y x, b(0.3)",
        "rdrobust y x, h(0.3 0.4 0.5)",
        "rdrobust y x, kernel(TRI)",
        "rdrobust y x, vce(NN)",
        "rdrobust y x, bwselect(MSERD)",
        "rdrobust y x, p(1.5)",
        "rdrobust y x in 1/20",
        "rdrobust y x in 1/8",
        "rdrobust y x, covs_drop(foo)",
        "rdrobust y x, stdvars(foo)",
        "rdrobust y x, nochecks",
        "rdrobust y x, detail",
        "rdbwselect y x, bwselect(foo)",
        "rdbwselect y",
        "rdbwselect y x, h(0.3)",
        "rdplot y x, binselect(foo) hide",
        "rdplot y x, nbins(-1) hide",
        "rdplot y x, nbins(0) hide",
        "rdplot y x, p(-1) hide",
        "rdplot y x, c(5) hide",
        "rdplot y",
        "rdplot y x, ci(120) hide",
        "rdplot y x, scale(0) hide",
        "rdplot y x, kernel(foo) hide",
        "rdplot y x, covs_eval(foo) hide",
        "rdplot y x, support(0.5 0.6) hide",
        "rdplot y x, genvars hide",
        "rdplot y x, genvars hide",
    ];
    let mut script = String::from(CENTRED);
    for (i, cmd) in cmds.iter().enumerate() {
        script.push_str(&format!("capture {cmd}\nscalar rc{} = _rc\n", i + 1));
    }
    script.push_str("capture scalar done = 1\n* @OBSERVE\n");
    run(DiffCase::new("rdrobust_error_return_codes", script)
        .require_scalars(user_scalars("rc", cmds.len()))
        .timeout_secs(600));
}
