//! The paper-only clock both benchmark harnesses use (the ten-paper release benchmark in
//! [`super::bench`] and the Crater corpus in [`crate::crater::runner`]).
//!
//! A StataNow session starts a Java virtual machine at its first `clear all` (about 1.2 s) or its
//! first PNG export. Timing the whole engine process charges that to the paper, which inflates the
//! speedup of every short paper. Both harnesses therefore run `clear all` first, write a start
//! marker file directly before the paper's `do` line and a done marker file directly after it, and
//! time the paper as the difference of the two files' modification times. Both engines execute the
//! same marker statements, and no constant is ever subtracted.
//!
//! A ratio is only ever taken between two times of the same [`TimingBasis`]
//! ([`PaperClocks::matched`]): a stata-se time recorded before the markers existed is a whole-process
//! time, and dividing it by a paper-only Rustata time would count the Java start-up again.

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::bench::{median, speedup};

/// What a reported engine time covers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimingBasis {
    /// The whole engine process: start-up, the harness lines before the paper, and the paper.
    /// Reports and reference captures written before the markers existed name no basis and are
    /// this one.
    #[default]
    ProcessWall,
    /// The paper's `do` line only (start marker to done marker).
    PaperOnly,
}

impl TimingBasis {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ProcessWall => "whole process",
            Self::PaperOnly => "paper only",
        }
    }
}

/// What ended a paper-only time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperEnd {
    /// The done marker written directly after the paper's `do` line.
    DoneMarker,
    /// The engine process exited before the done marker (the paper ended the session itself).
    ProcessExit,
}

/// A paper-only time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PaperTime {
    pub ms: f64,
    pub end: PaperEnd,
}

/// Shortest paper-only time ever reported. File modification times advance in kernel clock ticks
/// (1 ms at `CONFIG_HZ=1000`), so a shorter paper can read as zero; it is reported as one tick
/// rather than as a time that cannot be divided by.
pub const MARKER_TICK_MS: f64 = 1.0;

/// How far a paper-only time may exceed the monotonic host time of the run that contains it
/// (rounding of the two clocks) before the wall clock must have been stepped during the run.
const CLOCK_SLACK_MS: f64 = 5.0;

/// The statements that write the marker file `path` (a Stata path expression) through the file
/// handle `handle`.
#[must_use]
pub fn marker_statements(handle: &str, path: &str, word: &str) -> String {
    format!(
        "file open {handle} using `\"{path}\"', write replace\nfile write {handle} \"{word}\" _n\nfile close {handle}\n"
    )
}

/// The modification time of the marker file `<dir>/<name>` (`None` when it was never written).
/// Anything but a regular file is an error.
pub fn marker_time(dir: &Path, name: &str) -> Result<Option<SystemTime>, String> {
    let meta = match std::fs::symlink_metadata(dir.join(name)) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("cannot stat timing marker {name}: {err}")),
    };
    if !meta.is_file() {
        return Err(format!("timing marker {name} is not a regular file"));
    }
    meta.modified()
        .map(Some)
        .map_err(|err| format!("timing marker {name} has no modification time: {err}"))
}

/// The paper-only time of one run: start marker to done marker, or to `exited_at` when the paper
/// ended the session before the done marker. Fails closed without a start marker, on markers that
/// are out of order, and on a time longer than `wall`, the monotonic host time of the whole run.
pub fn paper_time(
    start: Option<SystemTime>,
    done: Option<SystemTime>,
    exited_at: SystemTime,
    wall: Duration,
) -> Result<PaperTime, String> {
    let start = start
        .ok_or_else(|| "no start marker (the paper's `do` line was never reached)".to_string())?;
    let (stop, end) = match done {
        Some(done) => (done, PaperEnd::DoneMarker),
        None => (exited_at, PaperEnd::ProcessExit),
    };
    let ms = stop
        .duration_since(start)
        .map_err(|_| "the start marker is newer than the end of the paper".to_string())?
        .as_secs_f64()
        * 1e3;
    let wall_ms = wall.as_secs_f64() * 1e3;
    if ms > wall_ms + CLOCK_SLACK_MS {
        return Err(format!(
            "paper time {ms:.1} ms exceeds the {wall_ms:.1} ms the whole run took (the system clock was stepped)"
        ));
    }
    Ok(PaperTime {
        ms: ms.max(MARKER_TICK_MS),
        end,
    })
}

