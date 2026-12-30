//! Clean-room synthetic parity tests for the degrees of freedom of `areg` with clusters, and for
//! `o.( )` around one name.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(name: &str, commands: &str, matrices: &str) {
    let case = DiffCase::new(name, format!("{PANEL}{commands}"))
        .require_matrices(matrices.split(' '))
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} parity failed: {e:?}"));
}

/// `e(df_r)` is the number of clusters less one, also where fewer residual degrees of freedom are
/// left. The standard errors do not depend on it. Without any left, clusters other than the absorbed
/// groups stop with r(504).
#[test]
fn areg_cluster_degrees_of_freedom() {
    compare("areg_cluster_df", FITS, "DF READERS STOPS");
}

/// Outside `#`, `o.(x)` is `x` in a list of covariates. An outcome `o.(y)` stops the jackknife.
#[test]
fn omitted_groups_of_one_name() {
    compare("omitted_groups_of_one", GROUPS, "LISTS OUTCOMES PRODUCTS");
}

/// Firms of two years, some with one, and clusters that hold, cross or split them.
const PANEL: &str = r#"
clear all
set obs 44
generate firm = cond(_n <= 36, ceil(_n / 2), _n)
generate year = 2020 + mod(_n, 2)
generate other = mod(_n * 7, 30)
generate state = ceil(firm / 4)
generate one = 1
generate row = _n
generate nearly = min(_n, 43)
generate part = firm if _n > 6
generate str4 name = "f" + string(firm)
generate double x = mod(_n * 37, 61) / 10
generate double z = mod(_n * 23, 59) / 10
generate double y = x / 3 + mod(_n * 41, 53) / 9
generate double twice = 2 * x
generate byte w = 1 + mod(_n, 3)
generate byte d = mod(_n * 11, 7) > 2
generate time = 1 + mod(_n * 29, 31) / 3
"#;

const FITS: &str = r#"
matrix DF = J(36, 10, .)
matrix READERS = J(4, 9, .)
local at 0
quietly foreach a in firm name {
    foreach c in firm other state one part name {
        foreach l in "y x" "y x z i.year" "y x twice [aw = w] if year == 2020 | firm < 9" {
            local ++at
            capture areg `l', absorb(`a') vce(cluster `c')
            matrix DF[`at', 1] = _rc
            if _rc continue
            matrix DF[`at', 2] = e(df_r), e(N_clust), e(df_a), e(df_m), e(rmse)
            matrix T = r(table)
            if e(N_clust) > 2 matrix DF[`at', 7] = T[2, 1], T[4, 1], T[5, 1], T[7, 1]
        }
    }
}
local at 0
quietly foreach c in firm other state name {
    areg y x z i.year, absorb(firm) vce(cluster `c')
    local ++at
    test x
    matrix READERS[`at', 1] = r(p), r(df_r)
    test x z
    matrix READERS[`at', 3] = r(p), r(df_r)
    lincom x - z
    matrix READERS[`at', 5] = r(p), r(df)
    margins, dydx(x)
    matrix T = r(table)
    matrix READERS[`at', 7] = T[4, 1], T[7, 1]
    areg, level(90)
    matrix T = r(table)
    matrix READERS[`at', 9] = T[5, 1]
}
matrix STOPS = J(24, 4, .)
local at 0
quietly foreach a in row nearly firm {
    foreach c in state row one `a' {
        foreach l in "y i.row" "y x [pw = 2]" {
            regress y z
            capture areg `l', absorb(`a') vce(cluster `c')
            matrix STOPS[`++at', 1] = _rc, e(N_clust), e(df_r), e(df_a)
        }
    }
}
clear
"#;

const GROUPS: &str = r#"
matrix LISTS = J(40, 4, .)
matrix OUTCOMES = J(12, 3, .)
matrix PRODUCTS = J(6, 4, .)
local at 0
quietly {
    stset time, failure(d)
    foreach list in "o.(x) z" "o.(tw*) z" "co.(x) z" "o.(o.x) z" "o.( x ) i.state" "o.(x)" "o.(x) o.(z)" "x o.(x) o.x" {
        foreach c in "stcox `list'" "poisson w `list'" "regress y `list'" "areg y `list', absorb(state)" "logit d `list'" {
            capture `c'
            matrix LISTS[`++at', 1] = _rc
            if _rc continue
            matrix LISTS[`at', 2] = colsof(e(b)), e(df_m)
            matrix LISTS[`at', 4] = cond(e(cmd) == "areg", e(rss), e(ll))
        }
    }
    local at 0
    foreach outcome in "o.(y)" "o.y" "c.(y)" {
        foreach c in "regress `outcome' x" "regress `outcome' x, vce(jackknife)" "logit `=subinstr("`outcome'", "y", "d", 1)' x" "logit `=subinstr("`outcome'", "y", "d", 1)' x, vce(jackknife)" {
            capture `c'
            matrix OUTCOMES[`++at', 1] = _rc
            if _rc continue
            matrix OUTCOMES[`at', 2] = _b[x], _se[x]
        }
    }
    local at 0
    foreach list in "o.(c.x#c.z) z" "o.(x c.x#c.z) z" {
        foreach c in "regress y `list'" "logit d `list'" "probit d `list'" {
            capture `c'
            matrix PRODUCTS[`++at', 1] = _rc, colsof(e(b)), e(df_m), e(ll)
        }
    }
}
clear
"#;
