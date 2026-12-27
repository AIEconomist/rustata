//! Differential coverage: disk `.ado` autoloading (`adopath`, sysdir precedence, letter
//! subdirectories, cache invalidation, private helpers, `DiskAdo` trace), the programming
//! commands `syntax` / `gettoken` / `tokenize` / `marksample` / `markout` / `confirm` /
//! `c_local` / `return` / `ereturn`, and the estimators and post-estimation commands `probit`,
//! `xtreg, fe`, `test`, `lincom`, `ttest` and `matrix`.
//!
//! Clean-room: every `.ado` fixture is a synthetic program authored inline in this file (never
//! StataCorp source) and admitted via `with_pinned_source` with its SHA-256. No `.ado` file is
//! committed; sysdir fixtures are pinned inputs staged into the engines' private per-run `HOME`
//! (`$STAGE/.home`; the host `~/ado` and `~/.stata*` are never visible).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::{AdoPathEntry, AdoSysdirs, StataSession};
use rustata_stata_test::{
    DiffCase, DifferentialEngine, ExecutionTraceEntry, GoldenStore, RustataEngine, TraceKind,
    live_engine_lock, run_case_from_env, scalar_key, sha256_hex,
};

const PROVENANCE: &str = "synthetic AIE-67 fixture authored inline in crates/rustata-stata-test/tests/ado_and_postest.rs (no StataCorp source)";

/// Serializes the runs of a live Stata in this module.
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

/// Admit a synthetic `.ado` fixture as a pinned input file of `case`.
fn pin(case: DiffCase, rel: &str, body: &str) -> DiffCase {
    let bytes = body.as_bytes().to_vec();
    let sha = sha256_hex(&bytes);
    case.with_input_file(rel, bytes)
        .with_pinned_source(rel, sha, PROVENANCE)
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn keys(prefix: fn(&str) -> String, names: &[&str]) -> Vec<String> {
    names.iter().map(|n| prefix(n)).collect()
}

fn disk_ado_entries<'a>(
    trace: &'a [ExecutionTraceEntry],
    name: &str,
) -> Vec<&'a ExecutionTraceEntry> {
    trace
        .iter()
        .filter(|e| matches!(e.kind, TraceKind::DiskAdo) && e.name == name)
        .collect()
}

// =============================================================================================
// syntax
// =============================================================================================

