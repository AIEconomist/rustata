//! Offline kernel regression tests for Opportunity Insights edge cases:
//! `[w=exp]` default weights, `misstable summarize`, empty `vce()`, `$S_level`, `glm ..., from()`,
//! parenthesized expression whitespace compaction, `ISO-8859-2`/`ISO-8859-15` delimited imports,
//! `reshape wide` stub unabbreviation, `statsby`, `drawnorm`, `describe, varlist`, `replace`
//! target unabbreviation, `twoway rbar`, and `total` estimation.

use rustata_kernel::session::{MatrixCell, StataScalar, StataSession};

fn scalar_f64(session: &StataSession, store: &str, key: &str) -> f64 {
    let s = match store {
        "r" => session.r_returns().get_scalar(key),
        "e" => session.e_returns().get_scalar(key),
        "scalar" => session.scalar(key),
        _ => None,
    };
    match s {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("expected finite {store}({key}), got {other:?}"),
    }
}

fn mat_cell(session: &StataSession, store: &str, name: &str, idx: usize) -> f64 {
    let m = match store {
        "e" => session.e_returns().get_matrix(name).expect("e() matrix"),
        _ => session.matrix(name).expect("matrix"),
    };
    match m.values[idx] {
        MatrixCell::Finite(v) => v,
        MatrixCell::Missing(m) => panic!("missing cell {idx} in {name}: {m:?}"),
    }
}

