//! Regression locks for the engine behaviour the community econometrics parity suite
//! (`crates/rustata-stata-test/tests/community_parity/community_11_parity.rs`) needed.
//!
//! Expected values were observed by black-box differential runs against live Stata/SE 19.5
//! (scalars and return codes only), except the probit score sum, which is the MLE first-order
//! condition.

use rustata_kernel::session::{MatrixCell, StataScalar, StataSession};

fn session_with(script: &str) -> StataSession {
    let mut session = StataSession::new(std::path::Path::new("."));
    if let Err(err) = session.run_script(script) {
        panic!("script failed: {err}\n{script}");
    }
    session
}

fn sc(s: &StataSession, name: &str) -> f64 {
    match s.scalar(name) {
        Some(StataScalar::Float(x)) => *x,
        other => panic!("scalar {name} is not numeric: {other:?}"),
    }
}

fn local(s: &StataSession, name: &str) -> Option<String> {
    s.local_macro(name).map(str::to_string)
}

/// `` `name++' `` substitutes the old value, `` `++name' `` the new one; expansion runs strictly
/// left to right; an undefined macro expands to "" and stays undefined; nested references work.
#[test]
fn inline_macro_increments_follow_stata() {
    let s = session_with(
        r#"
        local t 0
        local a `t++'
        local b `t'
        local c `t' `t++'
        local d `++t'
        local e `u++'
        local v 2.5
        local f `v++'
        local i 1
        local lc_1 foo
        local g `lc_`i++''
        "#,
    );
    assert_eq!(local(&s, "a").as_deref(), Some("0"));
    assert_eq!(local(&s, "b").as_deref(), Some("1"));
    assert_eq!(local(&s, "c").as_deref(), Some("1 1"));
    assert_eq!(local(&s, "d").as_deref(), Some("3"));
    assert_eq!(local(&s, "t").as_deref(), Some("3"));
    assert_eq!(local(&s, "e").unwrap_or_default(), "");
    assert_eq!(local(&s, "u"), None);
    assert_eq!(local(&s, "f").as_deref(), Some("2.5"));
    assert_eq!(local(&s, "v").as_deref(), Some("3.5"));
    assert_eq!(local(&s, "g").as_deref(), Some("foo"));
    assert_eq!(local(&s, "i").as_deref(), Some("2"));
}

/// A matrix `e()` / `r()` result expands to the word `matrix` in macro context; a missing one
/// to "". `prob` abbreviates `probit`, whose `e(cmdline)` keeps the arguments verbatim.
#[test]
fn probit_cmdline_score_and_model_based_variance() {
    let s = session_with(
        r#"
        clear
        set obs 200
        set seed 101
        gen double x = rnormal()
        gen byte d = (x + rnormal() > 0)
        gen byte g = mod(_n, 20)
        quietly prob d   x
        local vword "`e(V)'"
        local none "`e(no_such_result)'"
        scalar has_vmb_oim = ("`e(V_modelbased)'" == "matrix")
        matrix V_oim = e(V)
        quietly predict double s*, score
        quietly summarize s1
        scalar score_sum = r(sum)
        local slab : variable label s1
        quietly probit d x, vce(cluster g)
        matrix Vmb = e(V_modelbased)
        scalar vmb_diff = mreldif(Vmb, V_oim)
        "#,
    );
    assert_eq!(local(&s, "vword").as_deref(), Some("matrix"));
    assert_eq!(local(&s, "none").unwrap_or_default(), "");
    assert_eq!(sc(&s, "has_vmb_oim"), 0.0);
    assert!(
        sc(&s, "score_sum").abs() < 1e-6,
        "scores sum to zero at the MLE"
    );
    assert_eq!(
        local(&s, "slab").as_deref(),
        Some("equation-level score from probit")
    );
    assert!(
        sc(&s, "vmb_diff") < 1e-12,
        "e(V_modelbased) is the OIM variance"
    );
    assert_eq!(
        s.e_returns().get_macro("cmdline"),
        Some("probit d x, vce(cluster g)")
    );
}

/// `prob d   x` posts `e(cmdline)` = "probit d   x" (arguments verbatim).
#[test]
fn probit_abbreviation_cmdline_keeps_arguments_verbatim() {
    let s = session_with(
        r#"
        clear
        set obs 50
        set seed 7
        gen double x = rnormal()
        gen byte d = (x + rnormal() > 0)
        quietly prob d   x
        "#,
    );
    assert_eq!(s.e_returns().get_macro("cmdline"), Some("probit d   x"));
    let b = s.e_returns().get_matrix("b").expect("e(b)");
    assert!(matches!(b.values[0], MatrixCell::Finite(_)));
}

