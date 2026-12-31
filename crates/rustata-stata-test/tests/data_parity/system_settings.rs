//! `c()` settings that are limits or that `set` starts with: the same value as a macro, in an
//! expression and in Mata.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[track_caller]
fn check(name: &str, script: &str, scalars: &[&str]) {
    let case = DiffCase::new(name, script)
        .require_scalars(scalars.iter().map(|name| format!("scalar({name})")))
        .compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e}"));
}

/// One row for each setting: its macro, its expression, Mata's `st_global()` in brackets, and what
/// `st_numscalar()` or `st_strscalar()` finds.
#[test]
fn system_settings_as_macro_expression_and_in_mata() {
    let script = r#"
clear all
local names adosize charset checksum clevel cmdlen coeftabresults collect_double collect_label ///
    collect_warn docx_hardbreak docx_maxtable docx_paramode dots dtascomplevel dyndoc_version ///
    eqlen fvbase fvlabel fvtrack fvwrap fvwrapon graphics httpproxy httpproxyauth httpproxyport ///
    iterlog linegap logmsg macrolen matacache matalnum matamofirst mataoptimize ///
    max_N_current max_cmdlen max_it_cvars max_it_fvars max_k_current max_k_theory max_macrolen ///
    max_matdim max_matsize max_memory max_preservemem max_width_current max_width_theory maxdb ///
    maxstrlvarlen maxstrvarlen maxvlabellen min_matsize min_memory namelenbyte namelenchar ///
    netdebug printcolor rmsg_time rngstream scheme scrollbufsize sortmethod timeout1 timeout2 ///
    tracedepth traceexpand traceindent tracenumber tracesep varlabelpos virtual ///
    N k version version_rng maxvar level pi filename copycolor frame more type nosuchsetting
quietly set obs `: word count `names''
generate str80 answers = ""
mata:
void ask(real scalar i, string scalar name)
{
    real matrix number
    string matrix text
    string scalar found
    number = st_numscalar(name)
    text = st_strscalar(name)
    found = " [" + st_global(name) + "]"
    if (rows(number)) found = found + " number " + strofreal(number, "%18.0g")
    if (rows(text)) found = found + " text " + text
    st_sstore(i, "answers", st_sdata(i, "answers") + found)
}
end
local i = 0
foreach v of local names {
    local ++i
    local expression
    if "`v'" != "nosuchsetting" {
        local expression `=c(`v')'
    }
    quietly replace answers = "`v': `c(`v')', `expression'," in `i'
    mata: ask(`i', "c(`v')")
}
* @OBSERVE
"#;
    check(
        "system_settings_as_macro_expression_and_in_mata",
        script,
        &[],
    );
}