const MYAVG_ADO: &str = r#"*! myavg: synthetic AIE-67 fixture (syntax options, weights, marksample)
program define myavg, rclass
    version 19
    syntax varlist(numeric max=1) [if] [in] [fweight aweight] [, Scale(real 1) GENerate(name) noCONStant Label(string) LEVels(numlist >0 integer) Count(integer 3) *]
    marksample touse
    local wgt
    if "`weight'" != "" {
        local wgt "[`weight'`exp']"
    }
    quietly summarize `varlist' if `touse' `wgt'
    return scalar mean = r(mean) * `scale'
    return scalar N = r(N)
    return scalar count = `count'
    return local varlist "`varlist'"
    return local options "`options'"
    return local constant "`constant'"
    return local label `"`label'"'
    return local levels "`levels'"
    return local wtype "`weight'"
    return local wexp "`exp'"
    if "`generate'" != "" {
        quietly generate double `generate' = `varlist' * `scale' if `touse'
    }
end
"#;

const VLX_ADO: &str = r#"*! vlx: synthetic AIE-67 fixture (varlist expansion, if/in)
program define vlx, rclass
    syntax varlist(ts) [if] [in] [, *]
    return local varlist "`varlist'"
    return local if `"`if'"'
    return local in "`in'"
end
"#;

const STRICT_ADO: &str = r#"*! strict: synthetic AIE-67 fixture (no wildcard options)
program define strict, rclass
    syntax [varlist(default=none)] [if] [, Num(real 0) FLag]
    return local varlist "`varlist'"
    return scalar num = `num'
    return local flag "`flag'"
end
"#;

const NEEDOPT_ADO: &str = r#"*! needopt: synthetic AIE-67 fixture (required option, anything)
program define needopt, rclass
    syntax anything(name=items) , Mode(string) [Times(integer 1)]
    return local items `"`items'"'
    return local mode "`mode'"
    return scalar times = `times'
end
"#;

const NV_ADO: &str = r#"*! nv: synthetic AIE-67 fixture (newvarlist, typlist)
program define nv, rclass
    syntax newvarlist(min=1 max=2)
    return local varlist "`varlist'"
    return local typlist "`typlist'"
end
"#;

const USINGCMD_ADO: &str = r#"*! usingcmd: synthetic AIE-67 fixture (using/)
program define usingcmd, rclass
    syntax using/ [, Replace]
    return local using `"`using'"'
    return local replace "`replace'"
end
"#;

const EXPCMD_ADO: &str = r#"*! expcmd: synthetic AIE-67 fixture (newvarname =/exp)
program define expcmd, rclass
    syntax newvarname =/exp [if]
    return local varlist "`varlist'"
    return local exp `"`exp'"'
    quietly generate double `varlist' = `exp' `if'
end
"#;

const EXPCMD2_ADO: &str = r#"*! expcmd2: synthetic AIE-67 fixture (newvarname =exp)
program define expcmd2, rclass
    syntax newvarname =exp [if]
    return local exp `"`exp'"'
    quietly generate double `varlist' `exp' `if'
end
"#;

#[test]
fn syntax_options_varlists_and_error_codes() {
    let _guard = engine_lock();
    let script = r##"
clear all
set obs 12
gen double x = _n
gen double xsq = _n^2
gen double z = mod(_n, 4)
replace z = . in 3
gen str5 s = "a"
gen int fw = mod(_n, 2) + 1
gen int t = _n
tsset t
myavg x if x > 2, scale(2) gen(x2) lab("hello world") lev(1/3) extra(5) nocons
scalar m1 = r(mean)
scalar n1 = r(N)
scalar c1 = r(count)
scalar v1 = "`r(varlist)'"
scalar o1 = "`r(options)'"
scalar k1 = "`r(constant)'"
scalar l1 = "`r(label)'"
scalar lv1 = "`r(levels)'"
myavg z [fw=fw] in 2/10, count(7)
scalar m2 = r(mean)
scalar n2 = r(N)
scalar c2 = r(count)
scalar wt2 = "`r(wtype)'"
scalar e2 = "`r(wexp)'"
scalar k2 = "`r(constant)'"
vlx x*
scalar vl1 = "`r(varlist)'"
vlx x-z
scalar vl2 = "`r(varlist)'"
vlx xs
scalar vl3 = "`r(varlist)'"
vlx L.x L(1/2).z D.x if x > 3 in 2/9
scalar vl4 = "`r(varlist)'"
scalar vl4i = `"`r(if)'"'
scalar vl4n = "`r(in)'"
strict x z, num(2.5) fl
scalar st1 = "`r(varlist)'"
scalar st2 = r(num)
scalar st3 = "`r(flag)'"
strict
scalar st4 = "`r(varlist)'"
scalar st5 = r(num)
needopt a "b c" d, mode(fast) t(4)
scalar no1 = `"`r(items)'"'
scalar no2 = "`r(mode)'"
scalar no3 = r(times)
nv n1 n2
scalar nv1 = "`r(varlist)'"
scalar nv2 = "`r(typlist)'"
usingcmd using "my file.txt", replace
scalar us1 = "`r(using)'"
scalar us2 = "`r(replace)'"
expcmd w2 = x * 2 if x > 3
scalar ex1 = "`r(varlist)'"
scalar ex2 = "`r(exp)'"
expcmd w4 = x / 2
scalar ex3 = "`r(exp)'"
expcmd2 w5 = x + 1 if x < 5
scalar ex4 = "`r(exp)'"
expcmd2 w6 = x - 1
scalar ex5 = "`r(exp)'"
capture noisily myavg
scalar rc1 = _rc
capture noisily myavg s
scalar rc2 = _rc
capture noisily strict x in 1/3
scalar rc3 = _rc
capture noisily strict, bogus
scalar rc4 = _rc
capture noisily strict x, num(abc)
scalar rc5 = _rc
capture noisily myavg nosuchvar
scalar rc6 = _rc
capture noisily myavg x xsq
scalar rc7 = _rc
capture noisily needopt a b
scalar rc8 = _rc
capture noisily nv x
scalar rc9 = _rc
capture noisily myavg x [pw=fw]
scalar rc10 = _rc
* @OBSERVE
"##;
    let mut case = DiffCase::new("ado_and_postest_syntax_options", script)
        .require_scalars(scalars(&[
            "m1", "n1", "c1", "v1", "o1", "k1", "l1", "lv1", "m2", "n2", "c2", "wt2", "e2", "k2",
            "vl1", "vl2", "vl3", "vl4", "vl4i", "vl4n", "st1", "st2", "st3", "st4", "st5", "no1",
            "no2", "no3", "nv1", "nv2", "us1", "us2", "ex1", "ex2", "ex3", "ex4", "ex5", "rc1",
            "rc2", "rc3", "rc4", "rc5", "rc6", "rc7", "rc8", "rc9", "rc10",
        ]))
        .compare_dataset(true);
    for (rel, body) in [
        ("myavg.ado", MYAVG_ADO),
        ("vlx.ado", VLX_ADO),
        ("strict.ado", STRICT_ADO),
        ("needopt.ado", NEEDOPT_ADO),
        ("nv.ado", NV_ADO),
        ("usingcmd.ado", USINGCMD_ADO),
        ("expcmd.ado", EXPCMD_ADO),
        ("expcmd2.ado", EXPCMD2_ADO),
    ] {
        case = pin(case, rel, body);
    }
    run(&case);
}

// =============================================================================================
// gettoken / tokenize
// =============================================================================================

#[test]
fn gettoken_and_tokenize_forms() {
    let _guard = engine_lock();
    let script = r##"
clear all
local s `"alpha "beta gamma" (delta eps) zeta,eta"'
gettoken a b : s
scalar g1 = "`a'"
scalar g2 = `"`b'"'
gettoken c : b
scalar g3 = "`c'"
gettoken c : b, quotes
scalar g4 = `"`c'"'
gettoken d e : b, quotes
gettoken f g : e, match(par)
scalar g5 = "`f'"
scalar g6 = "`par'"
scalar g7 = `"`g'"'
gettoken h i : g, parse(",")
scalar g8 = "`h'"
scalar g9 = `"`i'"'
gettoken (local) loc1 (global) glob1 : s
scalar g10 = "`loc1'"
scalar g11 = `"$glob1"'
local br "x[1 2] y(3 4) z"
gettoken j k : br, bind
scalar g12 = "`j'"
gettoken j k : k, bind
scalar g13 = "`j'"
gettoken q : b, qed(wasq)
scalar g14 = "`q'"
scalar g15 = `wasq'
gettoken q : s, qed(wasq)
scalar g16 = `wasq'
local empty ""
gettoken m n : empty
scalar g17 = "`m'"
scalar g18 = "`n'"
tokenize `"one "two three" four"'
scalar k1 = "`1'"
scalar k2 = "`2'"
scalar k3 = "`3'"
scalar k4 = "`4'"
tokenize "a,b c", parse(",")
scalar k5 = "`1'"
scalar k6 = "`2'"
scalar k7 = "`3'"
scalar k8 = "`4'"
* @OBSERVE
"##;
    let case =
        DiffCase::new("ado_and_postest_gettoken_tokenize", script).require_scalars(scalars(&[
            "g1", "g2", "g3", "g4", "g5", "g6", "g7", "g8", "g9", "g10", "g11", "g12", "g13",
            "g14", "g15", "g16", "g17", "g18", "k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8",
        ]));
    run(&case);
}

// =============================================================================================
// marksample / markout / mark
// =============================================================================================

const MK_ADO: &str = r#"*! mk: synthetic AIE-67 fixture (marksample/markout options)
program define mk, rclass
    syntax varlist [if] [in] [fweight] [, STRok NOVARlist ZEROweight]
    if "`novarlist'" != "" {
        marksample touse, novarlist `strok' `zeroweight'
    }
    else {
        marksample touse, `strok' `zeroweight'
    }
    quietly count if `touse'
    return scalar n = r(N)
    markout `touse' z
    quietly count if `touse'
    return scalar n2 = r(N)
end
"#;

#[test]
fn marksample_markout_and_mark() {
    let _guard = engine_lock();
    let script = r##"
clear all
set obs 14
gen int t = _n
tsset t
gen double x = _n
replace x = . in 2
gen str3 s = "ok"
replace s = "" in 5
gen double z = mod(_n, 3)
replace z = . in 7
gen int w = 1 + mod(_n, 2)
replace w = 0 in 9
mk x
scalar a1 = r(n)
scalar a2 = r(n2)
mk x if x > 3 in 1/10
scalar b1 = r(n)
scalar b2 = r(n2)
mk x s, strok
scalar c1 = r(n)
scalar c2 = r(n2)
mk x s
scalar d1 = r(n)
mk x [fw=w]
scalar e1 = r(n)
mk x [fw=w], zeroweight
scalar f1 = r(n)
mk x, novarlist
scalar h1 = r(n)
scalar h2 = r(n2)
mark t1 if x > 2
markout t1 z
mark t2 in 3/12
markout t2 s, strok
mark t3
markout t3 L.x s
* @OBSERVE
"##;
    let case = pin(
        DiffCase::new("ado_and_postest_marksample_markout", script)
            .require_scalars(scalars(&[
                "a1", "a2", "b1", "b2", "c1", "c2", "d1", "e1", "f1", "h1", "h2",
            ]))
            .compare_dataset(true),
        "mk.ado",
        MK_ADO,
    );
    run(&case);
}

// =============================================================================================
// confirm / c_local / rclass + eclass return semantics / program drop / discard
// =============================================================================================

const SETLOC_ADO: &str = r#"*! setloc: synthetic AIE-67 fixture (c_local)
program define setloc
    c_local result "hello from c_local"
    c_local count = 2 + 3
end
"#;

const RPEND_ADO: &str = r#"*! rpend: synthetic AIE-67 fixture (rclass pending r())
program define rpend, rclass
    quietly summarize x
    return scalar a = r(mean)
    quietly summarize z
    return scalar b = r(mean)
    return scalar c = r(N)
    return local tag "pending"
end
"#;

const RADD_ADO: &str = r#"*! radd: synthetic AIE-67 fixture (return add)
program define radd, rclass
    quietly summarize x
    return add
    return scalar extra = 1
end
"#;

const NONR_ADO: &str = r#"*! nonr: synthetic AIE-67 fixture (nclass program leaves r())
program define nonr
    quietly summarize z
end
"#;

const EREPOST_ADO: &str = r#"*! erepost: synthetic AIE-67 fixture (ereturn repost)
program define erepost, eclass
    tempname b
    matrix `b' = e(b)
    matrix `b'[1, 1] = 2
    ereturn repost b = `b'
end
"#;

const SRET_ADO: &str = r#"*! sretprog: synthetic AIE-67 fixture (sclass sreturn)
program define sretprog, sclass
    sreturn clear
    sreturn local name "sval"
    sreturn local count "3"
end
"#;

const EPOST_ADO: &str = r#"*! epost: synthetic AIE-67 fixture (ereturn post)
program define epost, eclass
    tempname b V
    matrix `b' = (1.5, -0.5)
    matrix colnames `b' = x z
    matrix `V' = (0.25, 0.01 \ 0.01, 0.16)
    matrix colnames `V' = x z
    matrix rownames `V' = x z
    ereturn post `b' `V', depname(y) obs(12) dof(10)
    ereturn scalar custom = 42
    ereturn local cmd "epost"
end
"#;

#[test]
fn confirm_clocal_return_and_program_lifecycle() {
    let _guard = engine_lock();
    let script = r##"
clear all
set obs 12
gen double x = _n
gen double z = mod(_n, 5)
gen str4 s = "ab"
capture confirm variable x
scalar cf1 = _rc
capture confirm variable nosuch
scalar cf2 = _rc
capture confirm new variable x
scalar cf3 = _rc
capture confirm numeric variable s
scalar cf4 = _rc
capture confirm string variable s
scalar cf5 = _rc
capture confirm number 3.5
scalar cf6 = _rc
capture confirm integer number 3.5
scalar cf7 = _rc
capture confirm matrix nosuchmat
scalar cf8 = _rc
capture confirm scalar cf1
scalar cf9 = _rc
capture confirm file "nosuchfile.txt"
scalar cf10 = _rc
capture confirm name 1abc
scalar cf11 = _rc
capture confirm byte variable z
scalar cf12 = _rc
capture confirm double variable z
scalar cf13 = _rc
capture confirm new variable brandnew
scalar cf14 = _rc
setloc
scalar cl1 = "`result'"
scalar cl2 = `count'
nonr
scalar nr1 = r(mean)
rpend
scalar rp1 = r(a)
scalar rp2 = r(b)
scalar rp3 = r(c)
scalar rp4 = "`r(tag)'"
scalar rp5 = missing(r(mean))
radd
scalar ra1 = r(N)
scalar ra2 = r(mean)
scalar ra3 = r(extra)
epost
scalar ep1 = e(N)
scalar ep2 = e(df_r)
scalar ep3 = e(custom)
scalar ep4 = "`e(cmd)'"
scalar ep5 = "`e(depvar)'"
scalar ep6 = _b[z]
scalar ep7 = _se[x]
test x
scalar ep8 = r(F)
scalar ep9 = r(p)
erepost
scalar er1 = _b[x]
scalar er2 = _se[x]
scalar er3 = e(custom)
sretprog
scalar sr1 = "`s(name)'"
scalar sr2 = `s(count)' + 1
program define tmpprog
    display "tmp"
end
program drop tmpprog
capture tmpprog
scalar pd1 = _rc
discard
scalar dd1 = missing(e(N))
rpend
scalar dd2 = r(a)
* @OBSERVE
"##;
    let mut case =
        DiffCase::new("ado_and_postest_confirm_clocal_return", script).require_scalars(scalars(&[
            "cf1", "cf2", "cf3", "cf4", "cf5", "cf6", "cf7", "cf8", "cf9", "cf10", "cf11", "cf12",
            "cf13", "cf14", "cl1", "cl2", "nr1", "rp1", "rp2", "rp3", "rp4", "rp5", "ra1", "ra2",
            "ra3", "ep1", "ep2", "ep3", "ep4", "ep5", "ep6", "ep7", "ep8", "ep9", "pd1", "dd1",
            "dd2", "er1", "er2", "er3", "sr1", "sr2",
        ]));
    for (rel, body) in [
        ("setloc.ado", SETLOC_ADO),
        ("rpend.ado", RPEND_ADO),
        ("radd.ado", RADD_ADO),
        ("nonr.ado", NONR_ADO),
        ("epost.ado", EPOST_ADO),
        ("erepost.ado", EREPOST_ADO),
        ("sretprog.ado", SRET_ADO),
    ] {
        case = pin(case, rel, body);
    }
    run(&case);
}

// =============================================================================================
// adopath precedence, letter subdirectories, cache invalidation, private helpers, trace
// =============================================================================================

fn src_ado(name: &str, src: &str) -> String {
    format!(
        "*! {name}: synthetic AIE-67 fixture (search-path source tag)\nprogram define {name}, rclass\n    return local src \"{src}\"\nend\n"
    )
}

fn version_ado(v: u32) -> String {
    format!(
        "*! vercmd: synthetic AIE-67 fixture (cache invalidation, version {v})\nprogram define vercmd, rclass\n    return scalar v = {v}\nend\n"
    )
}

const HELPER_ADO: &str = r#"*! helper: synthetic AIE-67 fixture (private subprogram)
program define helper, rclass
    _helper_sub 21
    return scalar out = r(out)
end

program define _helper_sub, rclass
    args val
    return scalar out = 2 * `val'
end
"#;

#[test]
fn adopath_precedence_letter_dirs_cache_and_trace() {
    let _guard = engine_lock();
    let script = r##"
clear all
prec
scalar s1 = "`r(src)'"
quietly adopath + alt
prec
scalar s2 = "`r(src)'"
discard
prec
scalar s3 = "`r(src)'"
letcmd
scalar s4 = "`r(src)'"
quietly adopath ++ alt
discard
prec
scalar s5 = "`r(src)'"
quietly adopath ++ v1
vercmd
scalar v1 = r(v)
quietly adopath ++ v2
vercmd
scalar v2 = r(v)
discard
vercmd
scalar v3 = r(v)
program drop vercmd
quietly adopath ++ v1
vercmd
scalar v4 = r(v)
helper
scalar h1 = r(out)
capture _helper_sub 1
scalar h2 = _rc
capture nosuchcmd_aie67
scalar h3 = _rc
capture Helper
scalar h4 = _rc
* @OBSERVE
"##;
    let prec_cwd = src_ado("prec", "cwd");
    let prec_alt = src_ado("prec", "alt");
    let letcmd = src_ado("letcmd", "alt-letter");
    let v1 = version_ado(1);
    let v2 = version_ado(2);
    let mut case =
        DiffCase::new("ado_and_postest_adopath_precedence", script).require_scalars(scalars(&[
            "s1", "s2", "s3", "s4", "s5", "v1", "v2", "v3", "v4", "h1", "h2", "h3", "h4",
        ]));
    for (rel, body) in [
        ("prec.ado", prec_cwd.as_str()),
        ("alt/prec.ado", prec_alt.as_str()),
        ("alt/l/letcmd.ado", letcmd.as_str()),
        ("v1/vercmd.ado", v1.as_str()),
        ("v2/vercmd.ado", v2.as_str()),
        ("helper.ado", HELPER_ADO),
    ] {
        case = pin(case, rel, body);
    }
    run(&case);

    // Every autoloaded call records a `DiskAdo` trace entry with the resolved file and its hash.
    let captured = RustataEngine::new()
        .execute_run(&case)
        .expect("RustataEngine run");
    let trace = &captured.execution_trace;
    let expect_file = |name: &str, rel: &str, body: &str| {
        let sha = sha256_hex(body.as_bytes());
        let hits = disk_ado_entries(trace, name);
        assert!(
            hits.iter().any(|e| e.source_sha256 == sha
                && e.source_path.as_ref().is_some_and(|p| p.ends_with(rel))),
            "missing DiskAdo trace for {name} from {rel} (sha {sha}); trace: {trace:#?}"
        );
    };
    expect_file("prec", "prec.ado", &prec_cwd);
    expect_file("prec", "alt/prec.ado", &prec_alt);
    expect_file("letcmd", "alt/l/letcmd.ado", &letcmd);
    expect_file("vercmd", "v1/vercmd.ado", &v1);
    expect_file("vercmd", "v2/vercmd.ado", &v2);
    expect_file("helper", "helper.ado", HELPER_ADO);
    // The private helper is not a session program: it never appears as its own trace entry.
    assert!(disk_ado_entries(trace, "_helper_sub").is_empty());
}

// =============================================================================================
// PERSONAL / PLUS / OLDPLACE precedence inside the private per-run HOME
// =============================================================================================

#[test]
fn sysdir_personal_plus_oldplace_precedence() {
    let _guard = engine_lock();
    let fixtures: Vec<(&str, String)> = vec![
        ("ado/personal/pcmd.ado", src_ado("pcmd", "personal")),
        ("ado/plus/p/pcmd.ado", src_ado("pcmd", "plus")),
        ("ado/plus/q/qcmd.ado", src_ado("qcmd", "plus")),
        ("ado/qcmd.ado", src_ado("qcmd", "oldplace")),
        ("ado/ocmd.ado", src_ado("ocmd", "oldplace")),
        (
            "ado/personal/s/scmd.ado",
            src_ado("scmd", "personal-letter"),
        ),
        ("ado/personal/ccmd.ado", src_ado("ccmd", "personal")),
    ];
    let script = r##"
clear all
pcmd
scalar p1 = "`r(src)'"
qcmd
scalar p2 = "`r(src)'"
ocmd
scalar p3 = "`r(src)'"
scmd
scalar p4 = "`r(src)'"
ccmd
scalar p5 = "`r(src)'"
* @OBSERVE
"##;
    let ccmd_cwd = src_ado("ccmd", "cwd");
    let mut case = pin(
        DiffCase::new("ado_and_postest_sysdir_precedence", script)
            .require_scalars(scalars(&["p1", "p2", "p3", "p4", "p5"])),
        "ccmd.ado",
        &ccmd_cwd,
    );
    // Both engines run with a private per-run HOME (`$STAGE/.home`); the sysdir fixtures are
    // pinned inputs staged INTO it, so the clean-room scan and the SHA-256 pin cover the exact
    // bytes PERSONAL / PLUS / OLDPLACE resolve to (the host profile is never consulted).
    for (rel, body) in &fixtures {
        case = pin(case, &format!(".home/{rel}"), body);
    }

    run(&case);
    let captured = RustataEngine::new()
        .execute_run(&case)
        .expect("RustataEngine run");

    let trace = &captured.execution_trace;
    for (name, rel) in [
        ("pcmd", "ado/personal/pcmd.ado"),
        ("qcmd", "ado/plus/q/qcmd.ado"),
        ("ocmd", "ado/ocmd.ado"),
        ("scmd", "ado/personal/s/scmd.ado"),
    ] {
        let expected = Path::new(".home").join(rel);
        let body = &fixtures.iter().find(|(r, _)| *r == rel).expect("fixture").1;
        let hits = disk_ado_entries(trace, name);
        assert!(
            hits.iter().any(|e| e
                .source_path
                .as_deref()
                .is_some_and(|p| p.ends_with(&expected))
                && e.source_sha256 == sha256_hex(body.as_bytes())),
            "missing DiskAdo trace for {name} from {}; trace: {trace:#?}",
            expected.display()
        );
    }
    let ccmd_hits = disk_ado_entries(trace, "ccmd");
    assert!(
        ccmd_hits
            .iter()
            .all(|e| e.source_sha256 == sha256_hex(ccmd_cwd.as_bytes())),
        "ccmd must resolve to the working-directory copy: {ccmd_hits:#?}"
    );
}

/// A `mata:` statement inside an autoloaded program runs on the session's Mata VM,
/// replacing the earlier explicit `_rc = 199` placeholder (Rustata-only).
#[test]
fn mata_inside_autoloaded_ado_runs() {
    let _guard = engine_lock();
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ado_and_postest_mata");
    if root.exists() {
        fs::remove_dir_all(&root).expect("reset mata root");
    }
    fs::create_dir_all(&root).expect("mkdir");
    fs::write(
        root.join("usesmata.ado"),
        "*! usesmata: synthetic AIE-67 fixture\nprogram define usesmata\n    mata: st_numscalar(\"m\", 1)\nend\n",
    )
    .expect("write usesmata.ado");
    let mut session = StataSession::new(&root);
    session.set_ado_sysdirs(AdoSysdirs::from_home(None));
    session
        .eval("usesmata")
        .expect("Mata inside an autoloaded program runs");
    assert_eq!(
        session.scalar("m"),
        Some(&rustata_kernel::session::StataScalar::Float(1.0))
    );
}

/// `adopath -` is forbidden in clean-room `.do` scripts, so its semantics are exercised against
/// the kernel directly (Rustata-only): removal by name and by Stata position (BASE = 1, SITE = 2).
#[test]
fn adopath_minus_removes_by_name_and_position() {
    let _guard = engine_lock();
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ado_and_postest_adopath_minus");
    if root.exists() {
        fs::remove_dir_all(&root).expect("reset adopath-minus root");
    }
    for (dir, src) in [("d1", "d1"), ("d2", "d2")] {
        fs::create_dir_all(root.join(dir)).expect("mkdir");
        fs::write(root.join(dir).join("foo.ado"), src_ado("foo", src)).expect("write foo.ado");
    }
    let mut session = StataSession::new(&root);
    session.set_ado_sysdirs(AdoSysdirs::from_home(None));
    let src_of = |session: &StataSession| session.r_returns().get_macro("src").map(str::to_string);

    session.eval("adopath + d1").expect("adopath + d1");
    session.eval("adopath ++ d2").expect("adopath ++ d2");
    session.eval("foo").expect("foo from d2");
    assert_eq!(src_of(&session).as_deref(), Some("d2"));

    session.eval("adopath - d2").expect("adopath - d2");
    session.eval("discard").expect("discard");
    session.eval("foo").expect("foo from d1");
    assert_eq!(src_of(&session).as_deref(), Some("d1"));

    let path = session.ado_path().to_vec();
    assert_eq!(&path[..2], &[AdoPathEntry::Base, AdoPathEntry::Site]);
    session
        .eval("adopath - 1")
        .expect("adopath - 1 removes BASE");
    assert_eq!(session.ado_path().first(), Some(&AdoPathEntry::Site));

    let err = session
        .eval("adopath - not_on_path")
        .expect_err("removing an absent entry fails");
    assert_eq!(err.rc(), 111);

    session.eval("adopath - d1").expect("adopath - d1");
    session.eval("discard").expect("discard");
    let err = session.eval("foo").expect_err("foo no longer resolvable");
    assert_eq!(err.rc(), 199);
}

// =============================================================================================
// probit
// =============================================================================================

fn binary_fixture() -> &'static str {
    r#"
clear all
set obs 80
gen int id = _n
gen byte firm = mod(_n - 1, 5) + 1
gen byte sector = mod(_n - 1, 3) + 1
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double noise = mod(17 * _n, 23) * 0.25 - 2.75
gen byte y_bin = (0.3 + 0.9 * x1 - 0.7 * x2 + 0.4 * (firm == 2) - 0.3 * (firm == 3) + noise > 0)
gen int fw = mod(_n, 3) + 1
gen double pw = 1.0 + 0.25 * mod(_n, 4)
"#
}

const PROBIT_SCALARS: &[&str] = &[
    "N",
    "df_m",
    "rank",
    "k",
    "k_eq",
    "k_dv",
    "ll",
    "ll_0",
    "r2_p",
    "chi2",
    "p",
    "converged",
    "ic",
    "cmd",
    "depvar",
    "chi2type",
    "vce",
    "predict",
    "title",
];

#[test]
fn probit_vce_weights_iterate_and_predict() {
    let _guard = engine_lock();
    let specs: &[(&str, &str, &[&str])] = &[
        ("ado_and_postest_probit_oim", "probit y_bin x1 x2", &[]),
        (
            "ado_and_postest_probit_robust_fv",
            "probit y_bin x1 x2 i.sector, vce(robust)",
            &["vcetype"],
        ),
        (
            "ado_and_postest_probit_cluster",
            "probit y_bin x1 x2, vce(cluster firm)",
            &["N_clust", "clustvar", "vcetype"],
        ),
        (
            "ado_and_postest_probit_fweight",
            "probit y_bin x1 x2 [fw=fw]",
            &["wtype", "wexp"],
        ),
        (
            "ado_and_postest_probit_pweight",
            "probit y_bin x1 x2 [pw=pw]",
            &["wtype", "wexp", "vcetype"],
        ),
        (
            "ado_and_postest_probit_iweight",
            "probit y_bin x1 x2 [iw=pw]",
            &["wtype", "wexp"],
        ),
        (
            "ado_and_postest_probit_iterate1",
            "probit y_bin x1 x2, iterate(1)",
            &[],
        ),
        (
            "ado_and_postest_probit_nocons_if",
            "probit y_bin x1 x2 if firm != 3, noconstant",
            &[],
        ),
    ];
    for &(case_id, cmd, extra) in specs {
        let script = format!("{}\n{cmd}\n* @OBSERVE\n", binary_fixture());
        // Without a constant there is no constant-only model: e(ll_0) / e(r2_p) are not posted.
        let no_cons = cmd.contains("noconstant");
        let mut req: Vec<String> = PROBIT_SCALARS
            .iter()
            .filter(|k| !(no_cons && matches!(**k, "ll_0" | "r2_p")))
            .map(|k| scalar_key::e(k))
            .collect();
        req.extend(keys(scalar_key::e, extra));
        let case = DiffCase::new(case_id, script)
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-6, 1e-6);
        run(&case);
    }

    let predict = format!(
        "{}\nprobit y_bin x1 x2 i.sector\npredict double p_hat\npredict double xb_hat, xb\npredict double p_if if firm <= 2, pr\n* @OBSERVE\n",
        binary_fixture()
    );
    run(&DiffCase::new("ado_and_postest_probit_predict", predict)
        .require_matrices(["e(b)"])
        .compare_dataset(true)
        .tolerances(1e-6, 1e-6));

    let aweight = format!(
        "{}\ncapture probit y_bin x1 x2 [aw=pw]\n* @OBSERVE\n",
        binary_fixture()
    );
    run(&DiffCase::new("ado_and_postest_probit_aweight_rc101", aweight).expected_rc(101));

    // A regressor that is nonzero only for successes predicts them perfectly: Stata drops those
    // observations and the regressor before fitting.
    let perfect = format!(
        "{}\ngen byte sep = (y_bin == 1 & mod(id, 4) == 0)\nprobit y_bin x1 x2 sep\n* @OBSERVE\n",
        binary_fixture()
    );
    run(
        &DiffCase::new("ado_and_postest_probit_perfect_prediction", perfect)
            .require_scalars(keys(
                scalar_key::e,
                &["N", "df_m", "rank", "ll", "ll_0", "chi2"],
            ))
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-6, 1e-6),
    );
}

