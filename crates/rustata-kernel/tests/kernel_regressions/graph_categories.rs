//! `graph bar` and `graph box` put every observation into its `over()` categories once. The values are
//! compared with a plain search of all rows for each bar, to the last bit.

use rustata_kernel::session::StataSession;

/// `y` has values whose sum depends on the order of the additions.
const DATA: &str = r#"
clear
set obs 300
gen a = mod(_n * 7, 5)
replace a = . if mod(_n, 9) == 0
gen str2 s = cond(mod(_n, 4) == 0, "", cond(mod(_n, 3) == 0, "q", "p"))
gen g = mod(_n, 2)
gen double y = cond(mod(_n, 3) == 0, 1e16, cond(mod(_n, 3) == 1, _n / 10, -1e16))
replace y = . if mod(_n, 11) == 0
"#;

/// The rows of `DATA`: `a`, `s`, `g`, `y`.
fn rows() -> Vec<(Option<u32>, &'static str, u32, Option<f64>)> {
    (1..=300u32)
        .map(|i| {
            let y = match i % 3 {
                0 => 1e16,
                1 => f64::from(i) / 10.0,
                _ => -1e16,
            };
            (
                (i % 9 != 0).then_some(i * 7 % 5),
                [["p", "q"][usize::from(i % 3 == 0)], ""][usize::from(i % 4 == 0)],
                i % 2,
                (i % 11 != 0).then_some(y),
            )
        })
        .collect()
}

fn graph(session: &mut StataSession, command: &str) -> serde_json::Value {
    session.run_script(&format!("{command}\n")).unwrap();
    assert_eq!(session.last_rc(), 0, "{command}");
    serde_json::to_value(session.plots().last().unwrap()).unwrap()
}

/// The bars of each panel, by series and category.
fn bars(session: &mut StataSession, command: &str) -> Vec<Vec<Vec<Option<f64>>>> {
    graph(session, command)["metadata"]["bars"]["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|panel| serde_json::from_value(panel["values"].clone()).unwrap())
        .collect()
}

#[test]
fn bars_hold_the_rows_of_their_categories_in_data_order() {
    let mut session = StataSession::new(".");
    session.run_script(DATA).unwrap();
    let rows = rows();
    // The sum of `y` as `graph bar` has to add it: `None` without a value.
    let sum = |a: Option<u32>, s: &str, g: Option<u32>| -> Option<f64> {
        let values: Vec<f64> = rows
            .iter()
            .filter(|r| r.0 == a && r.1 == s && g.is_none_or(|g| r.2 == g))
            .filter_map(|r| r.3)
            .collect();
        (!values.is_empty()).then(|| values.iter().sum())
    };
    let sorted: Vec<Option<u32>> = (0..5).map(Some).collect();
    let backwards: Vec<Option<u32>> = (std::iter::once(None))
        .chain((0..5).rev().map(Some))
        .collect();

    // The first over() is the inner one.
    let want: Vec<_> = ["p", "q"]
        .iter()
        .flat_map(|s| sorted.iter().map(|&a| sum(a, s, None)))
        .collect();
    let got = bars(&mut session, "graph bar (sum) y, over(a) over(s)");
    assert_eq!(got, [[want]]);

    let got = bars(
        &mut session,
        "graph hbar (sum) y if s != \"\", over(a, descending) over(s) missing",
    );
    let want: Vec<_> = ["p", "q"]
        .iter()
        .flat_map(|s| backwards.iter().map(|&a| sum(a, s, None)))
        .collect();
    assert_eq!(got, [[want]]);

    // asyvars: the levels of the first over() are the series.
    let got = bars(
        &mut session,
        "graph bar (sum) y, over(a) over(s, descending) asyvars by(g)",
    );
    let want: Vec<Vec<Vec<_>>> = [0, 1]
        .iter()
        .map(|&g| {
            let series = |&a: &Option<u32>| ["q", "p"].map(|s| sum(a, s, Some(g))).to_vec();
            sorted.iter().map(series).collect()
        })
        .collect();
    assert_eq!(got, want);

    // The total of (percent) leaves out the rows without a category.
    let got = bars(&mut session, "graph bar (percent) y, over(a) over(s)");
    let count = |a: Option<u32>, s: &str| {
        let inside = |r: &&(_, &str, _, Option<f64>)| r.0 == a && r.1 == s && r.3.is_some();
        rows.iter().filter(inside).count() as f64
    };
    let counts: Vec<f64> = ["p", "q"]
        .iter()
        .flat_map(|s| sorted.iter().map(|&a| count(a, s)))
        .collect();
    let total: f64 = counts.iter().sum();
    let want: Vec<_> = counts.iter().map(|n| Some(100.0 * n / total)).collect();
    assert_eq!(got, [[want]]);
}

/// One pass over the rows for each of the 5,000 categories, with a search through the categories for each
/// row, would take hours here.
#[test]
fn many_categories_do_not_multiply_the_rows() {
    let mut session = StataSession::new(".");
    session
        .run_script(
            "clear\nset obs 20000\ngen id = mod(_n * 7919, 5000)\ngen str6 s = string(id)\n\
             gen u = mod(id, 50)\ngen t = floor(id / 50)\ngen y = _n\n",
        )
        .unwrap();
    // `id` is `k` in rows that are 5,000 apart, so the mean is the first row plus 7,500.
    let first = |id: usize| (1..=5000).find(|n| n * 7919 % 5000 == id).unwrap() as f64;
    let got = bars(&mut session, "graph hbar (mean) y, over(id)");
    assert_eq!(got[0][0].len(), 5000);
    for id in [0, 1, 777, 4999] {
        assert_eq!(got[0][0][id], Some(first(id) + 7500.0), "id {id}");
    }
    let two = bars(&mut session, "graph bar (mean) y, over(u) over(t)");
    assert_eq!(two, got, "category u + 50 * t is id");
    let series = bars(&mut session, "graph bar (mean) y, over(s) asyvars");
    assert_eq!(series[0].len(), 5000);

    let boxes = graph(&mut session, "graph box y, over(id) nooutsides");
    let medians = boxes["layers"][2]["points"].as_array().unwrap();
    assert_eq!(medians.len(), 5000);
    assert_eq!(medians[777][1].as_f64(), Some(first(777) + 7500.0));
}
