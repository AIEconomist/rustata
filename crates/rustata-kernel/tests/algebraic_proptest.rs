//! Randomized algebraic econometric invariants for the pure-Rust
//! estimation stack (`regress`, `areg`, `reghdfe`, `ivreg2`, `ivreghdfe`, `logit`, `ppmlhdfe`).
//!
//! The live StataNow/SE 19.5 differential suite (`crates/rustata-stata-test`) pins Rustata to a
//! reference engine on hand-written fixtures. This suite complements it with reference-free,
//! black-box algebraic identities that every correct implementation must satisfy on *any*
//! well-posed dataset:
//!
//! 1. Covariance matrix hygiene: exact symmetry and finiteness for every VCE (including 2-way
//!    Cameron-Gelbach-Miller clustering), plus positive semi-definiteness via a `faer` symmetric
//!    eigendecomposition for the guaranteed-PSD estimators only. Multiway CGM clustering is
//!    intentionally excluded from the PSD assertion: live Stata itself produces slightly negative
//!    eigenvalues for finite-sample 2-way clustered `reghdfe`.
//! 2. Frisch-Waugh-Lovell: absorbed fixed effects reproduce explicit dummy-variable regressions
//!    in both `e(b)` and `e(V)` once degrees-of-freedom conventions are matched explicitly.
//! 3. Projection idempotence (`P^2 y = P y`) and clean collinear-column dropping.
//! 4. Exact (weighted) normal equations: `X'We = 0` for OLS/FE and `X_hat'We = 0` for 2SLS,
//!    where `X_hat = P_Z X` is the weighted first-stage projection (`Z'We` is NOT zero under
//!    over-identification, which a dedicated deterministic test demonstrates).
//! 5. Row-permutation invariance and scoped scale equivariance.
//!
//! Clean-room: every expectation below is derived from textbook linear algebra or from Rustata's
//! own public `EstimationResult`/`e()` output. No StataCorp source or trace output is consulted.
//!
//! Reproducibility: each property runs through an explicit [`TestRunner`] built from a fixed
//! ChaCha seed (`SEED_*` constants) with `failure_persistence: None`, so every run explores the
//! identical input sequence and never writes `.proptest-regressions` files. To explore fresh
//! inputs locally, change a seed constant; a failure reports the property name, its seed, and
//! the shrunk minimal input.

// Dense matrix code below indexes rows/columns explicitly; iterator rewrites obscure the algebra.
#![allow(clippy::needless_range_loop)]

use std::collections::BTreeMap;
use std::fmt::Debug;

use faer::linalg::solvers::SolveLstsq;
use faer::{Mat, Side};
use proptest::prelude::*;
use proptest::sample::Index;
use proptest::strategy::ValueTree;
use proptest::test_runner::{Config, RngAlgorithm, RngSeed, TestRng, TestRunner};
use rustata_kernel::dataset::{ColumnData, PackedDouble, StataDataset, StataVariable};
use rustata_kernel::estimation::EstimationResult;
use rustata_kernel::session::{StataScalar, StataSession};

// ---------------------------------------------------------------------------------------------
// Deterministic proptest harness
// ---------------------------------------------------------------------------------------------

const SEED_VCE_MATRIX: u64 = 0xA1E5_7001;
const SEED_FWL: u64 = 0xA1E5_7002;
const SEED_IDEMPOTENCE: u64 = 0xA1E5_7003;
const SEED_COLLINEARITY: u64 = 0xA1E5_7004;
const SEED_ORTHOGONALITY: u64 = 0xA1E5_7005;
const SEED_OVERID: u64 = 0xA1E5_7006;
const SEED_PERMUTATION: u64 = 0xA1E5_7007;
const SEED_RESPONSE_SCALE: u64 = 0xA1E5_7008;
const SEED_REGRESSOR_SCALE: u64 = 0xA1E5_7009;

/// Expand a documented `u64` seed into ChaCha's 32-byte key (SplitMix64 stream).
fn chacha_seed(seed: u64) -> [u8; 32] {
    let mut state = seed;
    let mut out = [0u8; 32];
    for chunk in out.chunks_exact_mut(8) {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        chunk.copy_from_slice(&z.to_le_bytes());
    }
    out
}

/// A fully deterministic runner: fixed ChaCha seed, no failure persistence files.
fn seeded_runner(seed: u64, cases: u32) -> TestRunner {
    let config = Config {
        cases,
        failure_persistence: None,
        max_shrink_iters: 128,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(seed),
        ..Config::default()
    };
    TestRunner::new_with_rng(
        config,
        TestRng::from_seed(RngAlgorithm::ChaCha, &chacha_seed(seed)),
    )
}

fn run_property<S>(
    name: &str,
    seed: u64,
    cases: u32,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S: Strategy,
    S::Value: Debug,
{
    let mut runner = seeded_runner(seed, cases);
    if let Err(err) = runner.run(&strategy, test) {
        panic!("property `{name}` failed (seed {seed:#x}, {cases} cases): {err}");
    }
}

/// Draw one deterministic value from `strategy` (used by the seeded non-property tests).
fn sample_once<S: Strategy>(strategy: S, seed: u64) -> S::Value {
    let mut runner = seeded_runner(seed, 1);
    strategy
        .new_tree(&mut runner)
        .expect("strategy must generate a value")
        .current()
}

// ---------------------------------------------------------------------------------------------
// In-memory datasets
// ---------------------------------------------------------------------------------------------

/// Column-oriented dataset (`NaN` encodes Stata system missing `.`).
#[derive(Debug, Clone)]
struct Frame {
    n: usize,
    cols: Vec<(String, Vec<f64>)>,
}

impl Frame {
    fn new(n: usize) -> Self {
        Self {
            n,
            cols: Vec::new(),
        }
    }

    fn push(&mut self, name: &str, vals: Vec<f64>) {
        assert_eq!(vals.len(), self.n, "column {name} length mismatch");
        self.cols.push((name.to_string(), vals));
    }

    fn col(&self, name: &str) -> &[f64] {
        self.cols
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_slice())
            .unwrap_or_else(|| panic!("frame has no column {name}"))
    }

    fn with_column(&self, name: &str, vals: Vec<f64>) -> Self {
        let mut out = self.clone();
        out.push(name, vals);
        out
    }

    /// New row `i` receives old row `perm[i]`.
    fn permuted(&self, perm: &[usize]) -> Self {
        Self {
            n: self.n,
            cols: self
                .cols
                .iter()
                .map(|(name, v)| (name.clone(), perm.iter().map(|&p| v[p]).collect()))
                .collect(),
        }
    }

    fn session(&self) -> StataSession {
        let mut ds = StataDataset::with_obs(self.n);
        for (name, vals) in &self.cols {
            let data = ColumnData::Double(
                vals.iter()
                    .map(|&v| PackedDouble::from_f64_lossy(v))
                    .collect(),
            );
            ds.add_variable(StataVariable::new(name.as_str(), data))
                .expect("add frame variable");
        }
        let mut session = StataSession::new(".");
        session.set_dataset(ds);
        session
    }
}

const MIN_PANEL_ROWS: usize = 48;
const DRAWS_PER_ROW: usize = 12;

/// Raw randomness for one two-way panel; [`build_panel`] turns it into a dataset.
#[derive(Debug, Clone)]
struct PanelDraw {
    g1: usize,
    g2: usize,
    reps: usize,
    unbalanced: bool,
    n_clust: usize,
    n_clust2: usize,
    beta: (f64, f64),
    fe1: Vec<f64>,
    fe2: Vec<f64>,
    rows: Vec<[f64; DRAWS_PER_ROW]>,
}

fn panel_draw() -> impl Strategy<Value = PanelDraw> {
    (
        3usize..=6,
        2usize..=5,
        2usize..=4,
        any::<bool>(),
        3usize..=7,
        2usize..=5,
        -2.0f64..2.0,
        -2.0f64..2.0,
    )
        .prop_flat_map(|(g1, g2, reps, unbalanced, n_clust, n_clust2, b1, b2)| {
            let reps = reps.max(MIN_PANEL_ROWS.div_ceil(g1 * g2));
            let n = g1 * g2 * reps;
            (
                Just((g1, g2, reps, unbalanced, n_clust, n_clust2, (b1, b2))),
                prop::collection::vec(-1.0f64..1.0, g1),
                prop::collection::vec(-1.0f64..1.0, g2),
                prop::collection::vec(prop::array::uniform12(-1.0f64..1.0), n),
            )
        })
        .prop_map(
            |((g1, g2, reps, unbalanced, n_clust, n_clust2, beta), fe1, fe2, rows)| PanelDraw {
                g1,
                g2,
                reps,
                unbalanced,
                n_clust,
                n_clust2,
                beta,
                fe1,
                fe2,
                rows,
            },
        )
}