// =============================================================================================
// xtreg, fe
// =============================================================================================

fn panel_fixture() -> &'static str {
    r#"
clear all
set obs 60
gen int firm = ceil(_n / 6)
bysort firm: gen int year = _n
gen byte sector = ceil(firm / 2)
gen double x1 = mod(7 * _n, 11) * 0.2 - 1 + 0.05 * firm
gen double x2 = mod(5 * _n, 9) * 0.25 - 1
gen double y = 1 + 0.6 * x1 - 0.4 * x2 + 0.3 * firm + mod(13 * _n, 7) * 0.15
gen double w = 1 + mod(firm, 3)
drop if firm == 4 & year > 3
"#
}

const XTREG_SCALARS: &[&str] = &[
    "N", "N_g", "g_min", "g_avg", "g_max", "df_m", "df_r", "df_a", "F", "rss", "r2", "r2_a",
    "r2_w", "r2_b", "r2_o", "sigma_u", "sigma_e", "sigma", "rho", "corr", "ll", "ll_0", "rmse",
    "rank", "Tbar", "Tcon", "cmd", "model", "ivar", "vce", "depvar", "predict",
];

#[test]
fn xtreg_fe_vce_weights_and_predict() {
    let _guard = engine_lock();
    let specs: &[(&str, &str, &[&str])] = &[
        (
            "ado_and_postest_xtreg_fe",
            "xtreg y x1 x2, fe",
            &["F_f", "p_f"],
        ),
        (
            "ado_and_postest_xtreg_fe_robust",
            "xtreg y x1 x2, fe vce(robust)",
            &["N_clust", "clustvar", "vcetype"],
        ),
        (
            "ado_and_postest_xtreg_fe_cluster",
            "xtreg y x1 x2, fe vce(cluster sector)",
            &["N_clust", "clustvar", "vcetype"],
        ),
        (
            "ado_and_postest_xtreg_fe_aweight",
            "xtreg y x1 x2 [aw=w], fe",
            &["wtype", "wexp", "F_f", "p_f"],
        ),
        (
            "ado_and_postest_xtreg_fe_factor",
            "xtreg y x1 x2 i.year, fe",
            &["F_f", "p_f"],
        ),
    ];
    for &(case_id, cmd, extra) in specs {
        let script = format!("{}\nxtset firm year\n{cmd}\n* @OBSERVE\n", panel_fixture());
        let mut req = keys(scalar_key::e, XTREG_SCALARS);
        req.extend(keys(scalar_key::e, extra));
        let case = DiffCase::new(case_id, script)
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-7, 1e-7);
        run(&case);
    }

    let predict = format!(
        "{}\nxtset firm year\nxtreg y x1 x2, fe\npredict double p_xb, xb\npredict double p_u, u\npredict double p_e, e\npredict double p_ue, ue\npredict double p_xbu, xbu\npredict double p_def\n* @OBSERVE\n",
        panel_fixture()
    );
    run(&DiffCase::new("ado_and_postest_xtreg_fe_predict", predict)
        .require_matrices(["e(b)"])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-7));

    let not_xtset = format!(
        "{}\ncapture xtreg y x1 x2, fe\n* @OBSERVE\n",
        panel_fixture()
    );
    run(&DiffCase::new("ado_and_postest_xtreg_not_xtset_rc459", not_xtset).expected_rc(459));

    let iweight = format!(
        "{}\nxtset firm year\ncapture xtreg y x1 x2 [iw=w], fe\n* @OBSERVE\n",
        panel_fixture()
    );
    run(&DiffCase::new("ado_and_postest_xtreg_iweight_rc101", iweight).expected_rc(101));
}

