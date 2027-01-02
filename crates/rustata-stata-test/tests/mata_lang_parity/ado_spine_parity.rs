//! Differential coverage for the `.ado` wrapper and language spine — the helper
//! commands and language hooks that StataCorp-style `.ado` wrappers lean on:
//!
//! - factor-variable / time-series helpers: `fvexpand`, `fvunab`, `tsunab`, `fvrevar`, `tsrevar`,
//!   `_rmcoll` (base / empty-cell / structural omission, `expand`, `forcedrop`, `collinear`);
//! - constraints: `constraint define|drop|dir|list|get|free`, `: constraint`, and `makecns`
//!   producing `e(Cns)` / `r(cns#)`;
//! - `program define ..., byable(recall|onecall)` with `_by()`, `_byindex()`, `_byvars`,
//!   `_byrc0`, and by-group restriction of `marksample` / `mark`;
//! - `_estimates hold|unhold|drop|clear|dir`, `_return hold|restore|drop`;
//! - `_parse comma|expand|combine`, `_vce_parserun`, `_assert`, `nobreak`, `cscript`,
//!   `has_eprop()`, `_coef_table`, `_coef_table_header`, `_bs_display`;
//! - `display in <color>` / `display as <style>` directives, empty `[]` weight clauses;
//! - `c()` preamble values (`c(stata_version)`, `c(level)` / `set level`, `c(flavor)`, `c(os)`,
//!   `c(machine_type)`, `c(bit)`, `c(SE)`, `c(current_date)` / `c(current_time)` formats, the
//!   `c(seed)` save/restore round trip, ...).
//!
//! Each case is a compact *spec*: lines before `@cases` are emitted verbatim; after it every
//! line is one command run as `capture noisily <cmd>` followed by `scalar rcN = _rc` and one
//! scalar per capture expression (`#caps` switches the capture list; `=expr` evaluates an
//! expression, anything else captures a macro's text). `!line` passes a setup line through.
//!
//! Observables deliberately left out (each verified to differ for reasons outside this
//! ticket): exact-tie `_rmcoll, forcedrop` pivots, tempvar names past `__000009` (Stata counts
//! in base 36), `r()` / `e()` name-list order and `e(beta)` after `regress`, `c(seed)` state-code
//! text, wall-clock `c(current_date)` / `c(current_time)` values, and `e()` left over after a
//! failed estimation command. `findfile`, `sysdir`, `creturn list`, and `c(sysdir_*)` are
//! clean-room-blocked in differential scripts and are covered by kernel unit tests instead.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key, sha256_hex};

fn store() -> GoldenStore {
    GoldenStore::workspace_default()
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &store()).unwrap_or_else(|err| {
        panic!(
            "{}: Stata/SE 19.5 and Rustata must agree: {err}",
            case.case_id
        )
    });
}

/// Names of every `scalar NAME = ...` assignment in `script` (in order, deduplicated).
fn assigned_scalars(script: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in script.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix("scalar ") else {
            continue;
        };
        let Some((name, _)) = rest.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !names.iter().any(|n| n == name)
        {
            names.push(name.to_string());
        }
    }
    names
}