#[test]
fn oi_default_weights_empty_vce_s_level_and_paren_whitespace() {
    let mut s = StataSession::new(".");
    s.run_script(
        r#"
        clear
        set obs 20
        gen x = _n
        gen y = 1 + 2*x + mod(_n, 3)
        gen byte d = mod(_n, 2)
        gen w = 1 + mod(_n, 3)
        gen g = mod(_n, 4)

        // Default [w=...] resolves to aweight for regress and fweight for tabulate/logit.
        qui regress y x [w=w]
        assert e(wtype) == "aweight"
        local b_w = _b[x]
        qui regress y x [aw=w]
        assert abs(_b[x] - `b_w') < 1e-12

        qui tabulate d [w=w]
        local n_tab_w = r(N)
        qui tabulate d [fw=w]
        assert `n_tab_w' == r(N)

        qui logit d x [w=w]
        assert e(wtype) == "fweight"

        // Empty vce() is accepted as default VCE; bare `vce` without parens stays r(198).
        qui regress y x, vce()
        assert e(N) == 20
        qui areg y x, absorb(g) vce()
        assert e(N) == 20
        qui logit d x, vce()
        assert e(N) == 20
        capture regress y x, vce
        assert _rc == 198

        // Legacy system global $S_level tracks `set level` and survives `macro drop _all`.
        assert "$S_level" == "95"
        set level 90
        assert "$S_level" == "90"
        macro drop _all
        assert "$S_level" == "90"
        set level 95

        // Parenthesized expression whitespace compaction (Chetty-Friedman DP replication scripts).
        gen noise_infused_theta_g_1 = _n * 2
        gen double diff_1 = (noise_infused_theta_g _1 - x)^2
        assert diff_1[5] == 25
        gen double num_join = 1 + (2 3)
        assert num_join[1] == 24
        gen str10 kept_str = ("a b")
        assert kept_str[1] == "a b"
        "#,
    )
    .expect("oi defaults script");
}

#[test]
fn oi_misstable_summarize_and_replace_reshape_describe_varlist() {
    let mut s = StataSession::new(".");
    s.run_script(
        r#"
        clear
        set obs 6
        gen id = ceil(_n / 2)
        gen t = mod(_n, 2) + 1
        gen g_ = _n * 10
        gen str4 s = "ok"
        replace s = "" in 1

        // No numeric missing values -> r(vartype)=="none" and r(max)==.
        misstable sum
        assert "`r(vartype)'" == "none"
        assert `r(max)' == .

        // Introduce dot and extended missing values, test generate() and r() returns.
        replace g_ = . in 2
        replace g_ = .a in 4
        misstable sum g_, showzeros gen(m_)
        assert "`r(vartype)'" == "numeric"
        assert r(N_eq_dot) == 1
        assert r(N_gt_dot) == 1
        assert r(N_lt_dot) == 4
        assert r(K_uniq) == 4
        assert r(min) == 10
        assert r(max) == 60
        assert m_g_[2] == 1 & m_g_[4] == 1 & m_g_[1] == 0

        // `replace` unabbreviates unique target names unless `set varabbrev off`.
        replace g = 99 if _n == 1
        assert g_[1] == 99
        set varabbrev off
        capture replace g = 100 if _n == 1
        assert _rc == 111
        set varabbrev on

        // `describe, varlist` posts r(varlist).
        drop m_g_
        describe, varlist short
        assert "`r(varlist)'" == "id t g_ s"

        // `reshape wide` unabbreviates stub `g` -> `g_` -> `g_1 g_2`.
        drop s
        reshape wide g, i(id) j(t)
        assert _N == 3
        confirm variable g_1 g_2
        assert g_2[1] == 99
        "#,
    )
    .expect("oi misstable/replace/reshape/describe script");
}

#[test]
fn oi_glm_from_statsby_drawnorm_total_rbar_and_iso8859_2() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let csv_path = tmp.path().join("latin2.csv");
    // ISO-8859-2 bytes: 0xB3 = 'ł', 0xE6 = 'ć'
    let mut raw = b"id,city\n1,Wroc".to_vec();
    raw.push(0xB3);
    raw.extend_from_slice(b"aw\n2,Zamo");
    raw.push(0x9C); // control / pass-through
    raw.push(0xE6);
    raw.push(b'\n');
    std::fs::write(&csv_path, raw).expect("write latin2 csv");

    let mut s = StataSession::new(tmp.path());
    s.run_script(&format!(
        r#"
        import delimited using "{}", clear encoding(ISO-8859-2)
        assert "`r(encoding)'" == "ISO-8859-2"
        assert _N == 2
        assert city[1] == "Wrocław"
        "#,
        csv_path.display()
    ))
    .expect("iso-8859-2 import");

    // Gompertz binomial-log GLM with `from(...)` inside `statsby` with spaced `name = r(...)`.
    s.run_script(
        r#"
        clear
        program define gomp_step, rclass
            syntax, age(varname) mort(varname) n(varname)
            glm `mort' `age' [fw=`n'], link(log) family(binomial) from(_cons=-10 `age'=0.1) vce()
            return scalar gomp_int = _b[_cons]
            return scalar gomp_slope = _b[`mort':`age']
        end

        set obs 74
        gen int grp = cond(_n <= 37, 1, 2)
        gen int age = 40 + mod(_n - 1, 37)
        gen long n = 2000
        gen double mort = round(n * exp(-9.5 - 0.1 * grp + 0.09 * age)) / n
        expand 2
        bys grp age: replace n = cond(_n == 1, round(mort * n), round(n - mort * n))
        by grp age: replace mort = (_n == 1)
        statsby gomp_int = r(gomp_int) gomp_slope = r(gomp_slope), by(grp) clear: gomp_step, age(age) mort(mort) n(n)
        assert _N == 2
        assert abs(gomp_slope[1] - 0.09) < 0.01
        assert gomp_int[2] < gomp_int[1]
        "#,
    )
    .expect("glm from + statsby");

    // `drawnorm` with means(), sds(), corr(), clear, double, seed().
    s.run_script(
        r#"
        clear
        matrix mu = (2 \ -3)
        matrix sd = (0.5 \ 2.0)
        matrix R = (1, 0.5 \ 0.5, 1)
        drawnorm a b, n(2000) clear double means(mu) sds(sd) corr(R) seed(42)
        assert _N == 2000
        qui summarize a
        assert abs(r(mean) - 2.0) < 0.05
        assert abs(r(sd) - 0.5) < 0.05
        qui correlate a b
        assert abs(r(rho) - 0.5) < 0.06
        "#,
    )
    .expect("drawnorm");

    // `total` estimation (unweighted, fw, pw, over(), aw rejected r(101)).
    s.run_script(
        r#"
        clear
        set obs 10
        gen x = _n
        gen y = _n * _n
        gen g = mod(_n, 2)
        gen w = 1 + mod(_n, 3)

        capture total x [aw=w]
        assert _rc == 101

        total x y
        "#,
    )
    .expect("total unweighted");
    assert!((mat_cell(&s, "e", "b", 0) - 55.0).abs() < 1e-12);
    assert!((mat_cell(&s, "e", "b", 1) - 385.0).abs() < 1e-12);
    assert!((mat_cell(&s, "e", "V", 0) - (10.0 * 82.5 / 9.0)).abs() < 1e-10);
    assert_eq!(scalar_f64(&s, "e", "df_r"), 9.0);

    s.run_script("total x [pw=w]").expect("total pw");
    assert!((mat_cell(&s, "e", "b", 0) - 107.0).abs() < 1e-12);
    assert!((mat_cell(&s, "e", "V", 0) - 405.483_333_333_333_35).abs() < 1e-9);

    s.run_script("total x, over(g)").expect("total over");
    assert!((mat_cell(&s, "e", "b", 0) - 30.0).abs() < 1e-12);
    assert!((mat_cell(&s, "e", "b", 1) - 25.0).abs() < 1e-12);
    assert!((mat_cell(&s, "e", "V", 0) - 50.0).abs() < 1e-12);

    // `twoway rbar` exports valid SVG containing `rs-rbar` rectangles.
    let svg_path = tmp.path().join("rbar.svg");
    s.run_script(&format!(
        r#"
        clear
        set obs 4
        gen x = _n
        gen hi = x + 1.5
        gen lo = x - 0.5
        twoway (rbar hi lo x, barwidth(0.2) color(navy)) (scatter x x)
        graph export "{}", replace
        "#,
        svg_path.display()
    ))
    .expect("twoway rbar");
    let svg = std::fs::read_to_string(&svg_path).expect("read rbar svg");
    assert!(svg.contains("rs-rbar") && svg.contains("<rect "));
}

