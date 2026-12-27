//! `MataHost` kernel bridge and source-backed library registry: differential
//! coverage against StataNow/SE 19.5:
//!
//! 1. paths: `pathjoin()` and `dir()` over a scratch directory tree;
//! 2. the data bridge: `_st_data()`, `_st_sdata()`, `_st_store()`, `_st_sstore()`;
//! 3. `st_macroexpand()`, `st_tsrevar()`/`_st_tsrevar()`, and `st_rclear()`/`st_eclear()`/
//!    `st_sclear()`;
//! 4. dataset mutation (`st_dropvar()`, `st_keepvar()`, `st_dropobsin()`/`st_dropobsif()`,
//!    `st_keepobsin()`, `st_varrename()`) and their return codes, plus `st_updata()`;
//! 5. timers shared between Mata (`timer_on()`/`timer_value()`) and the `timer` command;
//! 6. `mata mosave` and `mata mlib create/add/index` with autoloading after `mata clear` and
//!    `mata drop`, including libraries found through a project-local `adopath +` directory.
//!
//! Every script is a black-box probe that observes only scalars, matrices, and return codes.
//! Stata writes its own compiled `.mo`/`.mlib` files into the case's scratch directory; they
//! are never read back, and no StataCorp source is read or embedded.

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

/// Serializes the runs of a live Stata in this module.
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

// =============================================================================================
// 1. Paths
// =============================================================================================

#[test]
fn mata_host_v2_paths_and_dir() {
    let _guard = engine_lock();
    let script = r##"
clear all
mkdir hv_sub
mkdir hv_sub/zdir
file open fh using "hv_sub/b.txt", write replace
file write fh "x" _n
file close fh
file open fh using "hv_sub/a.txt", write replace
file write fh "x" _n
file close fh
file open fh using "hv_sub/c d.txt", write replace
file write fh "x" _n
file close fh
file open fh using "hv_sub/.hidden", write replace
file write fh "x" _n
file close fh
mata:
string scalar hv_join(string matrix v)
{
    string scalar s
    real scalar i
    s = strofreal(rows(v)) + "x" + strofreal(cols(v)) + ":"
    for (i = 1; i <= rows(v); i++) s = s + "|" + v[i, 1]
    return(s)
}
st_strscalar("pj_plain", pathjoin("a", "b"))
st_strscalar("pj_trail", pathjoin("a/", "b"))
st_strscalar("pj_lead", pathjoin("a", "/b"))
st_strscalar("pj_both", pathjoin("a/", "/b"))
st_strscalar("pj_double", pathjoin("a", "//b"))
st_strscalar("pj_empty1", pathjoin("", "b"))
st_strscalar("pj_empty2", pathjoin("a", ""))
st_strscalar("pj_empty3", pathjoin("", ""))
st_strscalar("pj_root", pathjoin("/", "b"))
st_strscalar("pj_space", pathjoin("a b", "c d"))
st_strscalar("pj_slash", pathjoin("a", "/"))
st_strscalar("pj_bs", pathjoin("a", "x" + char(92) + "y"))
st_strscalar("pj_bslead", pathjoin("a", char(92) + "b"))
st_strscalar("pj_nested", pathjoin(pathjoin("a", "b"), "c.txt"))
st_strscalar("dir_all", hv_join(sort(dir("hv_sub", "files", "*"), 1)))
st_strscalar("dir_txt", hv_join(sort(dir("hv_sub", "files", "*.txt"), 1)))
st_strscalar("dir_dirs", hv_join(sort(dir("hv_sub", "dirs", "*"), 1)))
st_strscalar("dir_bracket", hv_join(sort(dir("hv_sub", "files", "[ab].txt"), 1)))
st_strscalar("dir_prefix", hv_join(sort(dir("hv_sub", "files", "a*", 1), 1)))
st_strscalar("dir_none", hv_join(dir("hv_sub", "files", "zzz*")))
st_strscalar("dir_missing", hv_join(dir("hv_nosuch", "files", "*")))
st_strscalar("dir_top", hv_join(sort(dir(".", "dirs", "hv_*"), 1)))
st_numscalar("dir_cols", cols(dir("hv_sub", "files", "*")))
fh = fopen(pathjoin("hv_sub", "io.txt"), "w")
fput(fh, "first")
fput(fh, "second")
fclose(fh)
st_numscalar("io_exists", fileexists(pathjoin("hv_sub", "io.txt")))
st_strscalar("io_listed", hv_join(sort(dir("hv_sub", "files", "io*"), 1)))
fh = fopen(pathjoin("hv_sub", "io.txt"), "r")
st_strscalar("io_l1", fget(fh))
st_strscalar("io_l2", fget(fh))
fclose(fh)
st_numscalar("io_open_missing", _fopen(pathjoin("hv_nosuch", "io.txt"), "r") < 0)
unlink(pathjoin("hv_sub", "io.txt"))
st_numscalar("io_gone", fileexists(pathjoin("hv_sub", "io.txt")))
end
capture mata: unlink(pathjoin("hv_sub", "io.txt"))
scalar rc_unlink_missing = _rc
capture mata: dir("hv_sub", "bogus", "*")
scalar rc_dir_type = _rc
capture mata: pathjoin("a", 1)
scalar rc_pj_type = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_host_v2_paths_and_dir", script).require_scalars(scalars(&[
        "pj_plain",
        "pj_trail",
        "pj_lead",
        "pj_both",
        "pj_double",
        "pj_empty1",
        "pj_empty2",
        "pj_empty3",
        "pj_root",
        "pj_space",
        "pj_slash",
        "pj_bs",
        "pj_bslead",
        "pj_nested",
        "dir_all",
        "dir_txt",
        "dir_dirs",
        "dir_bracket",
        "dir_prefix",
        "dir_none",
        "dir_missing",
        "dir_top",
        "dir_cols",
        "io_exists",
        "io_listed",
        "io_l1",
        "io_l2",
        "io_open_missing",
        "io_gone",
        "rc_unlink_missing",
        "rc_dir_type",
        "rc_pj_type",
    ]));
    run(&case);
}