// =============================================================================================
// test / lincom
// =============================================================================================

const TEST_F_SCALARS: &[&str] = &[
    "t1F", "t1df", "t1dfr", "t1p", "t2F", "t2df", "t2p", "t3F", "t3p", "t4F", "t4df", "t4p", "t5F",
    "t5p", "t6F", "t6df", "t6p", "t7F", "t7p", "t8F", "t8df", "t8drop", "l1est", "l1se", "l1t",
    "l1df", "l1p", "l1lb", "l1ub", "l2est", "l2se", "l2lb", "l2ub", "l2lev", "l3est", "l3se",
    "l4est", "l4se",
];

fn test_lincom_f_script(fit: &str) -> String {
    format!(
        r##"
{fit}
test x1
scalar t1F = r(F)
scalar t1df = r(df)
scalar t1dfr = r(df_r)
scalar t1p = r(p)
test x1 x2
scalar t2F = r(F)
scalar t2df = r(df)
scalar t2p = r(p)
test x1 = x2
scalar t3F = r(F)
scalar t3p = r(p)
test (x1 = 0) (x2 = 2*x1)
scalar t4F = r(F)
scalar t4df = r(df)
scalar t4p = r(p)
test _b[x1] + x2 = 0.5
scalar t5F = r(F)
scalar t5p = r(p)
test x1
test x2, accumulate
scalar t6F = r(F)
scalar t6df = r(df)
scalar t6p = r(p)
test 2*x1 = 0.3
scalar t7F = r(F)
scalar t7p = r(p)
test (x1 = 0) (2*x1 = 0)
scalar t8F = r(F)
scalar t8df = r(df)
scalar t8drop = r(drop)
lincom x1 + x2
scalar l1est = r(estimate)
scalar l1se = r(se)
scalar l1t = r(t)
scalar l1df = r(df)
scalar l1p = r(p)
scalar l1lb = r(lb)
scalar l1ub = r(ub)
lincom 2*x1 - x2, level(90)
scalar l2est = r(estimate)
scalar l2se = r(se)
scalar l2lb = r(lb)
scalar l2ub = r(ub)
scalar l2lev = r(level)
lincom _b[x1] - _b[x2]
scalar l3est = r(estimate)
scalar l3se = r(se)
lincom x1 - 0.5
scalar l4est = r(estimate)
scalar l4se = r(se)
* @OBSERVE
"##
    )
}

fn linear_fixture() -> &'static str {
    r#"
clear all
set obs 60
gen int firm = ceil(_n / 6)
bysort firm: gen int year = _n
gen byte g = mod(_n - 1, 3) + 1
gen double x1 = mod(7 * _n, 11) * 0.2 - 1 + 0.05 * firm
gen double x2 = mod(5 * _n, 9) * 0.25 - 1
gen double zinst = mod(11 * _n, 13) * 0.1 + 0.3 * x1
gen double y = 1 + 0.6 * x1 - 0.4 * x2 + 0.3 * firm + 0.2 * g + mod(13 * _n, 7) * 0.15
"#
}

#[test]
fn test_and_lincom_after_linear_estimators() {
    let _guard = engine_lock();
    let fits: &[(&str, &str, &[&str])] = &[
        ("ado_and_postest_test_regress", "regress y x1 x2 i.g", &[]),
        (
            "ado_and_postest_test_areg",
            "areg y x1 x2, absorb(firm)",
            &[],
        ),
        (
            "ado_and_postest_test_xtreg_fe",
            "xtset firm year\nxtreg y x1 x2, fe",
            &[],
        ),
        (
            "ado_and_postest_test_reghdfe",
            "reghdfe y x1 x2, absorb(firm year)",
            &["reghdfe", "ftools"],
        ),
        (
            "ado_and_postest_test_ivreg2_small",
            "ivreg2 y (x1 = zinst) x2, small",
            &["ivreg2", "ranktest"],
        ),
        (
            "ado_and_postest_test_restored_regress",
            "regress y x1 x2 i.g\nestimates store m1\nareg y x1, absorb(firm)\nestimates restore m1",
            &[],
        ),
    ];
    for &(case_id, fit, addons) in fits {
        let script = format!("{}{}", linear_fixture(), test_lincom_f_script(fit));
        let case = DiffCase::new(case_id, script)
            .require_addons(addons.iter().copied())
            .require_scalars(scalars(TEST_F_SCALARS))
            .tolerances(1e-7, 1e-7);
        run(&case);
    }

    // Factor-level constraints after regress.
    let factor = format!(
        "{}\nregress y x1 x2 i.g\ntest 2.g = 3.g\nscalar f1F = r(F)\nscalar f1p = r(p)\ntest 2.g 3.g\nscalar f2F = r(F)\nscalar f2df = r(df)\nlincom 3.g - 2.g\nscalar f3est = r(estimate)\nscalar f3se = r(se)\n* @OBSERVE\n",
        linear_fixture()
    );
    run(&DiffCase::new("ado_and_postest_test_factor_levels", factor)
        .require_scalars(scalars(&["f1F", "f1p", "f2F", "f2df", "f3est", "f3se"]))
        .tolerances(1e-7, 1e-7));

    // The last `test` leaves its full r() set at the observation point.
    let r_keys = format!(
        "{}\nregress y x1 x2\ntest x1 x2\n* @OBSERVE\n",
        linear_fixture()
    );
    run(&DiffCase::new("ado_and_postest_test_regress_r", r_keys)
        .require_scalars(keys(scalar_key::r, &["F", "df", "df_r", "p", "drop"]))
        .tolerances(1e-7, 1e-7));
    let lincom_keys = format!(
        "{}\nregress y x1 x2\nlincom x1 + 2*x2\n* @OBSERVE\n",
        linear_fixture()
    );
    run(
        &DiffCase::new("ado_and_postest_lincom_regress_r", lincom_keys)
            .require_scalars(keys(
                scalar_key::r,
                &["estimate", "se", "t", "df", "p", "lb", "ub", "level"],
            ))
            .tolerances(1e-7, 1e-7),
    );
}

#[test]
fn test_and_lincom_after_probit_use_chi2_and_z() {
    let _guard = engine_lock();
    let script = format!(
        r##"{}
probit y_bin x1 x2 i.sector
test x1
scalar c1 = r(chi2)
scalar c1df = r(df)
scalar c1p = r(p)
test x1 x2
scalar c2 = r(chi2)
scalar c2df = r(df)
scalar c2p = r(p)
test x1 = x2
scalar c3 = r(chi2)
test [y_bin]x1 = 0.5
scalar c4 = r(chi2)
test 2.sector = 3.sector
scalar c5 = r(chi2)
test x1
test x2, accumulate
scalar c6 = r(chi2)
scalar c6df = r(df)
lincom x1 + x2
scalar z1est = r(estimate)
scalar z1se = r(se)
scalar z1z = r(z)
scalar z1p = r(p)
scalar z1lb = r(lb)
scalar z1ub = r(ub)
test x1 x2
* @OBSERVE
"##,
        binary_fixture()
    );
    let mut req = scalars(&[
        "c1", "c1df", "c1p", "c2", "c2df", "c2p", "c3", "c4", "c5", "c6", "c6df", "z1est", "z1se",
        "z1z", "z1p", "z1lb", "z1ub",
    ]);
    req.extend(keys(scalar_key::r, &["chi2", "df", "p", "drop"]));
    run(&DiffCase::new("ado_and_postest_test_probit", script)
        .require_scalars(req)
        .tolerances(1e-6, 1e-6));
}

// =============================================================================================
// ttest
// =============================================================================================

#[test]
fn ttest_one_two_sample_paired_and_unpaired() {
    let _guard = engine_lock();
    let fixture = r#"
clear all
set obs 40
gen byte grp = 1 + (_n > 18)
gen double a = mod(7 * _n, 11) * 0.3 + 0.1 * grp
gen double b = a + mod(3 * _n, 5) * 0.2 - 0.3
"#;
    let one = &[
        "N_1", "mu_1", "sd_1", "se", "t", "df_t", "p", "p_l", "p_u", "level",
    ][..];
    let two = &[
        "N_1", "N_2", "mu_1", "mu_2", "sd_1", "sd_2", "sd", "se", "t", "df_t", "p", "p_l", "p_u",
        "level",
    ][..];
    // Paired tests report both margins but no pooled r(sd).
    let paired = &[
        "N_1", "N_2", "mu_1", "mu_2", "sd_1", "sd_2", "se", "t", "df_t", "p", "p_l", "p_u", "level",
    ][..];
    let specs: &[(&str, &str, &[&str])] = &[
        ("ado_and_postest_ttest_one_sample", "ttest a == 1.2", one),
        (
            "ado_and_postest_ttest_one_sample_if_level",
            "ttest a == 1 if grp == 1, level(90)",
            one,
        ),
        ("ado_and_postest_ttest_by", "ttest a, by(grp)", two),
        (
            "ado_and_postest_ttest_by_unequal",
            "ttest a, by(grp) unequal",
            two,
        ),
        (
            "ado_and_postest_ttest_by_welch",
            "ttest a, by(grp) unequal welch",
            two,
        ),
        ("ado_and_postest_ttest_paired", "ttest a == b", paired),
        (
            "ado_and_postest_ttest_unpaired",
            "ttest a == b, unpaired",
            two,
        ),
        (
            "ado_and_postest_ttest_unpaired_unequal",
            "ttest a == b, unpaired unequal",
            two,
        ),
    ];
    for &(case_id, cmd, names) in specs {
        let script = format!("{fixture}\n{cmd}\n* @OBSERVE\n");
        run(&DiffCase::new(case_id, script)
            .require_scalars(keys(scalar_key::r, names))
            .tolerances(1e-9, 1e-9));
    }
}

