//! Commands with many groups read the rows once, not once per group. The larger tests here ask for
//! billions of steps from an implementation that does not.

use rustata_kernel::session::{MatrixCell, StataMissing, StataScalar, StataSession};

fn run(session: &mut StataSession, script: &str) {
    session
        .run_script(script)
        .unwrap_or_else(|err| panic!("{script}: {err}"));
}

fn e_matrix(session: &StataSession, name: &str) -> Vec<MatrixCell> {
    let e = session.e_returns();
    e.get_matrix(name)
        .unwrap_or_else(|| panic!("e({name})"))
        .values
        .clone()
}

fn r_matrix(session: &StataSession, name: &str) -> Vec<MatrixCell> {
    let r = session.r_returns();
    r.get_matrix(name)
        .unwrap_or_else(|| panic!("r({name})"))
        .values
        .clone()
}

fn number(cell: &MatrixCell) -> f64 {
    match cell {
        MatrixCell::Finite(v) => *v,
        MatrixCell::Missing(_) => panic!("missing"),
    }
}

fn e_scalar(session: &StataSession, name: &str) -> f64 {
    match session.e_returns().get_scalar(name) {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("e({name}) is {other:?}"),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-10 * a.abs().max(b.abs())
}

#[test]
fn tabstat_gives_each_group_its_rows_in_data_order() {
    let mut session = StataSession::new(".");
    // The sums depend on the order of the additions.
    run(
        &mut session,
        "set obs 200
gen double g = mod(_n * 7, 5) / 10
replace g = . if mod(_n, 9) == 0
replace g = .b if mod(_n, 23) == 0
gen str12 s = cond(g < ., \"group \" + string(g * 10), \"\")
gen double y = cond(mod(_n, 3) == 0, 1e16, cond(mod(_n, 3) == 1, _n / 10, -1e16))
",
    );
    let values = |s: &StataSession, name: &str| s.r_returns().get_macro(name).map(str::to_string);
    for (by, names) in [
        ("g", vec!["0", ".1", ".2", ".3", ".4", ".", ".b"]),
        (
            "s",
            vec!["", "group 0", "group 1", "group 2", "group 3", "group 4"],
        ),
    ] {
        run(
            &mut session,
            &format!("tabstat y, by({by}) statistics(sum n) missing save"),
        );
        let mut found = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let shown = values(&session, &format!("name{}", i + 1)).unwrap_or_default();
            assert_eq!(&shown, name, "by({by})");
            found.push(r_matrix(&session, &format!("Stat{}", i + 1)));
        }
        assert!(
            session
                .r_returns()
                .get_matrix(&format!("Stat{}", names.len() + 1))
                .is_none()
        );
        for (name, found) in names.iter().zip(found) {
            let condition = match (by, *name) {
                ("s", text) => format!("s == \"{text}\""),
                (_, level) => format!("g == {level}"),
            };
            run(
                &mut session,
                &format!("quietly tabstat y if {condition}, statistics(sum n) save"),
            );
            assert_eq!(found, r_matrix(&session, "StatTotal"), "{condition}");
        }
    }
}

#[test]
fn table_takes_the_values_of_a_group_from_its_rows() {
    let mut session = StataSession::new(".");
    run(
        &mut session,
        "set obs 120
gen str9 s = \"name \" + string(mod(_n * 5, 4))
replace s = \"\" if mod(_n, 10) == 0
gen b = mod(_n, 3)
replace b = .a if mod(_n, 7) == 0
gen double y = _n * _n
version 16: table s b, contents(freq mean y) replace missing
",
    );
    let ds = session.dataset();
    // Four names and the empty one, by three numbers and `.a`.
    assert_eq!(ds.n_obs(), 20);
    let cell = |var: &str, row| {
        ds.variable(var)
            .unwrap()
            .data()
            .get_num(row)
            .unwrap()
            .finite()
    };
    assert_eq!(cell("b", 3), None);
    let mut rows = 0.0;
    for row in 0..20 {
        let (name, b) = (
            (row / 4) as u32,
            [Some(0.0), Some(1.0), Some(2.0), None][row % 4],
        );
        assert_eq!(cell("b", row), b);
        let own: Vec<f64> = (1..=120)
            .filter(|n| (if n % 10 == 0 { 0 } else { 1 + n * 5 % 4 }) == name)
            .filter(|n| (n % 7 != 0).then_some(f64::from(n % 3)) == b)
            .map(|n| f64::from(n * n))
            .collect();
        assert_eq!(cell("table1", row), Some(own.len() as f64), "row {row}");
        let mean = own.iter().sum::<f64>() / own.len() as f64;
        assert!(close(cell("table2", row).unwrap(), mean), "row {row}");
        rows += own.len() as f64;
    }
    assert_eq!(rows, 120.0);
}

#[test]
fn table_adds_up_the_groups_of_a_percentage_once() {
    let mut session = StataSession::new(".");
    // 60,000 cells: a search of the denominator through all cells for each cell takes 3.6 billion
    // comparisons.
    run(
        &mut session,
        "set obs 60200
gen a = mod(_n, 200)
gen str3 b = string(floor((_n - 1) / 200))
replace b = \"0\" if b == \"300\"
quietly table (a) (b), statistic(percent, across(b)) statistic(rawproportion, across(a))
",
    );
    let table = session.collected_table().unwrap();
    assert_eq!(table.rows.len(), 60_001);
    for (label, values) in &table.rows[..60_000] {
        // The first column of `b` holds two rows for each `a`.
        let own = if label.ends_with("/ 0") { 2.0 } else { 1.0 };
        assert!(close(values[0].unwrap(), 100.0 * own / 301.0), "{label}");
        assert!(close(values[1].unwrap(), 1.0 / 200.0), "{label}");
    }
}

#[test]
fn proportions_have_the_multinomial_variance_in_every_group() {
    let mut session = StataSession::new(".");
    run(
        &mut session,
        "set obs 500
gen k = mod(_n * _n, 11)
gen h = mod(_n, 3)
gen fw = 1 + mod(_n, 4)
quietly proportion k [fw = fw], over(h)
",
    );
    let (b, v) = (e_matrix(&session, "b"), e_matrix(&session, "V"));
    let categories: Vec<u32> = (0..11)
        .filter(|k| (1..=500).any(|n| n * n % 11 == *k))
        .collect();
    let p = categories.len() * 3;
    assert_eq!((b.len(), v.len()), (p, p * p));
    let weight = |keep: &dyn Fn(u32) -> bool| -> f64 {
        (1..=500)
            .filter(|&n| keep(n))
            .map(|n| f64::from(1 + n % 4))
            .sum()
    };
    let share = |j: usize| {
        let (k, h) = (categories[j / 3], j as u32 % 3);
        weight(&|n| n * n % 11 == k && n % 3 == h) / weight(&|n| n % 3 == h)
    };
    for i in 0..p {
        assert!(close(number(&b[i]), share(i)), "b {i}");
        for j in 0..p {
            let v = number(&v[i * p + j]);
            let size = weight(&|n| n % 3 == i as u32 % 3);
            let same = if i == j { share(i) } else { 0.0 };
            if i % 3 != j % 3 {
                assert_eq!(v, 0.0, "groups are independent");
            } else {
                assert!(
                    (v - (same - share(i) * share(j)) / size).abs() < 1e-15,
                    "V {i} {j}"
                );
            }
        }
    }
}

#[test]
fn robust_proportions_are_the_sum_over_the_rows_or_clusters() {
    let mut session = StataSession::new(".");
    run(
        &mut session,
        "set obs 90
gen k = mod(_n * _n, 5)
gen c = mod(_n, 13)
gen double w = 1 + mod(_n, 4) / 8
",
    );
    // A row for each cluster gives the variance without clusters.
    run(
        &mut session,
        "gen id = _n\nquietly proportion k [pw = w], vce(cluster id)",
    );
    let by_row = e_matrix(&session, "V");
    run(&mut session, "quietly proportion k [pw = w]");
    assert_eq!(e_matrix(&session, "V"), by_row);
    // The scores of the clusters, summed by hand.
    run(
        &mut session,
        "quietly proportion k [pw = w], vce(cluster c)",
    );
    let (b, v) = (e_matrix(&session, "b"), e_matrix(&session, "V"));
    let w = |n: u32| 1.0 + f64::from(n % 4) / 8.0;
    let total: f64 = (1..=90).map(w).sum();
    let categories = [0, 1, 4];
    let score = |c: u32, j: usize| -> f64 {
        let is = |n: u32| f64::from(u8::from(n * n % 5 == categories[j]));
        let own = (1..=90).filter(|n| n % 13 == c);
        own.map(|n| w(n) * (is(n) - number(&b[j])) / total).sum()
    };
    for i in 0..3 {
        for j in 0..3 {
            let sum: f64 = (0..13).map(|c| score(c, i) * score(c, j)).sum();
            assert!((number(&v[i * 3 + j]) - sum * 13.0 / 12.0).abs() < 1e-15);
        }
    }
}

#[test]
fn the_rank_counts_the_groups_that_vary() {
    let mut session = StataSession::new(".");
    run(
        &mut session,
        "set obs 1000
gen g = int(_n / 2)
gen byte h = _n > 500
gen double x = mod(_n * 37, 101)
gen double x2 = 2 * x
",
    );
    // The first and the last group have one row and no variance.
    run(&mut session, "quietly mean x, over(g)");
    assert_eq!(e_scalar(&session, "N_over"), 501.0);
    assert_eq!(e_scalar(&session, "rank"), 499.0);
    run(&mut session, "quietly total x, over(g)");
    assert_eq!(e_scalar(&session, "rank"), 499.0);
    // `x2` adds nothing to `x` within a group.
    run(&mut session, "quietly mean x x2, over(h)");
    assert_eq!(e_scalar(&session, "rank"), 2.0);
    run(&mut session, "quietly mean x x2 g, over(h)");
    assert_eq!(e_scalar(&session, "rank"), 4.0);
}

/// One row per group, or a few, for tens of thousands of groups.
#[test]
fn many_groups_with_few_rows_take_one_pass() {
    let mut session = StataSession::new(".");
    run(
        &mut session,
        "set obs 60000
gen long g = mod(_n * 7, 50000)
gen str12 s = \"group\" + string(g)
gen double y = _n
quietly tabstat y, by(g) statistics(n sum) save
",
    );
    assert_eq!(r_matrix(&session, "Stat50000").len(), 2);
    assert_eq!(
        r_matrix(&session, "StatTotal"),
        [
            MatrixCell::Finite(60000.0),
            MatrixCell::Finite(1_800_030_000.0)
        ]
    );
    run(&mut session, "quietly tabstat y, by(s) save");
    assert!(session.r_returns().get_matrix("Stat50000").is_some());
    run(
        &mut session,
        "version 16: table s, contents(freq sum y) replace",
    );
    assert_eq!(session.dataset().n_obs(), 50000);
}

#[test]
fn proportion_and_anova_with_hundreds_of_categories() {
    let mut session = StataSession::new(".");
    run(
        &mut session,
        "set obs 20000
gen k = mod(_n * 7, 400)
gen h = mod(_n, 3)
gen double y = mod(_n * _n, 101) + k / 100
quietly proportion k
",
    );
    let v = e_matrix(&session, "V");
    let share = 50.0 / 20000.0;
    assert!(close(number(&v[0]), share * (1.0 - share) / 20000.0));
    assert!(close(number(&v[1]), -share * share / 20000.0));
    assert_eq!(e_scalar(&session, "rank"), 399.0);

    // The sums of squares of one factor are those of the group means.
    run(&mut session, "quietly anova y k\n");
    let y = |n: u64| (n * n % 101) as f64 + (n * 7 % 400) as f64 / 100.0;
    let mean = (1..=20000).map(y).sum::<f64>() / 20000.0;
    let mut groups = vec![0.0; 400];
    for n in 1..=20000u64 {
        groups[(n * 7 % 400) as usize] += y(n) / 50.0;
    }
    let between: f64 = groups.iter().map(|g| 50.0 * (g - mean).powi(2)).sum();
    let total: f64 = (1..=20000).map(|n| (y(n) - mean).powi(2)).sum();
    assert!(close(e_scalar(&session, "ss_1"), between));
    assert!(close(e_scalar(&session, "mss"), between));
    assert!(close(e_scalar(&session, "rss"), total - between));
    assert_eq!(e_scalar(&session, "df_1"), 399.0);
    let (b, v) = (e_matrix(&session, "b"), e_matrix(&session, "V"));
    assert_eq!(b.len(), 401);
    assert_eq!(number(&b[0]), 0.0);
    let cons = number(&b[400]);
    assert!(close(cons, groups[0]));
    assert!(close(number(&b[250]) + cons, groups[250]));
    let mse = (total - between) / 19600.0;
    assert!(close(number(&v[250 * 401 + 250]), mse * 2.0 / 50.0));
    assert!(close(number(&v[250 * 401 + 17]), mse / 50.0));

    // `h` is constant within no group, and the two factors are orthogonal up to the ends.
    run(&mut session, "quietly anova y k h, sequential\n");
    assert!(close(e_scalar(&session, "ss_1"), between));
    let (rss, ss_h) = (e_scalar(&session, "rss"), e_scalar(&session, "ss_2"));
    assert!(close(total - between - ss_h, rss));
    run(&mut session, "quietly anova y k h\n");
    assert!(close(e_scalar(&session, "rss"), rss));
    assert!(close(e_scalar(&session, "ss_2"), ss_h));
    let all = |s: &StataSession| (e_scalar(s, "ss_1"), e_scalar(s, "df_1"));
    let (ss_k, df_k) = all(&session);
    run(&mut session, "quietly anova y h k, sequential\n");
    assert!(close(e_scalar(&session, "ss_2"), ss_k));
    assert_eq!(e_scalar(&session, "df_2"), df_k);
}

/// `m` nests in `k`: all its levels are in the span of those of `k`, one of them nearly.
#[test]
fn wide_designs_omit_the_same_columns() {
    let mut session = StataSession::new(".");
    run(
        &mut session,
        "set seed 3
set obs 4000
gen k = mod(_n * 7, 60)
gen m = mod(k, 4)
gen double x = rnormal()
gen double copy = 2 * x
gen double near = x + 1e-6 * rnormal()
gen double y = x + k / 10 + rnormal()
quietly anova y k m c.x c.copy c.near
",
    );
    assert_eq!(e_scalar(&session, "rank"), 61.0);
    let df = [1, 2, 3, 4, 5].map(|t| e_scalar(&session, &format!("df_{t}")));
    assert_eq!(df, [59.0, 0.0, 1.0, 0.0, 0.0]);
    let b = e_matrix(&session, "b");
    assert_eq!(b.len(), 60 + 4 + 3 + 1);
    assert!(b[60..64].iter().chain(&b[65..67]).all(|b| number(b) == 0.0));
    assert!(!matches!(b[64], MatrixCell::Missing(StataMissing::Dot)) && number(&b[64]) != 0.0);
}