// =============================================================================================
// 2. The data bridge
// =============================================================================================

#[test]
fn mata_host_v2_underscore_data_bridge() {
    let _guard = engine_lock();
    let script = r##"
clear all
set obs 5
gen x = _n
gen str3 s = "a"
gen y = x^2
mata:
st_numscalar("d_first", _st_data(1, 1))
st_numscalar("d_last", _st_data(5, 3))
st_numscalar("d_far_obs", _st_data(99, 1))
st_numscalar("d_frac", _st_data(1.7, 1))
st_strscalar("sd_first", _st_sdata(1, 2))
st_strscalar("sd_far_obs", _st_sdata(99, 2))
_st_store(1, 1, 7)
st_numscalar("st_after", st_data(1, "x"))
_st_store(5, 3, -2.5)
st_numscalar("st_after2", st_data(5, "y"))
_st_sstore(2, 2, "zz")
st_strscalar("ss_after", st_sdata(2, "s"))
_st_sstore(3, 2, "abcdefgh")
st_strscalar("ss_trunc", st_sdata(3, "s"))
st_numscalar("nobs_after", st_nobs())
end
capture mata: _st_data(1, 99)
scalar rc_d_far_var = _rc
capture mata: _st_data(1, 2)
scalar rc_d_strvar = _rc
capture mata: _st_data(0, 1)
scalar rc_d_zero = _rc
capture mata: _st_data(., 1)
scalar rc_d_missing = _rc
capture mata: _st_data((1, 2), 1)
scalar rc_d_vector = _rc
capture mata: _st_data(1, "x")
scalar rc_d_name = _rc
capture mata: _st_sdata(1, 1)
scalar rc_sd_numvar = _rc
capture mata: _st_sdata(1, 99)
scalar rc_sd_far_var = _rc
capture mata: _st_store(99, 1, 7)
scalar rc_st_far_obs = _rc
capture mata: _st_store(1, 99, 7)
scalar rc_st_far_var = _rc
capture mata: _st_store(1, 2, 7)
scalar rc_st_strvar = _rc
capture mata: _st_store(1, 1, "a")
scalar rc_st_strval = _rc
capture mata: _st_store(1, 1, (1, 2))
scalar rc_st_vector = _rc
capture mata: _st_store(0, 1, 7)
scalar rc_st_zero = _rc
capture mata: _st_sstore(1, 1, "zz")
scalar rc_ss_numvar = _rc
capture mata: _st_sstore(99, 2, "zz")
scalar rc_ss_far_obs = _rc
capture mata: _st_sstore(1, 2, 5)
scalar rc_ss_realval = _rc
mata: st_matrix("data_final", st_data(., ("x", "y")))
* @OBSERVE
"##;
    let case = DiffCase::new("mata_host_v2_underscore_data_bridge", script)
        .require_scalars(scalars(&[
            "d_first",
            "d_last",
            "d_far_obs",
            "d_frac",
            "sd_first",
            "sd_far_obs",
            "st_after",
            "st_after2",
            "ss_after",
            "ss_trunc",
            "nobs_after",
            "rc_d_far_var",
            "rc_d_strvar",
            "rc_d_zero",
            "rc_d_missing",
            "rc_d_vector",
            "rc_d_name",
            "rc_sd_numvar",
            "rc_sd_far_var",
            "rc_st_far_obs",
            "rc_st_far_var",
            "rc_st_strvar",
            "rc_st_strval",
            "rc_st_vector",
            "rc_st_zero",
            "rc_ss_numvar",
            "rc_ss_far_obs",
            "rc_ss_realval",
        ]))
        .require_matrices(matrices(&["data_final"]));
    run(&case);
}