/// Expand a spec (see the module docs) into a do-script.
fn spec_script(spec: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut caps: Vec<String> = vec!["r(varlist)".to_string()];
    let mut in_cases = false;
    let mut n = 0usize;
    for line in spec.lines() {
        if line.trim() == "@cases" {
            in_cases = true;
            out.push("capture program drop zzclr".to_string());
            out.push("program zzclr, rclass".to_string());
            out.push("    exit".to_string());
            out.push("end".to_string());
            continue;
        }
        if !in_cases {
            out.push(line.to_string());
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        if let Some(raw) = line.strip_prefix('!') {
            out.push(raw.to_string());
            continue;
        }
        if let Some(list) = line.strip_prefix("#caps ") {
            caps = list.split(',').map(|c| c.trim().to_string()).collect();
            continue;
        }
        n += 1;
        out.push("zzclr".to_string());
        out.push(format!("capture noisily {line}"));
        out.push(format!("scalar rc{n} = _rc"));
        for (j, cap) in caps.iter().enumerate() {
            match cap.strip_prefix('=') {
                Some(expr) => out.push(format!("scalar c{n}_{j} = {expr}")),
                None => out.push(format!("scalar c{n}_{j} = `\"`{cap}'\"'")),
            }
        }
    }
    out.push("* @OBSERVE".to_string());
    let mut script = out.join("\n");
    script.push('\n');
    script
}

/// Scalar case requiring every scalar the script assigns.
fn scalar_case(case_id: &str, script: &str) -> DiffCase {
    let names = assigned_scalars(script);
    assert!(!names.is_empty(), "{case_id}: no scalars assigned");
    DiffCase::new(case_id, script).require_scalars(names.iter().map(|n| scalar_key::scalar(n)))
}

fn run_spec(case_id: &str, spec: &str) {
    run(&scalar_case(case_id, &spec_script(spec)));
}

// =============================================================================================
// Spec expansion (offline)
// =============================================================================================

#[test]
fn spec_expansion_emits_capture_blocks() {
    let script =
        spec_script("clear all\n@cases\n#caps r(varlist),=c(k)\nfvexpand x\n!scalar keep = 1\n");
    assert!(script.starts_with("clear all\ncapture program drop zzclr\n"));
    assert!(script.contains("zzclr\ncapture noisily fvexpand x\nscalar rc1 = _rc\n"));
    assert!(script.contains("scalar c1_0 = `\"`r(varlist)'\"'\n"));
    assert!(script.contains("scalar c1_1 = c(k)\n"));
    assert!(script.contains("scalar keep = 1\n"));
    assert!(script.ends_with("* @OBSERVE\n"));
    assert_eq!(assigned_scalars(&script), ["rc1", "c1_0", "c1_1", "keep"]);
}

// =============================================================================================
// fvexpand / fvunab / tsunab
// =============================================================================================

#[test]
fn fvexpand_operators_bases_levels_and_errors() {
    run_spec(
        "ado_spine_fvexpand_core",
        r#"clear all
set obs 12
gen a = mod(_n,3)
gen b = mod(_n,2) + 1
gen x = _n
gen y = _n^2
gen c = 10*mod(_n,4)
gen t = _n
gen str3 s = "q"
replace a = . in 12
@cases
#caps r(varlist),r(fvops),r(tsops)
fvexpand i.a
fvexpand x
fvexpand x y
fvexpand i.a i.b
fvexpand i.a#i.b
fvexpand i.a##i.b
fvexpand i.a#c.x
fvexpand c.x#c.y
fvexpand c.x##c.y
fvexpand i.a##c.x
fvexpand ib1.a
fvexpand ib(last).a
fvexpand ib(first).a
fvexpand ib(freq).a
fvexpand ibn.a
fvexpand i(0 2).a
fvexpand i(1/2).a
fvexpand 1.a
fvexpand 2.a x
fvexpand i.a if a < 2
fvexpand i.a in 1/4
fvexpand i.c
fvexpand i.c if c > 10
fvexpand x-y
fvexpand i.(a b)
fvexpand i.a#i.b if b == 1
fvexpand i.s
fvexpand i.nosuch
fvexpand o.x
fvexpand 0b.a
fvexpand L.x
fvexpand x*
fvexpand
fvexpand a##b
fvexpand i.a#i.b#c.x
fvexpand c.x
fvexpand ib2.a#ib2.b
fvexpand io1.a
fvexpand bn.a
fvexpand 3.a
"#,
    );
}

#[test]
fn fvexpand_empty_cells_duplicates_and_groupings() {
    run_spec(
        "ado_spine_fvexpand_cells",
        r#"clear all
set obs 12
gen a = mod(_n,3)
gen b = mod(_n,2) + 1
gen x = _n
gen y = _n^2
gen t = _n
gen d = cond(_n <= 6, 1, 2)
gen e = cond(_n <= 6, 1, 3)
replace a = . in 12
replace b = 3 in 12
gen g = 1
gen h = 1.5
gen n = -1 in 1
replace n = 2 if n == .
@cases
#caps r(varlist),r(fvops),r(tsops)
fvexpand i.a i.b
fvexpand i.b
fvexpand i.a#i.b
fvexpand i.d#i.e
fvexpand i.d##i.e
fvexpand x x
fvexpand i.a i.a
fvexpand x i.a x
fvexpand i.g
fvexpand i.g#i.a
fvexpand i.h
fvexpand i.n
fvexpand i.b if a < .
fvexpand c.x#i.a
fvexpand i.a#c.x c.x
fvexpand x i.a#c.x
fvexpand i.a##i.b##i.d
fvexpand i.b, foo
fvexpand ib5.a
fvexpand ibn.g
fvexpand ib(freq).g
fvexpand i.(a b)#c.x
fvexpand i.a#(c.x c.y)
fvexpand (i.a i.b)#c.x
fvexpand 1.a#2.b
fvexpand 1b.a
fvexpand 1bn.a
fvexpand 0.a 1.a 2.a
fvexpand y-t
fvexpand x-t, x
fvexpand a b
fvexpand i.a if 0
fvexpand x if 0
fvexpand i.a#i.a
fvexpand c.x#c.x
fvexpand i.a##c.x##c.y
"#,
    );
}

// =============================================================================================
// fvrevar / tsrevar
// =============================================================================================

#[test]
fn fvrevar_and_tsrevar_values_and_lists() {
    // Tempvar names are compared only while Stata's base-36 counter and Rustata's decimal one
    // agree (`__000000`-`__000009`); later cases compare the count of variables instead.
    run_spec(
        "ado_spine_fvrevar_values",
        r#"clear all
set obs 12
gen a = mod(_n,3)
gen b = mod(_n,2) + 1
gen x = _n
gen y = _n^2
gen t = _n
replace a = . in 12
program define sumv, rclass
    local out ""
    foreach v of local 0 {
        quietly summarize `v'
        local out "`out' `=r(N)':`=r(sum)'"
    }
    return local sums "`out'"
    return local k "`c(k)'"
end
@cases
#caps r(varlist),r(fvops),r(tsops)
fvexpand 0.a
fvexpand 0.a 2.a
fvexpand 1.a 0.a
fvexpand 0.a#1.b
fvexpand i.a 0.a
fvexpand 2.a i.a
#caps r(varlist),=c(k)
fvrevar x
fvrevar x y
fvrevar i.a
!sumv `r(varlist)'
!scalar s_a = "`r(sums)'"
fvrevar i.b, list
fvrevar i.a#c.x, list
fvrevar i.a x L.y, list
fvrevar 2.a
!sumv `r(varlist)'
!scalar s_b = "`r(sums)'"
fvrevar i.a#i.b
!sumv `r(varlist)'
!scalar s_c = "`r(sums)'"
fvrevar c.x#c.y
!sumv `r(varlist)'
!scalar s_d = "`r(sums)'"
fvrevar i.a if x < 5
!sumv `r(varlist)'
!scalar s_e = "`r(sums)'"
fvrevar i.a, stub(zz)
fvrevar i.a, stub(zz)
fvrevar x, stub(qq)
tsrevar x
tsrevar L.x
!tsset t
#caps =c(k),=wordcount("`r(varlist)'")
tsrevar x
tsrevar L.x
!sumv `r(varlist)'
!scalar s_f = "`r(sums)'"
#caps r(varlist),=c(k)
tsrevar L.x D.y x, list
#caps =c(k),=wordcount("`r(varlist)'")
tsrevar L(1/2).x
tsrevar L.x, stub(ts)
tsrevar i.a
fvrevar L.x
!sumv `r(varlist)'
!scalar s_g = "`r(sums)'"
fvrevar L.x i.b
#caps r(varlist),r(fvops),r(tsops)
fvexpand L.x
fvexpand L.x i.a
fvexpand L(0/2).x
fvexpand cL.x#i.b
fvexpand i.b#cL.x
fvexpand D.x LD.y S2.x F.x
"#,
    );
}

#[test]
fn fvrevar_tempvar_storage_characteristics_and_reuse() {
    run_spec(
        "ado_spine_fvrevar_chars",
        r#"clear all
set obs 12
gen a = mod(_n,3)
gen b = mod(_n,2) + 1
gen x = _n
gen y = _n^2
gen t = _n
replace a = . in 12
program define info, rclass
    local out ""
    foreach v of local 0 {
        local chars : char `v'[]
        local lab : variable label `v'
        local typ : type `v'
        local fmt : format `v'
        local cv ""
        foreach c of local chars {
            local cv `"`cv' `c'=[``v'[`c']']"'
        }
        local out `"`out' {`v' `typ' `fmt' [`lab'] `cv'}"'
    }
    return local info `"`out'"'
end
@cases
#caps r(varlist),=c(k)
fvrevar i.a
!info `r(varlist)'
!scalar i_a = `"`r(info)'"'
!scalar d_a = `"`: char _dta[]'"'
fvrevar i.a, stub(zz)
!scalar cz = c(k)
!drop __000000
fvrevar i.a
!info `r(varlist)'
!scalar i_b = `"`r(info)'"'
fvrevar i.a i.b x, list
fvrevar c.x#i.a, list
fvrevar y x, list
fvrevar i.b#c.y x a, list
!tsset t
tsrevar L.x
!info `r(varlist)'
!scalar i_c = `"`r(info)'"'
tsrevar D.x
!info `r(varlist)'
!scalar i_d = `"`r(info)'"'
fvrevar c.x#c.y
!info `r(varlist)'
!scalar i_e = `"`r(info)'"'
!gen double w = x
fvrevar c.w#c.x
!info `r(varlist)'
!scalar i_f = `"`r(info)'"'
!replace x = 100 in 1
fvrevar c.x#c.y
!summarize `r(varlist)', meanonly
!scalar sm1 = r(sum)
tsrevar L.x
!summarize `r(varlist)', meanonly
!scalar sm2 = r(sum)
tsrevar L.x, list
tsrevar x L.x, substitute
"#,
    );
}

// =============================================================================================
// _rmcoll
// =============================================================================================

#[test]
fn rmcoll_collinearity_factor_bases_samples_and_options() {
    run_spec(
        "ado_spine_rmcoll_core",
        r#"clear all
set obs 20
gen a = mod(_n,3)
gen b = mod(_n,2) + 1
gen x = _n
gen y = mod(_n*7, 11)
gen z = x + y
gen w = 2*x
gen k = 1
gen t = _n
gen v = mod(_n*3, 7)
gen wt = 1 + mod(_n, 4)
replace v = . in 3
@cases
#caps r(varlist),=r(k_omitted),r(fvops)
_rmcoll x y
_rmcoll x y z
_rmcoll x w
_rmcoll w x
_rmcoll x y z, noconstant
_rmcoll k x
_rmcoll k x, noconstant
_rmcoll x x
_rmcoll i.a x
_rmcoll i.a x, expand
_rmcoll i.a x y z, expand
_rmcoll i.a x y z
_rmcoll i.a##i.b
_rmcoll i.a##i.b, expand
_rmcoll x y z if x > 5
_rmcoll x y z in 1/10
_rmcoll x y z [fw=wt]
_rmcoll x y z [aw=wt]
_rmcoll x v
_rmcoll x y z, collinear
_rmcoll x y z, noskipline
_rmcoll i.a x, forcedrop
_rmcoll x y z, expand forcedrop
_rmcoll
_rmcoll nosuch
_rmcoll x y z if x > 100
_rmcoll 1.a 2.a x
_rmcoll o.x y
_rmcoll x w, collinear expand
#caps r(varlist),r(fvops),r(tsops)
!tsset t
_rmcoll L.x x
_rmcoll L.x x D.x
"#,
    );
}

#[test]
fn rmcoll_forcedrop_constants_factor_bases_and_unab() {
    // `forcedrop` cases whose dropped variable depends on an exact residual tie are left out.
    run_spec(
        "ado_spine_rmcoll_forcedrop_unab",
        r#"clear all
set obs 20
gen a = mod(_n,3)
gen b = mod(_n,2) + 1
gen x = _n
gen y = mod(_n*7, 11)
gen z = x + y
gen w = 2*x
gen k = 1
gen t = _n
gen q = mod(_n*5, 13)
gen r = y + q
gen c = 3
@cases
#caps r(varlist),=r(k_omitted)
_rmcoll x w, forcedrop
_rmcoll w x, forcedrop
_rmcoll x y q z r
_rmcoll k x, forcedrop
_rmcoll x k, forcedrop
_rmcoll k c x
_rmcoll x k c
_rmcoll x k c, forcedrop
_rmcoll z y x, forcedrop
_rmcoll y z x, forcedrop
_rmcoll i.b x
_rmcoll ib2.b x
_rmcoll ibn.b x
_rmcoll ibn.b x, noconstant
_rmcoll i.b x, noconstant
_rmcoll i.a#c.x x
_rmcoll i.a#c.x
_rmcoll 2.a x
_rmcoll 0.a 2.a x
_rmcoll i.a i.b x
_rmcoll x i.b
_rmcoll i.b i.b
_rmcoll i.a x if a == 1
_rmcoll i.a x if a == 1, expand
_rmcoll i.a#i.b
#caps zz
fvunab zz : i.a x y
fvunab zz : i.(a b)
fvunab zz : x-z
fvunab zz : i.a#c.x
fvunab zz : ib2.b w*
fvunab zz : L.x
fvunab zz : nosuch
tsunab zz : x-z
tsunab zz : L.x
tsunab zz : i.a
tsunab zz : L(1/2).x
tsunab zz : nosuch
"#,
    );
}

// =============================================================================================
// constraint / makecns
// =============================================================================================

#[test]
fn constraint_define_drop_dir_free_and_makecns() {
    run_spec(
        "ado_spine_constraint_core",
        r#"clear all
set obs 30
gen x1 = mod(_n*7, 11)
gen x2 = mod(_n*5, 13)
gen x3 = mod(_n*3, 17)
gen y = x1 + 2*x2 - x3 + mod(_n*11, 7)
gen g = mod(_n, 3)
@cases
#caps r(free),=r(k)
constraint free
constraint 1 x1 = x2
constraint free
constraint define 3 x1 + x2 = 1
constraint free
constraint 2 [y]x3 = 0
constraint free
#caps =0
!local c1 : constraint 1
!scalar t1 = `"`c1'"'
!local c3 : constraint 3
!scalar t3 = `"`c3'"'
!local c2 : constraint 2
!scalar t2 = `"`c2'"'
!local c9 : constraint 9
!scalar t9 = `"[`c9']"'
!local cd : constraint dir
!scalar tdir = `"`cd'"'
constraint dir
constraint list
constraint list 1 3
constraint drop 2
!local cd : constraint dir
!scalar tdir2 = `"`cd'"'
constraint 0 x1 = 1
constraint 2000 x1 = 1
constraint 1999 x1 = 1
constraint 5
constraint drop 7
constraint drop 1999 3
!local cd : constraint dir
!scalar tdir3 = `"`cd'"'
constraint define 4 x2 = 2*x1
constraint define 4 x2 = 3*x1
!local c4 : constraint 4
!scalar t4 = `"`c4'"'
constraint drop _all
!local cd : constraint dir
!scalar tdir4 = `"[`cd']"'
constraint 1 x1 = x2
constraint 2 x3 = 0.5
constraint 3 _cons = 1
!quietly regress y x1 x2 x3
#caps =r(k),=e(k_autoCns),r(clist)
makecns 1
!matrix C1 = e(Cns)
!scalar r1 = rowsof(C1)
!scalar c1c = colsof(C1)
!scalar v1 = C1[1,1]*1000 + C1[1,2]*100 + C1[1,3]*10 + C1[1,4] + C1[1,5]/10
!scalar cn1 = `"`: colfullnames C1'"'
makecns 1 2
!matrix C2 = e(Cns)
!scalar r2 = rowsof(C2)
!scalar v2 = C2[2,3]*10 + C2[2,5]
makecns
!matrix C3 = e(Cns)
!scalar r3 = rowsof(C3)
makecns 1 2, r
!matrix C4 = r(Cns)
!scalar r4 = rowsof(C4)
makecns 1 3
!matrix C5 = e(Cns)
!scalar v5 = C5[2,4]*10 + C5[2,5]
makecns 1 2, displaycns
makecns 8
makecns 1 8
!constraint 9 x1 = x1
makecns 9
!constraint 10 x1 + x2 = 3 + x2
makecns 10
!constraint 11 nosuch = 1
makecns 11
!constraint 12 x1 = x2
makecns 1 12
!constraint 13 [y]x1 = 2
makecns 13
!constraint 14 2*x1 - 3 = x2/2
makecns 14
!matrix C6 = e(Cns)
!scalar v6 = C6[1,1]*1000 + C6[1,2]*100 + C6[1,5]
"#,
    );
}

#[test]
fn constraint_number_bounds_clists_and_return_values() {
    run_spec(
        "ado_spine_constraint_clist",
        r#"clear all
set obs 30
gen x1 = mod(_n*7, 11)
gen x2 = mod(_n*5, 13)
gen x3 = mod(_n*3, 17)
gen y = x1 + 2*x2 - x3 + mod(_n*11, 7)
gen g = mod(_n, 3)
@cases
#caps r(free),=0
constraint 1999 x1 = 1
constraint free
constraint 1998 x1 = 1
constraint 1 x1 = 1
constraint free
constraint 5000 x1 = 1
constraint 99999 x1 = 1
constraint 1.5 x1 = 1
constraint -3 x1 = 1
constraint abc x1 = 1
constraint drop _all
constraint 1 x1 = x2
constraint 2 x3 = 0.5
constraint 3 x1 = x2
constraint 4 x1 + x2 = 2
constraint 5 x1 = 3
!quietly regress y x1 x2 x3
#caps r(clist),=r(k),=0
makecns
!scalar m0 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 1 2, r
!scalar m1 = `"`: r(matrices)' | `: r(scalars)'"'
!scalar m1e = strpos(`"`: e(matrices)'"', "Cns") > 0
!matrix C = r(Cns)
!scalar m1r = rowsof(C)
!scalar m1c = `"`: colfullnames C'"'
!scalar m1v = C[1,1]*1000 + C[1,2]*100 + C[1,3]*10 + C[1,5]
makecns 1 2
!scalar m2 = `"`: r(matrices)' | `: r(scalars)' | `: r(macros)' | `: e(scalars)'"'
!scalar m2e = strpos(`"`: e(matrices)'"', "Cns") > 0
!matrix C = e(Cns)
!scalar m2r = rowsof(C)
makecns 1 3
!matrix C = e(Cns)
!scalar m3r = rowsof(C)
makecns 1 4 5
!matrix C = e(Cns)
!scalar m4r = rowsof(C)
makecns 1-3
makecns 1/2
makecns 3 1
!matrix C = e(Cns)
!scalar m5r = rowsof(C)
!scalar m5v = C[1,1]*10 + C[1,2]
makecns 2, nocnsnotes
makecns 2, displaycns
makecns 2, foo
!scalar m6 = strpos(`"`: e(matrices)'"', "Cns") > 0
!ereturn clear
makecns 1
"#,
    );
}

#[test]
fn makecns_auto_rows_multi_equation_and_posted_estimates() {
    run_spec(
        "ado_spine_constraint_equations",
        r#"clear all
set obs 30
gen x1 = mod(_n*7, 11)
gen x2 = mod(_n*5, 13)
gen x3 = mod(_n*3, 17)
gen y = x1 + 2*x2 - x3 + mod(_n*11, 7)
gen g = mod(_n, 3)
gen x4 = 2*x1
constraint 1 x1 = x2
constraint 2 x3 = 0.5
constraint 2000 x1 = 1
constraint 3 2.g = 1
constraint 4 x1 = 1
quietly regress y x1 x2 x3
@cases
#caps r(clist),=r(k),=r(k_autoCns),r(cns1),r(cns2),=e(k_autoCns)
makecns 1 2, r
makecns 1 2
makecns 2000
!quietly regress y i.g x1
makecns 3
!matrix C = e(Cns)
!scalar a1r = rowsof(C)
!scalar a1c = `"`: colfullnames C'"'
!scalar a1v = `"`=C[1,1]' `=C[1,2]' `=C[1,3]' `=C[1,4]' `=C[1,5]' `=C[1,6]'"'
!scalar a1w = `"`=C[2,1]' `=C[2,2]' `=C[2,3]' `=C[2,4]' `=C[2,5]' `=C[2,6]'"'
makecns 3, r
!quietly regress y x1 x4 x2
makecns 1
!matrix C = e(Cns)
!scalar a2r = rowsof(C)
!scalar a2v = `"`=C[1,1]' `=C[1,2]' `=C[1,3]' `=C[1,4]' `=C[1,5]'"'
!scalar a2w = `"`=C[2,1]' `=C[2,2]' `=C[2,3]' `=C[2,4]' `=C[2,5]'"'
makecns 4
!matrix C = e(Cns)
!scalar a3r = rowsof(C)
!quietly regress y x1 x2 x3
!matrix b0 = e(b)
!matrix V0 = e(V)
!ereturn post b0 V0
makecns 1 2
!matrix C = e(Cns)
!scalar a4r = rowsof(C)
!scalar a4c = `"`: colfullnames C'"'
!matrix b1 = (1, 2, 3)
!matrix colnames b1 = eq1:x1 eq1:x2 eq2:x1
!ereturn post b1
!constraint 6 [eq1]x1 = [eq2]x1
!constraint 7 [eq2]x1 = 4
makecns 6 7
!matrix C = e(Cns)
!scalar a5c = `"`: colfullnames C'"'
!scalar a5v = `"`=C[1,1]' `=C[1,2]' `=C[1,3]' `=C[1,4]' | `=C[2,1]' `=C[2,2]' `=C[2,3]' `=C[2,4]'"'
makecns 1
!constraint 8 [eq1]x1 + [eq1]x2 = 0
makecns 8
"#,
    );
}

#[test]
fn makecns_normal_forms_failures_and_cns_removal() {
    run_spec(
        "ado_spine_constraint_forms",
        r#"clear all
set obs 30
gen x1 = mod(_n*7, 11)
gen x2 = mod(_n*5, 13)
gen x3 = mod(_n*3, 17)
gen y = x1 + 2*x2 - x3 + mod(_n*11, 7)
gen g = mod(_n, 3)
gen x4 = 2*x1
constraint 1 x1 = x2
constraint 2 2*x1 - 3 = x2/2
constraint 3 x1 + x2 + x3 = 1.25
constraint 4 -x1 = 0
constraint 5 _b[x1] = _b[x3]
constraint 6 x1 = 0.000001
constraint 7 3*x2 = 1e10
constraint 8 _cons = -2
constraint 9 nosuch = 3
constraint 10 x1 x2 = 1
constraint 11 x1 = x2 = x3
constraint 12 (x1 + x2)/2 = 1
constraint 13 x1*x2 = 1
quietly regress y x1 x4 x2
@cases
#caps r(clist),=r(k),=r(k_autoCns),=e(k_autoCns)
makecns 1, r
!scalar s1 = `"`: colfullnames e(b)'"'
!matrix C = e(Cns)
!scalar s2 = `"`: colfullnames C'"'
!quietly regress y x1 x2 x3
!scalar s3 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 9
!scalar s4 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 2 3 4 5 6 7 8, r
!scalar t2 = `"`r(cns2)'"'
!scalar t3 = `"`r(cns3)'"'
!scalar t4 = `"`r(cns4)'"'
!scalar t5 = `"`r(cns5)'"'
!scalar t6 = `"`r(cns6)'"'
!scalar t7 = `"`r(cns7)'"'
!scalar t8 = `"`r(cns8)'"'
!scalar t1 = `"`r(cns1)'"'
!matrix C = e(Cns)
!scalar s5 = rowsof(C)
makecns 10
!scalar e10 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 11
!scalar e11 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 12, r
!scalar t12 = `"`r(cns1)'"'
!scalar e12 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 13
!scalar e13 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 1
makecns 99, r
!scalar s6 = strpos(`"`: e(matrices)'"', "Cns") > 0
makecns 1 99, r
!matrix C = e(Cns)
!scalar s7 = rowsof(C)
makecns 1, foo
!scalar s8 = strpos(`"`: e(matrices)'"', "Cns") > 0
!constraint drop _all
makecns
!scalar s9 = strpos(`"`: e(matrices)'"', "Cns") > 0
"#,
    );
}

// =============================================================================================
// _estimates / _return holds
// =============================================================================================

#[test]
fn estimates_hold_unhold_copy_restore_nullok_varname() {
    run_spec(
        "ado_spine_estimates_hold",
        r#"clear all
set obs 30
gen x1 = mod(_n*7, 11)
gen x2 = mod(_n*5, 13)
gen y = x1 + 2*x2 + mod(_n*11, 7)
quietly regress y x1 x2
@cases
#caps e(cmd),=e(N),=0
_estimates hold h1
!scalar a1 = `"`: e(scalars)'|`: e(macros)'|`: e(matrices)'"'
!quietly summarize y if e(sample)
!scalar a2 = r(N)
_estimates dir
!scalar a3 = `"`r(names)'"'
_estimates hold h1
_estimates unhold h1
!scalar a4 = `"`e(cmd)'|`e(depvar)'"'
_estimates unhold h1
_estimates hold h2, copy
!scalar a5 = `"`e(cmd)'"'
!quietly regress y x1 if x1 > 3
!scalar a6 = e(N)
_estimates unhold h2
!scalar a7 = e(N)
_estimates hold h3, restore
!scalar a8 = `"`e(cmd)'"'
_estimates hold h4, nullok
!scalar a9 = `"`e(cmd)'"'
_estimates hold h5, nullok
!ereturn clear
_estimates hold h6
_estimates hold h6, nullok
_estimates dir
!scalar b1 = `"`r(names)'"'
_estimates drop h5
_estimates dir
!scalar b2 = `"`r(names)'"'
_estimates unhold h4
!scalar b3 = e(N)
_estimates clear
_estimates dir
!scalar b4 = `"`r(names)'"'
_estimates hold h7, varname(hv)
!quietly regress y x2
_estimates hold h8, varname(hv2) copy
!capture confirm variable hv2
!scalar b5 = _rc
!quietly summarize hv2
!scalar b6 = r(sum)
_estimates unhold h8
!capture confirm variable hv2
!scalar b7 = _rc
_estimates unhold h3
!scalar b8 = e(N)
_estimates unhold nosuch
_estimates hold 1bad
"#,
    );
}

#[test]
fn return_hold_restore_drop_and_program_scoping() {
    let script = r#"clear all
set obs 30
gen x1 = mod(_n*7, 11)
gen x2 = mod(_n*5, 13)
gen y = x1 + 2*x2 + mod(_n*11, 7)
quietly summarize y
_return hold rh1
scalar c1 = r(N)
scalar c1b = `"`: r(scalars)'"'
quietly summarize x1
_return restore rh1
scalar c2 = r(mean)
capture _return restore rh1
scalar c2rc = _rc
quietly summarize x2
_return hold rh2
_return restore rh2, hold
scalar c3 = r(mean)
quietly summarize y
_return restore rh2
scalar c4 = r(mean)
capture _return restore rh2
scalar c4rc = _rc
_return hold rh3
capture _return hold rh3
scalar c5rc = _rc
_return drop rh3
capture _return restore rh3
scalar c6rc = _rc
quietly summarize x1
_return hold rh4
capture _return drop _all
scalar c7rc = _rc
capture _return restore rh4
scalar c8rc = _rc
capture _return dir
scalar c9rc = _rc
capture _return hold
scalar c10rc = _rc
capture noisily _return hold 9x
scalar c11rc = _rc
program define rprog, rclass
    quietly summarize x2
    _return hold inner
    return scalar z = 5
    _return restore inner
end
rprog
scalar c12 = r(mean)
scalar c13 = r(z)
program define rprog2, rclass
    quietly summarize x1
    _return hold inner2
    return scalar z = 7
end
rprog2
scalar c14 = r(z)
scalar c15 = r(mean)
capture _return restore inner2
scalar c16rc = _rc
quietly summarize y
_return hold rh5
quietly summarize x1
_return hold rh6
_return restore rh5
scalar c17 = r(mean)
_return restore rh6
scalar c18 = r(mean)
* @OBSERVE
"#;
    run(&scalar_case("ado_spine_return_hold", script));
}

// =============================================================================================
// _parse, _vce_parserun, nobreak, _assert, cscript, has_eprop()
// =============================================================================================

#[test]
fn parse_comma_expand_and_combine() {
    let script = r#"clear all
set obs 5
gen x = _n
local 0 `"y x1 x2 if x > 2, robust level(90)"'
_parse comma lhs rhs : 0
scalar p1 = `"[`lhs']|[`rhs']"'
local 0 `"y x1 x2"'
_parse comma lhs rhs : 0
scalar p2 = `"[`lhs']|[`rhs']"'
local 0 `"y "a,b" (c, d), opt(1, 2)"'
_parse comma lhs rhs : 0
scalar p3 = `"[`lhs']|[`rhs']"'
local 0 `", only"'
_parse comma lhs rhs : 0
scalar p4 = `"[`lhs']|[`rhs']"'
local 0 `"(y x1, robust) (z x2) if x > 1 in 1/4, level(90) tight"'
_parse expand eq gl : 0
scalar e1 = `"`eq_n'|`eq_1'|`eq_2'|`eq_3'|`gl_if'|`gl_in'|`gl_op'"'
local 0 `"(y x1) (z x2), common(level(90)) "'
_parse expand eq gl : 0
scalar e2 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'"'
local 0 `"(y x1) (z x2), level(90) noconst"'
_parse expand eq gl : 0, common(level(passthru))
scalar e3 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'"'
local 0 `"y x1 x2, robust"'
_parse expand eq gl : 0
scalar e4 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'"'
local 0 `"(y x1 [fw=x]) (z x2 if x > 2)"'
_parse expand eq gl : 0
scalar e5 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'"'
local 0 `"(y x1) [aw=x] (z x2)"'
capture noisily _parse expand eq gl : 0
scalar e6rc = _rc
scalar e6 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'|`gl_wt'"'
local 0 `"(y x1) (z x2) [aw=x], gweight"'
capture noisily _parse expand eq gl : 0, gweight
scalar e7rc = _rc
scalar e7 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'|`gl_wt'"'
local 0 `"(y x1"'
capture noisily _parse expand eq gl : 0
scalar e8rc = _rc
local 0 `"a b c"'
capture noisily _parse combine x : 0
scalar c1rc = _rc
scalar c1 = `"`x'"'
local 0 `"a b c"'
capture noisily _parse comma lhs : 0
scalar p5rc = _rc
capture noisily _parse nosuch a b : 0
scalar p6rc = _rc
local 0 `"(y x1) (z x2), level(90) noconst"'
_parse expand eq gl : 0, common(level noconst)
scalar e9 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'"'
local 0 `"(y x1 , a) (z x2, b), c"'
_parse expand eq gl : 0
scalar e10 = `"`eq_n'|`eq_1'|`eq_2'|`gl_if'|`gl_in'|`gl_op'"'
* @OBSERVE
"#;
    run(&scalar_case("ado_spine_parse", script));
}

#[test]
fn vce_parserun_nobreak_assert_cscript_and_has_eprop() {
    // `cscript` clears everything (scalars and, unlike `clear all`, global macros), so it runs
    // first; `cs2` checks that the second call dropped the global the first call's results
    // were kept in. The `vce(bootstrap)` path of `_vce_parserun` is left out: it hands off to
    // the `bootstrap` prefix, which Rustata does not run yet.
    // `adofile` lists the header lines of the file it names, so it names a staged self-written
    // `.ado` without header lines: the golden must never record an official file's.
    const CS_SYNTH_ADO: &[u8] = b"program define cs_synth\n    display 1\nend\n";
    let script = r#"clear all
set obs 10
constraint 1 x = 1
capture noisily cscript "test title" adofile cs_synth
global CS2 "`=_rc' `=c(N)' [`: constraint dir']"
set obs 10
constraint 2 x = 2
program define leftover
end
capture noisily cscript
scalar cs1rc = _rc
scalar cs1n = c(N)
scalar cs2 = "$CS2"
scalar cs4 = `"[`: constraint dir']"'
capture leftover
scalar cs5 = _rc
set obs 10
gen x = _n
gen y = mod(_n*7, 11)
scalar cs3 = c(k)
program define mywrap, eclass
    _vce_parserun mywrap, noeqlist : `0'
    scalar v_exit = `"`s(exit)'"'
    scalar v_s = `"[`s(vcetype)']|[`s(after)']|[`s(before)']"'
    if "`s(exit)'" != "" {
        exit
    }
    syntax varlist [if] [in] [, vce(passthru) *]
    regress `varlist' `if' `in', `vce'
end
mywrap y x
scalar m1 = e(N)
scalar m1s = `"`e(vce)'"'
mywrap y x, vce(robust)
scalar m2s = `"`e(vce)'"'
scalar m2x = v_exit
scalar m2v = v_s
mywrap y x if x > 2, vce(r) level(90)
scalar m3v = v_s
mywrap y x, vce(cluster x)
scalar m4v = v_s
mywrap y x, robust
scalar m5v = v_s
capture noisily _vce_parserun
scalar m4rc = _rc
sreturn clear
capture noisily nobreak scalar n1 = 5
scalar n1rc = _rc
nobreak {
    scalar n2 = 6
}
capture noisily nobreak {
    scalar n3 = 7
    error 459
}
scalar n3rc = _rc
capture noisily _assert 1 == 1
scalar a1rc = _rc
capture noisily _assert 1 == 2
scalar a2rc = _rc
capture noisily _assert 1 == 2, rc(459)
scalar a3rc = _rc
capture noisily _assert 1 == 2, msg("custom message") rc(7)
scalar a4rc = _rc
capture noisily _assert x > 0
scalar a5rc = _rc
capture noisily _assert
scalar a6rc = _rc
capture noisily _assert "a" == "a"
scalar a7rc = _rc
quietly regress y x
scalar hp1 = has_eprop(b)
scalar hp2 = has_eprop(V)
scalar hp3 = has_eprop(svyb)
scalar hp4 = has_eprop(mi)
scalar hp5 = `"`e(properties)'"'
capture ereturn local properties "b V svyb"
scalar hp5rc = _rc
program define postp, eclass
    tempname b
    matrix `b' = (1)
    ereturn post `b', properties("b V svyb")
end
postp
scalar hp5b = `"`e(properties)'"'
scalar hp6 = has_eprop(svyb)
scalar hp7 = has_eprop(sv)
ereturn clear
scalar hp8 = has_eprop(b)
* @OBSERVE
"#;
    run(&scalar_case("ado_spine_wrapper_helpers", script)
        .with_input_file("cs_synth.ado", CS_SYNTH_ADO.to_vec())
        .with_pinned_source(
            "cs_synth.ado",
            sha256_hex(CS_SYNTH_ADO),
            "synthetic fixture authored inline in this file (no StataCorp source)",
        ));
}

// =============================================================================================
// byable(onecall | recall)
// =============================================================================================

#[test]
fn byable_onecall_programs_see_by_state() {
    let script = r#"clear all
set obs 12
gen g = mod(_n, 3)
gen h = mod(_n, 2)
gen x = _n
gen y = mod(_n*7, 11)
program define o1, byable(onecall)
    syntax [varlist] [if] [in]
    global LOG `"$LOG [o1 `=_by()' `_byvars' n=`=_N']"'
end
program define o2, byable(onecall)
    syntax [varlist] [if] [in]
    marksample touse
    global LOG `"$LOG [o2 `=_by()' `_byvars']"'
end
program define o3, byable(onecall)
    syntax [varlist] [if] [in]
    marksample touse
    quietly count if `touse'
    global LOG `"$LOG [o3 `=_by()' N=`r(N)']"'
end
program define o4, byable(onecall)
    syntax [varlist] [if] [in] [, BY(varlist)]
    global LOG `"$LOG [o4 `=_by()' `_byvars' by=`by']"'
end
program define o5, byable(onecall)
    global LOG `"$LOG [o5 `=_by()' `_byvars' 0=`0']"'
end
program define o6, byable(onecall)
    syntax varlist [if]
    marksample touse, novarlist
    quietly count if `touse'
    global LOG `"$LOG [o6 `=_by()' N=`r(N)' `_byvars']"'
end
program define o7, byable(onecall)
    syntax varlist [if]
    tempvar t
    mark `t' `if'
    quietly count if `t'
    global LOG `"$LOG [o7 N=`r(N)']"'
    if _by() {
        quietly by `_byvars': gen double grpN = _N
        quietly summarize grpN
        global LOG `"$LOG [o7b `r(min)' `r(max)']"'
        drop grpN
    }
end
global LOG ""
capture noisily o1 x
scalar r1 = _rc
capture noisily bysort g: o1 x
scalar r2 = _rc
capture noisily o2 x
scalar r3 = _rc
capture noisily bysort g: o2 x
scalar r4 = _rc
capture noisily o3 x
scalar r5 = _rc
capture noisily bysort g: o3 x if y > 2
scalar r6 = _rc
capture noisily o4 x
scalar r7 = _rc
capture noisily bysort g: o4 x
scalar r8 = _rc
capture noisily o4 x, by(h)
scalar r9 = _rc
capture noisily bysort g h: o5 x if y > 3, opt
scalar r10 = _rc
capture noisily o6 x if y > 2
scalar r11 = _rc
capture noisily bysort g: o6 x if y > 2
scalar r12 = _rc
capture noisily bysort g: o7 x if y > 2
scalar r13 = _rc
capture noisily by g, rc0: o5 x
scalar r14 = _rc
scalar lg = `"$LOG"'
* @OBSERVE
"#;
    run(&scalar_case("ado_spine_byable_onecall", script));
}

#[test]
fn byable_recall_runs_once_per_group_with_restricted_samples() {
    let script = r#"clear all
set obs 12
gen g = mod(_n, 3)
gen h = mod(_n, 2)
gen x = _n
gen y = mod(_n*7, 11)
program define rr, byable(recall)
    syntax [varlist] [if] [in]
    quietly count if x > 0
    local c1 = r(N)
    quietly count
    local c2 = r(N)
    tempvar m
    mark `m' `if'
    quietly count if `m'
    local c3 = r(N)
    marksample t2, novarlist
    quietly count if `t2'
    local c4 = r(N)
    quietly summarize x
    local c5 = r(N)
    global LOG `"$LOG [`c1' `c2' `c3' `c4' `c5' i=`=_byindex()' a=`=_byn1()' b=`=_byn2()' rc0=`_byrc0']"'
end
program define oo, byable(onecall)
    global LOG `"$LOG [oo rc0=`_byrc0' i=`=_byindex()']"'
end
program define plain
    global LOG `"$LOG [plain]"'
end
global LOG ""
sort g x
capture noisily by g: rr x if y > 1
scalar r1 = _rc
capture noisily by g, rc0: rr x
scalar r2 = _rc
capture noisily by g, rc0: oo x
scalar r3 = _rc
capture noisily rr x
scalar r4 = _rc
capture noisily oo x
scalar r5 = _rc
capture noisily by g: rr x in 2/5
scalar r6 = _rc
capture noisily by g: plain
scalar r7 = _rc
scalar lg = `"$LOG"'
* @OBSERVE
"#;
    run(&scalar_case("ado_spine_byable_recall", script));
}

// =============================================================================================
// _coef_table / _coef_table_header / _bs_display
// =============================================================================================

#[test]
fn coef_table_rebuilds_r_table_and_validates_estimates() {
    // `r()` name lists are left out: Stata's include `PT_*` display internals.
    let script = r#"clear all
set obs 30
gen x1 = mod(_n*7, 11)
gen x2 = mod(_n*5, 13)
gen y = x1 + 2*x2 + mod(_n*11, 7)
quietly regress y x1 x2
matrix T0 = r(table)
capture noisily _coef_table
scalar k1rc = _rc
matrix T1 = r(table)
scalar k1r = rowsof(T1)
scalar k1c = colsof(T1)
scalar k1n = `"`: rowfullnames T1'"'
scalar k1d = mreldif(T1, T0)
scalar k1l = r(level)
scalar k1e = r(k_eform)
capture noisily _coef_table_header
scalar k2rc = _rc
scalar k2 = `"`: r(scalars)'|`: r(macros)'|`: r(matrices)'"'
capture noisily _coef_table, level(90)
scalar k3rc = _rc
matrix T3 = r(table)
scalar k3 = T3[5,1]
scalar k3l = r(level)
capture noisily _coef_table, eform(OR)
scalar k4rc = _rc
matrix T4 = r(table)
scalar k4 = T4[1,1]
scalar k4n = `"`: rowfullnames T4'"'
capture noisily _coef_table, neq(1) noomitted
scalar k5rc = _rc
matrix b = (1, 2, 3)
matrix V = (4, 0, 0 \ 0, 9, 0 \ 0, 0, 16)
matrix colnames b = a b c
matrix colnames V = a b c
matrix rownames V = a b c
ereturn post b V
capture noisily _coef_table
scalar k6rc = _rc
matrix T6 = r(table)
scalar k6 = T6[3,2]*1000 + T6[2,2]
scalar k6p = T6[4,1]
scalar k6df = T6[7,1]
scalar k6cv = T6[8,1]
scalar k6n = `"`: rowfullnames T6'"'
matrix b = (1, 2, 3)
matrix V = (4, 0, 0 \ 0, 9, 0 \ 0, 0, 16)
matrix colnames b = a b c
matrix colnames V = a b c
matrix rownames V = a b c
ereturn post b V, dof(20)
capture noisily _coef_table
scalar k7rc = _rc
matrix T7 = r(table)
scalar k7p = T7[4,1]
scalar k7df = T7[7,1]
scalar k7cv = T7[8,1]
capture noisily _coef_table_header
scalar k8rc = _rc
ereturn clear
capture noisily _coef_table
scalar k9rc = _rc
quietly regress y x1 x2
capture noisily _bs_display
scalar k10rc = _rc
capture noisily _bs_display, level(90)
scalar k11rc = _rc
* @OBSERVE
"#;
    run(&scalar_case("ado_spine_coef_table", script));
}

// =============================================================================================
// display in <color> / as <style>; empty weights
// =============================================================================================

#[test]
fn display_in_colors_and_as_styles() {
    run_spec(
        "ado_spine_display_in",
        r#"clear all
set obs 3
gen x = _n
@cases
#caps =0
display in gr "a"
display in green "a"
display in g "a"
display in gre "a"
display in ye "a"
display in y "a"
display in yel "a"
display in yellow "a"
display in wh "a"
display in w "a"
display in white "a"
display in bl "a"
display in b "a"
display in blue "a"
display in red "a"
display in r "a"
display in re "a"
display in smcl "a"
display in sm "a"
display in text "a"
display in result "a"
display in error "a"
display in input "a"
display in txt "a"
display in res "a"
display as gr "a"
display as ye "a"
display as red "a"
display as smcl "a"
display as txt "a"
display as res "a"
display as err "a"
display as inp "a"
display as te "a"
display as t "a"
display as r "a"
display as e "a"
display as error "a"
display as result "a"
display as text "a"
display in gr "a" in ye "b" _col(5) in wh "c"
display in
display in + 1
display in*2
"#,
    );
}

#[test]
fn empty_weight_clauses_mean_no_weight() {
    run_spec(
        "ado_spine_empty_weights",
        r#"clear all
set obs 20
gen x = mod(_n*7, 11)
gen y = x + mod(_n*5, 13)
gen w = 1 + mod(_n, 3)
program define sw
    syntax varlist [if] [in] [aw fw iw pw]
    global WT `"[`weight'][`exp']"'
end
@cases
#caps =e(N),=r(N),=`"$WT"'
regress y x []
regress y x [ ]
regress y x [], robust
regress y x [] if x > 2
regress y x if x > 2 []
summarize x []
count []
sw x []
sw x [ ]
sw x [] if x > 1
sw x [fw=w]
#caps =0
regress y x [fw]
regress y x [fw=]
regress y x [=w]
regress y x [foo=w]
regress y x [fw=nosuch]
regress y x [w]
sw x [fw]
sw x [=w]
sw x [foo=w]
regress y x [] []
regress y x [aw=w] []
#caps =e(N),=r(N)
!replace y = y > 8
logit y x []
!replace y = x + mod(_n*5, 13)
areg y x [], absorb(w)
summarize x [ ], detail
mean x []
tabulate w []
#caps =_N
collapse (mean) x [], by(w)
"#,
    );
}

