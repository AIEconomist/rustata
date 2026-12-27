//! Commands that number groups of equal keys: `egen group()`, `egen tag()` and `tabulate`.

use std::collections::BTreeMap;

use rustata_kernel::{
    ColumnData, MatrixCell, PackedDouble, StataMissing, StataNum, StataSession, StataVariable,
    StrLValue,
};

/// `None` for any missing value.
fn numbers(session: &StataSession, name: &str) -> Vec<Option<i64>> {
    let var = session.dataset().variable(name).expect("a variable");
    let value = |row| match var.data().get_num(row).expect("a number") {
        StataNum::Finite(v) => Some(v as i64),
        StataNum::Missing(_) => None,
    };
    (0..session.dataset().n_obs()).map(value).collect()
}

fn session_with(columns: Vec<(&str, ColumnData)>) -> StataSession {
    let mut session = StataSession::new(".");
    let n = columns[0].1.len();
    session.run_script(&format!("set obs {n}\n")).unwrap();
    for (name, data) in columns {
        session
            .dataset_mut()
            .add_variable(StataVariable::new(name, data))
            .unwrap();
    }
    session
}

fn small() -> StataSession {
    let x = [
        PackedDouble::finite(0.0),
        PackedDouble::MISSING_DOT,
        PackedDouble::finite(-0.0),
        PackedDouble::missing(StataMissing::A),
        PackedDouble::finite(2.0),
        PackedDouble::missing(StataMissing::Z),
        PackedDouble::finite(2.0),
        PackedDouble::MISSING_DOT,
    ];
    let long = |t: &str| StrLValue::Text(t.to_string());
    let binary = |b: &[u8]| StrLValue::Binary(b.to_vec());
    let l = vec![
        long("q"),
        binary(b"q\0"),
        long("z"),
        long(""),
        binary(b"q"),
        long("z "),
        long("Q"),
        binary(b"q\0"),
    ];
    let k = [1.0, 1.0, 2.0, 2.0, 1.0, 3.0, 3.0, 1.0].map(PackedDouble::finite);
    session_with(vec![
        ("x", ColumnData::Double(x.into_iter().collect())),
        (
            "s",
            ColumnData::fixed_strings(4, ["b", "a", "b", "", "a ", "a", "é", "a"]),
        ),
        ("k", ColumnData::Double(k.into_iter().collect())),
        ("l", ColumnData::StrL(l)),
    ])
}

/// Every expected value was checked with Stata/SE 19.5, except those of the binary text `l`.
#[test]
fn egen_group_and_tag_number_groups_in_sort_order_and_tag_the_first_row() {
    let mut s = small();
    s.run_script(
        "egen g1 = group(x)
egen g2 = group(x), missing
egen g3 = group(s)
egen g4 = group(s x), missing label
egen g5 = group(s k)
egen g6 = group(l) if k < 3
egen g7 = group(k s) in 2/7, label
egen g8 = group(s s)
egen t1 = tag(x)
egen t2 = tag(x), missing
egen t3 = tag(s k)
egen t5 = tag(l x) if k < 3, missing
",
    )
    .unwrap();
    let some = |values: [i64; 8]| values.map(|v| (v > 0).then_some(v)).to_vec();
    assert_eq!(numbers(&s, "g1"), some([1, 0, 1, 0, 2, 0, 2, 0]));
    assert_eq!(numbers(&s, "g2"), some([1, 3, 1, 4, 2, 5, 2, 3]));
    assert_eq!(numbers(&s, "g3"), some([3, 1, 3, 0, 2, 1, 4, 1]));
    assert_eq!(numbers(&s, "g4"), some([5, 2, 5, 1, 4, 3, 6, 2]));
    assert_eq!(numbers(&s, "g5"), some([4, 1, 5, 0, 3, 2, 6, 1]));
    assert_eq!(numbers(&s, "g6"), some([1, 2, 3, 0, 1, 0, 0, 2]));
    assert_eq!(numbers(&s, "g7"), some([0, 1, 3, 0, 2, 4, 5, 0]));
    assert_eq!(numbers(&s, "g8"), numbers(&s, "g3"));
    let tags = |values: [i64; 8]| values.map(Some).to_vec();
    assert_eq!(numbers(&s, "t1"), tags([1, 0, 0, 0, 1, 0, 0, 0]));
    assert_eq!(numbers(&s, "t2"), tags([1, 1, 0, 1, 1, 1, 0, 0]));
    assert_eq!(numbers(&s, "t3"), tags([1, 1, 1, 0, 1, 1, 1, 0]));
    assert_eq!(numbers(&s, "t5"), tags([1, 1, 1, 1, 1, 0, 0, 0]));

    let ds = s.dataset();
    assert_eq!(
        ds.variable("g4").unwrap().label.as_deref(),
        Some("group(s x)")
    );
    assert_eq!(ds.variable("t1").unwrap().label.as_deref(), Some("tag(x)"));
    let labels =
        |name: &str| -> Vec<String> { ds.value_labels()[name].values().cloned().collect() };
    assert_eq!(labels("g4"), [" .a", "a .", "a .z", "a  2", "b 0", "é 2"]);
    assert_eq!(labels("g7"), ["1 a", "1 a ", "2 b", "3 a", "3 é"]);
}