// =============================================================================================
// matrix basics
// =============================================================================================

#[test]
fn matrix_algebra_stripes_and_coefficient_access() {
    let _guard = engine_lock();
    let script = format!(
        r##"{}
matrix A = (1, 2 \ 3, 4)
matrix B = (5, 6 \ 7, 8)
matrix rownames A = ra1 ra2
matrix colnames B = alpha beta
matrix C = A * B
matrix D = A + B
matrix Dm = A - B
matrix E = A'
matrix F = inv(A)
matrix G = invsym(A' * A)
matrix H = A, B
matrix K = A \ B
matrix J1 = J(2, 3, 0.5)
matrix I3 = I(3)
matrix dg = diag((1, 2, 3))
matrix vd = vecdiag(A)
matrix v = vec(B)
matrix kr = A # B
matrix hd = hadamard(A, B)
matrix S2 = 2 * B
matrix Sn = -B
matrix sub = C[1..2, 2]
matrix A2 = A
matrix A2[1, 2] = 9
matrix input M = (1 2 3 \ 4 5 6)
matrix coleq M = eq1 eq1 eq2
matrix roweq M = r r
matrix rename M Mr
scalar el12 = el(A2, 1, 2)
scalar acc21 = A[2, 1]
scalar ra = rowsof(K)
scalar ca = colsof(H)
scalar tr = trace(A)
scalar dt = det(A)
scalar sym = issymmetric(G)
regress y x1 x2 i.g
matrix bb = e(b)
matrix VV = e(V)
matrix se2 = vecdiag(VV)
matrix bt = bb'
scalar bx1 = _b[x1]
scalar sx1 = _se[x1]
scalar bcons = _b[_cons]
scalar b2g = _b[2.g]
scalar cn = colnumb(bb, "x2")
scalar rn = rownumb(VV, "_cons")
matrix tmp = (1)
matrix drop tmp
capture confirm matrix tmp
scalar dropped = _rc
local cv x1
scalar ifb = 0
if _b[`cv'] < 0 {{
    scalar ifb = 1
}}
else if _se[x1] > 0 & el(bb, 1, 1) != 0 {{
    scalar ifb = 2
}}
* @OBSERVE
"##,
        linear_fixture()
    );
    run(&DiffCase::new("ado_and_postest_matrix_basics", script)
        .require_scalars(scalars(&[
            "el12", "acc21", "ra", "ca", "tr", "dt", "sym", "bx1", "sx1", "bcons", "b2g", "cn",
            "rn", "dropped", "ifb",
        ]))
        .require_matrices([
            "A", "B", "C", "D", "Dm", "E", "F", "G", "H", "K", "J1", "I3", "dg", "vd", "v", "kr",
            "hd", "S2", "Sn", "sub", "A2", "Mr", "bb", "VV", "se2", "bt",
        ])
        .tolerances(1e-9, 1e-9));
}

// =============================================================================================
// `test` rank/scale invariance, `lincom` variance validity,
// `test, accumulate` identity, `ttest by()` exactness/`reverse`, `xtreg, fe` centering, probit
// perfect-prediction screen, single-cluster VCE.
// =============================================================================================

/// `post3 v1 v2 v3` posts `b = (0.5, -0.3, 1)` with `V = diag(v1, v2, v3)` (an eclass helper:
/// Rustata requires `ereturn post` inside an eclass program); `rec i` records the last `test`.
const POST3_REC: &str = r#"
clear all
program define post3, eclass
    args v1 v2 v3
    matrix b = (0.5, -0.3, 1)
    matrix colnames b = x1 x2 _cons
    matrix V = (`v1', 0, 0 \ 0, `v2', 0 \ 0, 0, `v3')
    matrix colnames V = x1 x2 _cons
    matrix rownames V = x1 x2 _cons
    ereturn post b V
end
program define rec
    args i
    scalar c`i' = r(chi2)
    scalar d`i' = r(df)
    scalar p`i' = r(p)
    scalar dr`i' = r(drop)
    capture scalar x`i' = r(dropped_1)
    if _rc scalar x`i' = -1
    capture scalar y`i' = r(dropped_2)
    if _rc scalar y`i' = -1
end
"#;

fn rec_scalars(n: usize) -> Vec<String> {
    (1..=n)
        .flat_map(|i| {
            ["c", "d", "p", "dr", "x", "y"].map(|p| scalar_key::scalar(&format!("{p}{i}")))
        })
        .collect()
}

#[test]
fn test_rank_and_wald_are_invariant_to_restriction_scale() {
    let _guard = engine_lock();
    // Rescaling a restriction (1e-7, 1e7) keeps df and chi2/p; exactly or numerically collinear
    // restrictions are dropped (Stata's relative 1e-9 Schur tolerance, r(dropped_#) ascending);
    // restrictions with (near-)zero variance carry no information (df = 0 -> chi2 missing).
    let script = format!(
        r#"{POST3_REC}
post3 1 1 1
test (x1 = 0) (x2 = 0)
rec 1
test (x1 = 0) (1e-7*x2 = 0)
rec 2
test (1e-7*x1 = 0) (1e-7*x2 = 0)
rec 3
test (1e7*x1 = 0) (1e-7*x2 = 0)
rec 4
test (1e-9*x1 = 0) (x2 = 0)
rec 5
test (x1 = 0) (2*x1 = 0)
rec 6
test (x1 + x2 = 0) (x1 = 0) (x2 = 0.1)
rec 7
test (x1 = 0) (x1 + 1e-6*x2 = 0.1)
rec 8
test (x1 = 0) (x1 + 3.15e-5*x2 = 0)
rec 9
test (x1 = 0) (x1 + 3.17e-5*x2 = 0)
rec 10
test (2*x1 = 0) (x1 = 0) (3*x2 = 0) (x2 + 1e-6*_cons = 0)
rec 11
test (x1 = x1)
rec 12
post3 1e-20 1 1
test x1
rec 13
test (x1 = 0) (x2 = 0)
rec 14
post3 1e20 1e20 1
test (1e-12*x1 = 0) (1e-12*x2 = 0)
rec 15
post3 4 1 1
test (x1 = 0) (x1 + 3.5e-5*x2 = 0)
rec 16
* @OBSERVE
"#
    );
    run(
        &DiffCase::new("ado_and_postest_test_scale_invariant_rank_posted", script)
            .require_scalars(rec_scalars(16))
            .tolerances(1e-9, 1e-9),
    );

    // The same invariance on a fitted model (F form).
    let fitted = format!(
        r#"{}
regress y x1 x2
test x1 x2
scalar f1 = r(F)
scalar d1 = r(df)
scalar p1 = r(p)
test (x1 = 0) (1e-7*x2 = 0)
scalar f2 = r(F)
scalar d2 = r(df)
scalar p2 = r(p)
test (1e-7*x1 = 0) (1e7*x2 = 0)
scalar f3 = r(F)
scalar d3 = r(df)
test (x1 = 0) (2*x1 = 0) (x2 = 0)
scalar f4 = r(F)
scalar d4 = r(df)
scalar dr4 = r(drop)
scalar x4 = r(dropped_1)
test (x1 + x2 = 0) (x1 - x2 = 0) (x1 = 0)
scalar f5 = r(F)
scalar d5 = r(df)
scalar x5 = r(dropped_1)
* @OBSERVE
"#,
        linear_fixture()
    );
    run(
        &DiffCase::new("ado_and_postest_test_scale_invariant_rank_regress", fitted)
            .require_scalars(scalars(&[
                "f1", "d1", "p1", "f2", "d2", "p2", "f3", "d3", "f4", "d4", "dr4", "x4", "f5",
                "d5", "x5",
            ]))
            .tolerances(1e-7, 1e-7),
    );
}

#[test]
fn lincom_requires_v_and_reports_missing_se_for_invalid_variance() {
    let _guard = engine_lock();
    // No e(V): `lincom`/`test` are r(321) and `_se[]` is r(111). A negative or indefinite
    // a'Va has a missing se (and z/p/lb/ub); a zero variance has se = 0 with missing z/p/lb/ub;
    // zero-weight terms never touch V. A V with missing values cannot be posted (r(504)) and
    // the previous results stay active.
    let script = r#"
clear all
program define rec
    args i
    scalar rc`i' = _rc
    scalar e`i' = r(estimate)
    scalar s`i' = r(se)
    scalar z`i' = r(z)
    scalar p`i' = r(p)
    scalar lb`i' = r(lb)
    scalar ub`i' = r(ub)
end
program define postb, eclass
    matrix b = (0.5, -0.3, 1)
    matrix colnames b = x1 x2 _cons
    ereturn post b
end
program define postv, eclass
    args vexp
    matrix b = (0.5, -0.3, 1)
    matrix colnames b = x1 x2 _cons
    matrix V = `vexp'
    matrix colnames V = x1 x2 _cons
    matrix rownames V = x1 x2 _cons
    ereturn post b V
end
postb
capture lincom x1
scalar rc1 = _rc
capture lincom x1 + x2
scalar rc2 = _rc
capture test x1
scalar rc3 = _rc
capture scalar se15 = _se[x1]
scalar rc15 = _rc
capture postv "(-1, 0, 0 \ 0, 1, 0 \ 0, 0, 1)"
scalar rc4 = _rc
capture lincom x1
rec 8
capture lincom x2
rec 9
capture lincom 0*x1 + x2
rec 5
capture lincom x1 + x2
rec 6
capture postv "(1, 0.5, 0 \ 0.5, -1, 0 \ 0, 0, 1)"
scalar rc7 = _rc
matrix W3 = e(V)
capture lincom x1
rec 11
capture lincom x1 + x2
rec 12
capture lincom x1 - x2
rec 18
capture postv "(1, 0.9, 0.9 \ 0.9, 1, -0.9 \ 0.9, -0.9, 1)"
matrix W6 = e(V)
capture lincom -x1 + x2 + _cons
rec 13
capture lincom x1 + x2 - _cons
rec 14
capture postv "(1, 0, 0 \ 0, 0, 0 \ 0, 0, 1)"
matrix W7 = e(V)
capture lincom x2
rec 17
capture lincom x1 + x2
rec 1
capture postv "(1, ., 0 \ ., 1, 0 \ 0, 0, 1)"
scalar rc10 = _rc
capture lincom x1 + 0*x2
rec 16
matrix W16 = e(V)
* @OBSERVE
"#;
    let mut req = scalars(&["rc1", "rc2", "rc3", "rc4", "rc7", "rc10", "rc15"]);
    for i in [1, 5, 6, 8, 9, 11, 12, 13, 14, 16, 17, 18] {
        req.extend(
            ["rc", "e", "s", "z", "p", "lb", "ub"].map(|p| scalar_key::scalar(&format!("{p}{i}"))),
        );
    }
    run(
        &DiffCase::new("ado_and_postest_lincom_invalid_variance", script)
            .require_scalars(req)
            .require_matrices(["W3", "W6", "W7", "W16"])
            .tolerances(1e-9, 1e-9),
    );
}

#[test]
fn test_accumulate_is_bound_to_the_active_estimation_results() {
    let _guard = engine_lock();
    // `accumulate` builds on the previous `test` only while the same results are active: a refit
    // (even of the same model), `ereturn post`/`clear`, or restoring *other* results starts
    // afresh; `estimates store`, other commands, and data changes keep the constraints. Two
    // posted models with the same k but different coefficient names never mix.
    let script = r#"
clear all
set obs 60
gen double x1 = mod(7 * _n, 11) * 0.2 - 1
gen double x2 = mod(5 * _n, 9) * 0.25 - 1
gen double x3 = mod(3 * _n, 13) * 0.1
gen double y = 1 + 0.6 * x1 - 0.4 * x2 + 0.2 * x3 + mod(13 * _n, 7) * 0.15
program define rec
    args i
    scalar rc`i' = _rc
    scalar f`i' = r(F)
    scalar d`i' = r(df)
end
program define postab, eclass
    args n1 n2
    matrix b = (0.5, -0.3)
    matrix colnames b = `n1' `n2'
    matrix V = I(2)
    matrix colnames V = `n1' `n2'
    matrix rownames V = `n1' `n2'
    ereturn post b V
end
regress y x1 x2
test x1
capture test x2, accumulate
rec 1
regress y x1 x3
capture test x3, accumulate
rec 2
regress y x1 x2
test x1
regress y x1 x2
capture test x2, accumulate
rec 3
regress y x1 x2
estimates store m1
test x1
estimates store m2
capture test x2, accumulate
rec 4
regress y x1 x3
test x3
estimates restore m1
capture test x2, accumulate
rec 5
test x1
estimates restore m1
capture test x2, accumulate
rec 6
test x1
ereturn clear
estimates restore m1
capture test x2, accumulate
rec 7
test x1
summarize y
capture test x2, accumulate
rec 8
test x1
quietly gen double z = 1
capture test x2, accumulate
rec 9
regress y x1 x2 x3
test x1
regress y x1 x2
capture test x2, accumulate
rec 10
postab a1 a2
test a1
postab b1 b2
capture test b2, accumulate
scalar rc11 = _rc
scalar c11 = r(chi2)
scalar d11 = r(df)
postab b1 b2
test b1
capture test b2, accumulate
scalar rc12 = _rc
scalar c12 = r(chi2)
scalar d12 = r(df)
* @OBSERVE
"#;
    let mut req = Vec::new();
    for i in 1..=10 {
        req.extend(["rc", "f", "d"].map(|p| scalar_key::scalar(&format!("{p}{i}"))));
    }
    req.extend(scalars(&["rc11", "c11", "d11", "rc12", "c12", "d12"]));
    run(
        &DiffCase::new("ado_and_postest_test_accumulate_identity", script)
            .require_scalars(req)
            .tolerances(1e-9, 1e-9),
    );
}

#[test]
fn ttest_by_groups_on_exact_values_and_reverse_swaps_groups() {
    let _guard = engine_lock();
    // `by()` groups 0 and 0.000001 are distinct (exact stored values), and `reverse` swaps the
    // groups before every signed statistic (t, p_l/p_u, group 1/2 results).
    let script = r#"
clear all
set obs 40
gen double g = cond(_n <= 18, 0, 0.000001)
gen double a = mod(7 * _n, 11) * 0.3 + 0.1 * (g > 0)
ttest a, by(g)
scalar n1 = r(N_1)
scalar n2 = r(N_2)
scalar m1 = r(mu_1)
scalar m2 = r(mu_2)
scalar t0 = r(t)
scalar pl0 = r(p_l)
scalar pu0 = r(p_u)
ttest a, by(g) reverse
scalar nr1 = r(N_1)
scalar mr1 = r(mu_1)
scalar tr1 = r(t)
scalar plr1 = r(p_l)
scalar pur1 = r(p_u)
scalar sdr1 = r(sd_1)
scalar ser1 = r(se)
ttest a, by(g) unequal reverse
scalar ru1 = r(t)
scalar rud = r(df_t)
ttest a, by(g) unequal welch reverse
scalar ruw1 = r(df_t)
scalar ruwt = r(t)
ttest a, by(g) reverse level(90)
* @OBSERVE
"#;
    let mut req = scalars(&[
        "n1", "n2", "m1", "m2", "t0", "pl0", "pu0", "nr1", "mr1", "tr1", "plr1", "pur1", "sdr1",
        "ser1", "ru1", "rud", "ruw1", "ruwt",
    ]);
    req.extend(keys(
        scalar_key::r,
        &[
            "N_1", "N_2", "mu_1", "mu_2", "sd_1", "sd_2", "sd", "se", "t", "df_t", "p", "p_l",
            "p_u", "level",
        ],
    ));
    run(
        &DiffCase::new("ado_and_postest_ttest_by_exact_values_reverse", script)
            .require_scalars(req)
            .tolerances(1e-9, 1e-9),
    );
}

#[test]
fn xtreg_fe_centers_before_solving_large_offsets() {
    let _guard = engine_lock();
    // A regressor shifted by 1e8 must give the same slopes, rank and F as the unshifted one;
    // only `_cons` (= ybar - xbar'b) and its variance move.
    let script = r#"
clear all
set obs 60
gen int firm = ceil(_n / 6)
bysort firm: gen int year = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1 + 0.05 * firm
gen double x2 = mod(5 * _n, 9) * 0.25 - 1
gen double y = 1 + 0.6 * x1 - 0.4 * x2 + 0.3 * firm + mod(13 * _n, 7) * 0.15
gen double x_shifted = x1 + 1e8
xtset firm year
xtreg y x_shifted x2, fe
* @OBSERVE
"#;
    run(
        &DiffCase::new("ado_and_postest_xtreg_fe_large_offset", script)
            .require_scalars(keys(
                scalar_key::e,
                &[
                    "N", "N_g", "rank", "df_m", "df_r", "F", "p", "r2_w", "r2_b", "r2_o",
                    "sigma_u", "sigma_e", "rho", "corr", "rss", "F_f", "p_f", "ll", "ll_0", "r2_a",
                    "rmse",
                ],
            ))
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-7, 1e-7),
    );
}

/// Binary outcome where `s0 == 0` (or, recoded, `s1 == 1`) occurs only with `y == 1`.
const PERFECT_FIXTURE: &str = r#"
clear all
set obs 80
gen int id = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double noise = mod(17 * _n, 23) * 0.25 - 2.75
gen byte y = (0.3 + 0.9 * x1 - 0.7 * x2 + noise > 0)
gen byte d = (mod(id, 5) == 0)
replace y = 1 if d == 0 & mod(id, 3) != 0
gen byte s0 = (mod(id, 4) != 0)
replace s0 = 1 if y == 0
gen byte s1 = 1 - s0
"#;

#[test]
fn probit_perfect_prediction_screen_is_symmetric_and_asis_bypasses_it() {
    let _guard = engine_lock();
    // The perfectly-predicting level may be 0 (`s0`) or 1 (`s1`): both drop the same rows and
    // the regressor with identical e(rules); `asis` keeps both and fits the separated model.
    let codings = format!(
        r#"{PERFECT_FIXTURE}
probit y x1 s0
scalar n1 = e(N)
scalar c1 = e(converged)
scalar k1 = e(rank)
scalar ll1 = e(ll)
matrix b1 = e(b)
matrix r1 = e(rules)
probit y x1 s1
scalar n2 = e(N)
scalar c2 = e(converged)
scalar k2 = e(rank)
scalar ll2 = e(ll)
matrix b2 = e(b)
matrix r2 = e(rules)
capture noisily probit y x1 s0, asis
scalar rc3 = _rc
scalar n3 = e(N)
scalar c3 = e(converged)
scalar k3 = e(rank)
scalar ll3 = e(ll)
matrix b3 = e(b)
matrix V3 = e(V)
capture noisily probit y x1 s1, asis
scalar rc4 = _rc
scalar n4 = e(N)
scalar c4 = e(converged)
scalar k4 = e(rank)
scalar ll4 = e(ll)
matrix b4 = e(b)
* @OBSERVE
"#
    );
    run(
        &DiffCase::new("ado_and_postest_probit_perfect_prediction_codings", codings)
            .require_scalars(scalars(&[
                "n1", "c1", "k1", "ll1", "n2", "c2", "k2", "ll2", "rc3", "n3", "c3", "k3", "ll3",
                "rc4", "n4", "c4", "k4", "ll4",
            ]))
            .require_matrices(["b1", "r1", "b2", "r2", "b3", "V3", "b4"])
            .tolerances(1e-6, 1e-6),
    );

    // Two perfect predictors with opposite outcomes, an `asis` fit capped at 3 iterations, and
    // continuous complete separation (r(2000) with and without `asis`).
    let rules = format!(
        r#"{PERFECT_FIXTURE}
gen double xs = cond(y == 1, 1 + x1 * 0.01, -1 + x1 * 0.01)
capture probit y xs
scalar rc1 = _rc
capture probit y xs, asis
scalar rc2 = _rc
gen byte t0 = (mod(id, 6) != 0)
replace t0 = 1 if y == 1
capture probit y x1 s0 t0
scalar rc4 = _rc
scalar n4 = e(N)
scalar k4 = e(rank)
matrix r4 = e(rules)
matrix b4 = e(b)
capture probit y x1 s0 t0, asis iterate(3)
scalar rc5 = _rc
scalar n5 = e(N)
scalar ll5 = e(ll)
matrix b5 = e(b)
* @OBSERVE
"#
    );
    run(
        &DiffCase::new("ado_and_postest_probit_perfect_prediction_rules", rules)
            .require_scalars(scalars(&[
                "rc1", "rc2", "rc4", "n4", "k4", "rc5", "n5", "ll5",
            ]))
            .require_matrices(["r4", "b4", "b5"])
            .tolerances(1e-6, 1e-6),
    );

    let asis = format!("{PERFECT_FIXTURE}\nprobit y x1 s0, asis\n* @OBSERVE\n");
    run(&DiffCase::new("ado_and_postest_probit_asis_fit", asis)
        .require_scalars(keys(
            scalar_key::e,
            &["ic", "converged", "ll", "ll_0", "N", "rank", "df_m", "chi2"],
        ))
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-6, 1e-6));
}

#[test]
fn single_cluster_vce_for_xtreg_fe_and_probit() {
    let _guard = engine_lock();
    // G = 1 (one cluster, or a lone panel with vce(robust)) gives a zero clustered VCE: rank and
    // df_m follow rank(e(V)), the model test is missing, and nothing errors. G = 2/3 bound the
    // VCE rank by G - 1.
    let fixture = r#"
clear all
set obs 60
gen int firm = ceil(_n / 6)
bysort firm: gen int year = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1 + 0.05 * firm
gen double x2 = mod(5 * _n, 9) * 0.25 - 1
gen double x3 = mod(3 * _n, 13) * 0.1
gen double y = 1 + 0.6 * x1 - 0.4 * x2 + 0.3 * firm + mod(13 * _n, 7) * 0.15
gen byte one = 1
gen byte two = 1 + (_n > 30)
gen byte three = 1 + mod(_n, 3)
gen byte cl2 = 1 + (firm > 5)
gen byte cl3 = 1 + (firm > 3) + (firm > 6)
gen byte yb = (y > 2.5)
xtset firm year
"#;
    let summary = format!(
        r#"{fixture}
program define keep_fit
    args tag
    scalar r`tag' = e(rank)
    scalar dm`tag' = e(df_m)
    scalar f`tag' = e(F)
    scalar c`tag' = e(chi2)
    scalar nc`tag' = e(N_clust)
    matrix V`tag' = e(V)
end
xtreg y x1 x2 if firm == 3, fe vce(cluster one)
keep_fit a
xtreg y x1 x2 if firm <= 2, fe vce(cluster cl2)
keep_fit b
xtreg y x1 x2 if firm == 3, fe vce(cluster firm)
keep_fit c
xtreg y x1 x2 if firm <= 2, fe vce(cluster one)
keep_fit d
xtreg y x1 if firm <= 5, fe vce(cluster one)
keep_fit e
xtreg y x1 x2 if firm == 3, fe vce(robust)
keep_fit f
xtreg y x1 x2, fe vce(cluster cl2)
keep_fit g
xtreg y x1 x2 x3, fe vce(cluster cl3)
keep_fit h
probit yb x1, vce(cluster one)
keep_fit i
probit yb x1 x2, vce(cluster two)
keep_fit j
probit yb x1 x2, vce(cluster three)
keep_fit k
probit yb x1 x2 x3, vce(cluster cl3)
keep_fit l
* @OBSERVE
"#
    );
    let tags = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];
    let mut req = Vec::new();
    let mut mats = Vec::new();
    for t in tags {
        req.extend(["r", "dm", "f", "c", "nc"].map(|p| scalar_key::scalar(&format!("{p}{t}"))));
        mats.push(format!("V{t}"));
    }
    run(
        &DiffCase::new("ado_and_postest_single_cluster_rank_summary", summary)
            .require_scalars(req)
            .require_matrices(mats)
            .tolerances(1e-7, 1e-7),
    );

    // The full e() of a one-cluster xtreg, fe and probit.
    for (case_id, cmd, extra) in [
        (
            "ado_and_postest_xtreg_fe_single_cluster",
            "xtreg y x1 x2, fe vce(cluster one)",
            &[
                "N", "N_g", "N_clust", "rank", "df_m", "df_r", "df_a", "F", "r2_a", "rmse",
                "sigma_e", "sigma_u", "rho", "r2_w", "r2_b", "r2_o", "corr", "rss", "ll",
            ][..],
        ),
        (
            "ado_and_postest_probit_single_cluster",
            "probit yb x1 x2, vce(cluster one)",
            &[
                "N",
                "N_clust",
                "rank",
                "df_m",
                "ll",
                "ll_0",
                "chi2",
                "p",
                "converged",
            ][..],
        ),
    ] {
        let script = format!("{fixture}\n{cmd}\n* @OBSERVE\n");
        let mut req = keys(scalar_key::e, extra);
        req.extend(keys(scalar_key::e, &["vce", "vcetype", "clustvar"]));
        run(&DiffCase::new(case_id, script)
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-7, 1e-7));
    }
}