/// The limits in conditions, where a missing value would count as larger than any length.
#[test]
fn system_limits_in_conditions() {
    let script = r#"
clear all
quietly set obs 3
generate strL text = "a" * cond(_n == 1, 10, cond(_n == 2, 2045, 2046))
generate byte too_long = length(text) > c(maxstrvarlen)
generate byte long_macro = strlen(text) > `c(maxstrvarlen)'
mata:
lengths = strlen(st_sdata(., "text"))
st_numscalar("longest", max(lengths) <= st_numscalar("c(maxstrvarlen)"))
st_numscalar("same", st_numscalar("c(maxstrvarlen)") == c("maxstrvarlen"))
end
scalar branch = 0
if 3000 > c(maxstrvarlen) {
    scalar branch = 1
}
scalar matrix_fits = 12000 <= c(max_matdim)
scalar name_fits = 33 <= c(namelenchar)
matrix limits = (c(maxstrvarlen), c(max_matdim), c(clevel))
scalar in_matrix = limits[1, 1] + limits[1, 2]
drop text
* @OBSERVE
"#;
    check(
        "system_limits_in_conditions",
        script,
        &[
            "longest",
            "same",
            "branch",
            "matrix_fits",
            "name_fits",
            "in_matrix",
        ],
    );
}

/// `c()` shows what `set` and `mata set` have set, also after `clear all`, so that a do-file can
/// put it back.
#[test]
fn system_settings_after_set() {
    let script = r#"
set scheme s1color
set tracedepth 9
mata: mata set matamofirst on
clear all
quietly set obs 70
generate str40 did = ""
generate int rc = .
generate str20 now = ""
quietly replace did = "`c(scheme)' `c(tracedepth)' `c(matamofirst)'" in 70
local i = 0
foreach line in "scheme s1mono" "scheme s2color, permanentl" "scheme s2mono, bad" "SCHEME s1color" ///
    "tracedepth 3" "tracedepth 0" "tracedepth x" "tracedepth 32001" "TRACEDEPTH 4" "timeout1 60" "timeout1 0" "timeout1 32001" ///
    "timeout2 61" "timeout2 32001" "HTTPPROXY on" "matamofirst off" "matacache 400" "matacache 9" ///
    "httpproxy on" "httpproxy x" "httpproxy off" "matalnum on" "matalnum off" ///
    "mataoptimize off" "mataoptimize on" "rngstream 3" "rngstream 0" "rngstream 1+1" "rngstream 32769" "rngstream x" "maxdb 200" "linegap 2" ///
    "scrollbufsize 200000" "varlabelpos 20" "virtual on" {
    local ++i
    local setting : word 1 of `line'
    capture set `line'
    quietly replace rc = _rc in `i'
    quietly replace did = "`line'" in `i'
    quietly replace now = "`c(`setting')'" in `i'
}
foreach line in "mataoptimize off" "mataoptimize x" "matalnum on" "matamofirst on" ///
    "matacache 1000" "matac 500" "matacache 0" {
    local ++i
    capture mata: mata set `line'
    quietly replace rc = _rc in `i'
    quietly replace did = "mata set `line'" in `i'
    local now `c(mataoptimize)' `c(matalnum)' `c(matamofirst)' `c(matacache)' `: set matacache'
    quietly replace now = "`now'" in `i'
}
local kept : set matacache
mata: mata set matacache 100
mata: mata set matacache `kept'
local ++i
quietly replace did = "`c(matacache)' `: set rngstream'" in `i'
foreach setting in adosize clevel iterlog virtual {
    quietly replace did = did + " `: set `setting''" in `i'
}
set scheme s1mono
foreach maxvar in 2048 10000 32767 {
    preserve
    clear
    set maxvar `maxvar'
    local values
    foreach setting in max_k_theory max_k_current macrolen cmdlen max_macrolen max_cmdlen {
        local values `values' `setting':`c(`setting')'
    }
    restore
    foreach value of local values {
        local ++i
        quietly replace did = "`maxvar' `value'" in `i'
    }
}
scalar scheme = c(scheme) == "s1mono"
scalar untimed = c(rmsg_time)
local keep_scheme = c(scheme)
set scheme s2color
set scheme `keep_scheme'
scalar put_back = "`c(scheme)'" == "s1mono"
* @OBSERVE
"#;
    check(
        "system_settings_after_set",
        script,
        &["scheme", "untimed", "put_back"],
    );
}

/// The folder in Mata when its name holds one of the last characters of Unicode, which Rustata
/// also uses to mark single bytes in its own text.
#[test]
fn system_folder_with_a_rare_character_in_mata() {
    let script = r#"
clear all
quietly set obs 2
generate byte by_global = .
generate byte by_scalar = .
generate byte by_c = .
generate byte tail = .
local here = c(pwd)
local i = 0
foreach code in 1113857 1114111 {
    local ++i
    local odd = "d_" + uchar(`code')
    mkdir "`odd'"
    quietly cd "`odd'"
    mata: want = st_local("here") + "/d_" + uchar(`code')
    mata: st_store(`i', "by_global", st_global("c(pwd)") == want)
    mata: st_store(`i', "by_scalar", st_strscalar("c(pwd)") == want)
    mata: st_store(`i', "by_c", c("pwd") == want)
    mata: st_store(`i', "tail", strlen(st_global("c(pwd)")) - strlen(st_local("here")))
    quietly cd "`here'"
}
* @OBSERVE
"#;
    check("system_folder_with_a_rare_character_in_mata", script, &[]);
}