#[test]
fn phase4_review_round1_regressions() {
    let mut s = StataSession::new("phase4-r1");

    // 1. Default `[w=exp]` weight types across mean (fw), ivregress (aw), reghdfe (fw), ppmlhdfe (pw)
    //    plus `total [iw=w]` exact N, df_r, and variance.
    s.run_script(
        r#"
        clear
        set obs 40
        gen int g = mod(_n, 4)
        gen double x = _n
        gen double y = x * (g + 1) + mod(_n * 7, 5)
        gen double z = mod(_n * 3, 11) + x / 4
        gen int w = 1 + mod(_n, 3)
        gen int cnt = mod(_n * 5, 7)

        mean y [w=w]
        scalar s_mean_N = e(N)
        scalar s_mean_se = _se[y]

        ivregress 2sls y (x = z) [w=w]
        scalar s_iv_N = e(N)
        scalar s_iv_se = _se[x]

        reghdfe y x [w=w], absorb(g)
        scalar s_reghdfe_N = e(N)
        scalar s_reghdfe_se = _se[x]

        ppmlhdfe cnt x [w=w], absorb(g)
        scalar s_ppml_N = e(N)
        scalar s_ppml_se = _se[x]

        clear
        set obs 4
        gen double x = _n
        gen double w = _n
        gen int g = cond(_n <= 2, 1, 2)
        total x [iw=w]
        matrix Vt = e(V)
        scalar s_tot_iw_N = e(N)
        scalar s_tot_iw_df = e(df_r)
        scalar s_tot_iw_V = Vt[1,1]
        total x [iw=w], over(g)
        matrix Vt2 = e(V)
        scalar s_tot_iw_V11 = Vt2[1,1]
        scalar s_tot_iw_V22 = Vt2[2,2]
        "#,
    )
    .expect("default weights & total [iw=]");

    assert_eq!(scalar_f64(&s, "scalar", "s_mean_N"), 80.0);
    assert!((scalar_f64(&s, "scalar", "s_mean_se") - 4.3826558).abs() < 1e-5);
    assert_eq!(scalar_f64(&s, "scalar", "s_iv_N"), 40.0);
    assert!((scalar_f64(&s, "scalar", "s_iv_se") - 0.52563464).abs() < 1e-5);
    assert_eq!(scalar_f64(&s, "scalar", "s_reghdfe_N"), 80.0);
    assert!((scalar_f64(&s, "scalar", "s_reghdfe_se") - 0.123336).abs() < 1e-4);
    assert_eq!(scalar_f64(&s, "scalar", "s_ppml_N"), 40.0);
    assert!((scalar_f64(&s, "scalar", "s_ppml_se") - 0.0080438273).abs() < 1e-5);
    assert_eq!(scalar_f64(&s, "scalar", "s_tot_iw_N"), 10.0);
    assert_eq!(scalar_f64(&s, "scalar", "s_tot_iw_df"), 9.0);
    assert!((scalar_f64(&s, "scalar", "s_tot_iw_V") - (100.0 / 9.0)).abs() < 1e-9);
    assert!((scalar_f64(&s, "scalar", "s_tot_iw_V11") - 1.0).abs() < 1e-9);
    assert!((scalar_f64(&s, "scalar", "s_tot_iw_V22") - 2.0).abs() < 1e-9);

    // 2. Weighted `_pctile` excludes zero-weight rows across fw/aw/pw.
    s.run_script(
        r#"
        clear
        set obs 3
        gen double x = _n
        gen int w = (_n != 2)
        _pctile x [fw=w]
        scalar s_p_fw = r(r1)
        _pctile x [aw=w]
        scalar s_p_aw = r(r1)
        _pctile x [pw=w]
        scalar s_p_pw = r(r1)
        "#,
    )
    .expect("_pctile zero weights");
    assert_eq!(scalar_f64(&s, "scalar", "s_p_fw"), 2.0);
    assert_eq!(scalar_f64(&s, "scalar", "s_p_aw"), 2.0);
    assert_eq!(scalar_f64(&s, "scalar", "s_p_pw"), 2.0);

    // 3. `drawnorm`: inline vector means(1 -2), scalar conformability r(503), bounded n() r(901),
    //    and column-wise RNG draw order.
    s.run_script(
        r#"
        clear
        drawnorm a b, n(1000) means(1 -2) seed(42) double
        qui summarize a
        assert abs(r(mean) - 1.0) < 0.2
        qui summarize b
        assert abs(r(mean) - (-2.0)) < 0.2

        clear
        capture drawnorm a b, n(5) means(5) seed(42) double
        assert _rc == 503

        clear
        capture drawnorm a b c, n(99999999999999)
        assert _rc == 901

        // Column-wise RNG order: first column `a` of `drawnorm a b, n(3)` must match single-col `drawnorm a, n(3)`.
        clear
        set seed 12345
        drawnorm a1, n(3) double
        scalar s_c1 = a1[1]
        scalar s_c2 = a1[2]
        scalar s_c3 = a1[3]
        clear
        set seed 12345
        drawnorm a2 b2, n(3) double
        assert abs(a2[1] - scalar(s_c1)) < 1e-15
        assert abs(a2[2] - scalar(s_c2)) < 1e-15
        assert abs(a2[3] - scalar(s_c3)) < 1e-15
        "#,
    )
    .expect("drawnorm hardening");

    // 4. `statsby`: skip eager `_b[]` rewrite, preserve observation-relative `if _n<=3` & `in 1/20`,
    //    keep missing `by()` rows in `total`, drop empty groups from `if g==2`, and reject `reject()`.
    s.run_script(
        r#"
        clear
        set obs 40
        gen int g = mod(_n, 4)
        gen double x = _n
        gen double y = x * (g + 1) + mod(_n * 7, 5)
        quietly regress y x
        statsby b=_b[x] se=_se[x], by(g) clear: regress y x
        assert _N == 4
        assert abs(b[1] - 0.969697) < 1e-4
        assert abs(b[2] - 2.030303) < 1e-4
        assert abs(b[3] - 2.969697) < 1e-4
        assert abs(b[4] - 4.0) < 1e-4

        // Works even with NO prior estimates in memory.
        clear
        set obs 40
        gen int g = mod(_n, 4)
        gen double x = _n
        gen double y = x * (g + 1) + mod(_n * 7, 5)
        statsby b=_b[x], by(g) clear: regress y x
        assert _N == 4
        assert abs(b[4] - 4.0) < 1e-4

        // Observation-relative `if _n <= 3` on original rows.
        clear
        set obs 6
        gen double x = _n
        gen int g = mod(_n, 2)
        statsby b=r(mean), by(g) clear: summarize x if _n <= 3
        assert _N == 2
        assert abs(b[1] - 2.0) < 1e-12
        assert abs(b[2] - 2.0) < 1e-12

        // `total` includes missing `by()` rows even without `by(, missing)`.
        clear
        set obs 6
        gen double x = _n
        gen int g = mod(_n, 2)
        replace g = . in 2
        statsby b=r(mean), by(g) total clear: summarize x
        assert _N == 3
        assert abs(b[1] - 5.0) < 1e-12
        assert abs(b[2] - 3.0) < 1e-12
        assert abs(b[3] - 3.5) < 1e-12

        // Subcommand `if g == 2` restricts to 1 group; `in 1/20` works without r(198).
        clear
        set obs 40
        gen int g = mod(_n, 4)
        gen double x = _n
        gen double y = x * (g + 1) + mod(_n * 7, 5)
        statsby _b, by(g) clear: regress y x if g == 2
        assert _N == 1
        assert g[1] == 2

        clear
        set obs 40
        gen int g = mod(_n, 4)
        gen double y = _n
        statsby n=r(N), by(g) clear: summarize y in 1/20
        assert _N == 4
        assert n[1] == 5 & n[2] == 5

        // Unsupported `reject()` returns r(198) and preserves the dataset.
        clear
        set obs 5
        gen double x = _n
        gen int g = mod(_n, 2)
        capture statsby b=r(mean), by(g) clear reject(0): summarize x
        assert _rc == 198
        assert _N == 5
        "#,
    )
    .expect("statsby hardening");

    // 5. `glm`/`poisson` `from(m)` rejects unknown matrix stripes with r(111) unless `skip` is set.
    s.run_script(
        r#"
        clear
        set obs 10
        gen double x = _n
        gen int y = 1 + mod(_n, 3)
        matrix m = (0.1, -0.2)
        matrix colnames m = x bogus
        capture poisson y x, from(m)
        assert _rc == 111
        capture glm y x, family(poisson) link(log) from(m)
        assert _rc == 111
        poisson y x, from(m, skip)
        assert e(N) == 10
        "#,
    )
    .expect("glm/poisson from() unknown stripe");

    // 6. `misstable summarize, all` with comma attached to subcommand.
    s.run_script(
        r#"
        clear
        set obs 4
        gen double x = _n
        misstable summarize, all
        assert r(N_lt_dot) == 4
        "#,
    )
    .expect("misstable summarize, all");

    // 7. `twoway rbar` (vertical and horizontal) pads axis bounds so rectangles never clip off canvas.
    let tmp = tempfile::tempdir().expect("tempdir");
    let v_svg = tmp.path().join("rbar_v.svg");
    let h_svg = tmp.path().join("rbar_h.svg");
    s.run_script(&format!(
        r#"
        clear
        set obs 2
        gen double x = _n
        gen double low = x
        gen double high = x + 1
        twoway rbar low high x, barwidth(.8)
        graph export "{}", replace
        twoway rbar low high x, barwidth(.8) horizontal
        graph export "{}", replace
        "#,
        v_svg.display(),
        h_svg.display()
    ))
    .expect("rbar vertical & horizontal");
    for path in [&v_svg, &h_svg] {
        let svg = std::fs::read_to_string(path).expect("read svg");
        let layer_start = svg.find("rs-rbar").expect("rs-rbar layer");
        let layer_end = svg[layer_start..].find("</g>").expect("end g") + layer_start;
        let layer = &svg[layer_start..layer_end];
        let mut count = 0usize;
        for chunk in layer.split("<rect ").skip(1) {
            count += 1;
            let attr = |k: &str| -> f64 {
                let pat = format!("{k}=\"");
                let start = chunk.find(&pat).expect("rect attr") + pat.len();
                let end = chunk[start..].find('"').expect("attr end") + start;
                chunk[start..end].parse::<f64>().expect("f64 attr")
            };
            let x = attr("x");
            let y = attr("y");
            let w = attr("width");
            let h = attr("height");
            assert!(x >= 0.0 && x + w <= 720.5, "clipped x: x={x} w={w}");
            assert!(y >= 0.0 && y + h <= 520.5, "clipped y: y={y} h={h}");
        }
        assert_eq!(count, 2);
    }
}