/// Build a singleton-free two-way panel (`g1` x `g2` x `reps`, optionally unbalanced) with:
/// - `x1` exogenous (listwise missing on ~10% of rows, so `e(sample)` is non-trivial),
/// - `x2` endogenous (correlated with the structural error `u`), instruments `z1`, `z2`,
/// - `y` linear outcome, `yb` binary logit outcome, `yc` strictly positive PPML outcome,
/// - integer weights `w` in `1..=4` (valid for `fw`/`aw`/`pw`), cluster ids `cl`, `cl2`,
/// - `x3 = 2*x1 - 3*x2` (exact linear combination), observation id `obsid`, sort key `shuf`.
///
/// Row deletions and missing `x1` cells are only applied while every `g1` and `g2` level keeps at
/// least two complete rows, so no estimator drops singletons and all models share one sample.
fn build_panel(d: &PanelDraw) -> Frame {
    let mut cnt1 = vec![d.g2 * d.reps; d.g1];
    let mut cnt2 = vec![d.g1 * d.reps; d.g2];
    let mut kept: Vec<(usize, usize, [f64; DRAWS_PER_ROW])> = Vec::new();
    for i in 0..d.g1 {
        for j in 0..d.g2 {
            for r in 0..d.reps {
                let draws = d.rows[(i * d.g2 + j) * d.reps + r];
                if d.unbalanced && draws[10] < -0.5 && cnt1[i] > 2 && cnt2[j] > 2 {
                    cnt1[i] -= 1;
                    cnt2[j] -= 1;
                    continue;
                }
                kept.push((i, j, draws));
            }
        }
    }
    let n = kept.len();
    let mut x1_missing = vec![false; n];
    for (p, &(i, j, draws)) in kept.iter().enumerate() {
        if draws[11] < -0.8 && cnt1[i] > 2 && cnt2[j] > 2 {
            cnt1[i] -= 1;
            cnt2[j] -= 1;
            x1_missing[p] = true;
        }
    }

    let names = [
        "obsid", "g1", "g2", "cl", "cl2", "y", "x1", "x2", "x3", "z1", "z2", "yb", "yc", "w",
        "shuf",
    ];
    let mut cols: Vec<Vec<f64>> = vec![Vec::with_capacity(n); names.len()];
    let (b1, b2) = d.beta;
    for (p, &(i, j, dr)) in kept.iter().enumerate() {
        let fe1 = d.fe1[i];
        let fe2 = d.fe2[j];
        let x1 = dr[0] + 0.5 * fe1;
        let z1 = dr[1] + 0.4 * fe2;
        let z2 = dr[2] - 0.3 * fe1;
        let u = 0.6 * dr[3];
        let x2 = 0.9 * z1 + 0.7 * z2 + 0.3 * x1 + 0.8 * u + 0.4 * dr[4] + 0.3 * fe1;
        let y = 1.0 + b1 * x1 + b2 * x2 + 1.5 * fe1 + fe2 + u;
        let pr = f64::midpoint(dr[5], 1.0).clamp(1e-6, 1.0 - 1e-6);
        let latent = 0.2 + 0.9 * dr[0] - 0.7 * dr[2] + 0.5 * fe2 + (pr / (1.0 - pr)).ln();
        let yb = if latent > 0.0 { 1.0 } else { 0.0 };
        let yc = (0.3 + 0.4 * x1 - 0.25 * x2 + 0.5 * fe1 - 0.4 * fe2 + 0.5 * dr[6]).exp();
        let w = 1.0 + ((dr[7] + 1.0) * 2.0).floor();
        let (x1_obs, x3) = if x1_missing[p] {
            (f64::NAN, f64::NAN)
        } else {
            (x1, 2.0 * x1 - 3.0 * x2)
        };
        let row = [
            (p + 1) as f64,
            (3 * (i + 1)) as f64,
            (2 * (j + 1) + 1) as f64,
            (1 + p % d.n_clust) as f64,
            (1 + (p / d.n_clust) % d.n_clust2) as f64,
            y,
            x1_obs,
            x2,
            x3,
            z1,
            z2,
            yb,
            yc,
            w,
            dr[8],
        ];
        for (col, v) in cols.iter_mut().zip(row) {
            col.push(v);
        }
    }
    let mut frame = Frame::new(n);
    for (name, vals) in names.iter().zip(cols) {
        frame.push(name, vals);
    }
    frame
}

// ---------------------------------------------------------------------------------------------
// Model catalogue
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Model {
    Regress,
    Areg,
    Reghdfe,
    Ivreg2,
    Ivreghdfe,
    Logit,
    Ppmlhdfe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vce {
    /// `ols` / `unadjusted` / `oim` (model-based).
    Model,
    Robust,
    Hc2,
    Hc3,
    /// 1-way `cluster cl`.
    Cluster,
    /// 2-way Cameron-Gelbach-Miller `cluster cl cl2`.
    Cluster2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wt {
    None,
    Fw,
    Aw,
    Pw,
}

impl Wt {
    fn clause(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Fw => " [fw=w]",
            Self::Aw => " [aw=w]",
            Self::Pw => " [pw=w]",
        }
    }
}

const ALL_MODELS: [Model; 7] = [
    Model::Regress,
    Model::Areg,
    Model::Reghdfe,
    Model::Ivreg2,
    Model::Ivreghdfe,
    Model::Logit,
    Model::Ppmlhdfe,
];

const LINEAR_MODELS: [Model; 5] = [
    Model::Regress,
    Model::Areg,
    Model::Reghdfe,
    Model::Ivreg2,
    Model::Ivreghdfe,
];

/// Variable roles substituted into a model's command template.
#[derive(Debug, Clone, Copy)]
struct Vars<'a> {
    y: &'a str,
    x1: &'a str,
    x2: &'a str,
}

impl Model {
    fn is_glm(self) -> bool {
        matches!(self, Self::Logit | Self::Ppmlhdfe)
    }

    fn default_vars(self) -> Vars<'static> {
        let y = match self {
            Self::Logit => "yb",
            Self::Ppmlhdfe => "yc",
            _ => "y",
        };
        Vars {
            y,
            x1: "x1",
            x2: "x2",
        }
    }

    fn vces(self) -> &'static [Vce] {
        match self {
            Self::Regress => &[Vce::Model, Vce::Robust, Vce::Hc2, Vce::Hc3, Vce::Cluster],
            Self::Areg | Self::Logit => &[Vce::Model, Vce::Robust, Vce::Cluster],
            Self::Reghdfe | Self::Ivreg2 | Self::Ivreghdfe => {
                &[Vce::Model, Vce::Robust, Vce::Cluster, Vce::Cluster2]
            }
            Self::Ppmlhdfe => &[Vce::Robust, Vce::Cluster, Vce::Cluster2],
        }
    }

    fn weights(self) -> &'static [Wt] {
        if self.is_glm() {
            &[Wt::None, Wt::Fw, Wt::Pw]
        } else {
            &[Wt::None, Wt::Fw, Wt::Aw, Wt::Pw]
        }
    }

    /// `[pw]` implies a sandwich VCE: model-based (and `regress` HC3) VCEs are rejected.
    fn allows(self, vce: Vce, wt: Wt) -> bool {
        self.vces().contains(&vce)
            && self.weights().contains(&wt)
            && !(wt == Wt::Pw && matches!(vce, Vce::Model | Vce::Hc3))
    }

    /// Every supported `(vce, weight)` combination (2-way clustering optional).
    fn combos(self, two_way: bool) -> Vec<(Vce, Wt)> {
        let mut out = Vec::new();
        for &vce in self.vces() {
            if vce == Vce::Cluster2 && !two_way {
                continue;
            }
            for &wt in self.weights() {
                if self.allows(vce, wt) {
                    out.push((vce, wt));
                }
            }
        }
        out
    }

    /// Render the estimation command. `extra` holds additional options (`small`, `resid(...)`).
    fn command(self, v: Vars<'_>, vce: Vce, wt: Wt, extra: &[&str]) -> String {
        let w = wt.clause();
        let Vars { y, x1, x2 } = v;
        let stata_vce = |model_based: &str| -> String {
            match vce {
                Vce::Model => format!("vce({model_based})"),
                Vce::Robust => "vce(robust)".to_string(),
                Vce::Hc2 => "vce(hc2)".to_string(),
                Vce::Hc3 => "vce(hc3)".to_string(),
                Vce::Cluster => "vce(cluster cl)".to_string(),
                Vce::Cluster2 => "vce(cluster cl cl2)".to_string(),
            }
        };
        let iv_vce = || -> String {
            match vce {
                Vce::Model => String::new(),
                Vce::Robust => "robust".to_string(),
                Vce::Cluster => "cluster(cl)".to_string(),
                Vce::Cluster2 => "cluster(cl cl2)".to_string(),
                Vce::Hc2 | Vce::Hc3 => unreachable!("HC2/HC3 are regress-only"),
            }
        };
        let (head, mut opts) = match self {
            Self::Regress => (
                format!("regress {y} {x1} {x2} i.g1{w}"),
                vec![stata_vce("ols")],
            ),
            Self::Areg => (
                format!("areg {y} {x1} {x2}{w}"),
                vec!["absorb(g1)".to_string(), stata_vce("ols")],
            ),
            Self::Reghdfe => (
                format!("reghdfe {y} {x1} {x2}{w}"),
                vec!["absorb(g1 g2)".to_string(), stata_vce("unadjusted")],
            ),
            Self::Ivreg2 => (format!("ivreg2 {y} {x1} ({x2} = z1 z2){w}"), vec![iv_vce()]),
            Self::Ivreghdfe => (
                format!("ivreghdfe {y} {x1} ({x2} = z1 z2){w}"),
                vec!["absorb(g1)".to_string(), iv_vce()],
            ),
            Self::Logit => (format!("logit {y} {x1} {x2}{w}"), vec![stata_vce("oim")]),
            Self::Ppmlhdfe => (
                format!("ppmlhdfe {y} {x1} {x2}{w}"),
                vec!["absorb(g1 g2)".to_string(), stata_vce("robust")],
            ),
        };
        opts.extend(extra.iter().map(|s| (*s).to_string()));
        opts.retain(|o| !o.is_empty());
        if opts.is_empty() {
            head
        } else {
            format!("{head}, {}", opts.join(" "))
        }
    }
}

/// Resolve a drawn `Index` into one supported `(vce, weight)` combination.
fn pick_combo(model: Model, two_way: bool, idx: &Index) -> (Vce, Wt) {
    let combos = model.combos(two_way);
    combos[idx.index(combos.len())]
}

// ---------------------------------------------------------------------------------------------
// Estimation helpers
// ---------------------------------------------------------------------------------------------

fn fail(msg: impl Into<String>) -> TestCaseError {
    TestCaseError::fail(msg.into())
}