/// The clocks recorded for one engine on one paper, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineClocks {
    /// Whole engine process.
    pub process_ms: f64,
    /// Paper only (`None` when the run predates the markers or wrote no start marker).
    pub paper_ms: Option<f64>,
}

impl EngineClocks {
    /// The time on `basis` (`None` unless it is positive and finite).
    #[must_use]
    pub fn on(self, basis: TimingBasis) -> Option<f64> {
        match basis {
            TimingBasis::ProcessWall => Some(self.process_ms),
            TimingBasis::PaperOnly => self.paper_ms,
        }
        .filter(|ms| ms.is_finite() && *ms > 0.0)
    }
}

/// Both engines' times of one paper on ONE basis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchedTiming {
    pub basis: TimingBasis,
    pub stata_ms: f64,
    pub rustata_ms: f64,
}

impl MatchedTiming {
    #[must_use]
    pub fn speedup(self) -> Option<f64> {
        speedup(self.stata_ms, self.rustata_ms)
    }
}

/// The clocks of both engines on one paper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaperClocks {
    pub stata: EngineClocks,
    pub rustata: EngineClocks,
}

impl PaperClocks {
    /// Both times on `basis`, or `None` when either engine lacks it.
    #[must_use]
    pub fn on(self, basis: TimingBasis) -> Option<MatchedTiming> {
        Some(MatchedTiming {
            basis,
            stata_ms: self.stata.on(basis)?,
            rustata_ms: self.rustata.on(basis)?,
        })
    }

    /// Paper-only times when BOTH engines have one, otherwise whole-process times of both. The two
    /// bases are never mixed in one ratio.
    #[must_use]
    pub fn matched(self) -> Option<MatchedTiming> {
        self.on(TimingBasis::PaperOnly)
            .or_else(|| self.on(TimingBasis::ProcessWall))
    }
}

/// Lower edges (ms of stata-se time) of every paper-length bucket after the first.
const PAPER_LENGTH_EDGES_MS: [f64; 3] = [1_000.0, 10_000.0, 60_000.0];
const PAPER_LENGTH_LABELS: [&str; 4] = [
    "under 1 s",
    "1 s to under 10 s",
    "10 s to under 60 s",
    "60 s or more",
];

/// Speedup over the papers whose stata-se time falls in `[min_stata_ms, max_stata_ms)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaperLengthBucket {
    pub label: String,
    pub min_stata_ms: f64,
    /// Exclusive upper edge (`None` for the last bucket).
    pub max_stata_ms: Option<f64>,
    pub papers: usize,
    pub stata_total_ms: f64,
    pub rustata_total_ms: f64,
    /// Median of the per-paper speedups (`None` for an empty bucket).
    pub median_speedup: Option<f64>,
    /// `stata_total_ms / rustata_total_ms` (`None` for an empty bucket).
    pub aggregate_speedup: Option<f64>,
}

/// The papers of `timings` by the length of their stata-se run: every bucket, empty ones included,
/// or nothing at all when no paper was timed.
#[must_use]
pub fn speedup_by_paper_length(timings: &[MatchedTiming]) -> Vec<PaperLengthBucket> {
    if timings.is_empty() {
        return Vec::new();
    }
    let bucket_of = |t: &MatchedTiming| {
        PAPER_LENGTH_EDGES_MS
            .iter()
            .filter(|edge| t.stata_ms >= **edge)
            .count()
    };
    PAPER_LENGTH_LABELS
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let papers: Vec<&MatchedTiming> =
                timings.iter().filter(|t| bucket_of(t) == i).collect();
            let speedups: Vec<f64> = papers.iter().filter_map(|t| t.speedup()).collect();
            // An empty `f64` sum is -0.0.
            let total =
                |pick: fn(&MatchedTiming) -> f64| 0.0 + papers.iter().map(|t| pick(t)).sum::<f64>();
            let (stata_total_ms, rustata_total_ms) =
                (total(|t| t.stata_ms), total(|t| t.rustata_ms));
            PaperLengthBucket {
                label: (*label).to_string(),
                min_stata_ms: i.checked_sub(1).map_or(0.0, |k| PAPER_LENGTH_EDGES_MS[k]),
                max_stata_ms: PAPER_LENGTH_EDGES_MS.get(i).copied(),
                papers: papers.len(),
                stata_total_ms,
                rustata_total_ms,
                median_speedup: median(&speedups),
                aggregate_speedup: speedup(stata_total_ms, rustata_total_ms),
            }
        })
        .collect()
}