#[test]
fn phase4_review_round2_regressions() {
    let mut s = StataSession::new("phase4-r2");

    // 1. `statsby` subcommand `if`/`in` followed by `[weight]` clause (before `, opts`).
    s.run_script(
        r#"
        clear
        set obs 80
        gen int id = 1 + mod(_n - 1, 4)
        bysort id: gen int t = _n
        gen double y = _n
        gen double x = sin(_n)
        gen int w = 1 + mod(_n, 3)

        statsby n=r(N) m=r(mean), by(id) clear: summarize y if t > 3 [aw=w]
        assert _N == 4
        assert n[1] == 17 & n[2] == 17 & n[3] == 17 & n[4] == 17

        clear
        set obs 80
        gen int id = 1 + mod(_n - 1, 4)
        gen double y = _n
        gen int fw = 2
        statsby n=r(N), by(id) clear: summarize y in 1/60 [fw=fw]
        assert _N == 4
        assert n[1] == 30 & n[2] == 30 & n[3] == 30 & n[4] == 30

        clear
        set obs 80
        gen int id = 1 + mod(_n - 1, 4)
        bysort id: gen int t = _n
        gen double x = _n / 10
        gen double y = 1 + 2 * x + mod(_n, 5)
        gen double w = 1 + mod(_n, 2)
        statsby b=_b[x], by(id) clear: regress y x if t > 3 [aw=w], robust
        assert _N == 4
        assert !missing(b[1]) & !missing(b[4])
        "#,
    )
    .expect("statsby if/in followed by weight");

    // 2. `glm`/`poisson` warm start `from(b0)` and `from(b0, copy)` with factor base/omitted stripes.
    s.run_script(
        r#"
        clear
        set obs 300
        set seed 1
        gen double x = rnormal()
        gen double x3 = 2 * x
        gen int g = 1 + mod(_n, 3)
        gen int h = 1 + mod(_n, 2)
        gen int cnt = floor(exp(0.3 + 0.4 * x + 0.5 * rnormal()))

        poisson cnt x i.g
        matrix b0 = e(b)
        scalar s_ll0 = e(ll)
        poisson cnt x i.g, from(b0)
        assert abs(e(ll) - scalar(s_ll0)) < 1e-8
        poisson cnt x i.g, from(b0, copy)
        assert abs(e(ll) - scalar(s_ll0)) < 1e-8

        matrix b_short = (0.4, 0.0, 0.0, 0.3)
        capture poisson cnt x i.g, from(b_short, copy)
        assert _rc == 503

        glm cnt x ib2.g, family(poisson) link(log)
        matrix b1 = e(b)
        glm cnt x ib2.g, family(poisson) link(log) from(b1)
        assert e(N) == 300

        poisson cnt x x3 c.x##i.g
        matrix b2 = e(b)
        poisson cnt x x3 c.x##i.g, from(b2)
        assert e(N) == 300

        glm cnt i.g##i.h, family(poisson) link(log)
        matrix b3 = e(b)
        glm cnt i.g##i.h, family(poisson) link(log) from(b3)
        assert e(N) == 300
        "#,
    )
    .expect("glm/poisson from(b0) with factor base/omitted stripes");

    // 3. `total [iw=w]` keeps `e(_N)` equal to physical observation count while `e(N)`/`e(df_r)` use sum(w).
    s.run_script(
        r#"
        clear
        set obs 4
        gen double x = _n
        gen double w = _n
        total x [iw=w]
        matrix mN = e(_N)
        assert e(N) == 10
        assert e(df_r) == 9
        assert mN[1,1] == 4
        "#,
    )
    .expect("total [iw=] e(_N) parity");
}