// =============================================================================================
// 3. Macros, time-series operators, and stored-result clears
// =============================================================================================

#[test]
fn mata_host_v2_macroexpand_tsrevar_and_clears() {
    let _guard = engine_lock();
    let script = r##"
clear all
set obs 6
gen x = _n
gen y = x^2
local myloc hello
local q myloc
global myglob gbar
mata:
st_strscalar("me_local", st_macroexpand(char(96) + "myloc" + char(39) + " world"))
st_strscalar("me_global", st_macroexpand(char(36) + "myglob x"))
st_strscalar("me_plain", st_macroexpand("plain"))
st_strscalar("me_absent", st_macroexpand(char(96) + "nosuch" + char(39) + "z"))
st_strscalar("me_expr", st_macroexpand(char(96) + "=1+2" + char(39)))
st_strscalar("me_fn", st_macroexpand(char(96) + ":word 2 of a b c" + char(39)))
st_strscalar("me_nested", st_macroexpand(char(96) + char(96) + "q" + char(39) + char(39)))
st_strscalar("me_quote", st_macroexpand(char(34) + "a b" + char(34)))
st_strscalar("me_lead", st_macroexpand("  lead"))
st_strscalar("me_trail", st_macroexpand("trail  "))
st_strscalar("me_empty", st_macroexpand(""))
meout = "unset"
st_numscalar("me_u_rc", _st_macroexpand(meout, char(96) + "myloc" + char(39) + "!"))
st_strscalar("me_u_out", meout)
end
tsset x
summarize x
mata:
v = st_tsrevar("L.y")
st_matrix("tr_lag", st_data(., v))
st_numscalar("tr_rN", st_numscalar("r(N)"))
st_numscalar("tr_plain", st_tsrevar("y"))
st_numscalar("tr_cols", cols(st_tsrevar(("y", "L.y", "D.y"))))
st_matrix("tr_diff", st_data(., st_tsrevar("D.y")))
st_matrix("tr_lead2", st_data(., st_tsrevar("F2.y")))
st_matrix("tr_lagdiff", st_data(., st_tsrevar("L2D.y")))
st_matrix("tr_u_absent", _st_tsrevar("nosuch"))
st_matrix("tr_u_mixed", _st_tsrevar(("y", "nosuch")))
st_numscalar("tr_empty", cols(st_tsrevar(J(1, 0, ""))))
end
capture mata: st_tsrevar("nosuch")
scalar rc_tr_absent = _rc
capture mata: st_macroexpand(1)
scalar rc_me_type = _rc
summarize x
scalar rN_before = r(N)
mata: st_rclear()
scalar rN_after = r(N)
regress y x
scalar eN_before = e(N)
mata: st_eclear()
scalar eN_after = e(N)
mata: st_strscalar("ecmd_after", st_global("e(cmd)"))
mata: st_global("s(foo)", "bar")
mata: st_strscalar("s_before", st_global("s(foo)"))
mata: st_sclear()
mata: st_strscalar("s_after", st_global("s(foo)"))
* @OBSERVE
"##;
    let case = DiffCase::new("mata_host_v2_macroexpand_tsrevar_and_clears", script)
        .require_scalars(scalars(&[
            "me_local",
            "me_global",
            "me_plain",
            "me_absent",
            "me_expr",
            "me_fn",
            "me_nested",
            "me_quote",
            "me_lead",
            "me_trail",
            "me_empty",
            "me_u_rc",
            "me_u_out",
            "tr_rN",
            "tr_plain",
            "tr_cols",
            "tr_empty",
            "rc_tr_absent",
            "rc_me_type",
            "rN_before",
            "rN_after",
            "eN_before",
            "eN_after",
            "ecmd_after",
            "s_before",
            "s_after",
        ]))
        .require_matrices(matrices(&[
            "tr_lag",
            "tr_diff",
            "tr_lead2",
            "tr_lagdiff",
            "tr_u_absent",
            "tr_u_mixed",
        ]));
    run(&case);
}

// =============================================================================================
// 4. Dataset mutation and st_updata()
// =============================================================================================

