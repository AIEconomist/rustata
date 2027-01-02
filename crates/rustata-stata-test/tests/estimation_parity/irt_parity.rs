//! Clean-room parity tests of `irt` on made-up data.
//!
//! The numbers are from StataNow/MP 19.5 on Windows, shown with `%21.0g`.

use rustata_stata_test::{DiffCase, GoldenStore, ScalarValue, run_case_from_env};

/// Runs `script` after [`DATA`]. Each pair of `numbers` has an expression and Stata's value.
#[track_caller]
fn check(id: &str, script: &str, numbers: &[(&str, f64)]) {
    let name = |i: usize| format!("seen{i}");
    let seen: Vec<String> = (0..numbers.len())
        .map(|i| format!("scalar {} = {}\n", name(i), numbers[i].0))
        .collect();
    let script = format!("{DATA}\n{script}\n{}", seen.concat());
    let scalars = (0..numbers.len()).map(|i| format!("scalar({})", name(i)));
    let case = DiffCase::new(format!("irt_{id}"), script).require_scalars(scalars.clone());
    let run = run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{id}: {err}"));
    assert_eq!(run.observed_rc, 0, "{id}");
    for (scalar, (expression, stata)) in scalars.zip(numbers) {
        let ScalarValue::Float(value) = run.scalars[&scalar] else {
            panic!("{id}: {expression} is {}", run.scalars[&scalar]);
        };
        // The tolerances of the harness: 1e-8, or 1e-7 of the number.
        let error = (value - stata).abs();
        assert!(
            error <= 1e-8 || error <= 1e-7 * stata.abs(),
            "{id}: {expression} is {value}, in Stata {stata}"
        );
    }
}

#[test]
fn irt_1pl() {
    check(
        "1pl",
        "irt 1pl b1-b5, intpoints(20)
matrix V = e(V)
matrix L = e(ilog)
matrix T = r(table)
matrix R = r(V)",
        &[
            ("e(ll)", -1046.7699708704577),
            ("e(N)", 400.0),
            ("e(ic)", 4.0),
            ("e(rank)", 6.0),
            ("e(k)", 11.0),
            ("e(k_eq)", 6.0),
            ("e(N_patterns)", 26.0),
            ("L[1,1]", -1110.9085130327242),
            ("L[1,2]", -1047.5314674180072),
            ("L[1,3]", -1046.7756991129831),
            ("_b[b1:Theta]", 2.1157404860962945),
            ("_b[b5:Theta]", 2.1157404860962954),
            ("_b[b1:_cons]", 2.0692975799683024),
            ("_b[b3:_cons]", -0.0034254793280075746),
            ("_b[b5:_cons]", -2.2139337576073475),
            ("_b[/var(Theta)]", 1.0),
            ("V[1,1]", 0.02295544406954544),
            ("V[2,2]", 0.04020432441898082),
            ("V[10,10]", 0.04198849422546616),
            ("V[11,11]", 0.0),
            ("T[1,1]", 2.1157404860962945),
            ("T[2,1]", 0.15151054111693166),
            ("T[1,2]", -0.9780488644835251),
            ("T[2,2]", 0.09822682425679773),
            ("T[3,2]", -9.957044543419002),
            ("T[5,6]", 0.8497005811169428),
            ("T[6,6]", 1.2431210783978552),
            ("T[8,1]", 1.9599639845400538),
            ("R[2,1]", 0.006027302085381358),
            ("R[6,3]", 0.001418952138211926),
        ],
    );
}

/// The default of 7 points, where the grid of each person shows in the log likelihood.
#[test]
fn irt_1pl_default_points() {
    check(
        "1pl_default_points",
        "irt (1pl b1-b5)
matrix V = e(V)",
        &[
            ("e(n_quad)", 7.0),
            ("e(ll)", -1046.7779822964596),
            ("_b[b1:Theta]", 2.1155293983059895),
            ("_b[b4:_cons]", -1.0397602273104947),
            ("V[1,1]", 0.022889350645965072),
            ("V[10,10]", 0.04202582577958425),
        ],
    );
}

