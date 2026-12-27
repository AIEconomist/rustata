//! `el()`, `colsof()`, `V[i,i]`, `_b[]` and `_se[]` look at a matrix without copying it. A look must
//! see every change of the matrix or of the results before it, and stay cheap when they are large.
//! All expected values were checked with StataNow 19.5.

use rustata_kernel::session::StataSession;

fn run(script: &str) {
    let mut s = StataSession::new(std::env::temp_dir());
    s.run_script(script).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn looks_see_every_change_of_matrices_and_results() {
    run(r#"
        set obs 40
        generate double x1 = mod(_n * 7, 11)
        generate double x2 = mod(_n * 5, 13)
        generate byte g = 1 + mod(_n, 3)
        generate double y = 1 + 2 * x1 - x2 + g + mod(_n * 3, 7)
        program define keep_b, eclass
            tempname b V
            matrix `b' = (5, 6, 7)
            matrix colnames `b' = eq1:x1 eq1:x2 eq2:x1
            matrix `V' = diag((4, 9, 16))
            matrix colnames `V' = eq1:x1 eq1:x2 eq2:x1
            matrix rownames `V' = eq1:x1 eq1:x2 eq2:x1
            ereturn post `b' `V', obs(12) dof(7)
            assert _b[x1] == 5 & _b[eq2:x1] == 7 & [eq2]x1 == 7 & _se[x2] == 3 & [eq2]_se[x1] == 4
        end
        program define double_b, eclass
            tempname b
            matrix `b' = e(b) * 2
            scalar before = _b[x1]
            ereturn repost b = `b'
            assert _b[x1] == 2 * before & el(e(b), 1, 1) == 2 * before
            capture confirm matrix `b'
            assert _rc != 0
        end
        program define rename_b, eclass
            tempname b
            matrix `b' = e(b)
            matrix colnames `b' = eq1:z1 eq1:x2 eq2:z1
            ereturn repost b = `b', rename
            assert _b[z1] == 10 & [eq2]_b[z1] == 14 & colnumb(e(V), "eq2:z1") == 3
            capture display _b[x1]
            assert _rc == 111
        end
        program define extra, eclass
            tempname M
            matrix `M' = (`1', 2)
            ereturn matrix extra = `M'
        end
        program define give, rclass
            tempname M
            matrix `M' = (`1', 2 \ 3, 4)
            return matrix M = `M'
            matrix Q = return(M)
            assert Q[1, 1] == `1' & Q[2, 2] == 4
        end

        quietly regress y x1 x2 i.g
        estimates store first
        scalar b1 = _b[x1]
        scalar s1 = _se[x1]
        assert _b[1.g] == 0 & _se[1b.g] == 0 & _b[2.g] == el(e(b), 1, 4) & _se[_cons] == sqrt(e(V)[6, 6])
        quietly regress y x1
        assert _b[x1] != b1 &colsof(e(b)) == 2 & rowsof(e(V)) == 2
        capture display _b[x2]
        assert _rc == 111
        quietly estimates restore first
        assert _b[x1] == b1 & _se[x1] == s1 &colsof(e(b)) == 6
        keep_b
        double_b
        assert _b[x1] == 10 & _se[x1] == 2
        rename_b
        assert _b[z1] == 10
        extra 3
        assert el(e(extra), 1, 1) == 3 & colsof(e(extra)) == 2
        extra 4
        assert e(extra)[1, 1] == 4
        ereturn clear
        capture display _b[x1]
        assert _rc == 111

        matrix A = (1, 2 \ 3, .a)
        matrix A = A, A[1..2, 1]
        assert colsof(A) == 3 & el(A, 2, 2) == .a & A[2, 3] == 3 & matmissing(A)
        matrix A = A'
        assert rowsof(A) == 3 & el(A, 2, 2) == .a & A[3, 2] == 3
        matrix A[2, 2] = el(A, 1, 2) + 1
        assert A[2, 2] == 4 & !matmissing(A)
        matrix B = A
        matrix A[1, 1] = 9
        assert B[1, 1] == 1 & A[1, 1] == 9
        matrix rename A C
        capture display el(A, 1, 1)
        assert _rc == 111
        assert el(C, 1, 1) == 9 & el("A", 1, 1) == . & el("C", 1, 1) == 9
        matrix C = nullmat(C) \ nullmat(D)
        matrix D = nullmat(D) \ B
        assert rowsof(C) == 3 & mreldif(D, B) == 0
        give 1
        assert el(r(M), 1, 1) == 1 & trace(r(M)) == 5
        give 8
        assert r(M)[1, 1] == 8 & det(r(M)) == 26
    "#);
}

/// 4,000 looks at a million numbers: a fraction of a second here, but many seconds if every look copies them.
#[test]
fn looks_at_a_large_matrix_stay_cheap() {
    run(r#"
        matrix V = I(1000)
        forvalues i = 1/1000 {
            matrix v = el(V, `i', `i')
            assert v[1, 1] == V[`i', `i'] & colsof(V) == 1000
            matrix z = J(1, colsof(V), 0)
        }
    "#);
}