fn fit(session: &mut StataSession, cmd: &str) -> Result<EstimationResult, TestCaseError> {
    session
        .eval(&format!("quietly {cmd}"))
        .map_err(|e| fail(format!("`{cmd}` failed with rc={}: {e}", e.rc())))?;
    session
        .active_estimation()
        .cloned()
        .ok_or_else(|| fail(format!("`{cmd}` left no active estimation")))
}

fn run(session: &mut StataSession, cmd: &str) -> Result<(), TestCaseError> {
    session
        .eval(&format!("quietly {cmd}"))
        .map(|_| ())
        .map_err(|e| fail(format!("`{cmd}` failed with rc={}: {e}", e.rc())))
}

fn scalar(e: &EstimationResult, key: &str) -> Option<f64> {
    match e.scalars.get(key) {
        Some(StataScalar::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn req_scalar(e: &EstimationResult, key: &str) -> Result<f64, TestCaseError> {
    scalar(e, key).ok_or_else(|| fail(format!("{} is missing e({key})", e.cmd)))
}

fn k_of(e: &EstimationResult) -> usize {
    e.stripes.len()
}

fn v_at(e: &EstimationResult, i: usize, j: usize) -> f64 {
    e.v[i * k_of(e) + j]
}

/// Standard-error scale `sqrt(|V_ii|)`. The absolute value matters: finite-sample 2-way CGM
/// clustering (`V1 + V2 - V12`) can produce negative diagonal entries.
fn se_at(e: &EstimationResult, i: usize) -> f64 {
    v_at(e, i, i).abs().sqrt()
}

fn term_pos(e: &EstimationResult, term: &str) -> Result<usize, TestCaseError> {
    e.stripes
        .iter()
        .position(|(_, t)| t == term)
        .ok_or_else(|| fail(format!("{}: term {term} not in {:?}", e.cmd, e.stripes)))
}

/// Number of active (non-base, non-omitted) coefficients, i.e. the model's parameter count `K`.
fn active_k(e: &EstimationResult) -> Result<usize, TestCaseError> {
    if e.design.columns.len() != k_of(e) {
        return Err(fail(format!(
            "{}: design has {} columns but e(b) has {} stripes",
            e.cmd,
            e.design.columns.len(),
            k_of(e)
        )));
    }
    Ok(e.design.columns.iter().filter(|c| !c.is_omitted).count())
}

/// Read a session variable as `f64` (`NaN` for missing).
fn var_values(session: &StataSession, name: &str) -> Result<Vec<f64>, TestCaseError> {
    let var = session
        .dataset()
        .variable(name)
        .ok_or_else(|| fail(format!("variable {name} not found")))?;
    Ok((0..session.dataset().n_obs())
        .map(|i| {
            var.data()
                .get_num(i)
                .and_then(|v| v.finite())
                .unwrap_or(f64::NAN)
        })
        .collect())
}

fn sample_rows(mask: &[bool]) -> Vec<usize> {
    mask.iter()
        .enumerate()
        .filter_map(|(i, &b)| b.then_some(i))
        .collect()
}

fn keyed_mask(ids: &[f64], mask: &[bool]) -> BTreeMap<i64, bool> {
    ids.iter()
        .zip(mask)
        .map(|(&id, &m)| (id as i64, m))
        .collect()
}

/// `true` if every level of `fe` (on `rows`) maps into exactly one level of `cl`.
fn is_nested(fe: &[f64], cl: &[f64], rows: &[usize]) -> bool {
    let mut owner: BTreeMap<i64, i64> = BTreeMap::new();
    for &r in rows {
        let (f, c) = (fe[r] as i64, cl[r] as i64);
        if *owner.entry(f).or_insert(c) != c {
            return false;
        }
    }
    true
}

/// `|a - b| <= rtol * scale`, with exact equality required when `scale == 0`.
fn close(a: f64, b: f64, scale: f64, rtol: f64) -> bool {
    a == b || (a - b).abs() <= rtol * scale
}

/// Assert `b_a[ia] = m * b_b[ib]` and `V_a[ia,ja] = v_factor * m_i * m_j * V_b[ib,jb]` for all
/// aligned pairs `(ia, ib, m)`, with SE-normalised (scale-aware) relative tolerance `rtol`.
fn assert_aligned(
    label: &str,
    a: &EstimationResult,
    b: &EstimationResult,
    pairs: &[(usize, usize, f64)],
    v_factor: f64,
    rtol: f64,
) -> Result<(), TestCaseError> {
    for &(ia, ib, m) in pairs {
        let expected = m * b.b[ib];
        let scale = a.b[ia].abs() + expected.abs() + se_at(a, ia) + m.abs() * se_at(b, ib);
        prop_assert!(
            close(a.b[ia], expected, scale, rtol),
            "{label}: b[{}] = {:.15e}, expected {:.15e} (rtol {rtol:e})",
            a.stripes[ia].1,
            a.b[ia],
            expected
        );
    }
    for &(ia, ib, mi) in pairs {
        for &(ja, jb, mj) in pairs {
            let expected = v_factor * mi * mj * v_at(b, ib, jb);
            let scale = se_at(a, ia) * se_at(a, ja)
                + (v_factor * mi * mj).abs() * se_at(b, ib) * se_at(b, jb)
                + v_at(a, ia, ja).abs()
                + expected.abs();
            prop_assert!(
                close(v_at(a, ia, ja), expected, scale, rtol),
                "{label}: V[{}, {}] = {:.15e}, expected {:.15e} (v_factor {v_factor}, rtol {rtol:e})",
                a.stripes[ia].1,
                a.stripes[ja].1,
                v_at(a, ia, ja),
                expected
            );
        }
    }
    Ok(())
}

fn assert_scalar_rel(
    label: &str,
    actual: f64,
    expected: f64,
    rtol: f64,
) -> Result<(), TestCaseError> {
    prop_assert!(
        close(actual, expected, actual.abs() + expected.abs(), rtol),
        "{label}: {actual:.15e} vs expected {expected:.15e} (rtol {rtol:e})"
    );
    Ok(())
}

/// Assert `a[r] ~= b[r]` on `rows` relative to the vectors' sup-norm.
fn assert_vec_close(
    label: &str,
    a: &[f64],
    b: &[f64],
    rows: &[usize],
    rtol: f64,
) -> Result<(), TestCaseError> {
    let scale = rows
        .iter()
        .map(|&r| a[r].abs().max(b[r].abs()))
        .fold(1.0f64, f64::max);
    for &r in rows {
        prop_assert!(
            (a[r] - b[r]).abs() <= rtol * scale,
            "{label}: row {r}: {:.15e} vs {:.15e} (scale {scale:e}, rtol {rtol:e})",
            a[r],
            b[r]
        );
    }
    Ok(())
}

/// Ascending eigenvalues of the symmetric row-major `k x k` matrix `v` (`faer` self-adjoint EVD).
fn symmetric_eigenvalues(v: &[f64], k: usize) -> Vec<f64> {
    let m = Mat::<f64>::from_fn(k, k, |i, j| v[i * k + j]);
    m.self_adjoint_eigenvalues(Side::Lower)
        .expect("symmetric eigendecomposition must converge")
}

// ---------------------------------------------------------------------------------------------
// Design-matrix helpers for normal-equation checks
// ---------------------------------------------------------------------------------------------

/// Column `vals` restricted to `rows`.
fn on_rows(vals: &[f64], rows: &[usize]) -> Vec<f64> {
    rows.iter().map(|&r| vals[r]).collect()
}

/// One indicator column per distinct level of `fe` among `rows` (spans the constant).
fn dummies(fe: &[f64], rows: &[usize]) -> Vec<Vec<f64>> {
    let mut levels: Vec<i64> = rows.iter().map(|&r| fe[r] as i64).collect();
    levels.sort_unstable();
    levels.dedup();
    levels
        .iter()
        .map(|&lvl| {
            rows.iter()
                .map(|&r| if fe[r] as i64 == lvl { 1.0 } else { 0.0 })
                .collect()
        })
        .collect()
}

/// Weighted first-stage projection `X_hat = Z (Z'WZ)^{-1} Z'W X`, via least squares on `sqrt(W)`.
fn weighted_projection(z: &[Vec<f64>], x: &[Vec<f64>], w: &[f64]) -> Vec<Vec<f64>> {
    let n = w.len();
    let a = Mat::<f64>::from_fn(n, z.len(), |i, j| w[i].sqrt() * z[j][i]);
    let b = Mat::<f64>::from_fn(n, x.len(), |i, j| w[i].sqrt() * x[j][i]);
    let pi = a.qr().solve_lstsq(&b);
    (0..x.len())
        .map(|c| {
            (0..n)
                .map(|i| (0..z.len()).map(|l| z[l][i] * pi[(l, c)]).sum())
                .collect()
        })
        .collect()
}

/// `(||C'We||_inf, max_j sum_i |w_i c_ij e_i|)`: the cross-product sup-norm and its natural scale.
fn weighted_cross(cols: &[Vec<f64>], w: &[f64], e: &[f64]) -> (f64, f64) {
    let mut sup = 0.0f64;
    let mut scale = 0.0f64;
    for c in cols {
        let mut dot = 0.0;
        let mut abs = 0.0;
        for i in 0..w.len() {
            let t = w[i] * c[i] * e[i];
            dot += t;
            abs += t.abs();
        }
        sup = sup.max(dot.abs());
        scale = scale.max(abs);
    }
    (sup, scale)
}

fn weight_vector(frame: &Frame, wt: Wt, rows: &[usize]) -> Vec<f64> {
    match wt {
        Wt::None => vec![1.0; rows.len()],
        Wt::Fw | Wt::Aw | Wt::Pw => on_rows(frame.col("w"), rows),
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Covariance symmetry / finiteness for all VCEs; PSD for guaranteed-PSD estimators only
// ---------------------------------------------------------------------------------------------

/// `(model, vce, psd_guaranteed)`. Multiway CGM clustering is asserted symmetric + finite only.
const VCE_MATRIX: &[(Model, Vce, bool)] = &[
    (Model::Regress, Vce::Model, true),
    (Model::Regress, Vce::Robust, true),
    (Model::Regress, Vce::Hc2, true),
    (Model::Regress, Vce::Hc3, true),
    (Model::Regress, Vce::Cluster, true),
    (Model::Areg, Vce::Model, true),
    (Model::Areg, Vce::Robust, true),
    (Model::Areg, Vce::Cluster, true),
    (Model::Reghdfe, Vce::Model, true),
    (Model::Reghdfe, Vce::Robust, true),
    (Model::Reghdfe, Vce::Cluster, true),
    (Model::Reghdfe, Vce::Cluster2, false),
    (Model::Ivreg2, Vce::Model, true),
    (Model::Ivreg2, Vce::Robust, true),
    (Model::Ivreg2, Vce::Cluster, true),
    (Model::Ivreg2, Vce::Cluster2, false),
    (Model::Ivreghdfe, Vce::Model, true),
    (Model::Ivreghdfe, Vce::Robust, true),
    (Model::Ivreghdfe, Vce::Cluster, true),
    (Model::Ivreghdfe, Vce::Cluster2, false),
    (Model::Logit, Vce::Model, true),
    (Model::Logit, Vce::Robust, true),
    (Model::Logit, Vce::Cluster, true),
    (Model::Ppmlhdfe, Vce::Robust, true),
    (Model::Ppmlhdfe, Vce::Cluster, true),
    (Model::Ppmlhdfe, Vce::Cluster2, false),
];

fn check_vce_matrix(
    label: &str,
    e: &EstimationResult,
    psd_guaranteed: bool,
) -> Result<(), TestCaseError> {
    let k = k_of(e);
    prop_assert_eq!(e.v.len(), k * k, "{}: e(V) is not k x k", label);
    prop_assert!(
        e.v.iter().all(|x| x.is_finite()),
        "{label}: e(V) has non-finite entries: {:?}",
        e.v
    );
    let max_abs = e.v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    let sym_tol = 64.0 * f64::EPSILON * max_abs;
    for i in 0..k {
        for j in (i + 1)..k {
            let (a, b) = (e.v[i * k + j], e.v[j * k + i]);
            prop_assert!(
                (a - b).abs() <= sym_tol,
                "{label}: e(V) asymmetric at ({i},{j}): {a:e} vs {b:e}"
            );
        }
    }
    if psd_guaranteed {
        let trace: f64 = (0..k).map(|i| e.v[i * k + i]).sum();
        let min_eig = symmetric_eigenvalues(&e.v, k)
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        let floor = -1e-10 * trace.max(1.0);
        prop_assert!(
            min_eig >= floor,
            "{label}: e(V) not PSD: min eigenvalue {min_eig:e} < {floor:e} (trace {trace:e})"
        );
    }
    Ok(())
}

#[test]
fn vce_symmetry_finiteness_and_scoped_psd() {
    run_property(
        "vce_symmetry_finiteness_and_scoped_psd",
        SEED_VCE_MATRIX,
        24,
        (panel_draw(), any::<Index>(), any::<bool>()),
        |(draw, wt_idx, small)| {
            let frame = build_panel(&draw);
            let mut s = frame.session();
            for &(model, vce, psd) in VCE_MATRIX {
                let wts = model.weights();
                let drawn_wt = wts[wt_idx.index(wts.len())];
                let mut weightings = vec![Wt::None];
                if drawn_wt != Wt::None && model.allows(vce, drawn_wt) {
                    weightings.push(drawn_wt);
                }
                for wt in weightings {
                    let extra: &[&str] = if small && model == Model::Ivreg2 {
                        &["small"]
                    } else {
                        &[]
                    };
                    let cmd = model.command(model.default_vars(), vce, wt, extra);
                    let e = fit(&mut s, &cmd)?;
                    check_vce_matrix(&cmd, &e, psd)?;
                }
            }
            Ok(())
        },
    );
}

// ---------------------------------------------------------------------------------------------
// 2. Frisch-Waugh-Lovell with explicit sample alignment and matched DoF
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FwlVce {
    Model,
    Robust,
    /// Cluster on `cl`, which does not nest any absorbed FE.
    ClusterOther,
    /// Cluster on the (first) absorbed FE `g1` itself, so that FE is nested in the cluster.
    ClusterOnFe,
}

impl FwlVce {
    fn regress(self) -> &'static str {
        match self {
            Self::Model => "vce(ols)",
            Self::Robust => "vce(robust)",
            Self::ClusterOther => "vce(cluster cl)",
            Self::ClusterOnFe => "vce(cluster g1)",
        }
    }

    fn reghdfe(self) -> &'static str {
        match self {
            Self::Model => "vce(unadjusted)",
            other => other.regress(),
        }
    }

    fn iv(self) -> &'static str {
        match self {
            Self::Model => "",
            Self::Robust => "robust",
            Self::ClusterOther => "cluster(cl)",
            Self::ClusterOnFe => "cluster(g1)",
        }
    }
}

/// Align `terms` between an absorbed-FE result and its explicit-dummy counterpart (multiplier 1).
fn term_pairs(
    a: &EstimationResult,
    b: &EstimationResult,
    terms: &[&str],
) -> Result<Vec<(usize, usize, f64)>, TestCaseError> {
    terms
        .iter()
        .map(|t| Ok((term_pos(a, t)?, term_pos(b, t)?, 1.0)))
        .collect()
}

/// Exact numerical rank of a column set (`faer` singular values, `max(n, p) * eps * s_max`).
fn exact_rank(cols: &[Vec<f64>]) -> usize {
    let n = cols.first().map_or(0, Vec::len);
    let m = Mat::<f64>::from_fn(n, cols.len(), |i, j| cols[j][i]);
    let svals = m.singular_values().expect("SVD must converge");
    let s_max = svals.iter().copied().fold(0.0f64, f64::max);
    let tol = s_max * (n.max(cols.len()) as f64) * f64::EPSILON;
    svals.iter().filter(|&&v| v > tol).count()
}

/// Number of distinct levels of `fe` on `rows`.
fn n_levels(fe: &[f64], rows: &[usize]) -> usize {
    let mut levels: Vec<i64> = rows.iter().map(|&r| fe[r] as i64).collect();
    levels.sort_unstable();
    levels.dedup();
    levels.len()
}

/// Connected components of the bipartite level graph of two FEs on `rows` (union-find): the
/// number of exact linear dependencies among `[D1 D2]`.
fn fe_components(g1: &[f64], g2: &[f64], rows: &[usize]) -> usize {
    let mut index: BTreeMap<(u8, i64), usize> = BTreeMap::new();
    let mut parent: Vec<usize> = Vec::new();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let mut node = |key: (u8, i64), parent: &mut Vec<usize>| -> usize {
        *index.entry(key).or_insert_with(|| {
            parent.push(parent.len());
            parent.len() - 1
        })
    };
    for &r in rows {
        let a = node((1, g1[r] as i64), &mut parent);
        let b = node((2, g2[r] as i64), &mut parent);
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent[ra] = rb;
        }
    }
    (0..parent.len())
        .filter(|&x| find(&mut parent, x) == x)
        .count()
}

/// Absorbed-FE parameter counts derived from the data alone (never from the estimator's own
/// `e(df_a)` / `e(df_m)`), for one absorbed-vs-explicit-dummy comparison.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AbsorbedDof {
    /// `e(N)`: sample rows, or the sum of frequency weights.
    n: f64,
    /// `rank([x, D_1, ..., D_m])`: the explicit-dummy fit's parameter count (spans `_cons`).
    k_dummies: f64,
    /// Parameter count in the absorbed fit's small-sample corrections.
    k_absorbed: f64,
    /// Expected `e(df_a)` of the absorbed fit.
    df_a: f64,
}