#[test]
fn mata_host_v2_dataset_mutation() {
    let _guard = engine_lock();
    let script = r##"
clear all
set obs 6
gen x = _n
gen xlong = 10 * _n
gen str3 s = "a"
gen y = x^2
gen z = 0
gen nv2 = 1
capture mata: st_dropvar("nv")
scalar rc_dv_abbrev = _rc
capture mata: st_dropvar("nv*")
scalar rc_dv_wild = _rc
capture mata: st_dropvar("nosuch")
scalar rc_dv_nosuch = _rc
capture mata: st_dropvar(("y", "nosuch"))
scalar rc_dv_mixed = _rc
capture mata: st_dropvar(0)
scalar rc_dv_idx0 = _rc
capture mata: st_dropvar(99)
scalar rc_dv_idx99 = _rc
mata: st_matrix("dims_after_failures", (st_nobs(), st_nvar()))
mata: st_dropvar(("nv2", "z"))
mata: st_dropvar(J(1, 0, ""))
mata: st_matrix("dims_after_drop", (st_nobs(), st_nvar()))
capture mata: st_keepvar("nosuch")
scalar rc_kv_nosuch = _rc
capture mata: st_keepvar("x-s")
scalar rc_kv_range = _rc
mata: st_keepvar(("y", "x", "s"))
mata: st_strscalar("kept_names", invtokens(st_varname(1..st_nvar())))
clear
set obs 6
gen x = _n
gen y = 2 * _n
capture mata: st_varrename("x", "y")
scalar rc_rn_exists = _rc
capture mata: st_varrename("x", "1bad")
scalar rc_rn_bad = _rc
capture mata: st_varrename("x", "x")
scalar rc_rn_same = _rc
capture mata: st_varrename("nosuch", "q")
scalar rc_rn_nosuch = _rc
capture mata: st_varrename("x", "a2345678901234567890123456789012x")
scalar rc_rn_long = _rc
capture mata: st_varrename("y", "x2")
scalar rc_rn_ok = _rc
capture mata: st_varrename(2, "y")
scalar rc_rn_index = _rc
mata: st_strscalar("renamed_names", invtokens(st_varname(1..st_nvar())))
mata: st_dropobsin((2 \ 2 \ 5))
mata: st_matrix("obs_after_dup", st_data(., "x"))
mata: st_dropobsin((3 \ 1))
mata: st_matrix("obs_after_rev", st_data(., "x"))
capture mata: st_dropobsif((1 \ 0))
scalar rc_doif_len = _rc
mata: st_dropobsif(J(st_nobs(), 1, 0))
mata: st_dropobsin(J(0, 1, .))
mata: st_matrix("obs_after_noop", st_data(., "x"))
clear
set obs 4
gen x = _n
mata: st_keepobsin((4 \ 2))
mata: st_matrix("obs_after_keep", st_data(., "x"))
mata: st_keepobsif(st_data(., "x") :== 4)
mata: st_matrix("obs_after_keepif", st_data(., "x"))
clear
set obs 5
gen x = _n
gen str3 s = "a"
gen y = x^2
mata: st_updata(0)
mata: st_numscalar("up_reset", st_updata() != 0)
mata: st_store(1, "x", 9)
mata: st_numscalar("up_store", st_updata() != 0)
mata: st_sstore(1, "s", "q")
mata: st_numscalar("up_sstore", st_updata() != 0)
mata: st_view(V = ., ., "x")
mata: V[2, 1] = 5
mata: st_numscalar("up_view", st_updata() != 0)
mata: st_dropvar(J(1, 0, ""))
mata: st_numscalar("up_drop_none", st_updata() != 0)
mata: st_updata(1)
mata: st_numscalar("up_set", st_updata() != 0)
mata: st_numscalar("up_cchanged", st_numscalar("c(changed)"))
mata: st_updata(0)
mata: st_numscalar("up_cchanged0", st_numscalar("c(changed)"))
mata: st_addvar("double", "nv")
mata: st_numscalar("up_addvar", st_updata() != 0)
mata: st_updata(0)
mata: st_addobs(1)
mata: st_numscalar("up_addobs", st_updata() != 0)
mata: st_updata(0)
mata: st_varrename("nv", "nv3")
mata: st_numscalar("up_rename", st_updata() != 0)
mata: st_updata(0)
mata: st_dropobsin(6)
mata: st_numscalar("up_dropobs", st_updata() != 0)
mata: st_updata(0)
mata: st_dropvar("nv3")
mata: st_numscalar("up_dropvar", st_updata() != 0)
mata: st_updata(0)
replace x = 2 * x
mata: st_numscalar("up_replace", st_updata() != 0)
mata: st_updata(0)
label variable x "lab"
mata: st_numscalar("up_label", st_updata() != 0)
mata: st_matrix("final_dims", (st_nobs(), st_nvar()))
* @OBSERVE
"##;
    let case = DiffCase::new("mata_host_v2_dataset_mutation", script)
        .require_scalars(scalars(&[
            "rc_dv_abbrev",
            "rc_dv_wild",
            "rc_dv_nosuch",
            "rc_dv_mixed",
            "rc_dv_idx0",
            "rc_dv_idx99",
            "rc_kv_nosuch",
            "rc_kv_range",
            "kept_names",
            "rc_rn_exists",
            "rc_rn_bad",
            "rc_rn_same",
            "rc_rn_nosuch",
            "rc_rn_long",
            "rc_rn_ok",
            "rc_rn_index",
            "renamed_names",
            "rc_doif_len",
            "up_reset",
            "up_store",
            "up_sstore",
            "up_view",
            "up_drop_none",
            "up_set",
            "up_cchanged",
            "up_cchanged0",
            "up_addvar",
            "up_addobs",
            "up_rename",
            "up_dropobs",
            "up_dropvar",
            "up_replace",
            "up_label",
        ]))
        .require_matrices(matrices(&[
            "dims_after_failures",
            "dims_after_drop",
            "obs_after_dup",
            "obs_after_rev",
            "obs_after_noop",
            "obs_after_keep",
            "obs_after_keepif",
            "final_dims",
        ]));
    run(&case);
}

