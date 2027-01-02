//! What `irt` shows, and that what it does not have yet stops with an error and changes nothing.

use rustata_kernel::session::StataSession;

const DATA: &str = r#"
set obs 400
gen double th = invnormal((_n-0.5)/400)
gen byte g = mod(_n,2)
forvalues j = 1/5 {
    gen byte b`j' = (th + 0.8*invnormal((mod(_n*(37+2*`j'),401)+0.5)/402)) > (`j'-3)*0.5
}
"#;

fn shown(session: &mut StataSession, script: &str) -> String {
    session.take_output();
    session.run_script(script).unwrap();
    session.take_output()
}

#[test]
fn what_is_missing_stops_with_an_error() {
    let commands = [
        "irt 2pl b1-b5",
        "irt 3pl b1-b5",
        "irt grm b1-b5",
        "irt nrm b1-b5",
        "irt pcm b1-b5",
        "irt gpcm b1-b5",
        "irt rsm b1-b5",
        "irt (1pl b1-b3) (1pl b4 b5)",
        "irt hybrid (1pl b1-b3) (2pl b4 b5)",
        "irt (0: 1pl b1-b5), group(g)",
        "irt (1pl b1-b5, cns(a@1))",
        "irt 1pl b1-b5 [fweight=g]",
        "irt 1pl b1-b5 [pweight=g]",
        "irt 1pl b1-b5, cns(a@1)",
        "irt 1pl b1-b5, vce(robust)",
        "irt 1pl b1-b5, vce(cluster g)",
        "irt 1pl b1-b5, intmethod(ghermite)",
        "irt 1pl b1-b5, startvalues(zero)",
        "irt 1pl b1-b5, from(B)",
        "irt 1pl b1-b5, noestimate",
        "irt 1pl b1-b5, technique(bfgs)",
        "irt 1pl b1-b5, estmetric",
        "irt, coeflegend",
        "estat report b1",
        "estat report, sort(b)",
        "estat report, byparm",
        "estat report, post",
        "estat greport",
        "predict new, scores",
        "predict new, xb",
        "predict new, latent ebmodes",
        "predict new, pr marginal",
        "predict new, pr outcome(b1)",
    ];
    let mut session = StataSession::new(".");
    session.run_script(DATA).unwrap();
    shown(&mut session, "irt 1pl b1-b5, group(g)\n");
    for command in commands {
        let text = shown(
            &mut session,
            &format!(
                "capture {command}
display \"rc \" _rc \" \" e(N_groups) \" `e(model1)'\"
capture confirm variable new
display \"new \" _rc
"
            ),
        );
        assert!(text.contains("rc 199 2 1pl"), "{command}: {text}");
        assert!(text.contains("new 111"), "{command}: {text}");
    }
}

/// The mean and the variance of the first group are not estimated.
#[test]
fn the_table_of_each_group() {
    let mut session = StataSession::new(".");
    session.run_script(DATA).unwrap();
    let text = shown(
        &mut session,
        "label define names 0 \"Control\"
label values g names
irt 1pl b1-b5, group(g) nolog
",
    );
    for part in [
        "One-parameter logistic model                               Number of obs = 400\n",
        "Group: Control",
        "Group: 1\n\n---",
        "  mean(Theta)|          0  (omitted)",
        "   var(Theta)|          1  (constrained)",
    ] {
        assert_eq!(text.matches(part).count(), 1, "{part}: {text}");
    }
    let lines = text.lines().filter(|line| line.contains("Discrim |"));
    assert_eq!(lines.count(), 2, "{text}");
    let replay = shown(&mut session, "irt\n");
    assert_eq!(text.trim(), replay.trim());
    // Stata's covariances are not those of these numbers.
    let text = shown(
        &mut session,
        "quietly estat report
capture confirm matrix r(V)
display \"rc \" _rc
",
    );
    assert!(text.contains("rc 111"), "{text}");
}

/// Both persons have one right answer of two, so the discrimination stays at 0, and there is no
/// difficulty.
#[test]
fn without_discrimination_there_are_no_difficulties() {
    let mut session = StataSession::new(".");
    let text = shown(
        &mut session,
        "set obs 8
gen a = mod(_n,2)
gen b = 1 - a
irt 1pl a b, iterate(0)
matrix B = r(b)
matrix V = r(V)
matrix T = r(table)
display \"missing \" missing(B[1,2]) missing(V[1,2]) missing(V[2,2]) missing(T[1,2]) missing(T[2,3])
display \"there \" missing(B[1,1]) missing(V[1,1])
",
    );
    assert!(text.contains("missing 11111"), "{text}");
    assert!(text.contains("there 00"), "{text}");
    assert!(text.contains("convergence not achieved"), "{text}");
}
