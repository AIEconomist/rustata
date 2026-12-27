//! `mixed` with a thousand groups inside each of two top-level groups.  A second here, but many
//! minutes if every evaluation of the likelihood factors a dense matrix of all random effects.

use rustata_kernel::session::StataSession;

/// The reference numbers are Stata's; the groups are not in order in the data.
#[test]
fn mixed_handles_many_groups_inside_a_top_level_group() {
    let mut s = StataSession::new(std::env::temp_dir());
    s.run_script(
        r#"
        clear
        set obs 4000
        gen long k = mod(_n * 1237, 4000)
        gen byte top = 1 + (k >= 2000)
        gen int mid = floor(k / 2)
        gen double x = mod(_n * 379, 1009) / 1009
        gen double y = 1 + x / 2 + top + mod(mid * 617, 1999) / 800 + mod(_n * 7717, 3989) / 2000
        qui mixed y x || top: || mid:
        assert e(converged) == 1
        assert reldif(e(ll), -5030.037180411785) < 1e-9
        matrix b = e(b)
        matrix V = e(V)
        assert reldif(b[1,1], .50057081993584) < 1e-6
        assert reldif(b[1,2], 4.74543056948683) < 1e-6
        assert reldif(b[1,3], -.69036560674780) < 1e-4
        assert reldif(b[1,4], -.39860804773663) < 1e-5
        assert reldif(b[1,5], -.45762684032785) < 1e-5
        assert reldif(sqrt(V[1,1]), .04188963597148) < 1e-5
        assert reldif(sqrt(V[2,2]), .35561206201396) < 1e-4
        assert reldif(sqrt(V[3,3]), .50131168193031) < 1e-3
        assert reldif(sqrt(V[4,4]), .02390414180513) < 1e-4
        assert reldif(sqrt(V[5,5]), .01581143137442) < 1e-4
        predict double r1 r2, reffects reses(s1 s2)
        assert reldif(r1, -.50072055997671) < 1e-4 if top == 1
        assert reldif(r2, -.86376649141312) < 1e-5 if mid == 7
        assert reldif(s2, .37272942066193) < 1e-5 if mid == 7

        qui mixed y x || top: || mid: x, reml
        assert e(converged) == 1
        assert reldif(e(ll), -5032.254205490402) < 1e-9
        matrix b = e(b)
        assert reldif(b[1,1], .50057038614441) < 1e-6
        assert reldif(b[1,3], -.34307441403213) < 1e-4
        assert reldif(b[1,5], -.39861841769703) < 1e-4
    "#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
}