// =============================================================================================
// `lincom`/`test` with a negative posted variance and finite `e(df_r)`,
// `_se[]` of a negative diagonal variance, and `xtreg, fe` rank and fit under
// a `1e8` regressor shift.
// =============================================================================================

/// `postd vexp [dof]` posts `b = (0.5, -0.3, 1)` with `V = vexp` and, when given, `e(df_r)`;
/// `recl i` records the last `lincom` (t and z forms) and `_rc`.
const POSTD_RECL: &str = r#"
clear all
program define postd, eclass
    args vexp dof
    matrix b = (0.5, -0.3, 1)
    matrix colnames b = x1 x2 _cons
    matrix V = `vexp'
    matrix colnames V = x1 x2 _cons
    matrix rownames V = x1 x2 _cons
    if "`dof'" != "" {
        ereturn post b V, dof(`dof')
    }
    else {
        ereturn post b V
    }
end
program define recl
    args i
    scalar rc`i' = _rc
    scalar e`i' = r(estimate)
    scalar s`i' = r(se)
    scalar t`i' = r(t)
    scalar z`i' = r(z)
    scalar p`i' = r(p)
    scalar lb`i' = r(lb)
    scalar ub`i' = r(ub)
    scalar df`i' = r(df)
end
"#;

#[test]
fn lincom_and_test_with_negative_variance_and_finite_df_r_are_rc_0_with_missing_inference() {
    let _guard = engine_lock();
    // With e(df_r) = 15 a negative a'Va used to panic inside the Student-t CDF (exit
    // 101). Stata returns _rc = 0, r(df) = 15 and missing se/t/p/lb/ub; without e(df_r) the z
    // form is missing likewise. A zero variance keeps se = 0 with missing t/p/lb/ub; a valid
    // term next to the invalid one is unaffected. `test` drops the zero-information
    // restriction (df = 0, F/p missing) and still tests the valid one.
    let script = format!(
        r#"{POSTD_RECL}
postd "(-1, 0, 0 \ 0, 1, 0 \ 0, 0, 1)" 15
capture lincom x1
recl 1
capture lincom x1 + x2
recl 2
capture lincom x2
recl 3
capture lincom 2*x1 - x2, level(90)
recl 4
capture test x1
scalar trc5 = _rc
scalar tF5 = r(F)
scalar tp5 = r(p)
scalar tdf5 = r(df)
scalar tdr5 = r(df_r)
capture test x1 x2
scalar trc6 = _rc
scalar tF6 = r(F)
scalar tp6 = r(p)
scalar tdf6 = r(df)
postd "(1, 0, 0 \ 0, 0, 0 \ 0, 0, 1)" 15
capture lincom x2
recl 7
postd "(-1, 0, 0 \ 0, 1, 0 \ 0, 0, 1)"
capture lincom x1
recl 8
capture lincom x2
recl 9
capture test x1
scalar trc10 = _rc
scalar tc10 = r(chi2)
scalar tp10 = r(p)
scalar tdf10 = r(df)
* @OBSERVE
"#
    );
    let mut req = Vec::new();
    for i in [1, 2, 3, 4, 7, 8, 9] {
        req.extend(
            ["rc", "e", "s", "t", "z", "p", "lb", "ub", "df"]
                .map(|p| scalar_key::scalar(&format!("{p}{i}"))),
        );
    }
    req.extend(scalars(&[
        "trc5", "tF5", "tp5", "tdf5", "tdr5", "trc6", "tF6", "tp6", "tdf6", "trc10", "tc10",
        "tp10", "tdf10",
    ]));
    run(
        &DiffCase::new("ado_and_postest_lincom_negative_variance_df_r", script)
            .require_scalars(req)
            .tolerances(1e-9, 1e-9),
    );
}

#[test]
fn se_reference_is_missing_for_negative_diagonal_variance_in_every_expression_context() {
    let _guard = engine_lock();
    // `_se[x]` is missing for any negative V[i,i] (even -1e-20), exactly 0 for
    // V[i,i] == 0, and sqrt(V[i,i]) otherwise -- through `display`, an inline `=exp` macro, a
    // `local =` assignment, `scalar`, `generate`, and an `if` condition alike.
    let script = format!(
        r#"{POSTD_RECL}
postd "(-1, 0, 0 \ 0, 4, 0 \ 0, 0, 0)"
display _se[x1]
display `=_se[x1]'
scalar a1 = _se[x1]
scalar a2 = `=_se[x1]'
local m = _se[x1]
scalar a3 = `m'
scalar a4 = _se[x2]
scalar a5 = `=_se[x2]'
scalar a6 = _se[_cons]
scalar a7 = `=_se[_cons]'
scalar a8 = missing(_se[x1])
scalar a9 = 0
if missing(_se[x1]) scalar a9 = 1
set obs 2
generate double g = _se[x1]
summarize g
scalar a10 = r(N)
postd "(-1e-20, 0, 0 \ 0, 1, 0 \ 0, 0, 1)" 15
scalar b1 = _se[x1]
scalar b2 = `=_se[x1]'
local m2 = _se[x1]
scalar b3 = `m2'
scalar b4 = _se[x2]
* @OBSERVE
"#
    );
    run(
        &DiffCase::new("ado_and_postest_se_negative_diagonal_variance", script)
            .require_scalars(scalars(&[
                "a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9", "a10", "b1", "b2", "b3", "b4",
            ]))
            .tolerances(1e-12, 1e-12),
    );
}

/// `recx i` records the `xtreg, fe` fit statistics and coefficient matrices of model `i`.
const RECX: &str = r#"
program define recx
    args i
    scalar rk`i' = e(rank)
    scalar m`i' = e(df_m)
    scalar dr`i' = e(df_r)
    scalar s`i' = e(rss)
    scalar w`i' = e(r2_w)
    scalar ra`i' = e(r2_a)
    scalar ro`i' = e(r2_o)
    scalar rb`i' = e(r2_b)
    scalar se`i' = e(sigma_e)
    scalar su`i' = e(sigma_u)
    scalar rh`i' = e(rho)
    scalar co`i' = e(corr)
    scalar f`i' = e(F)
    scalar pp`i' = e(p)
    scalar ff`i' = e(F_f)
    scalar ll`i' = e(ll)
    scalar l0`i' = e(ll_0)
    matrix b`i' = e(b)
    matrix V`i' = e(V)
end
"#;

const RECX_STATS: &[&str] = &[
    "rk", "m", "dr", "s", "w", "ra", "ro", "rb", "se", "su", "rh", "co", "f", "pp", "ff", "ll",
    "l0",
];

fn recx_keys(models: &[(usize, &[&str])]) -> (Vec<String>, Vec<String>) {
    let mut req = Vec::new();
    let mut mats = Vec::new();
    for (i, skip) in models {
        for stat in RECX_STATS.iter().filter(|s| !skip.contains(s)) {
            req.push(scalar_key::scalar(&format!("{stat}{i}")));
        }
        mats.push(format!("b{i}"));
        mats.push(format!("V{i}"));
    }
    (req, mats)
}

#[test]
fn xtreg_fe_keeps_tiny_exact_within_variation_at_a_1e8_shift_and_drops_panel_constants() {
    let _guard = engine_lock();
    // Exact within steps of 2^-22 (~2.4e-7, far below the old 16-ulp-of-magnitude
    // floor) on `d + 1e8` keep their slope (rank 1, same b and fit as the unshifted `d`);
    // columns constant within every panel at the 1e8 level (`c`, `c2`) are still dropped,
    // alone (zero slopes: F = 0, r2/r2_w/r2_a missing) or next to kept regressors. Every
    // quantity is on an exact dyadic grid, so Stata's own double-precision transform is exact.
    let exact = format!(
        r#"
clear all
set obs 16
gen int firm = ceil(_n / 4)
bysort firm: gen int year = _n
gen double k = mod(2 * _n + firm, 3)
gen double d = k * 2^-22
gen double xs = d + 1e8
gen double z = mod(7 * _n, 5) * 0.5
gen double y = firm + 0.5 * k + mod(5 * _n, 3) * 0.25 + 0.125 * z
gen double c = firm * 0.1 + 1e8
gen double c2 = 1e8 + 0.3
xtset firm year
{RECX}
xtreg y d, fe
recx 1
xtreg y xs, fe
recx 2
xtreg y xs c2, fe
recx 3
xtreg y c xs z, fe
recx 4
predict double u4, u
predict double e4, e
summarize u4
scalar pu4 = r(sd)
summarize e4
scalar pe4 = r(sd)
scalar pem4 = r(mean)
xtreg y c, fe
recx 5
xtreg y c z, fe
recx 6
* @OBSERVE
"#
    );
    // Model 4's pooled F_f (two pooled regressors at the 1e8 level) rests on the last-ulp bits
    // of Stata's pooled OLS solve and is not part of the contract.
    let (mut req, mats) = recx_keys(&[
        (1, &[]),
        (2, &[]),
        (3, &[]),
        (4, &["ff"]),
        (5, &[]),
        (6, &[]),
    ]);
    req.extend(scalars(&["pu4", "pe4", "pem4"]));
    run(
        &DiffCase::new("ado_and_postest_xtreg_fe_shift_exact_within", exact)
            .require_scalars(req)
            .require_matrices(mats)
            .tolerances(1e-7, 1e-7),
    );

    // Within steps of 2^-24 in panels of 5: the panel means are not on the 1e8 ulp grid, so
    // Stata's double-precision transform `(x - xbar_i) + xbar` rounds them. The slope is still
    // kept and the posted slope, `_cons`, rss (residuals `y - (x'b + _cons)` evaluated in double
    // on the original data) and the derived fit statistics are Stata's.
    let rounded = format!(
        r#"
clear all
set obs 15
gen int firm = ceil(_n / 5)
bysort firm: gen int year = _n
gen double k = mod(3 * _n, 7)
gen double d = k * 2^-24
gen double xs = d + 1e8
gen double y = firm + k + mod(5 * _n, 3) * 0.05
gen double c = firm * 0.1 + 1e8
xtset firm year
{RECX}
xtreg y d, fe
recx 1
xtreg y xs, fe
recx 2
xtreg y c xs, fe
recx 3
xtreg y c, fe
recx 4
* @OBSERVE
"#
    );
    let (req, mats) = recx_keys(&[(1, &[]), (2, &[]), (3, &[]), (4, &[])]);
    run(
        &DiffCase::new("ado_and_postest_xtreg_fe_shift_rounded_within", rounded)
            .require_scalars(req)
            .require_matrices(mats)
            .tolerances(1e-7, 1e-7),
    );
}

// =============================================================================================
// e(sample) across preserve / restore
// =============================================================================================

/// The data `restore` brings back carries the `e(sample)` marker it had when it was preserved,
/// while `e()` is untouched. Black-box (Stata 19.5): estimating BEFORE `preserve` keeps the
/// estimation sample through `restore` (with `_N` unchanged or changed in between, and through
/// an `eclass` program that preserves and exits without `ereturn post`); estimating AFTER
/// `preserve` leaves `e()` posted but an all-zero `e(sample)` once the data is restored —
/// explicitly, with `restore, preserve`, when the preserving `eclass` program exits, and when a
/// nested do-file that preserved aborts with an error (the W3-4 `cgmwildboot_2` probe
/// shape). `A; preserve; B; restore` brings back A's marker with B's `e()`.
#[test]
fn restore_keeps_the_preserved_esample_marker() {
    let _guard = engine_lock();
    let fixture =
        "clear all\nset obs 20\ngen double x = _n\ngen double y = mod(7*_n, 5) + 0.5*_n\n";
    let observe =
        "quietly count if e(sample)\nscalar in_sample = r(N)\nscalar n_obs = _N\n* @OBSERVE\n";
    let specs: &[(&str, &str)] = &[
        (
            "ado_and_postest_restore_esample_kept",
            "regress y x if x > 3\npreserve\nrestore\n",
        ),
        (
            "ado_and_postest_restore_esample_kept_n_changed",
            "regress y x if x > 3\npreserve\ndrop in 1/5\nset obs 30\nrestore\n",
        ),
        (
            "ado_and_postest_restore_esample_kept_eclass_exit",
            "program define rsx_pres_exit, eclass sortpreserve\npreserve\ncapture rsx_no_such_cmd\nexit\nend\nregress y x if x > 3\nrsx_pres_exit\n",
        ),
        (
            "ado_and_postest_restore_esample_zeroed",
            "preserve\nregress y x if x > 3\nrestore\n",
        ),
        (
            "ado_and_postest_restore_esample_zeroed_n_changed",
            "preserve\nregress y x if x > 3\ndrop in 1/5\nrestore\n",
        ),
        (
            "ado_and_postest_restore_esample_zeroed_restore_preserve",
            "preserve\nregress y x if x > 3\nrestore, preserve\ndrop in 1/2\n",
        ),
        (
            "ado_and_postest_restore_esample_zeroed_eclass_exit",
            "program define rsx_est_exit, eclass\npreserve\nregress y x if x > 3\nexit\nend\nrsx_est_exit\n",
        ),
        (
            "ado_and_postest_restore_esample_previous_marker",
            "regress y x if x > 3\npreserve\nregress y x if x > 10\nrestore\n",
        ),
        (
            "ado_and_postest_restore_esample_restore_not",
            "preserve\nregress y x if x > 3\nrestore, not\n",
        ),
    ];
    for &(case_id, body) in specs {
        let case = DiffCase::new(case_id, format!("{fixture}{body}{observe}"))
            .require_scalars(
                scalars(&["in_sample", "n_obs"])
                    .into_iter()
                    .chain(keys(scalar_key::e, &["N", "r2"])),
            )
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-9, 1e-9);
        run(&case);
    }

    // A nested do-file that preserved, estimated and then aborted with an error: the do-file's
    // preserve is restored as the error unwinds, exactly like the W3-4 probe sentinel.
    let nested = "preserve\nregress y x if x > 3\nexit 459\n";
    let case = DiffCase::new(
        "ado_and_postest_restore_esample_zeroed_nested_do_error",
        format!("{fixture}capture do rsx_nested.do\nscalar nested_rc = _rc\n{observe}"),
    )
    .with_input_file("rsx_nested.do", nested.as_bytes().to_vec())
    .require_scalars(
        scalars(&["in_sample", "n_obs", "nested_rc"])
            .into_iter()
            .chain(keys(scalar_key::e, &["N"])),
    )
    .require_matrices(["e(b)", "e(V)"])
    .require_sample(true)
    .tolerances(1e-9, 1e-9);
    run(&case);
}

/// Rustata-only: the all-zero marker only appears when estimation results exist, and stays
/// aligned with later row changes.
#[test]
fn restore_zeroes_the_marker_only_with_estimation_results() {
    let mut s = StataSession::new(env!("CARGO_TARGET_TMPDIR"));
    let run_script = |s: &mut StataSession, script: &str| {
        rustata_kernel::runtime::execute_source(s, "<rsx>", script, None).expect("script runs");
    };
    run_script(
        &mut s,
        "set obs 6\ngen double x = _n\ngen double y = mod(5*_n, 3) + _n\npreserve\nrestore\n",
    );
    assert!(s.e_sample().is_none(), "no estimation results: no marker");
    run_script(&mut s, "preserve\nregress y x\nrestore\n");
    assert_eq!(s.e_sample(), Some(&[false; 6][..]));
    run_script(&mut s, "set obs 8\n");
    assert_eq!(s.e_sample(), Some(&[false; 8][..]));
    run_script(&mut s, "regress y x if x > 2\npreserve\nrestore\n");
    assert_eq!(
        s.e_sample(),
        Some(&[false, false, true, true, true, true, false, false][..])
    );
}

/// Live differential parity: project-local `adopath ++ "./ado"` with a bundled legacy
/// `ivreg2.ado` overrides Rustata's native `ivreg2` fast path and matches StataNow/SE 19.5 on
/// every observable, plus the `.ado` runtime primitives exercised by legacy replication packages
/// (`_robust`, `matrix eigenvalues`, `matrix symeigen` symmetry tolerance, unspaced `: list A-B`,
/// `: piece`, `ereturn display, level()`, `n`/`no`/`break` prefixes, live `*` sync on `local 1`,
/// dual flag+typed `syntax` options, `chiprob`/`fprob`/`tprob`/`normprob`, and Mata `cross(1, Z)`).
#[test]
fn aie130_project_local_ado_precedence_and_legacy_ado_primitives_match_stata() {
    let custom_ivreg2 = r#"*! version 02.2.08 synthetic AIE-130 legacy override test
program define ivreg2, eclass
    version 11
    syntax varlist(min=1) [, SUM SUMmary(string) Cluster(varname)]
    tokenize `varlist'
    local dep "`1'"
    local 1 " "
    local rhs `*'
    local drop_me "`dep'"
    local kept : list varlist-drop_me
    quietly regress `dep' `kept'
    tempvar res
    predict double `res', resid
    matrix D = e(V) / (e(rmse)^2)
    matrix V0 = D
    _robust `res', variance(V0) minus(0)
    matrix VC = D
    if "`cluster'" != "" {
        _robust `res', variance(VC) cluster(`cluster') minus(2)
    }
    matrix b = e(b)
    ereturn post b VC, depname(`dep') obs(`e(N)')
    ereturn local cmd "ivreg2"
    ereturn local version "02.2.08-test"
    ereturn scalar v0_11 = V0[1,1]
    ereturn scalar summary_len = strlen("`summary'")
    ereturn scalar flag_sum = ("`sum'" == "sum")
    quietly ereturn display, level()
end
"#;
    let script = r#"
quietly adopath ++ "`c(pwd)'/ado"
clear
set seed 2026
set obs 60
gen int g = ceil(_n / 5)
gen double x = rnormal()
gen double y = 1.5 + 2.25 * x + rnormal()

n quietly ivreg2 y x, cluster(g) sum(log)
scalar legacy_b = _b[x]
scalar legacy_se = _se[x]
scalar legacy_v0 = e(v0_11)
scalar legacy_sumlen = e(summary_len)
scalar legacy_flag = e(flag_sum)
scalar legacy_disp_lvl = r(level)

ivreg2 y x, sum
scalar legacy_flag_only = e(flag_sum)

* Unspaced `: list` operators & `: piece`
local A "a b c"
local B "b d"
local sub : list A-B
local inter : list A&B
local uni : list A|B
scalar list_sub_n = wordcount("`sub'")
scalar list_inter_n = wordcount("`inter'")
scalar list_uni_n = wordcount("`uni'")
local p1 : piece 1 10 of "hello world foo bar"
local p2 : piece 2 10 of "hello world foo bar"
scalar piece1_len = strlen("`p1'")
scalar piece2_len = strlen("`p2'")

* `break` prefix + legacy probability aliases + `matrix eigenvalues` + `1e-9` `symeigen`
break scalar p_chi = chiprob(3, 4.2)
scalar p_f = fprob(2, 15, 3.1)
scalar p_t = tprob(15, -2.1)
scalar p_norm = normprob(1.25)

matrix A = (1, 2 \ 0, 3)
matrix eigenvalues er ec = A
scalar ev_sum = er[1,1] + er[1,2]
scalar ev_prod = er[1,1] * er[1,2]

matrix S = (2, 0.5 \ 0.5 + 1e-10, 2)
matrix symeigen SX sv = S
scalar sv1 = sv[1,1]
scalar sv2 = sv[1,2]

mata:
Z = (1, 2 \ 3, 4 \ 5, 6 \ 7, 8 \ 9, 10)
w = (1 \ 2 \ 1 \ 2 \ 1)
st_matrix("MC1", cross(1, Z))
st_matrix("MCW", cross(1, w, Z))
end
scalar mc1_1 = MC1[1,1]
scalar mc1_2 = MC1[1,2]
scalar mcw_1 = MCW[1,1]
scalar mcw_2 = MCW[1,2]
* @OBSERVE
"#;
    let _guard = engine_lock();
    let case = pin(
        DiffCase::new("aie130_local_ado_precedence_and_primitives", script),
        "ado/i/ivreg2.ado",
        custom_ivreg2,
    )
    .require_scalars(scalars(&[
        "legacy_b",
        "legacy_se",
        "legacy_v0",
        "legacy_sumlen",
        "legacy_flag",
        "legacy_disp_lvl",
        "legacy_flag_only",
        "list_sub_n",
        "list_inter_n",
        "list_uni_n",
        "piece1_len",
        "piece2_len",
        "p_chi",
        "p_f",
        "p_t",
        "p_norm",
        "ev_sum",
        "ev_prod",
        "sv1",
        "sv2",
        "mc1_1",
        "mc1_2",
        "mcw_1",
        "mcw_2",
    ]))
    .tolerances(1e-9, 1e-9);
    run(&case);
    let candidate = RustataEngine::new()
        .execute_run(&case)
        .expect("rustata execution succeeds");
    assert!(
        disk_ado_entries(&candidate.execution_trace, "ivreg2")
            .iter()
            .any(|entry| {
                entry
                    .source_path
                    .as_deref()
                    .and_then(Path::to_str)
                    .is_some_and(|p| p.ends_with("ado/i/ivreg2.ado"))
            }),
        "expected DiskAdo trace for local ivreg2.ado, got: {:?}",
        candidate.execution_trace
    );
}