#[test]
fn irt_1pl_missing_answers() {
    check(
        "1pl_missing_answers",
        "preserve
replace b2 = . if mod(_n, 7) == 0
replace b4 = .a if mod(_n, 5) == 0
irt 1pl b1-b5, intpoints(20)
matrix V = e(V)
matrix L = e(ilog)
scalar ll = e(ll)
scalar start = L[1,1]
scalar a = _b[b1:Theta]
scalar cons4 = _b[b4:_cons]
scalar v4 = V[8,8]
irt 1pl b1-b5, group(g) intpoints(20)
matrix L = e(ilog)
scalar start_g = L[1,1]
scalar ll_g = e(ll)
scalar mean = _b[/mean(Theta)#1.g]
restore, preserve
replace b1 = . if _n <= 200
replace b5 = . if _n > 200
irt 1pl b1-b5, intpoints(20)
matrix V = e(V)
matrix L = e(ilog)",
        &[
            ("ll", -979.5321993134196),
            ("start", -1040.21740761964),
            ("a", 2.103722093004057),
            ("cons4", -1.0119438128478078),
            ("v4", 0.037150997209073486),
            ("start_g", -1042.7019779141533),
            ("ll_g", -978.8964768152218),
            ("mean", 0.015626683191824874),
            ("L[1,1]", -805.410306807073),
            ("e(ll)", -764.419099613642),
            ("_b[b1:Theta]", 2.0167722739499636),
            ("_b[b1:_cons]", 3.861287821964207),
            ("V[2,2]", 0.2931458253003058),
        ],
    );
}

/// Each person answers some items, three answer none, and `predict` has a value for these too.
#[test]
fn irt_1pl_sample_and_latent() {
    check(
        "1pl_sample_and_latent",
        "replace b1 = . if g == 1
replace b5 = . if g == 0
replace b2 = . in 7
replace b3 = .a in 9
replace b1 = . in 11
foreach x of varlist b1-b5 {
    replace `x' = . in 20/22
}
irt 1pl b1-b5, intpoints(20)
predict double t, latent se(s)
predict double t2 if e(sample), latent
matrix N = e(_N)
count if e(sample)
scalar used = r(N)
count if !missing(t2)
scalar predicted = r(N)",
        &[
            ("e(N)", 397.0),
            ("used", 397.0),
            ("predicted", 397.0),
            ("N[1,1]", 198.0),
            ("N[1,5]", 199.0),
            ("e(ll)", -884.1283251543309),
            ("_b[b1:Theta]", 2.036778574865735),
            ("_b[b5:_cons]", -2.1717081501312983),
            ("t[7]", -0.8129751461598708),
            ("s[7]", 0.711596447959453),
            ("t[9]", -0.9683999672107926),
            ("t[11]", -1.1069104816663073),
            ("s[11]", 0.6592674949561478),
            ("t[20]", 0.0),
            ("s[20]", 1.0),
        ],
    );
}

#[test]
fn irt_predict_beyond_the_sample() {
    check(
        "predict_beyond_the_sample",
        "irt 1pl b1-b5 if _n <= 300, intpoints(20)
predict double t, latent
irt 1pl b1-b5
predict double p*
predict one
local label : variable label one
scalar same_label = \"`label'\" == \"Predicted probability (b1)\"
predict latent, latent
local label : variable label latent
scalar latent_label = \"`label'\" == \"empirical Bayes means for Theta\"
local type : type latent
scalar is_float = \"`type'\" == \"float\"
scalar prob1 = float(p1[200])
scalar prob5 = float(p5[1])",
        &[
            ("t[299]", 0.6408100007098185),
            ("t[301]", 1.1973897563451141),
            ("same_label", 1.0),
            ("latent_label", 1.0),
            ("is_float", 1.0),
            ("prob1", 0.828271746635437),
            ("prob5", 0.0056546395644545555),
            ("one[1]", 0.29171502590179443),
            ("latent[200]", -0.2341475784778595),
        ],
    );
}

#[test]
fn irt_1pl_group() {
    check(
        "1pl_group",
        "irt 1pl b1-b5, group(g) intpoints(20)
matrix V = e(V)
matrix L = e(ilog)
estat report
matrix T = r(table)
matrix B = r(b)
scalar n1 = colnumb(B, \"0bn.g#c.Discrim\")
scalar n2 = colnumb(B, \"b1:1.g#c.Diff\")
scalar n3 = colnumb(B, \"/var(Theta)#1.g\")",
        &[
            ("n1", 1.0),
            ("n2", 10.0),
            ("n3", 16.0),
            ("B[1,10]", -0.9117725511934739),
            ("B[1,14]", 0.9931014585001061),
            ("T[2,7]", 0.11102128488301746),
            ("T[5,8]", 0.48580416774802915),
            ("e(ll)", -1046.2344810722736),
            ("e(ic)", 5.0),
            ("e(rank)", 8.0),
            ("e(k)", 24.0),
            ("e(k_eq)", 9.0),
            ("e(k_dv)", 10.0),
            ("e(N_groups)", 2.0),
            ("L[1,1]", -1111.3240445130537),
            ("L[1,3]", -1050.9718115402907),
            ("L[1,5]", -1046.234531733478),
            ("_b[b1:0bn.g#c.Theta]", 2.248705106168544),
            ("_b[b1:1.g#c.Theta]", 2.2487051061685452),
            ("_b[b5:1.g]", -2.233192320672619),
            ("_b[/mean(Theta)#0bn.g]", 0.0),
            ("_b[/mean(Theta)#1.g]", 0.017100397857378567),
            ("_b[/var(Theta)#1.g]", 0.7806805350117458),
            ("V[1,1]", 0.0436154587742675),
            ("V[22,22]", 0.012325725697076122),
            ("V[24,24]", 0.03569993439446332),
        ],
    );
}

/// `difficult` takes another path, and with few points the derivatives show how the grid moves.
#[test]
fn irt_1pl_group_paths() {
    check(
        "1pl_group_paths",
        "irt 1pl b1-b5, group(g) difficult intpoints(20)
matrix L = e(ilog)
scalar third = L[1,3]
scalar ll = e(ll)
scalar var = _b[/var(Theta)#1.g]
irt 1pl b1-b5, group(g) intpoints(3)
matrix L = e(ilog)
scalar fourth = L[1,4]
scalar ll3 = e(ll)
irt 1pl b1-b5, group(g) intpoints(7)
matrix V = e(V)",
        &[
            ("third", -1050.3537316445052),
            ("ll", -1046.234481072297),
            ("var", 0.7806839730959684),
            ("fourth", -1047.9115131148258),
            ("ll3", -1047.914821876268),
            ("e(ll)", -1046.2421256120028),
            ("V[2,1]", 0.043634864641578966),
            ("V[24,2]", -0.025123524518270532),
            ("V[24,24]", 0.03570215937084382),
            ("V[22,4]", -0.015248787765181552),
        ],
    );
}

#[test]
fn irt_1pl_three_groups() {
    check(
        "1pl_three_groups",
        "gen g3 = mod(_n, 3)
irt 1pl b1-b5, group(g3) intpoints(20)
matrix V = e(V)",
        &[
            ("e(ll)", -1046.648820541236),
            ("e(ic)", 6.0),
            ("_b[b1:2.g3#c.Theta]", 2.0897202016223986),
            ("_b[/mean(Theta)#1.g3]", 0.012733328507935926),
            ("_b[/mean(Theta)#2.g3]", 0.04177994601216227),
            ("_b[/var(Theta)#2.g3]", 1.0956491125331136),
            ("V[36,36]", 0.1045953415897613),
        ],
    );
}

/// All who are in one group give the same answer to an item.
#[test]
fn irt_1pl_group_without_variation() {
    check(
        "1pl_group_without_variation",
        "replace b1 = 1 if g == 1
irt 1pl b1-b5, group(g) intpoints(20)
matrix L = e(ilog)",
        &[
            ("L[1,1]", -1122.9652337433197),
            ("L[1,4]", -1009.2451052315372),
            ("e(ll)", -999.6649641184327),
            ("e(ic)", 7.0),
            ("_b[b1:0bn.g]", 2.9339226031793397),
            ("_b[/var(Theta)#1.g]", 0.35839905023814583),
        ],
    );
}

/// A row without a group has the mean of the last group, whatever its answers, and one of another
/// group has nothing.
#[test]
fn irt_predict_without_a_group() {
    check(
        "predict_without_a_group",
        "gen g3 = mod(_n, 3)
irt 1pl b1-b5, group(g3) intpoints(20)
replace g3 = . in 1/3
replace g3 = 7 in 5/6
foreach x of varlist b1-b5 {
    replace `x' = . in 7/9
}
predict double t, latent se(s)
predict double pr
count if missing(t) & inrange(_n, 5, 6)
scalar others = r(N)
count if missing(pr)
scalar no_pr = r(N)",
        &[
            ("t[1]", 0.04177994601216231),
            ("s[3]", 1.0467325888368573),
            ("t[4]", -1.3746728793088978),
            ("s[4]", 0.6107322414760263),
            ("others", 2.0),
            ("no_pr", 5.0),
            ("s[7]", 0.9910623763398523),
            ("pr[7]", 0.8868001308797282),
            ("pr[8]", 0.8927519044459419),
            ("pr[10]", 0.6244981762722995),
        ],
    );
}

/// With few points the numbers of `predict` show where it ends the passes for the grids, which it
/// moves for all the rows together.
#[test]
fn irt_predict_some_rows() {
    check(
        "predict_some_rows",
        "irt 1pl b1-b5, group(g) intpoints(5)
predict double u, latent se(su)
predict double u3 in 1/3, latent se(su3)
count if !missing(u3)
scalar filled = r(N)
irt 1pl b1-b3 if _n <= 100, intpoints(5)
predict double w, latent se(sw)
predict double w2 if e(sample), latent se(sw2)",
        &[
            ("filled", 3.0),
            ("u[2]", -1.375572913933634),
            ("su[399]", 0.552474006923928),
            ("(u3[1] - u[1]) * 1e9", -4.968206291),
            ("w[1]", -0.42964543327577814),
            ("w[301]", 1.493477694125125),
            ("sw2[50]", 0.8698346536926087),
        ],
    );
}

#[test]
fn irt_table_names() {
    check(
        "table_names",
        "irt 1pl b1-b5
local names : colfullnames r(table)
scalar shared = \"`names'\" == \"Discrim b1:Diff b2:Diff b3:Diff b4:Diff b5:Diff\"
irt
local names : colfullnames r(table)
scalar again = \"`names'\" == \"Discrim b1:Diff b2:Diff b3:Diff b4:Diff b5:Diff\"",
        &[("shared", 1.0), ("again", 1.0)],
    );
}

#[test]
fn irt_by_group() {
    check(
        "by_group",
        "bysort g: irt 1pl b1-b5",
        &[
            ("e(N)", 200.0),
            ("e(ll)", -523.3912624240885),
            ("_b[b1:Theta]", 2.0149768570652387),
            ("_b[b5:_cons]", -2.196799307188157),
        ],
    );
}

#[test]
fn irt_return_codes() {
    let calls = [
        ("irt", 301.0),
        ("irt 1pl b1-b5, intpoints(1)", 198.0),
        ("irt 1pl b1-b5, intpoints(200)", 198.0),
        ("irt 1 b1-b5", 198.0),
        ("irt rasch b1-b5", 198.0),
        ("irt 1pl b1-b5 if g == 5", 2000.0),
        ("irt 1pl b1-b5 three", 198.0),
        ("irt 1pl b1 b1 b2", 198.0),
        ("irt 1pl b1 b2 one", 459.0),
        ("irt 1pl b1 b2 none", 2000.0),
        ("irt 1pl b1 b2 text", 198.0),
        ("irt 1pl b1-b5, group(text)", 109.0),
        ("irt 1pl b1-b5, group(half)", 459.0),
        ("irt 1pl b1-b5, group(negative)", 459.0),
        ("irt 1pl b1-b5, group(one)", 198.0),
        ("irt 1pl b1-b5, group(g) listwise", 0.0),
        ("predict double a b, latent", 103.0),
        ("predict double a b c", 102.0),
        ("predict double probability, pr", 0.0),
        ("irt 1pl b1-b5 if _n <= 100", 459.0),
        ("irt 1pl b1-b5", 0.0),
        ("irt 1pl b1-b5, intpoints(195)", 0.0),
        ("irt 1pl b1-b5, intpoints(196)", 198.0),
        ("estat greport", 321.0),
        ("estat report", 0.0),
        ("irt 1pl b1-b5, iterate(1)", 0.0),
    ];
    let mut script = "gen byte one = 1
gen byte three = mod(_n, 3)
gen byte none = .
gen str1 text = \"a\"
gen half = g + 0.5
gen negative = g - 1
"
    .to_string();
    for (i, (call, _)) in calls.iter().enumerate() {
        script += &format!("capture {call}\nscalar rc{i} = _rc\n");
    }
    let names: Vec<String> = (0..calls.len()).map(|i| format!("rc{i}")).collect();
    let mut numbers: Vec<(&str, f64)> = (names.iter().zip(calls))
        .map(|(name, (_, rc))| (name.as_str(), rc))
        .collect();
    numbers.extend([
        ("e(converged)", 0.0),
        ("e(ic)", 1.0),
        ("e(ll)", -1047.5422568832714),
    ]);
    check("return_codes", &script, &numbers);
}

/// `estat ic` and `test` read `e(b)` and `e(V)`.
#[test]
fn irt_later_commands() {
    check(
        "later_commands",
        "irt 1pl b1-b5
estimates store first
test [b1]_cons = [b2]_cons
scalar chi2 = r(chi2)
estat ic
matrix S = r(S)
regress b1 b2
estimates restore first",
        &[
            ("chi2", 23.114820401088277),
            ("S[1,4]", 6.0),
            ("S[1,5]", 2105.5559645929193),
            ("e(ll)", -1046.7779822964596),
        ],
    );
}

/// In data that the fit did not have, each number that is not 0 counts as 1.
#[test]
fn irt_predict_other_values() {
    check(
        "predict_other_values",
        "irt 1pl b1-b5, listw iter(50)
replace b1 = 3 in 1
replace b2 = 0.5 in 2
replace b1 = . in 3
predict double t, latent
capture predict double p1-p5, madeup
scalar rc1 = _rc
capture estat report, madeup
scalar rc2 = _rc",
        &[
            ("t[1]", -0.7450321343687707),
            ("t[2]", -0.7450321343687705),
            ("t[3]", -1.0961601812660053),
            ("rc1", 198.0),
            ("rc2", 198.0),
        ],
    );
}

/// A string item counts as missing, and a string group is an error.
#[test]
fn irt_predict_strings_and_names() {
    check(
        "predict_strings_and_names",
        "irt 1pl b1-b5, group(g)
capture predict double t, latent se(s1-s2)
scalar rc1 = _rc
capture confirm variable t, exact
scalar rc2 = _rc
rename g original
gen str1 g = \"x\"
capture predict double t, latent
scalar rc3 = _rc
capture predict double t, pr
scalar rc4 = _rc
drop g
rename original g
rename b2 old
gen str1 b2 = \"1\"
predict double of_string, latent
drop b2
gen b2 = .
predict double of_missing, latent
count if of_string != of_missing
scalar other = r(N)
summarize of_string",
        &[
            ("rc1", 103.0),
            ("rc2", 111.0),
            ("rc3", 109.0),
            ("rc4", 109.0),
            ("other", 0.0),
        ],
    );
}

const DATA: &str = "
clear all
set obs 400
gen double th = invnormal((_n-0.5)/400)
gen byte g = mod(_n,2)
forvalues j = 1/5 {
    gen byte b`j' = (th + 0.8*invnormal((mod(_n*(37+2*`j'),401)+0.5)/402)) > (`j'-3)*0.5
}
";