impl AbsorbedDof {
    /// Matched-DoF factor `V_absorbed / V_dummies`: both fits share the sandwich, only the `K` in
    /// the `(N-1)/(N-K)` / `sigma^2 = RSS/(N-K)` corrections can differ.
    fn factor(self) -> f64 {
        (self.n - self.k_dummies) / (self.n - self.k_absorbed)
    }

    /// Counts for absorbing `fes` (the first may be nested in the cluster variable `cluster`).
    ///
    /// `rank_fe = rank([D_1 ... D_m])` (cross-checked against `sum G_f - components` for two
    /// FEs). Without nesting `e(df_a)` counts every FE column, the absorbed constant included:
    /// `df_a = rank_fe`, `K = df_m + df_a = rank_full` (live Stata: `reghdfe_1way_unadj`,
    /// `reghdfe_2way_robust`, `ivreghdfe_1way_default` have `df_r = N - df_m - df_a`). When the
    /// first FE is nested in the cluster its `G_1` levels are excluded from `e(df_a)` and the
    /// constant is counted separately: `df_a = rank_fe - G_1`, `K = df_m + df_a + 1 =
    /// rank_full - (G_1 - 1)` (live Stata: `reghdfe_2way_cluster_nested_firm`,
    /// `ivreghdfe_1way_cluster_firm`).
    fn derive(
        frame: &Frame,
        wt: Wt,
        rows: &[usize],
        regressors: &[&str],
        fes: &[&[f64]],
        cluster: Option<&[f64]>,
    ) -> Result<Self, TestCaseError> {
        let n = match wt {
            Wt::Fw => on_rows(frame.col("w"), rows).iter().sum(),
            _ => rows.len() as f64,
        };
        let fe_cols: Vec<Vec<f64>> = fes.iter().flat_map(|fe| dummies(fe, rows)).collect();
        let rank_fe = exact_rank(&fe_cols);
        if let [g1, g2] = fes {
            let expected = n_levels(g1, rows) + n_levels(g2, rows) - fe_components(g1, g2, rows);
            prop_assert_eq!(rank_fe, expected, "rank([D1 D2]) vs G1 + G2 - components");
        } else {
            prop_assert_eq!(rank_fe, fe_cols.len(), "rank of a single FE's dummies");
        }
        let mut full: Vec<Vec<f64>> = regressors
            .iter()
            .map(|v| on_rows(frame.col(v), rows))
            .collect();
        full.extend(fe_cols);
        let rank_full = exact_rank(&full) as f64;
        let g_first = n_levels(fes[0], rows) as f64;
        let nested = cluster.is_some_and(|cl| is_nested(fes[0], cl, rows));
        let (df_a, k_absorbed) = if nested {
            (rank_fe as f64 - g_first, rank_full - (g_first - 1.0))
        } else {
            (rank_fe as f64, rank_full)
        };
        Ok(Self {
            n,
            k_dummies: rank_full,
            k_absorbed,
            df_a,
        })
    }

