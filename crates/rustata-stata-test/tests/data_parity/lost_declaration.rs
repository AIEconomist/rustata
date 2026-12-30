//! `collapse` and the panels of `xtset`: which declarations are lost.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const HEAD: &str = r#"clear all
set linesize 80
program data
    clear
    quietly set obs 96
    generate g = ceil(_n / 6)
    quietly bysort g: generate t = _n
    generate t2 = t + 1
    generate h = ceil(g / 2)
    generate byte s = g > 8
    generate double x = cos(_n * .9)
    generate double y = 1 + .5 * x + sin(_n * 5.1)
    quietly xtset g t
end
program state
    capture xtset
    display "xtset " _rc " `r(panelvar)' `r(timevar)'"
    capture generate l = L.y
    display "L.y " _rc
    capture xtsum y
    display "xtsum " _rc
    capture xtgls y
    display "xtgls " _rc
    capture tsfill
    display "tsfill " _rc " " _N
    local tis : char _dta[tis]
    local iis : char _dta[iis]
    display "`iis' `tis' : `: sortedby'"
end
"#;

#[track_caller]
fn check(name: &str, body: &str) {
    let show = format!("{HEAD}program show\n{body}end\n");
    let case = DiffCase::new(name, "run show.do\nshow\n* @OBSERVE\n")
        .with_input_file("show.do", show.into_bytes())
        .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e}"));
}

/// A panel or time variable that a statistic reads is no longer declared, even if a result has its name.
#[test]
fn collapse_loses_the_declared_source_parity() {
    let commands = [
        "collapse y t, by(g)",
        "collapse y (max) t, by(g h)",
        "collapse y (last) end = t, by(g)",
        "collapse y g, by(h t)",
        "collapse y g t [aw = t2], by(h) cw",
        "collapse (count) t if x > 0, by(g) fast",
        "collapse y, by(g t)",
        "collapse y t = t2, by(g)",
        "collapse y if t > 2 [aw = t], by(g)",
        "collapse y t",
        "collapse y t, by(g h)\ncollapse y, by(g t)",
        "collapse y t, by(g)\nquietly save lost, replace\nuse lost, clear",
        "collapse y t, by(g)\nrename (g t) (firm year)",
        "collapse y (max) t, by(g)\nquietly xtset g t",
        "collapse y t, by(g)\nquietly xtset g",
        "collapse y t, by(g)\nxtset, clear",
        "quietly xtset g\ncollapse y t, by(g)",
        "quietly xtset g\ncollapse y g, by(h)",
        "drop t2\ncontract g t",
    ];
    let body = commands.map(|c| {
        format!(
            "display _n `\"{}\"'\ndata\n{c}\nstate\n",
            c.replace('\n', "; ")
        )
    });
    check("collapse_lost_declaration", &body.concat());
}

/// `xtgee` and `xtgls` read the time, and declare that of `t()`, only for models that need it. Other
/// models keep the rows without a time.
#[test]
fn panel_models_that_need_no_time_parity() {
    let models = [
        "xtgee y x",
        "xtgee y x, corr(independent) vce(robust)",
        "xtgee y x, corr(ar1) force",
        "xtgls y x",
        "xtgls y x, panels(heteroskedastic)",
        "xtgls y x, corr(ar1) force",
        "xtpoisson n x, pa",
    ];
    let options = ["", "t(t2)", "i(g) t(t2)", "i(g) t(nothing)"];
    let mut body = String::new();
    for model in models {
        for option in options {
            let comma = if model.contains(',') { "" } else { "," };
            body += &format!(
                "data\ngenerate n = mod(_n * 7, 5)\nquietly replace t = . in 3\n\
                 quietly replace t2 = . in 9/10\ndisplay _n \"{model}{comma} {option}\"\n\
                 capture {model}{comma} {option}\ndisplay _rc _continue\n\
                 if !_rc display \" \" e(N) %9.5f _b[x] %9.5f _se[x]\nelse display\n\
                 capture xtset\ndisplay \"xtset \" _rc \" `r(panelvar)' `r(timevar)'\"\n"
            );
        }
    }
    check("panel_models_unread_time", &body);
}