/// `local` with an unterminated compound quote is r(198); `display` tolerates it.
#[test]
fn unterminated_compound_quote_rcs() {
    let s = session_with(
        r#"
        capture local w `"abc
        scalar rc_local = _rc
        capture noisily display `"abc
        scalar rc_display = _rc
        "#,
    );
    assert_eq!(sc(&s, "rc_local"), 198.0);
    assert_eq!(sc(&s, "rc_display"), 0.0);
}

/// Mata `_diag()` (scalar or vector diagonal), `eigensystemselecti()` (descending modulus,
/// complex results, r(3300) on a reversed range) and pointer truthiness in conditions.
#[test]
fn mata_diag_eigensystemselecti_and_pointer_conditions() {
    let s = session_with(
        r#"
        mata:
        A = J(3, 3, 0)
        _diag(A, 2)
        st_numscalar("d1", A[2, 2] + A[1, 2])
        _diag(A, (1, 2, 3))
        st_numscalar("d2", A[3, 3])
        S = (2, 1 \ 1, 2)
        X = L = .
        eigensystemselecti(S, (1, 1), X, L)
        st_numscalar("ev", Re(L[1]))
        st_numscalar("ev_im", Im(L[1]))
        st_numscalar("ev_cols", cols(X))
        st_numscalar("ev_norm", sqrt(sum(abs(X) :^ 2)))
        st_numscalar("ev_iscomplex", iscomplex(L) + iscomplex(X))
        p = &A
        st_numscalar("p_set", p ? 1 : 0)
        p = NULL
        st_numscalar("p_null", p ? 1 : 0)
        end
        capture mata: eigensystemselecti(S, (2, 1), X, L)
        scalar rc_range = _rc
        "#,
    );
    assert_eq!(sc(&s, "d1"), 2.0);
    assert_eq!(sc(&s, "d2"), 3.0);
    assert_eq!(sc(&s, "ev"), 3.0);
    assert_eq!(sc(&s, "ev_im"), 0.0);
    assert_eq!(sc(&s, "ev_cols"), 1.0);
    assert!((sc(&s, "ev_norm") - 1.0).abs() < 1e-12);
    assert_eq!(sc(&s, "ev_iscomplex"), 2.0);
    assert_eq!(sc(&s, "p_set"), 1.0);
    assert_eq!(sc(&s, "p_null"), 0.0);
    assert_eq!(sc(&s, "rc_range"), 3300.0);
}

/// A member function of any class may call another class's private method; top-level code
/// may not (r(3000)). A subclass redeclaring a member gets separate storage: parent methods
/// see the parent's copy, child methods and outside access the child's.
#[test]
fn mata_cross_class_private_access_and_member_shadowing() {
    let s = session_with(
        r#"
        mata:
        class PA {
            private:
                real scalar v
                void setv()
            public:
                real scalar getv()
        }
        void PA::setv(real scalar x) {
            v = x
        }
        real scalar PA::getv() return(v)
        class PB {
            void poke()
        }
        void PB::poke(class PA scalar a) {
            a.setv(7)
        }
        a = PA()
        b = PB()
        b.poke(a)
        st_numscalar("priv", a.getv())

        class SP {
            real scalar m
            void setp()
            real scalar getp()
        }
        void SP::setp() {
            m = 1
        }
        real scalar SP::getp() return(m)
        class SC extends SP {
            real scalar m
            void setc()
            real scalar getc()
        }
        void SC::setc() {
            m = 2
        }
        real scalar SC::getc() return(m)
        c = SC()
        c.setp()
        c.setc()
        st_numscalar("sh_parent", c.getp())
        st_numscalar("sh_child", c.getc())
        st_numscalar("sh_outside", c.m)
        end
        capture mata: a.setv(1)
        scalar rc_top = _rc
        "#,
    );
    assert_eq!(sc(&s, "priv"), 7.0);
    assert_eq!(sc(&s, "rc_top"), 3000.0);
    assert_eq!(sc(&s, "sh_parent"), 1.0);
    assert_eq!(sc(&s, "sh_child"), 2.0);
    assert_eq!(sc(&s, "sh_outside"), 2.0);
}

/// Taking the address of a by-reference parameter bound to a class member yields a pointer to
/// the member itself, which follows later writes to it.
#[test]
fn mata_address_of_member_bound_parameter_follows_the_member() {
    let s = session_with(
        r#"
        mata:
        class MP {
            real matrix content
            pointer(real matrix) scalar pdest
            void mark()
            void bind()
        }
        void MP::mark(real matrix c) {
            pdest = &c
        }
        void MP::bind() {
            mark(content)
        }
        x = MP()
        x.content = 1
        x.bind()
        x.content = 5
        st_numscalar("follow", *x.pdest)
        end
        "#,
    );
    assert_eq!(sc(&s, "follow"), 5.0);
}
