//! `ivregress` against its two stages done by hand with `regress`.
//!
//! With many exogenous regressors (`i.g` below) their cross products are read off those of the
//! instruments, so a wrong position of the endogenous block, of the constant or of an omitted
//! column shows here.

use rustata_kernel::session::{StataScalar, StataSession};

const DATA: &str = "clear
set seed 11
quietly set obs 400
gen byte g = 1 + mod(_n * 7, 40)
gen double x1 = rnormal()
gen double x2 = 0.4 * x1 + rnormal()
gen double twice = 2 * x1
gen double u = rnormal()
forvalues j = 1/4 {
    gen double z`j' = rnormal() + 0.2 * x1
}
gen double p1 = z1 + 0.5 * z2 + 0.4 * u + rnormal() + g / 20
gen double p2 = z2 - z3 - 0.3 * u + rnormal()
gen double p3 = z4 + 0.2 * u + rnormal()
gen double y = 1 + p1 - 0.5 * p2 + 0.2 * p3 + x1 - x2 + g / 10 + u
gen double wa = 0.3 + runiform()
gen int wf = 1 + mod(_n, 3)
";

fn number(session: &mut StataSession, expression: &str) -> f64 {
    session
        .run_script(&format!("scalar cell = {expression}"))
        .unwrap_or_else(|err| panic!("{expression}: {err}"));
    match session.scalar("cell") {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("{expression}: {other:?}"),
    }
}

#[test]
fn two_stage_least_squares_is_two_regressions() {
    for (endogenous, exogenous) in [
        (&["p1"][..], ""),
        (&["p1"], "x1 x2"),
        (&["p1"], "x1 twice x2 i.g"),
        (&["p1", "p2", "p3"], "i.g x1"),
        (&["p2", "p1"], "c.x1##c.x2 ibn.g"),
    ] {
        for weight in ["", "[aw=wa]", "[fw=wf]"] {
            for constant in ["", ", noconstant"] {
                let mut session = StataSession::new(std::env::temp_dir());
                let first: String = endogenous
                    .iter()
                    .map(|p| {
                        format!(
                            "quietly regress {p} {exogenous} z1 z2 z3 z4 {weight}{constant}
quietly predict double {p}_hat
"
                        )
                    })
                    .collect();
                let fitted: String = endogenous.iter().map(|p| format!("{p}_hat ")).collect();
                let block = endogenous.join(" ");
                let name = format!("({block}) {exogenous} {weight}{constant}");
                session
                    .run_script(&format!(
                        "{DATA}{first}quietly ivregress 2sls y {exogenous} ({block} = z1 z2 z3 z4) {weight}{constant}
matrix iv = e(b)
quietly regress y {fitted} {exogenous} {weight}{constant}
matrix ols = e(b)
"
                    ))
                    .unwrap_or_else(|err| panic!("{name}: {err}"));
                let columns = number(&mut session, "colsof(ols)") as usize;
                assert_eq!(
                    number(&mut session, "colsof(iv)") as usize,
                    columns,
                    "{name}"
                );
                for column in 1..=columns {
                    let iv = number(&mut session, &format!("iv[1, {column}]"));
                    let ols = number(&mut session, &format!("ols[1, {column}]"));
                    assert!(
                        (iv - ols).abs() <= 1e-9 * (1.0 + ols.abs()),
                        "{name}, column {column}: {iv} and {ols}"
                    );
                }
            }
        }
    }
}