/// `buckets` as a Markdown table (empty when nothing was timed).
#[must_use]
pub fn render_paper_length_table(buckets: &[PaperLengthBucket], basis: TimingBasis) -> String {
    let mut md = String::new();
    if buckets.is_empty() {
        return md;
    }
    let ratio = |v: Option<f64>| v.map_or_else(|| "—".to_string(), |v| format!("{v:.2}×"));
    let _ = writeln!(
        md,
        "| stata-se time ({}) | Papers | stata-se total (s) | rustata total (s) | Median speedup | Total speedup |",
        basis.label()
    );
    md.push_str("|---|---|---|---|---|---|\n");
    for b in buckets {
        let _ = writeln!(
            md,
            "| {} | {} | {:.2} | {:.2} | {} | {} |",
            b.label,
            b.papers,
            b.stata_total_ms / 1e3,
            b.rustata_total_ms / 1e3,
            ratio(b.median_speedup),
            ratio(b.aggregate_speedup)
        );
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALL: Duration = Duration::from_secs(10);

    fn at(ms: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(1_000_000 + ms)
    }

    fn clocks(stata: (f64, Option<f64>), rustata: (f64, Option<f64>)) -> PaperClocks {
        let engine = |(process_ms, paper_ms)| EngineClocks {
            process_ms,
            paper_ms,
        };
        PaperClocks {
            stata: engine(stata),
            rustata: engine(rustata),
        }
    }

    fn matched(stata_ms: f64, rustata_ms: f64) -> MatchedTiming {
        MatchedTiming {
            basis: TimingBasis::PaperOnly,
            stata_ms,
            rustata_ms,
        }
    }

    #[test]
    fn paper_time_runs_from_the_start_marker_to_the_done_marker() {
        // The process exits long after the paper: the exit time plays no part.
        let t = paper_time(Some(at(1_200)), Some(at(1_450)), at(9_000), WALL).unwrap();
        assert_eq!(t.end, PaperEnd::DoneMarker);
        assert!((t.ms - 250.0).abs() < 1e-9, "{t:?}");
        // Markers inside one kernel tick are reported as one tick, never as zero.
        let t = paper_time(Some(at(5)), Some(at(5)), at(6), WALL).unwrap();
        assert_eq!(t.ms, MARKER_TICK_MS);
    }

    #[test]
    fn an_early_exit_is_timed_to_the_process_exit() {
        let t = paper_time(Some(at(1_200)), None, at(1_700), WALL).unwrap();
        assert_eq!(t.end, PaperEnd::ProcessExit);
        assert!((t.ms - 500.0).abs() < 1e-9, "{t:?}");
    }

    #[test]
    fn paper_time_fails_closed() {
        // No start marker, whether or not the paper reached its end.
        for done in [None, Some(at(1_450))] {
            let err = paper_time(None, done, at(9_000), WALL).unwrap_err();
            assert!(err.contains("no start marker"), "{err}");
        }
        // Markers out of order, and an exit before the start marker.
        for (done, exit) in [(Some(at(100)), at(9_000)), (None, at(100))] {
            let err = paper_time(Some(at(1_200)), done, exit, WALL).unwrap_err();
            assert!(err.contains("newer than the end"), "{err}");
        }
        // The system clock jumped forward: the paper cannot outlast the run that contains it.
        let err = paper_time(Some(at(0)), Some(at(60_000)), at(60_001), WALL).unwrap_err();
        assert!(err.contains("clock was stepped"), "{err}");
    }

    #[test]
    fn marker_files_are_read_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(marker_time(dir.path(), "start.txt"), Ok(None));
        let before = SystemTime::now() - Duration::from_secs(1);
        std::fs::write(dir.path().join("start.txt"), "start\n").unwrap();
        let written = marker_time(dir.path(), "start.txt").unwrap().unwrap();
        assert!(written >= before);
        std::fs::create_dir(dir.path().join("dir.txt")).unwrap();
        assert!(marker_time(dir.path(), "dir.txt").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("start.txt"), dir.path().join("link.txt"))
                .unwrap();
            assert!(marker_time(dir.path(), "link.txt").is_err());
        }
    }

    #[test]
    fn a_ratio_never_mixes_a_process_time_with_a_paper_time() {
        // stata-se: 1300 ms process, of which 100 ms is the paper. Rustata: 60 ms, of which 50.
        let both = clocks((1_300.0, Some(100.0)), (60.0, Some(50.0)));
        let t = both.matched().unwrap();
        assert_eq!(t, matched(100.0, 50.0));
        assert_eq!(t.speedup(), Some(2.0));

        // Either engine without a paper time: whole process against whole process. The mixed
        // ratios (1300 / 50 = 26 and 100 / 60) never appear.
        for one_sided in [
            clocks((1_300.0, None), (60.0, Some(50.0))),
            clocks((1_300.0, Some(100.0)), (60.0, None)),
            clocks((1_300.0, None), (60.0, None)),
            clocks((1_300.0, Some(0.0)), (60.0, Some(50.0))),
            clocks((1_300.0, Some(f64::NAN)), (60.0, Some(50.0))),
        ] {
            assert_eq!(one_sided.on(TimingBasis::PaperOnly), None, "{one_sided:?}");
            let t = one_sided.matched().unwrap();
            assert_eq!(t.basis, TimingBasis::ProcessWall);
            assert_eq!((t.stata_ms, t.rustata_ms), (1_300.0, 60.0));
        }
        // Nothing usable at all.
        assert_eq!(clocks((0.0, None), (60.0, Some(50.0))).matched(), None);
    }

    #[test]
    fn paper_length_buckets_split_on_the_stata_time() {
        assert!(speedup_by_paper_length(&[]).is_empty());
        let buckets = speedup_by_paper_length(&[
            matched(200.0, 100.0),
            matched(999.9, 99.99),
            // An edge belongs to the longer bucket.
            matched(1_000.0, 250.0),
            matched(9_999.0, 3_333.0),
            matched(5_000.0, 500.0),
            matched(60_000.0, 30_000.0),
            matched(240_000.0, 20_000.0),
        ]);
        let shape: Vec<(&str, f64, Option<f64>, usize)> = buckets
            .iter()
            .map(|b| (b.label.as_str(), b.min_stata_ms, b.max_stata_ms, b.papers))
            .collect();
        assert_eq!(
            shape,
            [
                ("under 1 s", 0.0, Some(1_000.0), 2),
                ("1 s to under 10 s", 1_000.0, Some(10_000.0), 3),
                ("10 s to under 60 s", 10_000.0, Some(60_000.0), 0),
                ("60 s or more", 60_000.0, None, 2),
            ]
        );
        assert!((buckets[0].median_speedup.unwrap() - 6.0).abs() < 1e-9);
        assert!((buckets[1].median_speedup.unwrap() - 4.0).abs() < 1e-9);
        assert!((buckets[1].stata_total_ms - 15_999.0).abs() < 1e-9);
        assert!((buckets[1].rustata_total_ms - 4_083.0).abs() < 1e-9);
        assert_eq!(
            (buckets[2].median_speedup, buckets[2].aggregate_speedup),
            (None, None)
        );
        // The total speedup is a ratio of sums, not a mean of ratios (2 and 12).
        assert_eq!(buckets[3].aggregate_speedup, Some(6.0));
        assert_eq!(buckets[3].median_speedup, Some(7.0));

        let md = render_paper_length_table(&buckets, TimingBasis::PaperOnly);
        assert!(md.starts_with("| stata-se time (paper only) | Papers |"));
        assert!(
            md.contains("| 60 s or more | 2 | 300.00 | 50.00 | 7.00× | 6.00× |"),
            "{md}"
        );
        assert!(
            md.contains("| 10 s to under 60 s | 0 | 0.00 | 0.00 | — | — |"),
            "{md}"
        );
        assert_eq!(render_paper_length_table(&[], TimingBasis::PaperOnly), "");
    }

    #[test]
    fn a_missing_basis_reads_as_whole_process() {
        #[derive(Deserialize)]
        struct Old {
            #[serde(default)]
            basis: TimingBasis,
        }
        let old: Old = serde_json::from_str("{}").unwrap();
        assert_eq!(old.basis, TimingBasis::ProcessWall);
        assert_eq!(
            serde_json::to_string(&TimingBasis::PaperOnly).unwrap(),
            "\"paper_only\""
        );
    }
}