    /// Assert the fits' `e(N)`, the dummy fit's rank and the absorbed fit's `e(df_a)` against the
    /// independent counts.
    fn check(
        self,
        label: &str,
        absorbed: &EstimationResult,
        dummies: &EstimationResult,
    ) -> Result<(), TestCaseError> {
        prop_assert_eq!(
            req_scalar(absorbed, "N")?,
            self.n,
            "{}: absorbed e(N)",
            label
        );
        prop_assert_eq!(req_scalar(dummies, "N")?, self.n, "{}: dummy e(N)", label);
        prop_assert_eq!(
            active_k(dummies)? as f64,
            self.k_dummies,
            "{}: dummy-fit rank",
            label
        );
        prop_assert_eq!(
            req_scalar(absorbed, "df_a")?,
            self.df_a,
            "{}: e(df_a)",
            label
        );
        Ok(())
    }
}

/// Cluster column of an FWL VCE (`None` for non-clustered VCEs).
fn fwl_cluster(frame: &Frame, vce: FwlVce) -> Option<&[f64]> {
    match vce {
        FwlVce::Model | FwlVce::Robust => None,
        FwlVce::ClusterOther => Some(frame.col("cl")),
        FwlVce::ClusterOnFe => Some(frame.col("g1")),
    }
}

fn assert_same_sample(
    label: &str,
    a: &EstimationResult,
    b: &EstimationResult,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(&a.esample, &b.esample, "{}: e(sample) differs", label);
    assert_scalar_rel(
        &format!("{label}: e(N)"),
        req_scalar(a, "N")?,
        req_scalar(b, "N")?,
        0.0,
    )
}

#[test]
fn frisch_waugh_lovell_absorbed_fe_matches_dummy_regressions() {
    let vces = [
        FwlVce::Model,
        FwlVce::Robust,
        FwlVce::ClusterOther,
        FwlVce::ClusterOnFe,
    ];
    let wts = [Wt::None, Wt::Fw, Wt::Aw, Wt::Pw];
    run_property(
        "frisch_waugh_lovell_absorbed_fe_matches_dummy_regressions",
        SEED_FWL,
        48,
        (panel_draw(), any::<Index>(), any::<Index>()),
        |(draw, vce_idx, wt_idx)| {
            let frame = build_panel(&draw);
            let wt = wts[wt_idx.index(wts.len())];
            let mut vce = vces[vce_idx.index(vces.len())];
            if wt == Wt::Pw && vce == FwlVce::Model {
                vce = FwlVce::Robust; // [pw] requires a sandwich VCE.
            }
            let w = wt.clause();
            let mut s = frame.session();

            // areg vs regress i.g1: areg never applies a nested-cluster DoF reduction, so the
            // factor is exactly 1 for every VCE (including clustering on the absorbed FE).
            let rg1 = fit(
                &mut s,
                &format!("regress y x1 x2 i.g1{w}, {}", vce.regress()),
            )?;
            let ar = fit(
                &mut s,
                &format!("areg y x1 x2{w}, absorb(g1) {}", vce.regress()),
            )?;
            assert_same_sample("areg vs regress i.g1", &ar, &rg1)?;
            assert_aligned(
                "areg vs regress i.g1",
                &ar,
                &rg1,
                &term_pairs(&ar, &rg1, &["x1", "x2"])?,
                1.0,
                1e-8,
            )?;
            assert_scalar_rel(
                "areg vs regress i.g1: e(rss)",
                req_scalar(&ar, "rss")?,
                req_scalar(&rg1, "rss")?,
                1e-9,
            )?;

            let rows = sample_rows(&rg1.esample);
            let (g1, g2, cl) = (frame.col("g1"), frame.col("g2"), frame.col("cl"));
            match vce {
                FwlVce::ClusterOther => {
                    prop_assume!(!is_nested(g1, cl, &rows) && !is_nested(g2, cl, &rows));
                }
                FwlVce::ClusterOnFe => prop_assume!(!is_nested(g2, g1, &rows)),
                FwlVce::Model | FwlVce::Robust => {}
            }
            let cluster = fwl_cluster(&frame, vce);

            // reghdfe absorb(g1 g2) vs regress i.g1 i.g2.
            let rg12 = fit(
                &mut s,
                &format!("regress y x1 x2 i.g1 i.g2{w}, {}", vce.regress()),
            )?;
            let hd = fit(
                &mut s,
                &format!("reghdfe y x1 x2{w}, absorb(g1 g2) {}", vce.reghdfe()),
            )?;
            assert_same_sample("reghdfe vs regress i.g1 i.g2", &hd, &rg12)?;
            let rows12 = sample_rows(&rg12.esample);
            let dof12 =
                AbsorbedDof::derive(&frame, wt, &rows12, &["x1", "x2"], &[g1, g2], cluster)?;
            dof12.check("reghdfe vs regress i.g1 i.g2", &hd, &rg12)?;
            assert_aligned(
                "reghdfe vs regress i.g1 i.g2",
                &hd,
                &rg12,
                &term_pairs(&hd, &rg12, &["x1", "x2"])?,
                dof12.factor(),
                1e-7,
            )?;
            assert_scalar_rel(
                "reghdfe vs regress i.g1 i.g2: e(rss)",
                req_scalar(&hd, "rss")?,
                req_scalar(&rg12, "rss")?,
                1e-7,
            )?;

            // ivreghdfe absorb(g1) vs ivreg2 i.g1, small (ivreghdfe's absorb() default is small).
            let iv_opts = |base: &str| {
                let v = vce.iv();
                if v.is_empty() {
                    base.to_string()
                } else {
                    format!("{base} {v}")
                }
            };
            let ivd = fit(
                &mut s,
                &format!("ivreg2 y x1 i.g1 (x2 = z1 z2){w}, {}", iv_opts("small")),
            )?;
            let ivh = fit(
                &mut s,
                &format!("ivreghdfe y x1 (x2 = z1 z2){w}, {}", iv_opts("absorb(g1)")),
            )?;
            assert_same_sample("ivreghdfe vs ivreg2 i.g1", &ivh, &ivd)?;
            let rows_iv = sample_rows(&ivd.esample);
            let dof_iv = AbsorbedDof::derive(&frame, wt, &rows_iv, &["x1", "x2"], &[g1], cluster)?;
            dof_iv.check("ivreghdfe vs ivreg2 i.g1", &ivh, &ivd)?;
            assert_aligned(
                "ivreghdfe vs ivreg2 i.g1",
                &ivh,
                &ivd,
                &term_pairs(&ivh, &ivd, &["x2", "x1"])?,
                dof_iv.factor(),
                1e-8,
            )?;
            assert_scalar_rel(
                "ivreghdfe vs ivreg2 i.g1: e(rss)",
                req_scalar(&ivh, "rss")?,
                req_scalar(&ivd, "rss")?,
                1e-9,
            )?;
            Ok(())
        },
    );
}