#[test]
fn egen_group_and_tabulate_keep_the_declared_sort_order() {
    let mut s = StataSession::new(".");
    s.run_script(
        "set obs 3000
gen long id = _n
gen str12 s = \"id\" + string(mod(id * 7919, 611))
gen byte k = mod(id, 7)
sort s id
egen g = group(k id s) if k < 5
egen t = tag(k s)
tabulate s k
local by : sortedby
",
    )
    .unwrap();
    s.clear_output();
    s.run_script("display \"`by'\"\n").unwrap();
    assert_eq!(s.output().lines().last(), Some("s id"));
}

/// Many rows, with one and with four threads: the numbers of a sorted map of the values.
#[test]
fn egen_group_of_text_and_a_second_key_matches_a_sorted_map() {
    let n = 40_000usize;
    let firm = |row: usize| format!("firm number {}", row * 7_919 % 3_001);
    let year = |row: usize| 1990 + (row / 11 % 30) as i64;
    let mut first: BTreeMap<(String, i64), usize> = BTreeMap::new();
    for row in 0..n {
        first.entry((firm(row), year(row))).or_insert(row);
    }
    let number: BTreeMap<&(String, i64), i64> = first.keys().zip(1..).collect();
    let group: Vec<Option<i64>> = (0..n)
        .map(|row| Some(number[&(firm(row), year(row))]))
        .collect();
    let mut tag = vec![Some(0); n];
    for &row in first.values() {
        tag[row] = Some(1);
    }

    for threads in [1, 4] {
        let years = (0..n).map(|row| PackedDouble::finite(year(row) as f64));
        let mut s = session_with(vec![
            ("firm", ColumnData::fixed_strings(20, (0..n).map(firm))),
            ("year", ColumnData::Double(years.collect())),
        ]);
        s.run_script(&format!(
            "set processors {threads}
egen long g = group(firm year)
egen t = tag(firm year)
"
        ))
        .unwrap();
        assert!(numbers(&s, "g") == group, "group(), {threads} threads");
        assert!(numbers(&s, "t") == tag, "tag(), {threads} threads");
    }
}

#[test]
fn tabulate_lists_values_in_sort_order_with_their_counts() {
    let mut s = small();
    s.run_script("tabulate x, missing matcell(c) matrow(r)\n")
        .unwrap();
    let counts = [2.0, 2.0, 2.0, 1.0, 1.0].map(MatrixCell::Finite);
    assert_eq!(s.matrix("c").unwrap().values, counts);
    let values = [
        MatrixCell::Finite(0.0),
        MatrixCell::Finite(2.0),
        MatrixCell::Missing(StataMissing::Dot),
        MatrixCell::Missing(StataMissing::A),
        MatrixCell::Missing(StataMissing::Z),
    ];
    assert_eq!(s.matrix("r").unwrap().values, values);
    s.clear_output();
    s.run_script("tabulate s k if x < .\n").unwrap();
    let rows: Vec<Vec<&str>> = s
        .output()
        .lines()
        .filter(|line| line.contains('|'))
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(rows[1], ["s", "|", "1", "2", "3", "|", "Total"]);
    assert_eq!(rows[2], ["a", "|", "1", "0", "0", "|", "1"]);
    assert_eq!(rows[3], ["b", "|", "1", "1", "0", "|", "2"]);
    assert_eq!(rows[4], ["é", "|", "0", "0", "1", "|", "1"]);
}

/// Rows, order and `_fillin` as in Stata/SE 19.5.
#[test]
fn fillin_adds_the_absent_combinations_in_sort_order() {
    let mut s = small();
    s.run_script("drop l\nfillin k s\nlocal by : sortedby\n")
        .unwrap();
    let some = |values: [i64; 16]| values.map(|v| (v >= 0).then_some(v)).to_vec();
    let k = [1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3];
    assert_eq!(numbers(&s, "k"), some(k));
    let x = [-1, -1, -1, 2, 0, -1, -1, -1, -1, 0, -1, -1, -1, -1, -1, 2];
    assert_eq!(numbers(&s, "x"), some(x));
    let added = [1, 0, 0, 0, 0, 1, 0, 1, 1, 0, 1, 1, 0, 1, 1, 0];
    assert_eq!(numbers(&s, "_fillin"), some(added));
    let text = s.dataset().variable("s").unwrap().data();
    let texts = (0..16).map(|row| str::from_utf8(text.str_bytes_at(row).unwrap()).unwrap());
    let one_key = ["", "a", "a ", "b", "é"];
    let expected = ["", "a"]
        .iter()
        .chain(&one_key[1..])
        .chain(&one_key)
        .chain(&one_key);
    assert!(texts.eq(expected.copied()));
    s.clear_output();
    s.run_script("display \"`by'\"\n").unwrap();
    assert_eq!(s.output().lines().last(), Some("k s"));
}

