//! `egen`, `predict` and `generate` with `if` for a small group read its rows only. The new
//! variable must have the bits that `egen` and `generate` give in data which hold nothing but the
//! group, and `predict` without `if`.

use rustata_kernel::dataset::{StataNum, StataStorageType};
use rustata_kernel::session::{StataMissing, StataSession};

/// Groups of 0 to 40 rows. The rows of most lie far apart, those of group 8 side by side.
const DATA: &str = "set seed 5
set obs 1300
gen long n = _n
gen int id = cond(inrange(_n, 700, 739), 8, cond(mod(_n, 37) < 8, mod(_n, 37), 9 + mod(_n, 60)))
replace id = 100 if _n == 5
replace id = 101 if inlist(_n, 1, 1300)
gen str8 name = \"é\" + string(id)
gen int t = 2000 + mod(_n, 5)
gen double x = round(rnormal(), 0.25)
gen float y = x * 1e9 + rnormal()
replace y = . if mod(_n, 13) == 0
replace y = .b if mod(_n, 17) == 0
gen byte d = runiform() < 0.4
";

fn session() -> StataSession {
    let mut session = StataSession::new(std::env::temp_dir());
    run(&mut session, DATA);
    session
}

fn run(session: &mut StataSession, script: &str) {
    session
        .run_script(script)
        .unwrap_or_else(|err| panic!("{script}: {err}"));
}

/// The type of a variable and its cells by the number of the row in the full data.
fn cells(session: &StataSession, name: &str) -> (StataStorageType, Vec<(usize, StataNum)>) {
    let data = session.dataset();
    let numbers = data.variable("n").unwrap().data();
    let variable = data.variable(name).unwrap();
    let cell = |row: usize| match numbers.get_num(row) {
        Some(StataNum::Finite(n)) => (n as usize, variable.data().get_num(row).unwrap()),
        other => panic!("n[{row}] is {other:?}"),
    };
    (
        variable.storage_type(),
        (0..data.n_obs()).map(cell).collect(),
    )
}

fn same_bits(a: StataNum, b: StataNum) -> bool {
    match (a, b) {
        (StataNum::Finite(a), StataNum::Finite(b)) => a.to_bits() == b.to_bits(),
        _ => a == b,
    }
}

#[test]
fn new_variables_of_a_group_equal_those_of_its_own_data() {
    let mut all = session();
    // From the fifth statement on the rows come from an index.
    run(
        &mut all,
        &"count if id == 3\ncount if name == \"é3\"\n".repeat(6),
    );
    for fit in ["regress y x i.t", "areg y x, absorb(t)", "logit d x"] {
        run(&mut all, fit);
        for condition in [0, 1, 7, 8, 30, 100, 101, 999].iter().flat_map(|group| {
            [
                format!("id == {group}"),
                format!("name == \"é{group}\""),
                format!("id == {group} & t != 2003"),
            ]
        }) {
            let mut own = all.clone();
            run(&mut own, &format!("keep if {condition}"));
            let rows: Vec<usize> = cells(&own, "n").1.into_iter().map(|(n, _)| n).collect();
            let commands: &[&str] = match fit {
                "regress y x i.t" => &[
                    "egen v = mean(y)",
                    "egen double v = total(y)",
                    "egen v = total(x * y), missing",
                    "egen v = sd(y), by(t)",
                    "egen v = min(y / x)",
                    "egen v = max(y), by(t d)",
                    "egen v = count(y)",
                    "egen v = median(y)",
                    "egen v = pctile(x), p(90) by(t)",
                    "egen v = rank(y)",
                    "egen v = rank(x), field",
                    "egen v = rank(-x), track by(t)",
                    "egen v = rank(x), unique",
                    "egen v = std(y)",
                    "egen double v = std(x + y), by(d)",
                    "gen v = y",
                    "gen byte v = 1",
                    "gen double v = x / y",
                    "predict v",
                    "predict double v, residuals",
                    "predict v, stdp",
                    "predict v, cooksd",
                ],
                "areg y x, absorb(t)" => {
                    &["predict double v, xb", "predict v, d", "predict v, xbd"]
                }
                _ => &["predict double v", "predict v, xb", "predict v, stdp"],
            };
            for command in commands {
                let (left, options) = command.split_once(',').unwrap_or((command, ""));
                run(&mut all, &format!("{left} if {condition}, {options}"));
                let (storage, found) = cells(&all, "v");
                run(&mut all, "drop v");
                let mut expected = vec![StataNum::Missing(StataMissing::Dot); found.len()];
                // Some commands refuse data without observations.
                if !rows.is_empty() {
                    let reference = match command.starts_with("predict") {
                        true => &mut all,
                        false => &mut own,
                    };
                    run(reference, command);
                    let (same_storage, same_cells) = cells(reference, "v");
                    run(reference, "drop v");
                    assert_eq!(storage, same_storage, "{command} if {condition}");
                    for (number, cell) in same_cells {
                        if rows.contains(&number) {
                            expected[number - 1] = cell;
                        }
                    }
                }
                for (number, cell) in found {
                    let expected = expected[number - 1];
                    assert!(
                        same_bits(cell, expected),
                        "{command} if {condition}: {cell:?} in row {number}, not {expected:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_loop_sees_changes_of_the_group_variable() {
    let mut session = session();
    run(
        &mut session,
        "quietly {
    forvalues k = 1/8 {
        generate y`k' = 1 if id == `k'
        count if y`k' == 1
        local before = r(N)
        count if mod(id, 1000) == `k'
        assert r(N) == `before'
        replace id = `k' + 1 if id == `k' & t == 2001
        egen m`k' = count(n) if id == `k' + 1
        count if mod(id, 1000) == `k' + 1
        assert r(N) == m`k' if id == `k' + 1
        sort x n
        drop y`k'
        order n
        egen r`k' = rank(n) if id == `k' + 1
        assert (r`k' < .) == (id == `k' + 1)
    }
}",
    );
}