// =============================================================================================
// 5. Timers
// =============================================================================================

#[test]
fn mata_host_v2_timers() {
    let _guard = engine_lock();
    let script = r##"
clear all
mata:
timer_clear()
timer_on(1)
timer_off(1)
timer_on(1)
timer_off(1)
tv = timer_value(1)
st_matrix("t1_shape", (rows(tv), cols(tv), tv[2], tv[1] >= 0))
timer_off(2)
st_matrix("t2_value", timer_value(2))
timer_on(3)
timer_on(3)
st_numscalar("t3_running", timer_value(3)[2])
timer_off(3)
st_numscalar("t3_count", timer_value(3)[2])
timer_on(100)
timer_off(100)
st_numscalar("t100_count", timer_value(100)[2])
timer_clear(1)
st_matrix("t1_cleared", timer_value(1))
st_numscalar("t3_kept", timer_value(3)[2])
end
timer on 4
timer off 4
mata: st_numscalar("t4_count", timer_value(4)[2])
mata: timer_on(5)
mata: timer_off(5)
timer list 5
scalar r_nt5 = r(nt5)
scalar r_t5_ok = r(t5) >= 0
timer clear
mata: st_matrix("t5_cleared", timer_value(5))
mata: st_numscalar("t3_after_clear", timer_value(3)[2])
capture mata: timer_on("a")
scalar rc_on_string = _rc
capture timer on 0
scalar rc_cmd_on0 = _rc
capture timer on 101
scalar rc_cmd_on101 = _rc
capture timer bogus 1
scalar rc_cmd_bogus = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_host_v2_timers", script)
        .require_scalars(scalars(&[
            "t3_running",
            "t3_count",
            "t100_count",
            "t3_kept",
            "t4_count",
            "r_nt5",
            "r_t5_ok",
            "t3_after_clear",
            "rc_on_string",
            "rc_cmd_on0",
            "rc_cmd_on101",
            "rc_cmd_bogus",
        ]))
        .require_matrices(matrices(&[
            "t1_shape",
            "t2_value",
            "t1_cleared",
            "t5_cleared",
        ]));
    run(&case);
}

// =============================================================================================
// 6. mata mosave / mata mlib
// =============================================================================================