/// 27 billion combinations: an error at once instead of filling the memory.
#[test]
fn fillin_refuses_more_combinations_than_observations_can_exist() {
    let mut s = StataSession::new(".");
    s.run_script("set obs 3000\ngen a = _n\ngen b = _n\ngen c = _n\n")
        .unwrap();
    let error = s.run_script("fillin a b c\n").unwrap_err();
    assert_eq!(error.rc(), 901);
    assert_eq!(s.dataset().n_obs(), 3000);
}

#[test]
fn unique_and_distinct_count_groups_of_several_variables() {
    let mut s = small();
    let scalar = |s: &StataSession, name: &str| s.r_returns().get_scalar(name).unwrap().to_string();
    s.run_script("unique s k if k < 3, detail\n").unwrap();
    assert!(s.output().contains("min 1 mean 1.2 max 2"));
    assert_eq!(
        (scalar(&s, "N"), scalar(&s, "unique")),
        ("6".into(), "5".into())
    );

    // The count stands in the first row of the group in the order of `by` and the variables, and
    // that row may lie outside the sample.
    s.run_script("unique s, by(k) gen(u1)\nunique x if k == 1, by(s) gen(u2)\n")
        .unwrap();
    let some = |values: [i64; 8]| values.map(|v| (v > 0).then_some(v)).to_vec();
    assert_eq!(numbers(&s, "u1"), some([0, 3, 0, 2, 0, 2, 0, 0]));
    assert_eq!(numbers(&s, "u2"), some([1, 1, 0, 0, 1, 0, 0, 0]));

    for (command, n, distinct) in [
        ("distinct s x", "4", "2"),
        ("distinct s x, joint", "4", "3"),
        ("distinct s x, joint missing", "8", "6"),
        ("distinct l if k == 1, missing", "4", "2"),
    ] {
        s.run_script(&format!("{command}\n")).unwrap();
        let found = (scalar(&s, "N"), scalar(&s, "ndistinct"));
        assert_eq!(found, (n.into(), distinct.into()), "{command}");
    }
}

/// `by()` gives every group the values of a run on that group alone; missing is a group.
#[test]
fn winsor2_by_treats_every_group_on_its_own() {
    let mut s = StataSession::new(".");
    s.run_script(
        "set obs 400
gen byte g = mod(_n, 3)
replace g = . if g == 2
gen str2 h = cond(mod(_n, 5), \"a\", \"b\")
gen x = mod(_n * 7919, 1009) / 3
replace x = . if mod(_n, 17) == 0
gen int y = mod(_n * 7919, 1009)
",
    )
    .unwrap();
    for (options, tag) in [("cuts(10 90)", "c"), ("cuts(0 80) trim", "t")] {
        s.run_script(&format!(
            "winsor2 x y, {options} by(g h) suffix(_{tag})
gen {tag}_x = .
gen {tag}_y = .
foreach g in 0 1 . {{
    foreach h in a b {{
        winsor2 x y if g == `g' & h == \"`h'\", {options} suffix(_one)
        replace {tag}_x = x_one if g == `g' & h == \"`h'\"
        replace {tag}_y = y_one if g == `g' & h == \"`h'\"
        drop x_one y_one
    }}
}}
count if x_{tag} != {tag}_x | y_{tag} != {tag}_y
assert r(N) == 0
count if x_{tag} != x
assert r(N) > 20
",
        ))
        .unwrap();
    }
}

/// Every pair of rows with equal keys in data order, then the rows of the file without a partner
/// in key order. The keys have another storage type in the file.
#[test]
fn joinby_pairs_the_rows_of_equal_keys() {
    let mut s = StataSession::new(".");
    s.run_script(
        "tempfile file
set obs 300
gen long u = _n
gen strL k = \"k\" + string(mod(_n * 7, 90))
gen double t = mod(_n, 4)
replace t = .a if t == 3
save \"`file'\"
clear
set obs 1000
gen long m = _n
gen str5 k = \"k\" + string(mod(_n * 11, 120))
gen byte t = mod(_n, 5)
replace t = .a if t == 3
joinby k t using \"`file'\", unmatched(both)
",
    )
    .unwrap();
    // `.a` sorts after every number.
    let number = |t: i64| if t == 3 { 99 } else { t };
    let in_file = |u: i64| (format!("k{}", u * 7 % 90), number(u % 4));
    let in_data = |m: i64| (format!("k{}", m * 11 % 120), number(m % 5));
    let mut pairs: Vec<(Option<i64>, Option<i64>)> = Vec::new();
    for m in 1..=1000 {
        let partners: Vec<i64> = (1..=300).filter(|&u| in_file(u) == in_data(m)).collect();
        if partners.is_empty() {
            pairs.push((Some(m), None));
        }
        pairs.extend(partners.into_iter().map(|u| (Some(m), Some(u))));
    }
    let mut alone: Vec<i64> = (1..=300)
        .filter(|&u| (1..=1000).all(|m| in_file(u) != in_data(m)))
        .collect();
    assert!(!alone.is_empty());
    alone.sort_by_key(|&u| in_file(u));
    pairs.extend(alone.into_iter().map(|u| (None, Some(u))));
    let found: Vec<_> = numbers(&s, "m").into_iter().zip(numbers(&s, "u")).collect();
    assert!(found == pairs);
}
