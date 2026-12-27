//! Models with random effects add up their panels in the order of the panels, whatever the number of
//! threads.

use rustata_kernel::{MatrixCell, StataSession};

fn session(threads: usize, setup: &str) -> (StataSession, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_processors(threads).unwrap();
    s.eval(setup).unwrap();
    (s, dir)
}

/// The bits of `e(b)`, `e(V)` and `e(ll)`, or the return code.
fn outcome(s: &mut StataSession, fit: &str) -> Result<Vec<u64>, i32> {
    s.eval(fit).map_err(|error| error.rc())?;
    s.eval("matrix ll = e(ll)").unwrap();
    let cells = ["b", "V"]
        .iter()
        .flat_map(|name| &s.e_returns().get_matrix(name).unwrap().values)
        .chain(&s.matrices()["ll"].values);
    let bits = |cell: &MatrixCell| match cell {
        MatrixCell::Finite(v) => v.to_bits(),
        MatrixCell::Missing(_) => 0,
    };
    Ok(cells.map(bits).collect())
}

fn assert_same_on_several_threads(setup: &str, fits: &[&str]) {
    let run = |threads| {
        let (mut s, _dir) = session(threads, setup);
        let all = fits.iter().map(|fit| outcome(&mut s, fit));
        all.collect::<Vec<_>>()
    };
    let one = run(1);
    for threads in [2, 5] {
        for ((fit, one), several) in fits.iter().zip(&one).zip(run(threads)) {
            assert_eq!(*one, several, "`{fit}` on {threads} threads");
        }
    }
    let fitted = one.iter().filter(|outcome| outcome.is_ok()).count();
    assert!(fitted + 2 >= fits.len(), "{one:?}");
}

/// Panels of one row, small ones, and one with a third of the rows.
const UNEVEN: &str = "
    clear
    set seed 11
    set obs 1500
    gen long id = cond(_n <= 500, 1, cond(_n <= 600, _n, 1000 + mod(_n, 130)))
    gen byte k = mod(_n * 7, 6)
    gen double x = rnormal()
    gen double z = runiform()
    gen double u = rnormal()
    quietly bysort id (z): replace u = u[1]
    gen double y = .6 * x - z + u + rnormal()
    gen byte d = y > 0
    gen byte certain = cond(k == 3, 1, d)
    gen int c = floor(-ln(runiform()) * exp(.3 * x + u / 2))
    gen byte o = 1 + (y > -1) + (y > .5)
    gen double w = 1 + mod(id, 3) / 7
    gen long g = mod(id, 12)
    xtset id
";

#[test]
fn panel_models_give_the_same_bits_on_several_threads() {
    assert_same_on_several_threads(
        UNEVEN,
        &[
            "xtlogit d x z, re",
            "xtlogit d x z i.k [iw=w], re vce(cluster g)",
            "xtlogit certain x i.k, re intmethod(ghermite) intpoints(7)",
            "xtprobit d x z, re intmethod(aghermite)",
            "xtprobit d x c.x#i.k, re vce(robust)",
            "xttobit y x z, ll(-1)",
            "xttobit y x i.k, ll(-1) ul(2) intpoints(5)",
            "xtologit o x z",
            "xtpoisson c x z, re normal",
            "xtpoisson c x i.k, re vce(robust)",
            "xtnbreg c x z, re",
        ],
    );
}

#[test]
fn mixed_effects_models_give_the_same_bits_on_several_threads() {
    assert_same_on_several_threads(
        UNEVEN,
        &[
            "melogit d x z || id:",
            "melogit d x i.k || id:, vce(robust)",
            "melogit d x || id: z, intpoints(3) iterate(2)",
            "melogit d x || id: z, cov(un) intpoints(3) iterate(2)",
            "mepoisson c x z || id:, intmethod(ghermite)",
            "mepoisson c x z || id:, intmethod(laplace)",
            "meologit o x z || id:",
            "metobit y x z || id:, ll(-1)",
        ],
    );
}

/// So many coefficients that the threads also share out the cells of the Hessian.
#[test]
fn wide_designs_give_the_same_bits_on_several_threads() {
    assert_same_on_several_threads(
        "
        clear
        set seed 12
        set obs 1800
        gen int id = mod(_n, 90)
        gen int g = mod(_n * 7, 45)
        gen double x = rnormal()
        gen byte d = x + g / 45 + rnormal() > .5
        gen int c = floor(-ln(runiform()) * exp(.3 * x + g / 45))
        xtset id
        ",
        &[
            "xtprobit d x i.g, re",
            "xtpoisson c x i.g, re",
            "melogit d x i.g || id:",
        ],
    );
}

#[test]
fn a_break_ends_the_fit_and_the_session_goes_on() {
    let (mut s, _dir) = session(4, UNEVEN);
    for fit in ["xtlogit d x z, re", "melogit d x z || id:"] {
        let token = s.cancel_token().clone();
        let user = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            token.cancel();
        });
        let endless = format!("while 1 {{\n quietly {fit}\n}}");
        assert_eq!(s.eval(&endless).unwrap_err().rc(), 1, "{fit}");
        user.join().unwrap();
        s.cancel_token().reset();
        s.eval(fit).unwrap();
    }
}
