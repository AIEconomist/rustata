//! `sts generate|list|graph|test` with one failure time per record. Every command takes well under a
//! second here, but minutes if it scans all records again for each distinct time.

use rustata_kernel::session::StataSession;

fn run(script: &str) {
    let mut s = StataSession::new(std::env::temp_dir());
    s.run_script(script).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn sts_commands_handle_many_distinct_times() {
    run(r#"
        clear
        set obs 40000
        gen long T = mod(_n * 7919, 40000) + 1
        gen byte g = mod(T, 2)
        gen byte one = 1
        qui stset T, failure(one)
        qui sts generate S = s N = n D = d
        assert N == _N - T + 1 & D == 1
        assert reldif(S, 1 - T/_N) < 1e-9
        drop S N D
        qui sts generate N = n, by(g)
        assert N == (_N - T)/2 + cond(g, .5, 1)
        qui sts test g
        assert r(df) == 1 & r(chi2) < 1e-3 & r(chi2) >= 0
        sts graph, name(km) nodraw
        tempfile curve
        qui sts list, enter saving(`curve')
        use `curve', clear
        assert _N == 40001 & enter == cond(time == 0, 40000, 0)
        assert at_risk == 40001 - time & fail == 1 & lost == 0 if time > 0
    "#);
}

/// Delayed entry, ties, records that are never at risk and weights: counted by hand.
#[test]
fn sts_counts_with_delayed_entry_and_weights() {
    run(r#"
        clear
        input double(t0 t) byte(d w)
        0 2 1 1
        1 2 0 2
        0 5 1 3
        2 5 1 1
        3 4 0 4
        4 7 1 2
        end
        stset t [fw=w], failure(d) time0(t0)
        sts generate N = n D = d H = h
        assert N == 6 & D == 1 if _t == 2
        assert N == . & D == . if _t == 4
        assert N == 6 & D == 4 if _t == 5
        assert N == 2 & D == 2 if _t == 7
        assert float(H) == float(1/6) if _t == 2
        generate double tenth = w / 10
        stset t [iw=tenth], failure(d) time0(t0)
        drop N D H
        sts generate N = n D = d
        assert reldif(N, .6) < 1e-12 & reldif(D, .4) < 1e-12 if _t == 5
    "#);
}