#[test]
fn mata_host_v2_mosave_and_mlib() {
    let _guard = engine_lock();
    let script = r##"
clear all
mkdir subm
mata:
real scalar aie113f(real scalar x) return(2 * x)
real scalar aie113g(real scalar x) return(3 * x)
real scalar aie113h1(real scalar x) return(x + 1)
real scalar aie113h2(real scalar x) return(x + 2)
struct aie113_s {
    real scalar a, b
}
real scalar aie113_ssum(real scalar a, real scalar b)
{
    struct aie113_s scalar s
    s.a = a
    s.b = b
    return(s.a + s.b)
}
class aie113_C {
    real scalar v
    real scalar get()
}
real scalar aie113_C::get() return(v + 100)
real scalar aie113_cuse()
{
    class aie113_C scalar c
    c.v = 5
    return(c.get())
}
real scalar aie113k(real scalar x) return(x * 10)
real scalar aie113q(real scalar x) return(x * 7)
real scalar aie113m(real scalar x) return(x - 1)
end
capture mata: mata mosave aie113f()
scalar rc_mo_first = _rc
mata: st_numscalar("mo_exists", fileexists("aie113f.mo"))
capture mata: mata mosave aie113f()
scalar rc_mo_again = _rc
capture mata: mata mosave aie113f(), replace
scalar rc_mo_replace = _rc
capture mata: mata mosave nosuch_aie113()
scalar rc_mo_unknown = _rc
capture mata: mata mosave aie113g(), dir(subm)
scalar rc_mo_dir = _rc
mata: st_numscalar("mo_dir_exists", fileexists("subm/aie113g.mo"))
capture mata: mata mosave aie113_ssum()
scalar rc_mo_ssum = _rc
capture mata: mata mosave aie113f(), dir(nosuchdir)
scalar rc_mo_baddir = _rc
capture mata: mata mosave 1abc()
scalar rc_mo_badname = _rc
capture mata: mata mosave
scalar rc_mo_noargs = _rc
capture mata: mata drop aie113f()
scalar rc_drop_f = _rc
capture mata: st_numscalar("call_f_mo", aie113f(4))
scalar rc_call_f_mo = _rc
capture mata: mata drop aie113_ssum()
scalar rc_drop_ssum = _rc
capture mata: st_numscalar("call_ssum_mo", aie113_ssum(1, 2))
scalar rc_call_ssum_mo = _rc
capture mata: mata mlib create laie113
scalar rc_mc_first = _rc
mata: st_numscalar("mc_exists", fileexists("laie113.mlib"))
capture mata: mata mlib create laie113
scalar rc_mc_again = _rc
capture mata: mata mlib create laie113, replace
scalar rc_mc_replace = _rc
capture mata: mata mlib create aie113bad
scalar rc_mc_badprefix = _rc
capture mata: mata mlib create laie113b, dir(subm)
scalar rc_mc_dir = _rc
capture mata: mata mlib create
scalar rc_mc_noname = _rc
capture mata: mata mlib create laie113d laie113e
scalar rc_mc_twonames = _rc
capture mata: mata mlib create laie113z, dir(nosuchdir)
scalar rc_mc_baddir = _rc
capture mata: mata mlib add laie113 aie113k()
scalar rc_ma_first = _rc
capture mata: mata mlib add laie113 nosuch_aie113()
scalar rc_ma_unknown = _rc
capture mata: mata mlib add lnosuchlib_aie113 aie113k()
scalar rc_ma_nolib = _rc
capture mata: mata mlib add laie113 aie113k()
scalar rc_ma_again = _rc
capture mata: mata mlib add laie113 aie113h*()
scalar rc_ma_wild = _rc
capture mata: mata mlib add laie113 zzzz*()
scalar rc_ma_wild_none = _rc
capture mata: mata mlib add laie113 aie113_ssum() aie113_s()
scalar rc_ma_struct = _rc
capture mata: mata mlib add laie113 aie113_cuse() aie113_C()
scalar rc_ma_class = _rc
capture mata: mata mlib add laie113b aie113q(), dir(subm)
scalar rc_ma_dir = _rc
capture mata: mata mlib add laie113 aie113m
scalar rc_ma_noparen = _rc
capture mata: mata mlib bogus
scalar rc_mlib_bogus = _rc
capture mata: mata mlib index laie113
scalar rc_mlib_index_args = _rc
mata: mata clear
capture mata: mata mlib index
scalar rc_index = _rc
capture mata: st_numscalar("call_k", aie113k(2))
scalar rc_call_k = _rc
capture mata: st_numscalar("call_h1", aie113h1(2))
scalar rc_call_h1 = _rc
capture mata: st_numscalar("call_ssum", aie113_ssum(3, 4))
scalar rc_call_ssum = _rc
capture mata: st_numscalar("call_cuse", aie113_cuse())
scalar rc_call_cuse = _rc
capture mata: st_numscalar("call_f_after_clear", aie113f(5))
scalar rc_call_f_after_clear = _rc
capture mata: aie113q(2)
scalar rc_call_q_offpath = _rc
capture mata: aie113g(5)
scalar rc_call_g_offpath = _rc
adopath + subm
capture mata: mata mlib index
scalar rc_index_subm = _rc
capture mata: st_numscalar("call_q_subm", aie113q(2))
scalar rc_call_q_subm = _rc
capture mata: st_numscalar("call_g_subm", aie113g(5))
scalar rc_call_g_subm = _rc
capture mata: mata drop aie113k()
scalar rc_drop_k = _rc
capture mata: st_numscalar("call_k_again", aie113k(3))
scalar rc_call_k_again = _rc
mata: c2 = aie113_C()
mata: st_numscalar("class_get", c2.get())
mata: mata clear
mata: unlink("aie113f.mo")
capture mata: aie113f(1)
scalar rc_call_f_unlinked = _rc
* @OBSERVE
"##;
    let case = DiffCase::new("mata_host_v2_mosave_and_mlib", script).require_scalars(scalars(&[
        "rc_mo_first",
        "mo_exists",
        "rc_mo_again",
        "rc_mo_replace",
        "rc_mo_unknown",
        "rc_mo_dir",
        "mo_dir_exists",
        "rc_mo_ssum",
        "rc_mo_baddir",
        "rc_mo_badname",
        "rc_mo_noargs",
        "rc_drop_f",
        "call_f_mo",
        "rc_call_f_mo",
        "rc_drop_ssum",
        "call_ssum_mo",
        "rc_call_ssum_mo",
        "rc_mc_first",
        "mc_exists",
        "rc_mc_again",
        "rc_mc_replace",
        "rc_mc_badprefix",
        "rc_mc_dir",
        "rc_mc_noname",
        "rc_mc_twonames",
        "rc_mc_baddir",
        "rc_ma_first",
        "rc_ma_unknown",
        "rc_ma_nolib",
        "rc_ma_again",
        "rc_ma_wild",
        "rc_ma_wild_none",
        "rc_ma_struct",
        "rc_ma_class",
        "rc_ma_dir",
        "rc_ma_noparen",
        "rc_mlib_bogus",
        "rc_mlib_index_args",
        "rc_index",
        "call_k",
        "rc_call_k",
        "call_h1",
        "rc_call_h1",
        "call_ssum",
        "rc_call_ssum",
        "call_cuse",
        "rc_call_cuse",
        "call_f_after_clear",
        "rc_call_f_after_clear",
        "rc_call_q_offpath",
        "rc_call_g_offpath",
        "rc_index_subm",
        "call_q_subm",
        "rc_call_q_subm",
        "call_g_subm",
        "rc_call_g_subm",
        "rc_drop_k",
        "call_k_again",
        "rc_call_k_again",
        "class_get",
        "rc_call_f_unlinked",
    ]));
    run(&case);
}