/// The FWL DoF check is sharp: on a nested-cluster draw the independently derived factor passes,
/// while an absorbed parameter count off by one in either direction, or the nesting decision
/// flipped, fails `assert_aligned`; an `e(df_a)` off by one fails the `e(df_a)` check.
#[test]
fn fwl_dof_factor_detects_perturbed_absorbed_rank_and_nesting() {
    let (frame, mut s, rg12, hd) = (0..64u64)
        .find_map(|i| {
            let frame = build_panel(&sample_once(panel_draw(), SEED_FWL.wrapping_add(i)));
            let mut s = frame.session();
            let rg12 = fit(&mut s, "regress y x1 x2 i.g1 i.g2, vce(cluster g1)").ok()?;
            let rows = sample_rows(&rg12.esample);
            if is_nested(frame.col("g2"), frame.col("g1"), &rows) {
                return None;
            }
            let hd = fit(&mut s, "reghdfe y x1 x2, absorb(g1 g2) vce(cluster g1)").ok()?;
            Some((frame, s, rg12, hd))
        })
        .expect("a draw whose g2 is not nested in g1");
    let (g1, g2) = (frame.col("g1"), frame.col("g2"));
    let rows = sample_rows(&rg12.esample);
    let pairs = term_pairs(&hd, &rg12, &["x1", "x2"]).expect("aligned terms");
    let dof = AbsorbedDof::derive(&frame, Wt::None, &rows, &["x1", "x2"], &[g1, g2], Some(g1))
        .expect("independent counts");
    dof.check("reghdfe nested", &hd, &rg12)
        .expect("e(df_a) matches the independent count");
    assert_aligned("reghdfe nested", &hd, &rg12, &pairs, dof.factor(), 1e-7)
        .expect("the independently derived factor must pass");

    let flipped = AbsorbedDof::derive(&frame, Wt::None, &rows, &["x1", "x2"], &[g1, g2], None)
        .expect("independent counts");
    assert_ne!(flipped, dof, "nesting must change the counts");
    let perturbed = [
        (
            "K_absorbed + 1",
            AbsorbedDof {
                k_absorbed: dof.k_absorbed + 1.0,
                ..dof
            },
        ),
        (
            "K_absorbed - 1",
            AbsorbedDof {
                k_absorbed: dof.k_absorbed - 1.0,
                ..dof
            },
        ),
        ("nesting flipped", flipped),
    ];
    for (label, wrong) in perturbed {
        assert!(
            assert_aligned(label, &hd, &rg12, &pairs, wrong.factor(), 1e-7).is_err(),
            "{label}: a wrong DoF factor ({}) must fail the FWL alignment",
            wrong.factor()
        );
    }
    for delta in [-1.0, 1.0] {
        let wrong = AbsorbedDof {
            df_a: dof.df_a + delta,
            ..dof
        };
        assert!(
            wrong.check("df_a perturbed", &hd, &rg12).is_err(),
            "e(df_a) off by {delta} must be caught"
        );
    }

    // Same sharpness for ivreghdfe (single absorbed FE nested in the cluster: df_a = 0).
    let ivd = fit(&mut s, "ivreg2 y x1 i.g1 (x2 = z1 z2), small cluster(g1)").expect("ivreg2");
    let ivh = fit(
        &mut s,
        "ivreghdfe y x1 (x2 = z1 z2), absorb(g1) cluster(g1)",
    )
    .expect("ivreghdfe");
    let rows_iv = sample_rows(&ivd.esample);
    let pairs_iv = term_pairs(&ivh, &ivd, &["x2", "x1"]).expect("aligned terms");
    let dof_iv = AbsorbedDof::derive(&frame, Wt::None, &rows_iv, &["x1", "x2"], &[g1], Some(g1))
        .expect("independent counts");
    assert_eq!(dof_iv.df_a, 0.0);
    dof_iv
        .check("ivreghdfe nested", &ivh, &ivd)
        .expect("e(df_a) = 0");
    assert_aligned(
        "ivreghdfe nested",
        &ivh,
        &ivd,
        &pairs_iv,
        dof_iv.factor(),
        1e-8,
    )
    .expect("the independently derived factor must pass");
    let flipped_iv = AbsorbedDof::derive(&frame, Wt::None, &rows_iv, &["x1", "x2"], &[g1], None)
        .expect("independent counts");
    for (label, wrong) in [
        (
            "iv K_absorbed + 1",
            AbsorbedDof {
                k_absorbed: dof_iv.k_absorbed + 1.0,
                ..dof_iv
            },
        ),
        (
            "iv K_absorbed - 1",
            AbsorbedDof {
                k_absorbed: dof_iv.k_absorbed - 1.0,
                ..dof_iv
            },
        ),
        ("iv nesting flipped", flipped_iv),
    ] {
        assert!(
            assert_aligned(label, &ivh, &ivd, &pairs_iv, wrong.factor(), 1e-8).is_err(),
            "{label}: a wrong DoF factor must fail the FWL alignment"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Projection idempotence and collinear-column dropping
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinearFit {
    Regress,
    RegressDummies,
    Areg,
    Reghdfe,
}

const LINEAR_FITS: [LinearFit; 4] = [
    LinearFit::Regress,
    LinearFit::RegressDummies,
    LinearFit::Areg,
    LinearFit::Reghdfe,
];

impl LinearFit {
    /// `(estimation command, fitted-value statistic)`; `resid_var` names `reghdfe`'s residuals.
    fn command(self, y: &str, xs: &str, rest: &str, resid_var: &str) -> (String, &'static str) {
        match self {
            Self::Regress => (format!("regress {y} {xs}{rest}"), "xb"),
            Self::RegressDummies => (format!("regress {y} {xs} i.g1 i.g2{rest}"), "xb"),
            Self::Areg => (format!("areg {y} {xs}{rest}, absorb(g1)"), "xbd"),
            Self::Reghdfe => (
                format!("reghdfe {y} {xs}{rest}, absorb(g1 g2) resid({resid_var})"),
                "xbd",
            ),
        }
    }

    /// Iterative FE solvers converge to `tol = 1e-8`; direct solvers are exact to rounding.
    fn rtol(self) -> f64 {
        match self {
            Self::Reghdfe => 1e-7,
            _ => 1e-9,
        }
    }
}

fn add_indicator(
    session: &mut StataSession,
    name: &str,
    mask: &[bool],
) -> Result<(), TestCaseError> {
    let data = ColumnData::Double(
        mask.iter()
            .map(|&m| PackedDouble::finite(if m { 1.0 } else { 0.0 }))
            .collect(),
    );
    session
        .dataset_mut()
        .add_variable(StataVariable::new(name, data))
        .map_err(|e| fail(format!("add {name}: {e}")))
}

#[test]
fn projection_idempotence_refit_of_fitted_values_is_exact() {
    let wts = [Wt::None, Wt::Fw, Wt::Aw, Wt::Pw];
    run_property(
        "projection_idempotence_refit_of_fitted_values_is_exact",
        SEED_IDEMPOTENCE,
        48,
        (panel_draw(), any::<Index>(), any::<Index>()),
        |(draw, fit_idx, wt_idx)| {
            let frame = build_panel(&draw);
            let kind = LINEAR_FITS[fit_idx.index(LINEAR_FITS.len())];
            let wt = wts[wt_idx.index(wts.len())];
            let rtol = kind.rtol();
            let mut s = frame.session();

            let (cmd, stat) = kind.command("y", "x1 x2", wt.clause(), "_r0");
            let e0 = fit(&mut s, &cmd)?;
            run(&mut s, &format!("predict double yhat, {stat}"))?;
            add_indicator(&mut s, "es", &e0.esample)?;

            // Re-project the fitted values onto the identical design and sample.
            let rest = format!(" if es{}", wt.clause());
            let (cmd1, _) = kind.command("yhat", "x1 x2", &rest, "_r1");
            let e1 = fit(&mut s, &cmd1)?;
            run(&mut s, &format!("predict double yhat2, {stat}"))?;
            prop_assert_eq!(&e1.esample, &e0.esample, "{}: e(sample) changed", cmd1);

            let rows = sample_rows(&e0.esample);
            let yhat = var_values(&s, "yhat")?;
            let yhat2 = var_values(&s, "yhat2")?;
            assert_vec_close(&format!("{cmd1}: P(Py) vs Py"), &yhat2, &yhat, &rows, rtol)?;

            // Zero residual norm: e(rss) relative to the weighted energy of yhat.
            let w = weight_vector(&frame, wt, &rows);
            let energy: f64 = rows
                .iter()
                .zip(&w)
                .map(|(&r, &wi)| wi * yhat[r] * yhat[r])
                .sum();
            let rss = req_scalar(&e1, "rss")?;
            // A residual sum of squares can only dip below zero by cancellation roundoff; a
            // materially negative e(rss) is a bug and must not be hidden by the clamp below.
            let neg_tol = 1e-12 * energy;
            prop_assert!(
                rss.is_finite() && rss >= -neg_tol,
                "{cmd1}: e(rss) = {rss:e} is negative beyond roundoff (tolerance {neg_tol:e})"
            );
            let resid_norm = rss.max(0.0).sqrt();
            prop_assert!(
                resid_norm <= rtol * energy.sqrt(),
                "{cmd1}: residual norm sqrt(rss) = {resid_norm:e} vs ||yhat||_w = {:e}",
                energy.sqrt()
            );

            // P y_hat = y_hat implies the identical coefficient vector.
            prop_assert_eq!(&e1.stripes, &e0.stripes);
            for i in 0..k_of(&e0) {
                let scale = e0.b[i].abs() + se_at(&e0, i);
                prop_assert!(
                    close(e1.b[i], e0.b[i], scale, rtol),
                    "{cmd1}: b[{}] = {:e} vs {:e}",
                    e0.stripes[i].1,
                    e1.b[i],
                    e0.b[i]
                );
            }
            Ok(())
        },
    );
}

#[test]
fn collinear_linear_combination_is_dropped_cleanly() {
    let fits = [LinearFit::Regress, LinearFit::Areg, LinearFit::Reghdfe];
    let wts = [Wt::None, Wt::Fw, Wt::Aw, Wt::Pw];
    run_property(
        "collinear_linear_combination_is_dropped_cleanly",
        SEED_COLLINEARITY,
        48,
        (panel_draw(), any::<Index>(), any::<Index>()),
        |(draw, fit_idx, wt_idx)| {
            let frame = build_panel(&draw);
            let kind = fits[fit_idx.index(fits.len())];
            let wt = wts[wt_idx.index(wts.len())];
            let rtol = kind.rtol();
            let mut s = frame.session();

            let (cmd0, stat) = kind.command("y", "x1 x2", wt.clause(), "_r0");
            let e0 = fit(&mut s, &cmd0)?;
            run(&mut s, &format!("predict double f0, {stat}"))?;
            run(&mut s, "predict double r0, residuals")?;

            // Append x3 = 2*x1 - 3*x2.
            let (cmd1, _) = kind.command("y", "x1 x2 x3", wt.clause(), "_r1");
            let e1 = fit(&mut s, &cmd1)?;
            run(&mut s, &format!("predict double f1, {stat}"))?;
            run(&mut s, "predict double r1, residuals")?;

            assert_same_sample(&cmd1, &e1, &e0)?;

            // Exactly one of {x1, x2, x3} is omitted, with a clean zero slot in e(b) and e(V).
            // (Which one is dropped follows the estimator's pivoting order; live Stata `regress`
            // may drop an earlier column, so only the count and cleanliness are invariant.)
            let x_slots: Vec<usize> = e1
                .stripes
                .iter()
                .enumerate()
                .filter(|(_, (_, t))| {
                    let base = t.strip_prefix("o.").unwrap_or(t);
                    matches!(base, "x1" | "x2" | "x3")
                })
                .map(|(i, _)| i)
                .collect();
            prop_assert_eq!(x_slots.len(), 3, "{}: stripes {:?}", cmd1, e1.stripes);
            let omitted: Vec<usize> = x_slots
                .iter()
                .copied()
                .filter(|&i| e1.design.columns[i].is_omitted)
                .collect();
            prop_assert_eq!(
                omitted.len(),
                1,
                "{}: expected exactly one omitted slot, stripes {:?}",
                cmd1,
                e1.stripes
            );
            let o = omitted[0];
            prop_assert!(
                e1.stripes[o].1.starts_with("o."),
                "{cmd1}: omitted stripe {:?} lacks the o. prefix",
                e1.stripes[o]
            );
            prop_assert!(e1.b[o] == 0.0, "{cmd1}: omitted b = {}", e1.b[o]);
            let k1 = k_of(&e1);
            for j in 0..k1 {
                prop_assert!(
                    e1.v[o * k1 + j] == 0.0 && e1.v[j * k1 + o] == 0.0,
                    "{cmd1}: omitted V row/col not zero at column {j}"
                );
            }

            // Fitted values, residuals, rss and r2 are invariant.
            let rows = sample_rows(&e0.esample);
            let (f0, f1) = (var_values(&s, "f0")?, var_values(&s, "f1")?);
            let (r0, r1) = (var_values(&s, "r0")?, var_values(&s, "r1")?);
            assert_vec_close(&format!("{cmd1}: fitted"), &f1, &f0, &rows, rtol)?;
            assert_vec_close(&format!("{cmd1}: residuals"), &r1, &r0, &rows, rtol)?;
            let (r2_0, r2_1) = (req_scalar(&e0, "r2")?, req_scalar(&e1, "r2")?);
            prop_assert!((r2_1 - r2_0).abs() <= rtol, "{cmd1}: r2 {r2_1} vs {r2_0}");
            assert_scalar_rel(
                &format!("{cmd1}: e(rss)"),
                req_scalar(&e1, "rss")?,
                req_scalar(&e0, "rss")?,
                rtol,
            )?;
            Ok(())
        },
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Exact weighted normal equations: X'We = 0 (OLS/FE) and X_hat'We = 0 (2SLS)
// ---------------------------------------------------------------------------------------------

/// Design/instrument columns (on `rows`) for each linear model's normal equations.
struct NormalEquations {
    /// Regressors `X` (including FE indicators / constant).
    x: Vec<Vec<f64>>,
    /// Instruments `Z` for 2SLS (`None` for OLS/FE).
    z: Option<Vec<Vec<f64>>>,
}

fn normal_equations(frame: &Frame, model: Model, rows: &[usize]) -> NormalEquations {
    let c = |name: &str| on_rows(frame.col(name), rows);
    let ones = vec![1.0; rows.len()];
    match model {
        Model::Regress => NormalEquations {
            x: vec![c("x1"), c("x2"), ones],
            z: None,
        },
        Model::Areg => {
            let mut x = vec![c("x1"), c("x2")];
            x.extend(dummies(frame.col("g1"), rows));
            NormalEquations { x, z: None }
        }
        Model::Reghdfe => {
            let mut x = vec![c("x1"), c("x2")];
            x.extend(dummies(frame.col("g1"), rows));
            x.extend(dummies(frame.col("g2"), rows));
            NormalEquations { x, z: None }
        }
        Model::Ivreg2 => NormalEquations {
            x: vec![c("x2"), c("x1"), ones.clone()],
            z: Some(vec![c("z1"), c("z2"), c("x1"), ones]),
        },
        Model::Ivreghdfe => {
            let d = dummies(frame.col("g1"), rows);
            let mut x = vec![c("x2"), c("x1")];
            x.extend(d.iter().cloned());
            let mut z = vec![c("z1"), c("z2"), c("x1")];
            z.extend(d);
            NormalEquations { x, z: Some(z) }
        }
        Model::Logit | Model::Ppmlhdfe => unreachable!("normal equations are linear-only"),
    }
}

/// Fit `model`, recover residuals `e`, and return `(||X'We||_inf or ||X_hat'We||_inf, scale,
/// ||Z'We||_inf)` on the fitted sample (`Z'We` is `0.0` for non-IV models).
fn residual_cross_products(
    frame: &Frame,
    model: Model,
    vce: Vce,
    wt: Wt,
    small: bool,
) -> Result<(f64, f64, f64, String), TestCaseError> {
    let mut extra: Vec<&str> = Vec::new();
    if matches!(model, Model::Reghdfe | Model::Ivreghdfe) {
        extra.push("resid(_resid)");
    }
    if small && model == Model::Ivreg2 {
        extra.push("small");
    }
    let cmd = model.command(model.default_vars(), vce, wt, &extra);
    let mut s = frame.session();
    let e = fit(&mut s, &cmd)?;
    run(&mut s, "predict double ehat, residuals")?;
    let rows = sample_rows(&e.esample);
    let resid = on_rows(&var_values(&s, "ehat")?, &rows);
    prop_assert!(
        resid.iter().all(|v| v.is_finite()),
        "{cmd}: non-finite in-sample residuals"
    );
    let w = weight_vector(frame, wt, &rows);
    let ne = normal_equations(frame, model, &rows);
    match ne.z {
        None => {
            let (sup, scale) = weighted_cross(&ne.x, &w, &resid);
            Ok((sup, scale, 0.0, cmd))
        }
        Some(z) => {
            let xhat = weighted_projection(&z, &ne.x, &w);
            let (sup, scale) = weighted_cross(&xhat, &w, &resid);
            let (z_sup, _) = weighted_cross(&z, &w, &resid);
            Ok((sup, scale, z_sup, cmd))
        }
    }
}

#[test]
fn weighted_normal_equations_hold_for_ols_fe_and_2sls() {
    let wts = [Wt::Fw, Wt::Aw, Wt::Pw];
    run_property(
        "weighted_normal_equations_hold_for_ols_fe_and_2sls",
        SEED_ORTHOGONALITY,
        48,
        (
            panel_draw(),
            any::<Index>(),
            prop::array::uniform5(any::<Index>()),
            any::<bool>(),
        ),
        |(draw, wt_idx, vce_idx, small)| {
            let frame = build_panel(&draw);
            let wt = wts[wt_idx.index(wts.len())];
            for (model, idx) in LINEAR_MODELS.iter().zip(&vce_idx) {
                // The point estimate (hence e) does not depend on the VCE; vary it anyway.
                let vces: Vec<Vce> = model
                    .vces()
                    .iter()
                    .copied()
                    .filter(|&v| model.allows(v, wt))
                    .collect();
                let vce = vces[idx.index(vces.len())];
                // Iterative FE demeaning converges to reghdfe's default `tol = 1e-8`.
                let rtol = if matches!(model, Model::Reghdfe | Model::Ivreghdfe) {
                    1e-8
                } else {
                    1e-10
                };
                let (sup, scale, _, cmd) = residual_cross_products(&frame, *model, vce, wt, small)?;
                prop_assert!(
                    sup <= rtol * scale,
                    "{cmd}: ||X'We||_inf = {sup:e} exceeds {rtol:e} * {scale:e}"
                );
            }
            Ok(())
        },
    );
}

#[test]
fn overidentified_2sls_is_orthogonal_to_xhat_not_to_instruments() {
    // Deterministic seeded draw (no shrinking needed): 2 excluded instruments for 1 endogenous
    // regressor, so the 2SLS normal equations constrain X_hat'We only; Z'We stays non-zero.
    let draw = sample_once(panel_draw(), SEED_OVERID);
    let frame = build_panel(&draw);
    let cases = [
        (Model::Ivreg2, Vce::Model, Wt::None, false),
        (Model::Ivreg2, Vce::Robust, Wt::Aw, true),
        (Model::Ivreg2, Vce::Cluster, Wt::Pw, false),
        (Model::Ivreg2, Vce::Model, Wt::Fw, true),
        (Model::Ivreghdfe, Vce::Model, Wt::None, false),
        (Model::Ivreghdfe, Vce::Robust, Wt::Fw, false),
        (Model::Ivreghdfe, Vce::Cluster, Wt::Aw, false),
        (Model::Ivreghdfe, Vce::Cluster, Wt::Pw, false),
    ];
    for (model, vce, wt, small) in cases {
        let (xhat_we, _, z_we, cmd) = residual_cross_products(&frame, model, vce, wt, small)
            .unwrap_or_else(|e| panic!("{model:?} {vce:?} {wt:?}: {e}"));
        assert!(
            z_we > 1e-3,
            "{cmd}: ||Z'We||_inf = {z_we:e} should be bounded away from 0 (over-identified)"
        );
        assert!(
            xhat_we < 1e-9,
            "{cmd}: ||X_hat'We||_inf = {xhat_we:e} should vanish (2SLS normal equations)"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 5a. Row-permutation invariance
// ---------------------------------------------------------------------------------------------

fn macros_and_scalars_match(
    label: &str,
    a: &EstimationResult,
    b: &EstimationResult,
    rtol: f64,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(&a.macros, &b.macros, "{}: e() macros differ", label);
    let ka: Vec<&String> = a.scalars.keys().collect();
    let kb: Vec<&String> = b.scalars.keys().collect();
    prop_assert_eq!(ka, kb, "{}: e() scalar names differ", label);
    for (key, va) in &a.scalars {
        let vb = &b.scalars[key];
        match (va, vb) {
            (StataScalar::Float(x), StataScalar::Float(y)) => {
                prop_assert!(
                    close(*x, *y, x.abs() + y.abs(), rtol) || (x - y).abs() <= 1e-12,
                    "{label}: e({key}) {x:.15e} vs {y:.15e}"
                );
            }
            _ => prop_assert_eq!(va, vb, "{}: e({}) differs", label, key),
        }
    }
    Ok(())
}

/// `(e(sample), _est_m variable, stored _est_m mask)` keyed by `obsid`.
type SampleMaps = (
    BTreeMap<i64, bool>,
    BTreeMap<i64, bool>,
    BTreeMap<i64, bool>,
);

fn sample_maps(s: &StataSession, store: &str) -> Result<SampleMaps, TestCaseError> {
    let ids = var_values(s, "obsid")?;
    let active = s
        .e_sample()
        .ok_or_else(|| fail("no active e(sample)"))?
        .to_vec();
    let est_var: Vec<bool> = var_values(s, &format!("_est_{store}"))?
        .iter()
        .map(|&v| v == 1.0)
        .collect();
    let stored = s
        .stored_estimate_sample(store)
        .ok_or_else(|| fail(format!("no stored mask for {store}")))?
        .to_vec();
    Ok((
        keyed_mask(&ids, &active),
        keyed_mask(&ids, &est_var),
        keyed_mask(&ids, &stored),
    ))
}

#[test]
fn row_permutation_leaves_estimates_and_samples_invariant() {
    run_property(
        "row_permutation_leaves_estimates_and_samples_invariant",
        SEED_PERMUTATION,
        24,
        (panel_draw(), prop::array::uniform7(any::<Index>())),
        |(draw, combo_idx)| {
            let frame = build_panel(&draw);
            // Random permutation: order rows by the uniform `shuf` key.
            let shuf = frame.col("shuf");
            let mut perm: Vec<usize> = (0..frame.n).collect();
            perm.sort_by(|&a, &b| shuf[a].total_cmp(&shuf[b]));
            let permuted = frame.permuted(&perm);

            for (model, idx) in ALL_MODELS.iter().zip(&combo_idx) {
                let (vce, wt) = pick_combo(*model, true, idx);
                let cmd = model.command(model.default_vars(), vce, wt, &[]);
                let rtol = if model.is_glm() || *model == Model::Reghdfe {
                    1e-7
                } else {
                    1e-9
                };

                let mut s0 = frame.session();
                let e0 = fit(&mut s0, &cmd)?;
                run(&mut s0, "estimates store m")?;
                let maps0 = sample_maps(&s0, "m")?;
                prop_assert_eq!(&maps0.0, &maps0.1, "{}: _est_m != e(sample)", cmd);
                prop_assert_eq!(&maps0.0, &maps0.2, "{}: stored mask != e(sample)", cmd);

                let mut s1 = permuted.session();
                let e1 = fit(&mut s1, &cmd)?;
                run(&mut s1, "estimates store m")?;
                let maps1 = sample_maps(&s1, "m")?;

                let label = format!("{cmd} (permuted rows)");
                prop_assert_eq!(&e1.stripes, &e0.stripes, "{}: stripes differ", label);
                let pairs: Vec<_> = (0..k_of(&e0)).map(|i| (i, i, 1.0)).collect();
                assert_aligned(&label, &e1, &e0, &pairs, 1.0, rtol)?;
                macros_and_scalars_match(&label, &e1, &e0, rtol)?;
                prop_assert_eq!(&maps1, &maps0, "{}: sample masks differ by obsid", label);

                // In-place permutation (`sort`) of the fitted dataset keeps e(sample), the
                // `_est_m` variable, and the stored mask aligned with their observations.
                run(&mut s0, "sort shuf")?;
                let sorted = sample_maps(&s0, "m")?;
                prop_assert_eq!(&sorted, &maps0, "{}: masks misaligned after sort", cmd);
            }
            Ok(())
        },
    );
}

// ---------------------------------------------------------------------------------------------
// 5b. Scoped scale equivariance
// ---------------------------------------------------------------------------------------------

/// Log-uniform magnitude in `[10^-1.3, 10^1.3]` with a random sign.
fn scale_factor() -> impl Strategy<Value = f64> {
    (-1.3f64..1.3, any::<bool>()).prop_map(|(e, neg)| {
        let m = 10f64.powf(e);
        if neg { -m } else { m }
    })
}

#[test]
fn response_scaling_is_equivariant_for_linear_models() {
    run_property(
        "response_scaling_is_equivariant_for_linear_models",
        SEED_RESPONSE_SCALE,
        48,
        (
            panel_draw(),
            any::<Index>(),
            any::<Index>(),
            scale_factor(),
            any::<bool>(),
        ),
        |(draw, model_idx, combo_idx, c, small)| {
            let frame = build_panel(&draw);
            let ys: Vec<f64> = frame.col("y").iter().map(|v| c * v).collect();
            let frame = frame.with_column("ys", ys);
            let model = LINEAR_MODELS[model_idx.index(LINEAR_MODELS.len())];
            let (vce, wt) = pick_combo(model, true, &combo_idx);
            let extra: &[&str] = if small && model == Model::Ivreg2 {
                &["small"]
            } else {
                &[]
            };
            let base_vars = model.default_vars();
            let scaled_vars = Vars {
                y: "ys",
                ..base_vars
            };
            let cmd0 = model.command(base_vars, vce, wt, extra);
            let cmd1 = model.command(scaled_vars, vce, wt, extra);
            let rtol = if matches!(model, Model::Reghdfe | Model::Ivreghdfe) {
                1e-7
            } else {
                1e-9
            };

            let mut s = frame.session();
            let e0 = fit(&mut s, &cmd0)?;
            let e1 = fit(&mut s, &cmd1)?;
            let label = format!("{cmd1} (c = {c})");
            prop_assert_eq!(&e1.stripes, &e0.stripes, "{}: stripes differ", label);
            assert_same_sample(&label, &e1, &e0)?;
            // b -> c b, V -> c^2 V.
            let pairs: Vec<_> = (0..k_of(&e0)).map(|i| (i, i, c)).collect();
            assert_aligned(&label, &e1, &e0, &pairs, 1.0, rtol)?;
            assert_scalar_rel(
                &format!("{label}: e(rmse)"),
                req_scalar(&e1, "rmse")?,
                c.abs() * req_scalar(&e0, "rmse")?,
                rtol,
            )?;
            assert_scalar_rel(
                &format!("{label}: e(rss)"),
                req_scalar(&e1, "rss")?,
                c * c * req_scalar(&e0, "rss")?,
                rtol,
            )?;
            if let (Some(a), Some(b)) = (scalar(&e1, "r2"), scalar(&e0, "r2")) {
                prop_assert!((a - b).abs() <= rtol, "{label}: r2 {a} vs {b}");
            }
            Ok(())
        },
    );
}

#[test]
fn regressor_scaling_is_equivariant_for_linear_and_glm_models() {
    run_property(
        "regressor_scaling_is_equivariant_for_linear_and_glm_models",
        SEED_REGRESSOR_SCALE,
        48,
        (
            panel_draw(),
            any::<Index>(),
            any::<Index>(),
            scale_factor(),
            any::<bool>(),
        ),
        |(draw, model_idx, combo_idx, d, scale_x2)| {
            let frame = build_panel(&draw);
            let target = if scale_x2 { "x2" } else { "x1" };
            let xs: Vec<f64> = frame.col(target).iter().map(|v| d * v).collect();
            let frame = frame.with_column("xs", xs);
            let model = ALL_MODELS[model_idx.index(ALL_MODELS.len())];
            let (vce, wt) = pick_combo(model, true, &combo_idx);
            let base_vars = model.default_vars();
            let scaled_vars = if scale_x2 {
                Vars {
                    x2: "xs",
                    ..base_vars
                }
            } else {
                Vars {
                    x1: "xs",
                    ..base_vars
                }
            };
            let cmd0 = model.command(base_vars, vce, wt, &[]);
            let cmd1 = model.command(scaled_vars, vce, wt, &[]);
            // GLM Newton/IRLS iterates are affine-equivariant, but their stopping rule is not.
            let rtol = if model.is_glm() {
                1e-6
            } else if matches!(model, Model::Reghdfe | Model::Ivreghdfe) {
                1e-7
            } else {
                1e-9
            };

            let mut s = frame.session();
            let e0 = fit(&mut s, &cmd0)?;
            let e1 = fit(&mut s, &cmd1)?;
            let label = format!("{cmd1} ({target} scaled by d = {d})");
            assert_same_sample(&label, &e1, &e0)?;
            prop_assert_eq!(k_of(&e1), k_of(&e0), "{}: k differs", label);
            // b_x -> b_x / d; V_xx -> V_xx / d^2; V_x,other -> V_x,other / d; others unchanged.
            let mut pairs = Vec::with_capacity(k_of(&e0));
            for (i, (eq, term)) in e0.stripes.iter().enumerate() {
                let (mapped, m) = if term == target {
                    ("xs".to_string(), 1.0 / d)
                } else {
                    (term.clone(), 1.0)
                };
                prop_assert_eq!(
                    &e1.stripes[i],
                    &(eq.clone(), mapped),
                    "{}: stripe order changed",
                    label
                );
                pairs.push((i, i, m));
            }
            assert_aligned(&label, &e1, &e0, &pairs, 1.0, rtol)?;
            for key in ["rss", "ll", "r2", "r2_p"] {
                if let (Some(a), Some(b)) = (scalar(&e1, key), scalar(&e0, key)) {
                    assert_scalar_rel(&format!("{label}: e({key})"), a, b, rtol)?;
                }
            }
            Ok(())
        },
    );
}