// =============================================================================================
// c() preamble values
// =============================================================================================

#[test]
fn c_preamble_values_set_level_and_seed_round_trip() {
    let script = r#"clear all
scalar c1 = c(stata_version)
scalar c2 = c(level)
scalar c5 = c(born_date)
scalar c6 = c(flavor)
scalar c7 = c(os)
scalar c9 = c(machine_type)
scalar c10 = c(bit)
scalar c11 = c(SE)
scalar c13 = `"`c(stata_version)'|`c(level)'|`c(flavor)'|`c(os)'|`c(bit)'|`c(SE)'|`c(machine_type)'"'
scalar c14 = c(edition)
scalar c15 = c(edition_real)
scalar c16 = c(byteorder)
scalar c17 = c(hostname) == ""
scalar c18 = c(username) == ""
scalar c19 = c(mode)
scalar c20 = c(console)
scalar c21 = c(more)
scalar c22 = c(rmsg)
scalar c23 = c(maxvar)
scalar c24 = c(changed)
scalar c25 = c(filename)
scalar c26 = c(filedate)
scalar c27 = c(alpha)
scalar c28 = c(ALPHA)
scalar c29 = c(Mons)
scalar c30 = c(Months)
scalar c31 = c(Wdays)
scalar c32 = c(Weekdays)
scalar c33 = c(rc)
scalar c34 = c(epsdouble)
scalar c35 = c(smallestdouble)
scalar c36 = c(epsfloat)
scalar c37 = c(max_N_theory)
scalar c38 = c(level) + 1
set level 90
scalar c39 = c(level)
scalar c41 = c(type)
scalar c42 = c(dp)
scalar c43 = c(linesize)
scalar c44 = c(pagesize)
scalar c45 = c(varabbrev)
scalar c46 = c(emptycells)
scalar c47 = c(maxiter)
scalar c48 = c(searchdefault)
scalar c49 = c(noisily)
scalar c50 = c(rng)
scalar c51 = c(rng_current)
scalar c52 = regexm(c(current_date), "^[ 0-9][0-9] [A-Z][a-z][a-z] [0-9][0-9][0-9][0-9]$")
scalar c53 = regexm(c(current_time), "^[0-9][0-9]:[0-9][0-9]:[0-9][0-9]$")
scalar c54 = c(stata_version) >= 19
scalar c56 = c(k)
scalar c57 = c(N)
scalar c58 = c(width)
scalar c60 = c(niceness)
scalar c61 = c(trace)
scalar c62 = c(level) == 90
capture set level 9
scalar l1rc = _rc
capture set level 99.995
scalar l2rc = _rc
capture set level 99.99
scalar l3rc = _rc
scalar l3 = c(level)
set level 95
set type double
scalar t1 = c(type)
set type float
set obs 5
set seed 12345
local s = c(seed)
gen double u1 = runiform()
set seed `s'
gen double u2 = runiform()
scalar sd1 = (u1[1] == u2[1]) & (u1[5] == u2[5])
scalar sd2 = strlen(`"`s'"') > 0
* @OBSERVE
"#;
    let case = scalar_case("ado_spine_c_values", script);
    // The offline recording comes from Linux x86-64. Check the exact native
    // values on macOS, including their expansion inside the combined macro.
    #[cfg(target_os = "macos")]
    {
        use rustata_stata_test::{
            DifferentialEngine, ExecutionMode, RustataEngine, ScalarValue, assert_parity,
        };
        if ExecutionMode::from_env().unwrap() == ExecutionMode::GoldenOnly {
            let mut expected = store().load(&case.case_id).unwrap().observation;
            let machine = if cfg!(target_arch = "aarch64") {
                "Mac (Apple Silicon)"
            } else {
                "Mac (Intel 64-bit)"
            };
            for (name, recorded, native) in [
                ("c7", "Unix", "MacOSX".to_owned()),
                ("c9", "PC (64-bit x86-64)", machine.to_owned()),
                (
                    "c13",
                    "19.5|95|IC|Unix|64|1|PC (64-bit x86-64)",
                    format!("19.5|95|IC|MacOSX|64|1|{machine}"),
                ),
            ] {
                let value = expected
                    .scalars
                    .get_mut(&format!("scalar({name})"))
                    .unwrap();
                assert_eq!(*value, ScalarValue::String(recorded.to_owned()));
                *value = ScalarValue::String(native);
            }
            let actual = RustataEngine::new().execute(&case).unwrap();
            assert_parity(&case, &expected, &actual).unwrap();
            return;
        }
    }
    run(&case);
}