#[test]
fn mata_host_v2_underscore_intrinsics_edge_cases() {
    use rustata_kernel::{StataScalar, StataSession};
    use rustata_mata::MataEngineMode;
    use rustata_stata_test::{
        ExecutionMode, LocalStataEngine, RustataEngine, run_differential_case,
    };

    let _guard = engine_lock();
    let script = r##"
clear all
set obs 3
gen byte b = _n
gen int i = _n * 10
gen long l = _n * 100
gen float f = _n + 0.5
gen double d = _n * 1.25
gen str3 s3 = "abc"
gen strL sl = "init"

mata:
mata clear
st_numscalar("bd_1_9", _st_data(1.9, 1.9))
st_numscalar("bd_3_0", _st_data(3.0, 5.0))
st_numscalar("bd_3_1", _st_data(3.1, 1.0))
st_numscalar("bd_v7_1", _st_data(1.0, 7.1))
st_numscalar("bd_neg", _st_data(-1, 1))
st_strscalar("bs_1_9", _st_sdata(1.9, 6.9))
st_strscalar("bs_3_1", _st_sdata(3.1, 6.0))
st_strscalar("bs_v7_1", _st_sdata(1.0, 7.1))

_st_store(3.1, 1, 99)
_st_store(1, 7.1, 99)
st_numscalar("noop_b3", _st_data(3, 1))

_st_store(1.9, 1.9, 100.9)
_st_store(2, 1, 101)
_st_store(3, 1, .c)
_st_store(1, 2, 32740.9)
_st_store(2, 2, 32741)
_st_store(3, 2, .z)
_st_store(1, 3, 2147483620.9)
_st_store(2, 3, 2147483621)
_st_store(1, 4, 1.5)
_st_store(2, 4, .a)
_st_store(1, 5, -0.0)
_st_store(2, 5, .m)
_st_sstore(1, 6, "abcdef")
_st_sstore(1, 7, "long strL payload 1234567890")

st_numscalar("b1", _st_data(1, 1))
st_numscalar("b2", _st_data(2, 1))
st_numscalar("b3_is_c", _st_data(3, 1) == .c)
st_numscalar("i1", _st_data(1, 2))
st_numscalar("i2", _st_data(2, 2))
st_numscalar("i3_is_z", _st_data(3, 2) == .z)
st_numscalar("l1", _st_data(1, 3))
st_numscalar("l2", _st_data(2, 3))
st_numscalar("f1", _st_data(1, 4))
st_numscalar("f2_is_a", _st_data(2, 4) == .a)
st_numscalar("d1", _st_data(1, 5))
st_numscalar("d2_is_m", _st_data(2, 5) == .m)
st_strscalar("s3_1", _st_sdata(1, 6))
st_strscalar("sl_1", _st_sdata(1, 7))

st_view(V = ., 1, "b")
st_sview(SV = "", 1, "s3")
end

capture mata: _st_data(V, 1)
scalar rc_view_arg0 = _rc
capture mata: _st_data((1, 2), V)
scalar rc_vec_then_view = _rc
capture mata: _st_data("a", V)
scalar rc_str_then_view = _rc
capture mata: _st_store(1, 1, V)
scalar rc_store_view = _rc
capture mata: _st_sstore(1, 6, SV)
scalar rc_sstore_view = _rc
capture mata: _st_data("a", (1, 2))
scalar rc_str_then_vec = _rc
capture mata: _st_store("a", 1, (1, 2))
scalar rc_st_str_then_vec = _rc
capture mata: _st_sstore("a", 6, (1, 2))
scalar rc_ss_str_then_vec = _rc
capture mata: _st_sstore(1, 6, J(0, 0, .))
scalar rc_ss_empty_real = _rc
capture mata: _st_sstore(1, "a", 5)
scalar rc_ss_real_before_str = _rc
capture mata: _st_data(1+0i, 1)
scalar rc_cplx_scalar = _rc
capture mata: _st_sstore(1, 6, 1+0i)
scalar rc_ss_cplx = _rc
mata: st_numscalar("done", 1)
* @OBSERVE
"##;

    // 1. Offline AST + Bytecode verification against the StataNow/SE 19.5 black-box contract.
    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s = StataSession::new(std::env::temp_dir());
        s.mata_vm_mut().set_engine_mode(engine);
        let outcome = s
            .run_script(script)
            .unwrap_or_else(|e| panic!("{engine:?} failed: {e}"));
        assert_eq!(outcome.rc, 3254, "{engine:?}: final _rc from last capture");
        assert_eq!(
            s.scalar("done"),
            Some(&StataScalar::Float(1.0)),
            "{engine:?}: script reached end"
        );
        for (name, expected) in [
            ("bd_1_9", 1.0),
            ("bd_3_0", 3.75),
            ("noop_b3", 3.0),
            ("b1", 100.0),
            ("b3_is_c", 1.0),
            ("i1", 32740.0),
            ("i3_is_z", 1.0),
            ("l1", 2_147_483_620.0),
            ("f1", 1.5),
            ("f2_is_a", 1.0),
            ("d1", 0.0),
            ("d2_is_m", 1.0),
            ("rc_view_arg0", 3103.0),
            ("rc_vec_then_view", 3103.0),
            ("rc_str_then_view", 3103.0),
            ("rc_store_view", 3103.0),
            ("rc_sstore_view", 3103.0),
            ("rc_str_then_vec", 3204.0),
            ("rc_st_str_then_vec", 3204.0),
            ("rc_ss_str_then_vec", 3204.0),
            ("rc_ss_empty_real", 3204.0),
            ("rc_ss_real_before_str", 3253.0),
            ("rc_cplx_scalar", 3253.0),
            ("rc_ss_cplx", 3254.0),
        ] {
            assert_eq!(
                s.scalar(name),
                Some(&StataScalar::Float(expected)),
                "{engine:?}: scalar {name}"
            );
        }
        for name in ["bd_3_1", "bd_v7_1", "bd_neg", "b2", "i2", "l2"] {
            assert!(
                matches!(s.scalar(name), Some(StataScalar::Missing(_))),
                "{engine:?}: expected missing for {name}, got {:?}",
                s.scalar(name)
            );
        }
        for (name, expected) in [
            ("bs_1_9", "abc"),
            ("bs_3_1", ""),
            ("bs_v7_1", ""),
            ("s3_1", "abc"),
            ("sl_1", "long strL payload 1234567890"),
        ] {
            assert_eq!(
                s.scalar(name),
                Some(&StataScalar::String(expected.into())),
                "{engine:?}: string scalar {name}"
            );
        }
    }

    // 2. When `RUSTATA_STATA_MODE=live`, assert direct live parity against StataNow/SE 19.5.
    if ExecutionMode::from_env().ok() == Some(ExecutionMode::Live) {
        let case = DiffCase::new("mata_host_v2_underscore_intrinsics_edge_cases", script)
            .require_scalars(scalars(&[
                "bd_1_9",
                "bd_3_0",
                "bd_3_1",
                "bd_v7_1",
                "bd_neg",
                "bs_1_9",
                "bs_3_1",
                "bs_v7_1",
                "noop_b3",
                "b1",
                "b2",
                "b3_is_c",
                "i1",
                "i2",
                "i3_is_z",
                "l1",
                "l2",
                "f1",
                "f2_is_a",
                "d1",
                "d2_is_m",
                "s3_1",
                "sl_1",
                "rc_view_arg0",
                "rc_vec_then_view",
                "rc_str_then_view",
                "rc_store_view",
                "rc_sstore_view",
                "rc_str_then_vec",
                "rc_st_str_then_vec",
                "rc_ss_str_then_vec",
                "rc_ss_empty_real",
                "rc_ss_real_before_str",
                "rc_cplx_scalar",
                "rc_ss_cplx",
            ]));
        let stata = LocalStataEngine::from_env().expect("detect local StataNow/SE");
        let rustata = RustataEngine::new();
        run_differential_case(
            &case,
            &rustata,
            Some(&stata),
            &GoldenStore::workspace_default(),
            ExecutionMode::Live,
            false,
        )
        .unwrap_or_else(|e| panic!("live parity failed: {e:?}"));
    }
}
