//! `estat vif` with many regressors.

use rustata_kernel::StataSession;
use rustata_kernel::session::StataScalar;

/// With one regression for each of the 120 regressors, each of them orthogonalizing all others,
/// this runs for minutes.
#[test]
fn estat_vif_with_many_regressors_agrees_with_the_r2_of_each_on_the_others() {
    let script = r#"
clear
set seed 7
set obs 12000
gen double common = rnormal()
forvalues i = 1/120 {
  gen double x`i' = common * (mod(`i', 7) / 3) + rnormal()
}
gen double y = x1 + rnormal()
quietly regress y x*, vce(robust)
"#;
    let mut session = StataSession::new(std::path::Path::new("."));
    session.run_script(script).expect("the fit");
    session.run_script("estat vif").expect("estat vif");
    let mut table: Vec<(String, f64)> = Vec::new();
    let r = session.r_returns();
    while let Some(name) = r.get_macro(&format!("name_{}", table.len() + 1)) {
        let Some(StataScalar::Float(vif)) = r.get_scalar(&format!("vif_{}", table.len() + 1))
        else {
            panic!("no factor for {name}");
        };
        table.push((name.to_string(), *vif));
    }
    assert_eq!(table.len(), 120);
    assert!(table.is_sorted_by(|a, b| a.1 >= b.1));

    for j in [1, 6, 63, 120] {
        let name = format!("x{j}");
        let fit = format!(
            "quietly unab all : x*\nquietly regress {name} `: list all - name'\nscalar r2 = e(r2)"
        );
        session
            .run_script(&format!("local name {name}\n{fit}"))
            .expect("the regression on the others");
        let Some(StataScalar::Float(r2)) = session.scalar("r2") else {
            panic!("no R2");
        };
        let found = table
            .iter()
            .find(|(n, _)| *n == name)
            .expect("in the table");
        let want = 1.0 / (1.0 - r2);
        assert!(
            (found.1 / want - 1.0).abs() < 1e-11,
            "{name}: {} {want}",
            found.1
        );
    }
}
