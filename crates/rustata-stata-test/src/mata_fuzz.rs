//! Deterministic seeded 100% bit-identical (`to_bits()`) Mata equivalence fuzzer.
//!
//! Compares outputs across `MataEngineMode` (`Ast` vs `Bytecode`) in-process
//! (inspecting raw `MataValue` globals, `to_bits()`, all 27 missing tags, signed zeros, shapes,
//! types, `mt64` RNG state, return codes, and execution-path counters), cross-binary against a
//! frozen pre-`T00` `$BASELINE_CLI` via confined `rustata-cli __diff-capture`, and optionally
//! against live StataNow/SE 19.5 (`stata-se`).

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

use rustata_kernel::{MatrixCell, StataScalar, StataSession};
use rustata_mata::parser::{ParseOptions, parse_program_with};
use rustata_mata::vm::{MataEngineMode, MataExecCounters, MataVm, RunOptions};
use rustata_mata::{
    AddVarType, AssocKeyAtom, AssocKeyType, ExecStataOptions, MataError, MataHost, MataPointer,
    MataReal, MataResult, MataValue, MatrixStripe, MissingTag, ObsSpec, PathStep, RealMatrix,
    SelectVar, StringMatrix, VarRef, VarSlotId, VarSpec, ViewHandle,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::doc_fuzz::SeededRng;
use crate::driver::LocalStataEngine;
use crate::rustata_adapter::RustataEngine;
use crate::schema::{CapturedObservation, DiffCase, NumericCell, ScalarValue, scalar_key};
use crate::{DifferentialEngine, compare_runs};

/// Default deterministic seed for the Mata equivalence fuzzer.
pub const DEFAULT_MATA_FUZZ_SEED: u64 = 0xA1E1_3700_0001;

/// All 16 required Mata equivalence fuzzing categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum MataFuzzCategory {
    Missing27AndSignedZero,
    OverflowBandAndSpecials,
    MatrixOpsAndLinalg,
    StructsAndStructMatrices,
    ClassesFull,
    Pointers,
    Aliasing,
    IsFleeting,
    UnsetLocals,
    SideEffectSubscripts,
    CompoundIndexedExtended,
    LexicalGotoAndDeclReset,
    ViewsAndInvalidation,
    OomRecoverable,
    Interruption,
    RngStateSuccessAndError,
    StatefulAliasing,
    FusionLazyTranspose,
    ParallelLoops,
}

impl MataFuzzCategory {
    /// All 19 categories (including extended-syntax compound assignment, `r(1)` interruption,
    /// stateful aliasing / receiver / escaped-pointer mutation-during-eval probes, T05
    /// lane-masked fusion & expression-level lazy transpose, and deterministic
    /// auto-parallel Mata `for` loops with fixed-draw `mt64` pre-draw).
    pub const ALL: [Self; 19] = [
        Self::Missing27AndSignedZero,
        Self::OverflowBandAndSpecials,
        Self::MatrixOpsAndLinalg,
        Self::StructsAndStructMatrices,
        Self::ClassesFull,
        Self::Pointers,
        Self::Aliasing,
        Self::IsFleeting,
        Self::UnsetLocals,
        Self::SideEffectSubscripts,
        Self::CompoundIndexedExtended,
        Self::LexicalGotoAndDeclReset,
        Self::ViewsAndInvalidation,
        Self::OomRecoverable,
        Self::Interruption,
        Self::RngStateSuccessAndError,
        Self::StatefulAliasing,
        Self::FusionLazyTranspose,
        Self::ParallelLoops,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing27AndSignedZero => "missing27_signed_zero",
            Self::OverflowBandAndSpecials => "overflow_band_specials",
            Self::MatrixOpsAndLinalg => "matrix_ops_linalg",
            Self::StructsAndStructMatrices => "structs",
            Self::ClassesFull => "classes",
            Self::Pointers => "pointers",
            Self::Aliasing => "aliasing",
            Self::IsFleeting => "isfleeting",
            Self::UnsetLocals => "unset_locals",
            Self::SideEffectSubscripts => "side_effect_subscripts",
            Self::CompoundIndexedExtended => "compound_indexed_extended",
            Self::LexicalGotoAndDeclReset => "lexical_goto_decl_reset",
            Self::ViewsAndInvalidation => "views_invalidation",
            Self::OomRecoverable => "oom_recoverable",
            Self::Interruption => "interruption",
            Self::RngStateSuccessAndError => "rng_state",
            Self::StatefulAliasing => "stateful_aliasing",
            Self::FusionLazyTranspose => "fusion_lazy_transpose",
            Self::ParallelLoops => "parallel_loops",
        }
    }
}

/// One generated deterministic Mata equivalence test case.
#[derive(Debug, Clone)]
pub struct MataFuzzCase {
    pub id: String,
    pub category: MataFuzzCategory,
    /// Full Stata `.do` script (without trailing `* @OBSERVE`, added when building a `DiffCase`),
    /// OR raw Mata source for `CompoundIndexedExtended` / `Interruption`.
    pub script: String,
    /// Expected outer return code (`0` for normal/caught-error cases, `1` for interruption).
    /// Prevents silent syntax/runtime bailout where both engines fail identically without testing
    /// the category.
    pub expected_rc: i32,
    /// Optional `(scalar_name, expected_rc)` checks asserting intentional `capture mata:` error
    /// probes actually fired with the expected Stata return code.
    pub expected_caught_rcs: Vec<(&'static str, i32)>,
    /// Namespace-qualified scalar keys captured in cross-binary / live runs.
    pub scalar_keys: Vec<String>,
    /// Matrix names captured in cross-binary / live runs.
    pub matrix_keys: Vec<String>,
    /// True if compatible with frozen pre-`T00a` `$BASELINE_CLI` (false for cases that
    /// intentionally exercise pre-`T00a` bugs fixed by `T00a` or `T01`, or extended/interrupt modes).
    pub baseline_compatible: bool,
    /// True if valid standard StataNow/SE 19.5 syntax suitable for `--live-sample`.
    pub live_stata_compatible: bool,
}

/// Options controlling deterministic Mata case generation.
#[derive(Debug, Clone, Copy)]
pub struct GeneratorOptions {
    /// When true, include `cross()` OOM (`r(3900)`) in `OomRecoverable`
    /// (enabled from `T01` onward once `linalg::cross` uses fallible `alloc_elements`).
    pub include_cross_oom: bool,
}

impl Default for GeneratorOptions {
    fn default() -> Self {
        Self {
            include_cross_oom: true,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Bit-exact value snapshot (in-process)
// ---------------------------------------------------------------------------------------------

/// Bit-exact representation of a [`MataValue`] (exact `to_bits()` on every real/complex cell,
/// exact missing tags, exact signed zeros, exact shapes, exact types, exact struct/class fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MataValueBitSnap {
    Real {
        rows: usize,
        cols: usize,
        bits: Vec<u64>,
    },
    Complex {
        rows: usize,
        cols: usize,
        bits: Vec<(u64, u64)>,
    },
    String {
        rows: usize,
        cols: usize,
        bytes: Vec<Vec<u8>>,
    },
    Pointer {
        rows: usize,
        cols: usize,
        kinds: Vec<String>,
    },
    Struct {
        rows: usize,
        cols: usize,
        elems: Vec<StructBitSnap>,
    },
    AssocArray {
        key_type: AssocKeyType,
        key_dim: usize,
        not_found: Box<MataValueBitSnap>,
        entries: Vec<(Vec<AssocKeyAtomSnap>, MataValueBitSnap)>,
    },
    View {
        rows: usize,
        cols: usize,
        kind: String,
    },
    Void,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssocKeyAtomSnap {
    Real(u64),
    String(Vec<u8>),
    Complex(u64, u64),
    Pointer(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructBitSnap {
    pub type_name: String,
    pub is_class: bool,
    pub fields: Vec<(String, MataValueBitSnap)>,
}

/// Deterministic canonical pointer labeler per VM snapshot so pointer values and pointer-keyed
/// `AssocArray` entries preserve logical pointer identity (`global:<name>`, exact `.field` /
/// `[row,col]` path steps, and deterministic `anon#<first_seen>` order) without depending on raw
/// allocator slot numbers.
struct PointerLabeler<'a> {
    vm: &'a MataVm,
    slot_labels: HashMap<VarSlotId, String>,
    next_anon: usize,
    pending_anon: Vec<(String, VarSlotId)>,
}

impl<'a> PointerLabeler<'a> {
    fn from_vm(vm: &'a MataVm) -> Self {
        let mut slot_labels = HashMap::new();
        for name in vm.global_names() {
            if let Some(id) = vm.global_slot_id(name) {
                slot_labels.insert(id, format!("global:{name}"));
            }
        }
        Self {
            vm,
            slot_labels,
            next_anon: 0,
            pending_anon: Vec::new(),
        }
    }

    fn label_slot(&mut self, id: VarSlotId) -> String {
        if let Some(lbl) = self.slot_labels.get(&id) {
            return lbl.clone();
        }
        let lbl = format!("anon#{}", self.next_anon);
        self.next_anon += 1;
        self.slot_labels.insert(id, lbl.clone());
        self.pending_anon.push((lbl.clone(), id));
        lbl
    }

    fn label_pointer(&mut self, p: &MataPointer) -> String {
        match p {
            MataPointer::Null => "null".to_string(),
            MataPointer::Function(name) => format!("fn:{name}"),
            MataPointer::Slot(id) => format!("slot:{}", self.label_slot(*id)),
            MataPointer::Path(path) => {
                let (slot, steps) = self.vm.pointer_path_target(path);
                if steps.is_empty() {
                    return format!("detached:{}", self.label_slot(slot));
                }
                let mut out = format!("path:{}", self.label_slot(slot));
                for step in steps {
                    match step {
                        PathStep::Field(f) => {
                            out.push('.');
                            out.push_str(f);
                        }
                        PathStep::Elem(idx) => {
                            use std::fmt::Write as _;
                            let _ = write!(out, "[{idx}]");
                        }
                    }
                }
                out
            }
        }
    }
}

impl MataValueBitSnap {
    fn from_value_labeled(v: &MataValue, labeler: &mut PointerLabeler<'_>) -> Self {
        match v {
            MataValue::RealMatrix(m) => Self::Real {
                rows: m.rows(),
                cols: m.cols(),
                bits: m
                    .as_slice()
                    .iter()
                    .map(|r| r.to_stata_double().to_bits())
                    .collect(),
            },
            MataValue::ComplexMatrix(m) => Self::Complex {
                rows: m.rows(),
                cols: m.cols(),
                bits: m
                    .as_slice()
                    .iter()
                    .map(|c| {
                        (
                            c.re.to_stata_double().to_bits(),
                            c.im.to_stata_double().to_bits(),
                        )
                    })
                    .collect(),
            },
            MataValue::StringMatrix(m) => Self::String {
                rows: m.rows(),
                cols: m.cols(),
                bytes: m.as_slice().iter().map(|s| s.as_bytes().to_vec()).collect(),
            },
            MataValue::Pointer(m) => Self::Pointer {
                rows: m.rows(),
                cols: m.cols(),
                kinds: m
                    .as_slice()
                    .iter()
                    .map(|p| labeler.label_pointer(p))
                    .collect(),
            },
            MataValue::Struct(m) => Self::Struct {
                rows: m.rows(),
                cols: m.cols(),
                elems: m
                    .as_slice()
                    .iter()
                    .map(|s| StructBitSnap {
                        type_name: s.type_name().to_string(),
                        is_class: s.is_class(),
                        fields: s
                            .fields()
                            .map(|(name, val)| {
                                (name.to_string(), Self::from_value_labeled(val, labeler))
                            })
                            .collect(),
                    })
                    .collect(),
            },
            MataValue::AssocArray(a) => Self::AssocArray {
                key_type: a.key_type(),
                key_dim: a.key_dim(),
                not_found: Box::new(Self::from_value_labeled(a.not_found(), labeler)),
                entries: a
                    .iter()
                    .map(|(k, v)| {
                        let key_atoms = k
                            .atoms()
                            .iter()
                            .map(|atom| match atom {
                                AssocKeyAtom::Real(r) => {
                                    AssocKeyAtomSnap::Real(r.to_stata_double().to_bits())
                                }
                                AssocKeyAtom::String(s) => {
                                    AssocKeyAtomSnap::String(s.as_bytes().to_vec())
                                }
                                AssocKeyAtom::Complex(c) => AssocKeyAtomSnap::Complex(
                                    c.re.to_stata_double().to_bits(),
                                    c.im.to_stata_double().to_bits(),
                                ),
                                AssocKeyAtom::Pointer(p) => {
                                    AssocKeyAtomSnap::Pointer(labeler.label_pointer(p))
                                }
                            })
                            .collect();
                        (key_atoms, Self::from_value_labeled(v, labeler))
                    })
                    .collect(),
            },
            MataValue::View(view) => Self::View {
                rows: view.rows(),
                cols: view.cols(),
                kind: format!("{:?}", view.kind()),
            },
            MataValue::Void => Self::Void,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScalarBitSnap {
    Float(u64),
    Missing(String),
    String(String),
}

impl ScalarBitSnap {
    fn from_kernel(s: &StataScalar) -> Self {
        match s {
            StataScalar::Float(f) => Self::Float(f.to_bits()),
            StataScalar::Missing(tag) => Self::Missing(tag.as_str().to_string()),
            StataScalar::String(st) => Self::String(st.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellBitSnap {
    Finite(u64),
    Missing(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixBitSnap {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<CellBitSnap>,
}

/// Complete bit-exact snapshot of a `StataSession` after running one Mata fuzz case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionBitSnap {
    pub rc: i32,
    pub rng_state: String,
    pub scalars: BTreeMap<String, ScalarBitSnap>,
    pub matrices: BTreeMap<String, MatrixBitSnap>,
    pub mata_globals: BTreeMap<String, MataValueBitSnap>,
    /// Cycle-aware snapshots of anonymous pointer target slots (`anon#0`, ...) reachable from
    /// globals so `p = &(1 + 1)` vs `p = &(1 + 2)` are distinguished.
    pub anon_targets: BTreeMap<String, MataValueBitSnap>,
}

impl SessionBitSnap {
    pub fn capture(session: &StataSession, rc: i32) -> Self {
        let scalars = session
            .scalars()
            .iter()
            .map(|(k, v)| (k.clone(), ScalarBitSnap::from_kernel(v)))
            .collect();
        let matrices = session
            .matrices()
            .iter()
            .map(|(k, m)| {
                let cells = m
                    .values
                    .iter()
                    .map(|c| match c {
                        MatrixCell::Finite(f) => CellBitSnap::Finite(f.to_bits()),
                        MatrixCell::Missing(tag) => CellBitSnap::Missing(tag.as_str().to_string()),
                    })
                    .collect();
                (
                    k.clone(),
                    MatrixBitSnap {
                        rows: m.rows,
                        cols: m.cols,
                        cells,
                    },
                )
            })
            .collect();
        let vm = session.mata_vm();
        let mut labeler = PointerLabeler::from_vm(vm);
        let mata_globals = vm
            .global_names()
            .filter_map(|name| {
                vm.global(name).map(|val| {
                    (
                        name.to_string(),
                        MataValueBitSnap::from_value_labeled(val, &mut labeler),
                    )
                })
            })
            .collect();
        let mut anon_targets = BTreeMap::new();
        while let Some((lbl, slot_id)) = labeler.pending_anon.pop() {
            if anon_targets.contains_key(&lbl) {
                continue;
            }
            if let Some(val) = vm.slot_value(slot_id) {
                let snap = MataValueBitSnap::from_value_labeled(val, &mut labeler);
                anon_targets.insert(lbl, snap);
            }
        }
        Self {
            rc,
            rng_state: session.rng_state().state_code(),
            scalars,
            matrices,
            mata_globals,
            anon_targets,
        }
    }

    pub fn diff(&self, other: &Self) -> Option<String> {
        if self.rc != other.rc {
            return Some(format!("rc mismatch: {} vs {}", self.rc, other.rc));
        }
        if self.rng_state != other.rng_state {
            return Some(format!(
                "rng_state mismatch (len {} vs {})",
                self.rng_state.len(),
                other.rng_state.len()
            ));
        }
        if self.scalars != other.scalars {
            for (k, v) in &self.scalars {
                if other.scalars.get(k) != Some(v) {
                    return Some(format!(
                        "scalar {k} mismatch: {v:?} vs {:?}",
                        other.scalars.get(k)
                    ));
                }
            }
            return Some("extra scalar key in candidate".to_string());
        }
        if self.matrices != other.matrices {
            for (k, v) in &self.matrices {
                if other.matrices.get(k) != Some(v) {
                    return Some(format!("matrix {k} bit mismatch"));
                }
            }
            return Some("extra matrix key in candidate".to_string());
        }
        if self.mata_globals != other.mata_globals {
            for (k, v) in &self.mata_globals {
                if other.mata_globals.get(k) != Some(v) {
                    return Some(format!(
                        "mata global {k} bit mismatch: {v:?} vs {:?}",
                        other.mata_globals.get(k)
                    ));
                }
            }
            return Some("extra mata global key in candidate".to_string());
        }
        if self.anon_targets != other.anon_targets {
            for (k, v) in &self.anon_targets {
                if other.anon_targets.get(k) != Some(v) {
                    return Some(format!(
                        "anonymous pointer target {k} bit mismatch: {v:?} vs {:?}",
                        other.anon_targets.get(k)
                    ));
                }
            }
            return Some("extra anonymous pointer target in candidate".to_string());
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------
// Deterministic program generator (all 16 categories)
// ---------------------------------------------------------------------------------------------

fn fmt_real(x: f64) -> String {
    if x == 0.0 && x.is_sign_negative() {
        "-0.0".to_string()
    } else if x.fract() == 0.0 && x.abs() < 1e9 {
        format!("{:.1}", x)
    } else {
        format!("{x:.17e}")
    }
}

fn pick(rng: &mut SeededRng, bound: usize) -> usize {
    (rng.next_u64() as usize) % bound
}

/// 70/30 stratified high-hazard scalar alphabet (values + missing tags) that lifts
/// 3-way interaction hit rates (overflow-band, signed-zero, subnormal, extreme cancellation,
/// boundary missing tags) from ~1e-9 to ~1e-3.
const HAZARD_FINITE_REALS: [f64; 11] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    1e-300,
    1e-16,
    1e16,
    6e307,
    -6e307,
    rustata_mata::MAX_MATA_DOUBLE,
    -rustata_mata::MAX_MATA_DOUBLE,
];

const HAZARD_MISSING_TAGS: [&str; 4] = [".", ".a", ".b", ".z"];

/// 80/20 stratified matrix dimension pool covering empty, scalar, SIMD-tail, and cache boundaries.
const HAZARD_DIMS: [usize; 15] = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33];

fn rand_real(rng: &mut SeededRng) -> f64 {
    if pick(rng, 10) < 7 {
        // 70% high-hazard finite values
        HAZARD_FINITE_REALS[pick(rng, HAZARD_FINITE_REALS.len())]
    } else {
        // 30% wide random finite values
        let raw = (rng.next_u64() % 20_001) as f64 - 10_000.0;
        let exp_bucket = pick(rng, 5);
        match exp_bucket {
            0 => raw / 17.0,
            1 => raw * 1e-6,
            2 => raw * 1e6,
            3 => raw / 3.0,
            _ => raw * 0.125,
        }
    }
}

fn rand_dim(rng: &mut SeededRng, max_dim: usize, allow_zero: bool) -> usize {
    let min_dim = usize::from(!allow_zero);
    if pick(rng, 10) < 8 {
        let mut eligible = [0usize; 15];
        let mut count = 0usize;
        for &d in &HAZARD_DIMS {
            if d >= min_dim && d <= max_dim {
                eligible[count] = d;
                count += 1;
            }
        }
        if count > 0 {
            return eligible[pick(rng, count)];
        }
    }
    min_dim + pick(rng, max_dim.saturating_sub(min_dim) + 1)
}

fn rand_mata_atom(rng: &mut SeededRng, allow_missing: bool) -> String {
    if allow_missing && pick(rng, 10) < 3 {
        if pick(rng, 10) < 7 {
            return HAZARD_MISSING_TAGS[pick(rng, HAZARD_MISSING_TAGS.len())].to_string();
        }
        let tag = MissingTag::ALL[pick(rng, MissingTag::ALL.len())];
        return tag.as_str().to_string();
    }
    fmt_real(rand_real(rng))
}

/// Build a compact Mata expression for an `rows × cols` matrix: explicit literal for small
/// shapes (`rows * cols <= 25`), fast deterministic generator expression for larger SIMD
/// boundary dimensions (`7..33`) so parse time stays negligible.
fn rand_matrix_expr(rng: &mut SeededRng, rows: usize, cols: usize, allow_missing: bool) -> String {
    if rows == 0 || cols == 0 {
        return format!("J({rows}, {cols}, .)");
    }
    if rows * cols <= 25 {
        return rand_matrix_lit(rng, rows, cols, allow_missing);
    }
    let base = fmt_real(rand_real(rng));
    let step = fmt_real(match pick(rng, 5) {
        0 => 0.125,
        1 => -0.25,
        2 => 1.0,
        3 => 1e-6,
        _ => 3.5,
    });
    format!("(J({rows}, {cols}, {base}) :+ ((1::{rows}) * (1..{cols})) :* ({step}))")
}

/// Emit explicit sparse tagged-missing subscript assignments for large matrices (`rows * cols > 25`)
/// so the fuzzer exercises partially-missing SIMD buffers and `set_real()` state transitions
/// (instead of collapsing every cell to `.` via `0 * .a`).
fn sparse_missing_injections(
    rng: &mut SeededRng,
    var: &str,
    rows: usize,
    cols: usize,
    allow_missing: bool,
) -> String {
    if !allow_missing || rows == 0 || cols == 0 || rows * cols <= 25 {
        return String::new();
    }
    let count = 3.min(rows * cols);
    let mut lines = String::new();
    for _ in 0..count {
        let r = pick(rng, rows) + 1;
        let c = pick(rng, cols) + 1;
        let tag = HAZARD_MISSING_TAGS[pick(rng, HAZARD_MISSING_TAGS.len())];
        lines.push_str(&format!("    {var}[{r}, {c}] = {tag}\n"));
    }
    lines
}

fn rand_matrix_lit(rng: &mut SeededRng, rows: usize, cols: usize, allow_missing: bool) -> String {
    if rows == 0 || cols == 0 {
        return format!("J({rows}, {cols}, .)");
    }
    let mut s = String::from("(");
    for r in 0..rows {
        if r > 0 {
            s.push_str(" \\ ");
        }
        for c in 0..cols {
            if c > 0 {
                s.push_str(", ");
            }
            s.push_str(&rand_mata_atom(rng, allow_missing));
        }
    }
    s.push(')');
    s
}

/// Generate `count` deterministic seeded Mata equivalence cases cycling across all 16 categories.
#[must_use]
pub fn generate_mata_cases(seed: u64, count: usize, opts: GeneratorOptions) -> Vec<MataFuzzCase> {
    let mut rng = SeededRng::new(seed);
    let mut out = Vec::with_capacity(count);
    for idx in 0..count {
        let cat = MataFuzzCategory::ALL[idx % MataFuzzCategory::ALL.len()];
        let case = generate_one_case(idx, cat, &mut rng, opts);
        out.push(case);
    }
    out
}

fn generate_one_case(
    idx: usize,
    cat: MataFuzzCategory,
    rng: &mut SeededRng,
    opts: GeneratorOptions,
) -> MataFuzzCase {
    let id = format!("mata_fuzz_{idx:04}_{}", cat.as_str());
    let seed_num = (rng.next_u64() % 1_000_000) + 1;
    match cat {
        MataFuzzCategory::Missing27AndSignedZero => {
            let t1 = MissingTag::ALL[pick(rng, 27)].as_str();
            let t2 = MissingTag::ALL[pick(rng, 27)].as_str();
            let t3 = MissingTag::ALL[pick(rng, 27)].as_str();
            let a = fmt_real(rand_real(rng));
            let b = fmt_real(rand_real(rng));
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real matrix f_miss27(real scalar a, real scalar b)
{{
    real rowvector M, C, Z
    real matrix P
    M = (., .a, .b, .c, .d, .e, .f, .g, .h, .i, .j, .k, .l, .m, .n, .o, .p, .q, .r, .s, .t, .u, .v, .w, .x, .y, .z)
    C = (a, b, 0, -0, {t1}, {t2}, {t3})
    Z = (-0.0, 0.0, -0.0 + 0.0, (-0.0) * 1.0, 0.0 * (-1.0), min((-0.0, 0.0)), max((-0.0, 0.0)))
    P = (M[1..7] :== {t1}) \ (M[1..7] :< {t2}) \ (M[1..7] :<= {t3}) \ (C :+ {t1}) \ Z
    return(P)
}}
G_M = f_miss27({a}, {b})
G_NEGZ = -0.0
G_POSZ = 0.0
G_MMZ = (0, 0) * (0 \ 0)
st_matrix("out_m", G_M)
st_numscalar("out_rc", 0)
st_strscalar("out_rng", rseed())
end
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_rc"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec!["out_m".to_string()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::OverflowBandAndSpecials => {
            let big = match pick(rng, 4) {
                0 => "6e307",
                1 => "5e307",
                2 => "8e307",
                _ => "8.9e307",
            };
            let t1 = MissingTag::ALL[pick(rng, 27)].as_str();
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real matrix f_ovf()
{{
    real rowvector X, Y, R1, R2, R3, R4
    real matrix A, B, P
    X = ({big}, {big}, 1e200, 0, 1, {t1})
    Y = ({big}, {big}, 1e200, 0, 0, 0)
    // Intermediates in [2^1023, 2^1024) MUST coerce to `.` before `:* 0`!
    R1 = (X :+ Y) :* 0
    R2 = (X :* Y) :* 0
    R3 = (1 :/ Y) :* 0
    R4 = (0 * {t1}, {t1} * 0, 1 / 0, 0 / 0, sqrt(-1), (-1)^0.5)
    A = (1, {t1} \ 0, 2)
    B = (0, 0 \ 0, 0)
    P = A * B
    st_matrix("out_p", P)
    return(R1 \ R2 \ R3 \ R4)
}}
G_OVF = f_ovf()
G_NEG_OVF = ((-{big}) + (-{big})) :* 0
st_matrix("out_m", G_OVF)
st_strscalar("out_rng", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![scalar_key::scalar("fuzz_rc"), scalar_key::scalar("out_rng")],
                matrix_keys: vec!["out_m".to_string(), "out_p".to_string()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::MatrixOpsAndLinalg => {
            let n = rand_dim(rng, 33, true);
            let k = rand_dim(rng, 33, true);
            let m = rand_dim(rng, 33, true);
            let with_miss = pick(rng, 3) == 0;
            let a_lit = rand_matrix_expr(rng, n, k, with_miss);
            let b_lit = rand_matrix_expr(rng, k, m, with_miss);
            let r_lit = rand_matrix_expr(rng, 1, m, with_miss);
            let c_lit = rand_matrix_expr(rng, n, 1, with_miss);
            let a_miss_inj = sparse_missing_injections(rng, "A", n, k, with_miss);
            let b_miss_inj = sparse_missing_injections(rng, "B", k, m, with_miss);
            let r_miss_inj = sparse_missing_injections(rng, "r", 1, m, with_miss);
            let c_miss_inj = sparse_missing_injections(rng, "c", n, 1, with_miss);
            let s = fmt_real(rand_real(rng));
            let p_deg2 = match pick(rng, 4) {
                0 => "(1, 0, 1)".to_string(),
                1 => "(1e-280, -1e20, 1)".to_string(),
                2 => "(0, 2, -4)".to_string(),
                _ => format!(
                    "({}, {}, {})",
                    fmt_real(rand_real(rng)),
                    fmt_real(rand_real(rng)),
                    fmt_real(rand_real(rng))
                ),
            };
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
void f_linalg()
{{
    real matrix A, B, P, T, C, S2, S3, IV2, IV3, CI2, Q, R
    real rowvector r, cs, qcs, mn, qmn
    real colvector c, rs, qrs
    complex rowvector pr
    A = {a_lit}
{a_miss_inj}    B = {b_lit}
{b_miss_inj}    r = {r_lit}
{r_miss_inj}    c = {c_lit}
{c_miss_inj}    P = A * B
    T = P'
    C = ((P :+ r) :- c) :* ({s})
    cs = colsum(C)
    qcs = quadcolsum(C)
    rs = rowsum(C)
    qrs = quadrowsum(C)
    mn = mean(C)
    if (cols(C) > 0) {{
        qmn = quadmeanvariance(C)[1, .]
    }}
    else {{
        qmn = J(1, 0, .)
    }}
    st_numscalar("out_pr", rows(P))
    st_numscalar("out_pc", cols(P))
    if (rows(P) > 0 & cols(P) > 0) {{
        st_matrix("out_p", P)
        st_matrix("out_t", T)
        st_matrix("out_c", C)
        st_matrix("out_neg", -C)
        st_matrix("out_abs", abs(C))
        st_matrix("out_sqrt", sqrt(abs(C)))
        st_matrix("out_div", C :/ (abs(r) :+ 1))
        st_matrix("out_cmp", (C :>= 0) + 2*(C :< 0) + 4*(C :== 0) + 8*(C :!= 0) + 16*(C :> 0) + 32*(C :<= 0))
        st_matrix("out_cmin", colmin(C))
        st_matrix("out_cmax", colmax(C))
        st_matrix("out_rmin", rowmin(C))
        st_matrix("out_rmax", rowmax(C))
    }}
    if (cols(cs) > 0) {{
        st_matrix("out_cs", cs)
        st_matrix("out_qcs", qcs)
        st_matrix("out_mn", mn)
        st_matrix("out_qmn", qmn)
    }}
    if (rows(rs) > 0) {{
        st_matrix("out_rs", rs)
        st_matrix("out_qrs", qrs)
    }}
    if (rows(A) > 0 & cols(A) > 0) {{
        real colvector w_a, v_k, v_k2, av
        real rowvector ma
        w_a = (1::rows(A)) :* 0.25 :+ 0.5
        ma = mean(A)
        st_matrix("out_cr", cross(A, A))
        st_matrix("out_crw", cross(A, w_a, A))
        st_matrix("out_crc", cross(A, 1, A, 1))
        st_matrix("out_crdev", crossdev(A, ma, w_a, A, ma))
        st_matrix("out_qcr", quadcross(A, A))
        st_numscalar("out_sym", issymmetric(cross(A, A)))
        // Bitwise identities 1..4
        v_k = (1::cols(A)) :* 0.125 :- 0.5
        v_k2 = (1::cols(A)) :* (-0.375) :+ 1.25
        av = A * v_k
        st_numscalar("out_id1a", av[1])
        st_numscalar("out_id1b", A[1, .] * v_k)
        st_numscalar("out_id2a", v_k' * v_k2)
        st_numscalar("out_id2b", cross(v_k, v_k2))
        st_numscalar("out_id3a", sum(v_k))
        st_numscalar("out_id3b", colsum(v_k))
        st_numscalar("out_id4a", ma[1])
        st_numscalar("out_id4b", mean(A[., 1]))
    }}
    st_numscalar("out_cr_sc", cross(2.5, 3.0, 4.0))
    st_numscalar("out_sum", sum(C))
    st_numscalar("out_qsum", quadsum(C))
    st_numscalar("out_min", min(C))
    st_numscalar("out_max", max(C))
    S2 = (4, 1 \ 1, 3)
    S3 = (5, 1, 0.5 \ 1, 4, 0.25 \ 0.5, 0.25, 3)
    IV2 = invsym(S2)
    IV3 = invsym(S3)
    CI2 = cholinv(S2)
    st_matrix("out_iv2", IV2)
    st_matrix("out_iv3", IV3)
    st_matrix("out_ci2", CI2)
    st_matrix("out_ci3", cholinv(S3))
    st_matrix("out_tiny_mm2", S2 * IV2)
    st_matrix("out_tiny_mm3", S3 * IV3)
    // Collinear non-integer matrix pivot stability
    {{
        real matrix Zc, Sc, Qc, Rc, Vc
        real rowvector evc
        Zc = (1.1, -0.7 \ 2.3, 1.9 \ -0.5, 3.1 \ 4.2, -2.4 \ 0.9, 0.6)
        Zc = (Zc, 0.7 * Zc[., 1] + 1.3 * Zc[., 2], -0.3 * Zc[., 1] + 2.1 * Zc[., 2])
        Qc = .; Rc = .
        qrd(Zc, Qc, Rc)
        st_matrix("out_col_r", Rc)
        st_matrix("out_col_qrs", qrsolve(Zc, (1 \ 2 \ 3 \ 4 \ 5)))
        Sc = cross(Zc, Zc)
        st_matrix("out_col_iv", invsym(Sc))
        Vc = .; evc = .
        eigensystem(Sc, Vc, evc)
        st_matrix("out_col_ev", Re(evc))
    }}
    pr = polyroots({p_deg2})
    st_numscalar("out_pr_c", cols(pr))
    if (cols(pr) > 0) {{
        st_matrix("out_pr_re", Re(pr))
        st_matrix("out_pr_im", Im(pr))
    }}
    else {{
        st_matrix("out_pr_re", (0))
        st_matrix("out_pr_im", (0))
    }}
    Q = .; R = .
    qrd(S3, Q, R)
    st_matrix("out_qr_r", R)
    st_matrix("out_qr_x", qrsolve(S3, (1 \ 2 \ 3)))
}}
f_linalg()
G_EMPTY = J(0, 3, .) * J(3, 0, .)
st_numscalar("out_er", rows(G_EMPTY))
st_numscalar("out_ec", cols(G_EMPTY))
st_strscalar("out_rng", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            let mut scalar_keys = vec![
                scalar_key::scalar("fuzz_rc"),
                scalar_key::scalar("out_pr"),
                scalar_key::scalar("out_pc"),
                scalar_key::scalar("out_sum"),
                scalar_key::scalar("out_qsum"),
                scalar_key::scalar("out_min"),
                scalar_key::scalar("out_max"),
                scalar_key::scalar("out_cr_sc"),
                scalar_key::scalar("out_pr_c"),
                scalar_key::scalar("out_er"),
                scalar_key::scalar("out_ec"),
                scalar_key::scalar("out_rng"),
            ];
            if n > 0 && k > 0 {
                scalar_keys.extend([
                    scalar_key::scalar("out_sym"),
                    scalar_key::scalar("out_id1a"),
                    scalar_key::scalar("out_id1b"),
                    scalar_key::scalar("out_id2a"),
                    scalar_key::scalar("out_id2b"),
                    scalar_key::scalar("out_id3a"),
                    scalar_key::scalar("out_id3b"),
                    scalar_key::scalar("out_id4a"),
                    scalar_key::scalar("out_id4b"),
                ]);
            }
            let mut matrix_keys: Vec<String> = vec![
                "out_iv2".into(),
                "out_iv3".into(),
                "out_ci2".into(),
                "out_ci3".into(),
                "out_tiny_mm2".into(),
                "out_tiny_mm3".into(),
                "out_col_r".into(),
                "out_col_qrs".into(),
                "out_col_iv".into(),
                "out_col_ev".into(),
                "out_pr_re".into(),
                "out_pr_im".into(),
                "out_qr_r".into(),
                "out_qr_x".into(),
            ];
            if n > 0 && m > 0 {
                matrix_keys.extend([
                    "out_p".into(),
                    "out_t".into(),
                    "out_c".into(),
                    "out_neg".into(),
                    "out_abs".into(),
                    "out_sqrt".into(),
                    "out_div".into(),
                    "out_cmp".into(),
                    "out_cmin".into(),
                    "out_cmax".into(),
                    "out_rmin".into(),
                    "out_rmax".into(),
                ]);
            }
            if m > 0 {
                matrix_keys.extend([
                    "out_cs".into(),
                    "out_qcs".into(),
                    "out_mn".into(),
                    "out_qmn".into(),
                ]);
            }
            if n > 0 {
                matrix_keys.extend(["out_rs".into(), "out_qrs".into()]);
            }
            if n > 0 && k > 0 {
                matrix_keys.extend([
                    "out_cr".into(),
                    "out_crw".into(),
                    "out_crc".into(),
                    "out_crdev".into(),
                    "out_qcr".into(),
                ]);
            }
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys,
                matrix_keys,
                baseline_compatible: true,
                live_stata_compatible: n * m <= 100 && n * k <= 100 && k * m <= 100,
            }
        }
        MataFuzzCategory::StructsAndStructMatrices => {
            let v1 = fmt_real(rand_real(rng));
            let v2 = fmt_real(rand_real(rng));
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
struct fz_In {{
    real scalar x
    real rowvector v
}}
struct fz_Out {{
    struct fz_In scalar inner
    real scalar tag
}}
real scalar fz_read_vec(struct fz_Out rowvector sp)
{{
    return(sp.tag + sp.inner.x + sum(sp[2].inner.v))
}}
void fz_mut_field(real scalar a)
{{
    a = a * 2 + 3
}}
void fz_struct_run()
{{
    struct fz_Out rowvector arr
    struct fz_Out scalar s1, s2
    arr = fz_Out(3)
    arr[1].tag = {v1}
    arr[1].inner.x = {v2}
    arr[2].inner.v = ({v1}, {v2}, 7)
    arr.tag = arr.tag + 1
    fz_mut_field(arr[1].inner.x)
    s1 = arr[1]
    s2 = arr[1]
    st_numscalar("out_sum", fz_read_vec(arr))
    st_numscalar("out_eq", s1 == s2)
    st_numscalar("out_x1", arr[1].inner.x)
    st_numscalar("out_t1", arr[1].tag)
}}
void fz_empty_struct_err()
{{
    struct fz_Out rowvector empty_s
    real scalar z
    empty_s = fz_Out(0)
    z = empty_s.tag
}}
fz_struct_run()
end
capture mata: fz_empty_struct_err()
scalar fuzz_empty_rc = _rc
mata: st_strscalar("out_rng", rseed())
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("fuzz_empty_rc", 3204)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("fuzz_empty_rc"),
                    scalar_key::scalar("out_sum"),
                    scalar_key::scalar("out_eq"),
                    scalar_key::scalar("out_x1"),
                    scalar_key::scalar("out_t1"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::ClassesFull => {
            let init = (rng.next_u64() % 50) + 1;
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
class fz_Base {{
    private:
        real scalar secret
    protected:
        real scalar prot
    public:
        static real scalar dtor_log
        real scalar pub
        void new()
        void destroy()
        virtual real scalar eval()
        real scalar get_secret()
        void set_all()
}}
void fz_Base::new() {{
    secret = {init}
    prot = 10
    pub = 1
}}
void fz_Base::destroy() {{
    dtor_log = dtor_log * 10 + pub
}}
real scalar fz_Base::eval() return(secret + prot + pub)
real scalar fz_Base::get_secret() return(secret)
void fz_Base::set_all(real scalar s, real scalar p, real scalar u) {{
    secret = s
    prot = p
    pub = u
}}
class fz_Sub extends fz_Base {{
    public:
        virtual real scalar eval()
        real scalar read_prot()
}}
real scalar fz_Sub::eval() return(super.eval() + 100)
real scalar fz_Sub::read_prot() return(prot)

void fz_init_sub(class fz_Sub scalar x)
{{
    x.set_all(7, 8, 4)
}}
real scalar fz_eval_sub(class fz_Sub scalar x) return(x.eval())

real scalar fz_class_run()
{{
    class fz_Base scalar b
    class fz_Sub scalar d
    u = fz_Sub()
    b.dtor_log = 0
    b.set_all(3, 4, 2)
    d.set_all(5, 6, 3)
    fz_init_sub(u)
    st_numscalar("out_b", b.eval())
    st_numscalar("out_d", d.eval())
    st_numscalar("out_u", fz_eval_sub(u))
    st_numscalar("out_prot", d.read_prot())
    return(b.get_secret() + d.get_secret())
}}
G_CL = fz_class_run()
g_chk = fz_Base()
st_numscalar("out_ret", G_CL)
st_numscalar("out_dtor", g_chk.dtor_log)
end
capture mata: g_priv = g_chk.secret
scalar fuzz_priv_rc = _rc
mata: st_strscalar("out_rng", rseed())
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("fuzz_priv_rc", 3000)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("fuzz_priv_rc"),
                    scalar_key::scalar("out_b"),
                    scalar_key::scalar("out_d"),
                    scalar_key::scalar("out_u"),
                    scalar_key::scalar("out_prot"),
                    scalar_key::scalar("out_ret"),
                    scalar_key::scalar("out_dtor"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                // Pre-existing Rustata destroys locals FIFO (`234`) while Stata destroys LIFO (`432`).
                live_stata_compatible: false,
            }
        }
        MataFuzzCategory::Pointers => {
            let v1 = fmt_real(rand_real(rng));
            let v2 = fmt_real(rand_real(rng));
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
struct fz_P {{
    real scalar val
}}
real scalar fz_double(real scalar x) return(x * 2 + 1)
pointer(real scalar) scalar fz_escape(real scalar a)
{{
    real scalar loc
    loc = a + 5
    return(&loc)
}}
void fz_ptr_member_eq(struct fz_P scalar s, real scalar a, pointer(real scalar) scalar q)
{{
    transmorphic pa
    st_numscalar("out_peq", (&a) == q)
    pa = asarray_create("pointer", 1)
    asarray(pa, &(s.val), 77)
    st_numscalar("out_paa", asarray_contains(pa, &a))
}}
void fz_ptr_run()
{{
    real scalar x
    pointer(real scalar) scalar px, pe, pq
    struct fz_P scalar s
    pointer(struct fz_P scalar) scalar ps
    pointer(function) scalar fp
    x = {v1}
    px = &x
    *px = *px + {v2}
    s.val = 10
    ps = &s
    ps->val = ps->val + x
    pq = &(s.val)
    fz_ptr_member_eq(s, s.val, pq)
    fp = &fz_double()
    pe = fz_escape(x)
    st_numscalar("out_x", x)
    st_numscalar("out_s", s.val)
    st_numscalar("out_fp", (*fp)(s.val))
    st_numscalar("out_esc", *pe)
}}
void fz_null_err()
{{
    pointer(real scalar) scalar p
    real scalar z
    p = NULL
    z = *p
}}
fz_ptr_run()
fz_gx = 11
fz_gy = 22
fz_pa = asarray_create("pointer", 1)
asarray(fz_pa, &fz_gx, 101)
asarray(fz_pa, &fz_gy, 202)
end
capture mata: fz_null_err()
scalar fuzz_null_rc = _rc
mata: st_strscalar("out_rng", rseed())
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("fuzz_null_rc", 3010)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("fuzz_null_rc"),
                    scalar_key::scalar("out_x"),
                    scalar_key::scalar("out_s"),
                    scalar_key::scalar("out_peq"),
                    scalar_key::scalar("out_paa"),
                    scalar_key::scalar("out_fp"),
                    scalar_key::scalar("out_esc"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::Aliasing => {
            let v1 = fmt_real(rand_real(rng));
            let v2 = fmt_real(rand_real(rng));
            let test_member_alias_fix = (idx / MataFuzzCategory::ALL.len()) % 2 == 1;
            let script = if test_member_alias_fix {
                format!(
                    r#"clear all
set seed {seed_num}
mata:
struct fz_Al {{
    real scalar a
    real scalar b
    real rowvector v
}}
struct fz_AlOuter {{
    struct fz_Al scalar inner
    real scalar n
}}
struct fz_AlNode {{
    real scalar x
    struct fz_AlNode matrix nxt
}}
class fz_AlLeaf {{
    public:
        real scalar x
        struct fz_Al scalar bx
        real scalar step()
        real scalar go_idx()
}}
class fz_AlWrap {{
    public:
        class fz_AlLeaf scalar b
}}
void fz_reset_wrap_typed(class fz_AlWrap scalar w)
{{
    w = fz_AlWrap()
    w.b.bx.a = 5
}}
real scalar fz_AlLeaf::step(real scalar d)
{{
    x = x + d
    return(x)
}}
real scalar fz_AlLeaf::go_idx(transmorphic w, real scalar y)
{{
    fz_reset_wrap_typed(w)
    bx = fz_Al()
    bx.a = 11
    return(y)
}}
real scalar fz_k_deref(real rowvector rv)
{{
    rv = ({v1} + 9, {v2} + 10)
    return(1)
}}
void fz_deref_fast()
{{
    real rowvector dv
    pointer scalar p, q
    dv = ({v1} + 3, {v2} + 4); p = &dv
    st_numscalar("out_r6_deref_val", (*p)[fz_k_deref(dv)])
    dv = ({v1} + 3, {v2} + 4); p = &dv; q = &((*p)[fz_k_deref(dv)])
    st_numscalar("out_r6_deref_addr", *q)
}}
void fz_nop_r7()
{{
}}
real scalar fz_reset_leaf_arr(class fz_AlLeaf rowvector la)
{{
    la[2] = fz_AlLeaf()
    la[2].x = 5
    return(100)
}}
real scalar fz_clear_wrap(class fz_AlWrap scalar w)
{{
    class fz_AlWrap scalar nw
    nw.b.x = 5
    w = nw
    return(33)
}}
real scalar fz_inner_p01(struct fz_AlOuter scalar o, real scalar y)
{{
    o = fz_AlOuter()
    o.inner.a = 5
    y = 33
    return(y)
}}
real scalar fz_outer_p01(struct fz_Al scalar v, real scalar w)
{{
    return(100 * v.a + w)
}}
real scalar fz_g_p11(real scalar a, struct fz_Al scalar b)
{{
    b = fz_Al()
    b.a = 5
    a = 9
    return(1)
}}
real scalar fz_put_p11(real scalar v, real scalar dummy)
{{
    return(v)
}}
real scalar fz_pair(real scalar x, real scalar y)
{{
    x = x + 10
    y = y * 3
    return(x + y)
}}
real scalar fz_mut_ret(real scalar x)
{{
    x = x + 7
    return(x * 2)
}}
void fz_bump_b(struct fz_Al scalar s)
{{
    s.b = s.b + 1
}}
void fz_nested_step(struct fz_AlOuter scalar o, real scalar t)
{{
    fz_bump_b(o.inner)
    t = t + 5
}}
void fz_ov_mut(struct fz_Al scalar s, real scalar y)
{{
    s.b = 5
    y = 77
}}
void fz_ov_rev(real scalar y, struct fz_Al scalar s)
{{
    s.b = 5
    y = 77
}}
real scalar fz_triple_det(struct fz_AlOuter scalar o, struct fz_Al scalar s, real scalar y)
{{
    o = fz_AlOuter()
    s.a = 5
    y = 77
    return(s.a)
}}
void fz_replace_2x3(struct fz_Al matrix arr, real scalar y)
{{
    arr = fz_Al(2, 3)
    arr[1, 3].a = 13
    arr[2, 1].a = 21
    y = 77
}}
real scalar fz_reset_al(struct fz_Al scalar b)
{{
    b = fz_Al()
    b.a = 5
    return(1)
}}
real scalar fz_idx_det(struct fz_Al scalar b, real scalar y)
{{
    y[fz_reset_al(b)] = 77
    return(y)
}}
real scalar fz_subm_det(struct fz_Al scalar b, real scalar y)
{{
    y[|1, fz_reset_al(b)|] = 77
    return(y)
}}
void fz_put_pend(real scalar v, real scalar i, real scalar w)
{{
    v = 77
    w = w + 1
}}
real scalar fz_pend_param(struct fz_Al scalar b, real scalar y)
{{
    fz_put_pend(y, fz_reset_al(b), y)
    return(y)
}}
void fz_shrink_1x1(struct fz_Al matrix arr, real scalar y)
{{
    arr = fz_Al(1, 1)
    arr[1, 1].a = 11
    y = 77
}}
void fz_r11_store(real scalar x, pointer scalar p)
{{
    p = &x
}}
void fz_r11_fwd(real scalar x, pointer scalar p)
{{
    fz_r11_store(x, p)
}}
void fz_r11_nest(struct fz_Al scalar b, pointer scalar p)
{{
    p = &(b.a)
}}
void fz_alias_run()
{{
    real scalar x, r1, r2, r3, r5, r_tri, idx_i
    struct fz_Al scalar s
    struct fz_AlOuter scalar o
    struct fz_Al matrix arr
    struct fz_AlNode scalar n1, n2, n3, ntmp
    class fz_AlWrap scalar w
    class fz_AlLeaf rowvector larr
    pointer scalar p, r11p, r11q, r11r
    pointer(struct fz_Al) scalar r11p1
    x = {v1}
    r1 = fz_pair(x, x)
    st_numscalar("out_r1", r1)
    st_numscalar("out_x1", x)

    x = {v2}
    r2 = fz_pair(x = x + 1, x)
    st_numscalar("out_r2", r2)
    st_numscalar("out_x2", x)

    x = {v1}
    r3 = fz_pair(x, fz_mut_ret(x))
    st_numscalar("out_r3", r3)
    st_numscalar("out_x3", x)

    // Equivalent spellings s.a vs s[1,1].a + nested helper + overlapping siblings both orders + triple detach
    s.a = {v2}
    r5 = fz_pair(s.a, s[1, 1].a)
    st_numscalar("out_r5", r5)
    st_numscalar("out_sa5", s.a)

    o = fz_AlOuter()
    o.inner.a = {v1} + 8
    o.inner.b = {v2}
    fz_nested_step(o, o.inner.a)
    st_numscalar("out_r6_step_a", o.inner.a)
    st_numscalar("out_r6_step_b", o.inner.b)
    fz_ov_mut(o.inner, o.inner.a)
    st_numscalar("out_r6_ov1_a", o.inner.a)
    st_numscalar("out_r6_ov1_b", o.inner.b)
    fz_ov_rev(o.inner.a, o.inner)
    st_numscalar("out_r6", o.inner.b)
    st_numscalar("out_r6_ov2_a", o.inner.a)
    r_tri = fz_triple_det(o, o.inner, o.inner.a)

    arr = fz_Al(2, 2)
    fz_replace_2x3(arr, arr[2, 1].a)
    st_numscalar("out_r4", arr[1, 3].a)
    st_numscalar("out_sa4", arr[2, 1].a)

    arr = fz_Al(1, 2)
    fz_shrink_1x1(arr, arr[2].a)
    st_numscalar("out_al_arr", arr[1, 1].a)
    s = fz_Al(); s.a = 7
    st_numscalar("out_al_idx", fz_idx_det(s, s.a))
    st_numscalar("out_al_idx_bx", s.a)
    s = fz_Al(); s.a = 7
    st_numscalar("out_al_subm", fz_subm_det(s, s.a))
    s = fz_Al(); s.a = 7
    st_numscalar("out_al_pend", fz_pend_param(s, s.a))
    st_numscalar("out_al_pend_bx", s.a)

    // Round 5: pending ancestor + exact match + overlapping swap + method receiver detach + single-eval &()
    o = fz_AlOuter(); o.inner.a = 7
    st_numscalar("out_r5_p01", fz_outer_p01(o.inner, fz_inner_p01(o, o.inner.a)))
    st_numscalar("out_r5_p01_obx", o.inner.a)
    s = fz_Al(); s.a = 7
    st_numscalar("out_r5_p11", fz_put_p11(s.a, fz_g_p11(s.a, s)))
    st_numscalar("out_r5_p11_bx", s.a)
    n3 = fz_AlNode(); n3.x = 12
    n2 = fz_AlNode(); n2.x = 9; n2.nxt = n3
    n1 = fz_AlNode(); n1.x = 7; n1.nxt = n2
    swap(n1, n1.nxt)
    st_numscalar("out_r5_swap_px", n1.x)
    ntmp = n1.nxt
    st_numscalar("out_r5_swap_cx", ntmp.x)
    w.b.x = 7
    st_numscalar("out_r5_meth_ret", w.b.step(fz_clear_wrap(w)))
    st_numscalar("out_r5_meth_wx", w.b.x)
    arr = fz_Al(1, 2)
    arr[1].v = (10, 11)
    arr[2].v = (20, 21)
    idx_i = 1
    p = &(arr[idx_i++].v[1])
    st_numscalar("out_r5_addr_i", idx_i)
    st_numscalar("out_r5_addr_v", *p)
    st_numscalar("out_r5_rng", cols(0.4 .. 1.4))
    // Round 6: indexed method receiver detach, class-local-free Fast deref subscript, (-0.7)..0.3
    w = fz_AlWrap(); w.b.bx.a = {v1} + 7
    st_numscalar("out_r6_idx_recv", w.b[1].go_idx(w, w.b.bx.a))
    fz_deref_fast()
    st_numscalar("out_r6_rng_opp", cols((-0.7) .. 0.3))
    // Round 7: exact element overwrite keeps receiver attached + Unicode Final_Sigma
    larr = fz_AlLeaf(1, 2)
    larr[2].x = 7
    st_numscalar("out_r7_elem_ret", larr[2].step(fz_reset_leaf_arr(larr)))
    st_numscalar("out_r7_elem_x", larr[2].x)
    st_numscalar("out_r7_u1", ustrlower("ΑΣ" + uchar(8217) + "Α") == ("ασ" + uchar(8217) + "α"))
    st_numscalar("out_r7_u2", ustrlower("Α" + uchar(183) + "Σ") == ("α" + uchar(183) + "ς"))
    st_numscalar("out_r7_u3", ustrlower("ΑΣ" + uchar(173) + "Α") == ("ασ" + uchar(173) + "α"))
    // Round 11: escaped member pointer detachment across container replacement (`forward` + nested)
    s = fz_Al(); s.a = 7
    fz_r11_fwd(s.a, r11p)
    s = fz_Al(); s.a = 5
    st_numscalar("out_r11_fwd_p", *r11p)
    *r11p = 19
    st_numscalar("out_r11_fwd_bx", s.a)
    o = fz_AlOuter(); o.inner.a = 7
    r11p1 = &(o.inner)
    fz_r11_nest(o.inner, r11q)
    o = fz_AlOuter(); o.inner.a = 5
    *r11q = 23
    st_numscalar("out_r11_nest_p", *r11q)
    st_numscalar("out_r11_nest_p1x", r11p1->a)
    r11r = &(r11p1->a)
    st_numscalar("out_r11_nest_eq", r11q == r11r)

    st_numscalar("out_x6", r_tri)

    {{
        real matrix MA, MB, MC, MD
        MA = J(5, 7, 1.5)
        MB = MA
        MB[2, 3] = .a
        st_numscalar("out_cow1", sum(MA))
        st_numscalar("out_cow2", missing(MB))
        MB[2, 3] = 3.25
        st_numscalar("out_cow3", missing(MB))
        st_numscalar("out_cow4", sum(MB))
        MC = ((MA :+ 2.0) :* 3.0) :- 1.0
        st_numscalar("out_cow5", sum(MC))
        st_addobs(4)
        (void) st_addvar("double", ("fa_x", "fa_y"))
        st_store(., ("fa_x", "fa_y"), (1, 2 \ 3, 4 \ 5, 6 \ 7, 8))
        MD = st_data(., ("fa_x", "fa_y"))
        st_numscalar("out_std1", sum(MD))
        st_store(2, "fa_y", .b)
        MD = st_data(., ("fa_x", "fa_y"))
        st_numscalar("out_std2", missing(MD))
        st_numscalar("out_std3", sum(MD))
    }}
}}
fz_alias_run()
st_strscalar("out_rng", rseed())
end
capture mata: (void)(fz_nop_r7() & 1)
scalar out_r7_and_rc = _rc
capture mata: (void)(1 | fz_nop_r7())
scalar out_r7_or_rc = _rc
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
                )
            } else {
                format!(
                    r#"clear all
set seed {seed_num}
mata:
struct fz_Al {{
    real scalar a
    real scalar b
}}
class fz_AlLeafE {{
    public:
        real scalar x
        real scalar step()
}}
real scalar fz_AlLeafE::step(real scalar d)
{{
    x = x + d
    return(x)
}}
real scalar fz_reset_leaf_e(class fz_AlLeafE rowvector la)
{{
    la[2] = fz_AlLeafE()
    la[2].x = 5
    return(100)
}}
void fz_elem_recv_e()
{{
    class fz_AlLeafE rowvector larr
    larr = fz_AlLeafE(1, 2)
    larr[2].x = 7
    st_numscalar("out_r7_elem_ret", larr[2].step(fz_reset_leaf_e(larr)))
    st_numscalar("out_r7_elem_x", larr[2].x)
}}
void fz_nop_r7()
{{
}}
real scalar fz_r7_and_fn()
{{
    return(fz_nop_r7() & 1)
}}
real scalar fz_r7_or_fn()
{{
    return(1 | fz_nop_r7())
}}
real scalar fz_pair(real scalar x, real scalar y)
{{
    x = x + 10
    y = y * 3
    return(x + y)
}}
real scalar fz_mut_ret(real scalar x)
{{
    x = x + 7
    return(x * 2)
}}
real scalar fz_struct_pair(struct fz_Al scalar s, real scalar f)
{{
    s.a = s.a + 5
    f = f * 2
    return(s.a + f)
}}
real scalar fz_ptr_alias(real scalar x, pointer(real scalar) scalar p)
{{
    x = x + 11
    *p = *p * 2
    return(x + *p)
}}
void fz_alias_run()
{{
    real scalar x, r1, r2, r3, r4, r6
    struct fz_Al scalar s
    x = {v1}
    r1 = fz_pair(x, x)
    st_numscalar("out_r1", r1)
    st_numscalar("out_x1", x)

    x = {v2}
    r2 = fz_pair(x = x + 1, x)
    st_numscalar("out_r2", r2)
    st_numscalar("out_x2", x)

    x = {v1}
    r3 = fz_pair(x, fz_mut_ret(x))
    st_numscalar("out_r3", r3)
    st_numscalar("out_x3", x)

    s.a = {v1}; s.b = {v2}
    r4 = fz_struct_pair(s, s.b)
    st_numscalar("out_r4", r4)
    st_numscalar("out_sa4", s.a + s.b)

    st_numscalar("out_r5", 0)
    st_numscalar("out_sa5", 0)

    x = {v1}
    r6 = fz_ptr_alias(x, &x)
    st_numscalar("out_r6", r6)
    st_numscalar("out_x6", x)
    st_numscalar("out_al_arr", 0)
    st_numscalar("out_al_idx", 0)
    st_numscalar("out_al_idx_bx", 0)
    st_numscalar("out_al_subm", 0)
    st_numscalar("out_al_pend", 0)
    st_numscalar("out_al_pend_bx", 0)
    st_numscalar("out_r5_p01", 0)
    st_numscalar("out_r5_p01_obx", 0)
    st_numscalar("out_r5_p11", 0)
    st_numscalar("out_r5_p11_bx", 0)
    st_numscalar("out_r5_swap_px", 0)
    st_numscalar("out_r5_swap_cx", 0)
    st_numscalar("out_r5_meth_ret", 0)
    st_numscalar("out_r5_meth_wx", 0)
    st_numscalar("out_r5_addr_i", 0)
    st_numscalar("out_r5_addr_v", 0)
    st_numscalar("out_r5_rng", 0)
    st_numscalar("out_r6_step_a", 0)
    st_numscalar("out_r6_step_b", 0)
    st_numscalar("out_r6_ov1_a", 0)
    st_numscalar("out_r6_ov1_b", 0)
    st_numscalar("out_r6_ov2_a", 0)
    st_numscalar("out_r6_idx_recv", 0)
    st_numscalar("out_r6_deref_val", 0)
    st_numscalar("out_r6_deref_addr", 0)
    st_numscalar("out_r6_rng_opp", 0)
    fz_elem_recv_e()
    st_numscalar("out_r7_u1", ustrlower("ΑΣ" + uchar(8217) + "Α") == ("ασ" + uchar(8217) + "α"))
    st_numscalar("out_r7_u2", ustrlower("Α" + uchar(183) + "Σ") == ("α" + uchar(183) + "ς"))
    st_numscalar("out_r7_u3", ustrlower("ΑΣ" + uchar(173) + "Α") == ("ασ" + uchar(173) + "α"))

    // T01 CoW aliasing, Arc::get_mut in-place ops, set_real MissingState transitions, st_data()
    {{
        real matrix MA, MB, MC, MD
        MA = J(5, 7, 1.5)
        MB = MA
        MB[2, 3] = .a
        st_numscalar("out_cow1", sum(MA))
        st_numscalar("out_cow2", missing(MB))
        MB[2, 3] = 3.25
        st_numscalar("out_cow3", missing(MB))
        st_numscalar("out_cow4", sum(MB))
        MC = ((MA :+ 2.0) :* 3.0) :- 1.0
        st_numscalar("out_cow5", sum(MC))
        st_addobs(4)
        (void) st_addvar("double", ("fa_x", "fa_y"))
        st_store(., ("fa_x", "fa_y"), (1, 2 \ 3, 4 \ 5, 6 \ 7, 8))
        MD = st_data(., ("fa_x", "fa_y"))
        st_numscalar("out_std1", sum(MD))
        st_store(2, "fa_y", .b)
        MD = st_data(., ("fa_x", "fa_y"))
        st_numscalar("out_std2", missing(MD))
        st_numscalar("out_std3", sum(MD))
    }}
}}
fz_alias_run()
st_strscalar("out_rng", rseed())
end
capture mata: (void) fz_r7_and_fn()
scalar out_r7_and_rc = _rc
capture mata: (void) fz_r7_or_fn()
scalar out_r7_or_rc = _rc
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
                )
            };
            let mut scalar_keys = vec![
                scalar_key::scalar("fuzz_rc"),
                scalar_key::scalar("out_r1"),
                scalar_key::scalar("out_x1"),
                scalar_key::scalar("out_r2"),
                scalar_key::scalar("out_x2"),
                scalar_key::scalar("out_r3"),
                scalar_key::scalar("out_x3"),
                scalar_key::scalar("out_r4"),
                scalar_key::scalar("out_sa4"),
                scalar_key::scalar("out_r5"),
                scalar_key::scalar("out_sa5"),
                scalar_key::scalar("out_r6"),
                scalar_key::scalar("out_x6"),
                scalar_key::scalar("out_al_arr"),
                scalar_key::scalar("out_al_idx"),
                scalar_key::scalar("out_al_idx_bx"),
                scalar_key::scalar("out_al_subm"),
                scalar_key::scalar("out_al_pend"),
                scalar_key::scalar("out_al_pend_bx"),
                scalar_key::scalar("out_r5_p01"),
                scalar_key::scalar("out_r5_p01_obx"),
                scalar_key::scalar("out_r5_p11"),
                scalar_key::scalar("out_r5_p11_bx"),
                scalar_key::scalar("out_r5_swap_px"),
                scalar_key::scalar("out_r5_swap_cx"),
                scalar_key::scalar("out_r5_meth_ret"),
                scalar_key::scalar("out_r5_meth_wx"),
                scalar_key::scalar("out_r5_addr_i"),
                scalar_key::scalar("out_r5_addr_v"),
                scalar_key::scalar("out_r5_rng"),
                scalar_key::scalar("out_r6_step_a"),
                scalar_key::scalar("out_r6_step_b"),
                scalar_key::scalar("out_r6_ov1_a"),
                scalar_key::scalar("out_r6_ov1_b"),
                scalar_key::scalar("out_r6_ov2_a"),
                scalar_key::scalar("out_r6_idx_recv"),
                scalar_key::scalar("out_r6_deref_val"),
                scalar_key::scalar("out_r6_deref_addr"),
                scalar_key::scalar("out_r6_rng_opp"),
                scalar_key::scalar("out_r7_elem_ret"),
                scalar_key::scalar("out_r7_elem_x"),
                scalar_key::scalar("out_r7_u1"),
                scalar_key::scalar("out_r7_u2"),
                scalar_key::scalar("out_r7_u3"),
                scalar_key::scalar("out_r7_and_rc"),
                scalar_key::scalar("out_r7_or_rc"),
                scalar_key::scalar("out_cow1"),
                scalar_key::scalar("out_cow2"),
                scalar_key::scalar("out_cow3"),
                scalar_key::scalar("out_cow4"),
                scalar_key::scalar("out_cow5"),
                scalar_key::scalar("out_std1"),
                scalar_key::scalar("out_std2"),
                scalar_key::scalar("out_std3"),
                scalar_key::scalar("out_rng"),
            ];
            if test_member_alias_fix {
                scalar_keys.extend([
                    scalar_key::scalar("out_r11_fwd_p"),
                    scalar_key::scalar("out_r11_fwd_bx"),
                    scalar_key::scalar("out_r11_nest_p"),
                    scalar_key::scalar("out_r11_nest_p1x"),
                    scalar_key::scalar("out_r11_nest_eq"),
                ]);
            }
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("out_r7_and_rc", 3204), ("out_r7_or_rc", 3204)],
                scalar_keys,
                matrix_keys: vec![],
                // Even occurrences stay bit-identical to pre-T00 frozen baseline AND live Stata 19.5;
                // odd occurrences exercise M1 F1 overlapping/nested/equivalent member-arg aliasing
                // & triple container-replacement detachment against live StataNow/SE 19.5.
                baseline_compatible: !test_member_alias_fix,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::IsFleeting => {
            let v = fmt_real(rand_real(rng));
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
struct fz_Fl {{
    real rowvector M
}}
real scalar fz_check_fl(transmorphic x) return(isfleeting(x))
void fz_fl_run()
{{
    real rowvector A
    struct fz_Fl scalar s
    A = (1, 2, {v})
    s.M = (3, 4, {v})
    st_numscalar("out_loc", isfleeting(A))
    st_numscalar("out_mem", isfleeting(s.M))
    st_numscalar("out_tmp", isfleeting(A + s.M))
    st_numscalar("out_lit", isfleeting((1, 2)))
    st_numscalar("out_floc", fz_check_fl(A))
    st_numscalar("out_fmem", fz_check_fl(s.M))
    st_numscalar("out_ftmp", fz_check_fl(A + s.M))
    st_numscalar("out_fasgn", fz_check_fl(A = A :+ 1))
}}
fz_fl_run()
st_strscalar("out_rng", rseed())
end
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_loc"),
                    scalar_key::scalar("out_mem"),
                    scalar_key::scalar("out_tmp"),
                    scalar_key::scalar("out_lit"),
                    scalar_key::scalar("out_floc"),
                    scalar_key::scalar("out_fmem"),
                    scalar_key::scalar("out_ftmp"),
                    scalar_key::scalar("out_fasgn"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                // Pre-existing Rustata `isfleeting()` checks syntactic lvalue directly rather than caller-temp flag.
                live_stata_compatible: false,
            }
        }
        MataFuzzCategory::UnsetLocals => {
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
transmorphic fz_unset_ret()
{{
    st_numscalar("out_r", rows(u))
    st_numscalar("out_c", cols(u))
    st_numscalar("out_len", length(u))
    st_strscalar("out_el", eltype(u))
    return(u)
}}
G_U = fz_unset_ret()
st_numscalar("out_gr", rows(G_U))
st_numscalar("out_gc", cols(G_U))
st_strscalar("out_rng", rseed())
end
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_r"),
                    scalar_key::scalar("out_c"),
                    scalar_key::scalar("out_len"),
                    scalar_key::scalar("out_el"),
                    scalar_key::scalar("out_gr"),
                    scalar_key::scalar("out_gc"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::SideEffectSubscripts => {
            // Note: `A[|1, shrink(A)|]` exercises Divergence 2 fixed in T00a (so pre-T00a
            // `$BASELINE_CLI` had the pre-fix bug on submatrix shrinkage; Ast/Fast/Ref/Opt and
            // live Stata 19.5 all agree 100%).
            let v1 = fmt_real(rand_real(rng));
            let v2 = fmt_real(rand_real(rng));
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
struct fz_SE {{
    real scalar n
}}
real scalar fz_shrink2(real rowvector X)
{{
    X = ({v1}, {v2})
    return(2)
}}
real scalar fz_shrink2_dot(real rowvector X)
{{
    X = ({v1}, {v2})
    return(.)
}}
real scalar fz_shrink1_ret3(real rowvector X)
{{
    X = ({v1})
    return(3)
}}
void fz_se_ok()
{{
    real rowvector A, R1, R2, R3, I1
    struct fz_SE rowvector arr
    real scalar i, vp
    A = (10, 20, 30, 40)
    R1 = A[|1, fz_shrink2(A)|]
    st_matrix("out_r1", R1)
    A = (10, 20, 30, 40)
    R2 = A[|1, 1 \ 1, fz_shrink2(A)|]
    st_matrix("out_r2", R2)
    A = (10, 20, 30, 40)
    R3 = A[|1, 1 \ 1, fz_shrink2_dot(A)|]
    st_matrix("out_r3", R3)
    A = (10, 20, 30, 40)
    I1 = A[1, fz_shrink2(A)]
    st_matrix("out_i1", I1)
    arr = fz_SE(3)
    arr[1].n = 10; arr[2].n = 20; arr[3].n = 30
    i = 1
    vp = arr[i++].n++
    st_numscalar("out_i", i)
    st_numscalar("out_vp", vp)
    st_numscalar("out_n1", arr[1].n)
    st_numscalar("out_n2", arr[2].n)
}}
void fz_se_oob_sub()
{{
    real rowvector A, R
    A = (10, 20, 30, 40)
    R = A[|1, fz_shrink1_ret3(A)|]
}}
void fz_se_oob_idx()
{{
    real rowvector A, R
    A = (10, 20, 30, 40)
    R = A[1, fz_shrink1_ret3(A)]
}}
fz_se_ok()
end
capture mata: fz_se_oob_sub()
scalar out_rc_sub = _rc
capture mata: fz_se_oob_idx()
scalar out_rc_idx = _rc
mata: st_strscalar("out_rng", rseed())
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("out_rc_sub", 3301), ("out_rc_idx", 3301)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_i"),
                    scalar_key::scalar("out_vp"),
                    scalar_key::scalar("out_n1"),
                    scalar_key::scalar("out_n2"),
                    scalar_key::scalar("out_rc_sub"),
                    scalar_key::scalar("out_rc_idx"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec![
                    "out_r1".into(),
                    "out_r2".into(),
                    "out_r3".into(),
                    "out_i1".into(),
                ],
                baseline_compatible: false,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::CompoundIndexedExtended => {
            let delta = (rng.next_u64() % 20) + 1;
            let mult = (rng.next_u64() % 50) + 10;
            // Raw Mata source parsed with `ParseOptions::extended()` in-process!
            let script = format!(
                r#"
struct fz_CE {{
    real rowvector M
}}
void fz_ce_run() {{
    real rowvector A, B, C
    struct fz_CE scalar s
    real scalar i, j, k, v1, v2
    A = (10, 20, 30, 40)
    i = 1
    A[i++] += {delta}
    v1 = (A[i++] += i * {mult})
    s.M = (5, 15, 25, 35)
    j = 1
    s.M[j++] += {delta}
    v2 = (s.M[j++] += j * {mult})
    B = (1, 2, 3, 4)
    k = 1
    B[|1, k++ \ 1, 2|] += ({delta}, {mult})
    C = A + s.M + B
    st_numscalar("out_i", i)
    st_numscalar("out_j", j)
    st_numscalar("out_k", k)
    st_numscalar("out_v1", v1)
    st_numscalar("out_v2", v2)
    st_numscalar("out_c1", C[1])
    st_numscalar("out_c2", C[2])
    st_numscalar("out_c3", C[3])
    st_numscalar("out_c4", C[4])
}}
fz_ce_run()
"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![],
                matrix_keys: vec![],
                baseline_compatible: false,
                live_stata_compatible: false,
            }
        }
        MataFuzzCategory::LexicalGotoAndDeclReset => {
            let n_iters = (rng.next_u64() % 7) + 2;
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real rowvector fz_goto_decl()
{{
    real scalar i, acc, skipped, reset_sum
    i = 0
    acc = 0
    skipped = 0
    reset_sum = 0
LOOP_TOP:
    i++
    if (i > {n_iters}) goto LOOP_END
    if (mod(i, 2) == 0) {{
        skipped = skipped + 1
        goto LOOP_TOP
    }}
    acc = acc + i * i
    goto LOOP_TOP
LOOP_END:
    for (i = 1; i <= 3; i++) {{
        real scalar tmp
        reset_sum = reset_sum + missing(tmp)
        tmp = i * 10
    }}
    return((acc, skipped, reset_sum))
}}
G_GD = fz_goto_decl()
st_matrix("out_m", G_GD)
st_strscalar("out_rng", rseed())
end
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![scalar_key::scalar("fuzz_rc"), scalar_key::scalar("out_rng")],
                matrix_keys: vec!["out_m".into()],
                baseline_compatible: true,
                // Exercises Rustata mid-block `Decl` re-reset inside a `for` loop (Stata requires top-of-function decls).
                live_stata_compatible: false,
            }
        }
        MataFuzzCategory::ViewsAndInvalidation => {
            let c1 = (rng.next_u64() % 30) + 1;
            let script = format!(
                r#"clear all
set seed {seed_num}
set obs 5
gen double x = _n * {c1}
gen double y = _n + 0.5
gen double z = cond(_n == 3, .a, _n * 2)
mata:
real matrix fz_view_rw()
{{
    real matrix V, Y, Dfin, Dmiss, Alias, Uniq
    st_view(V, ., ("x", "y"))
    V[2, 1] = V[2, 1] + 100
    Y = V
    // T01: st_data() RealMatrixBuilder MissingState::None vs Any + CoW aliasing + set_real + in-place Arc::get_mut.
    Dfin = st_data(., ("x", "y"))
    Dmiss = st_data(., ("x", "z"))
    Alias = Dfin
    Dfin[1, 1] = .b
    Dfin[1, 1] = 42.5
    Dmiss[3, 2] = 7.5
    Uniq = -(Dfin + Alias)
    Uniq = (!Uniq) :+ (Dmiss :/ 2)
    return(Y + Uniq)
}}
G_VR = fz_view_rw()
st_matrix("out_y", G_VR)
G_V = .
st_view(G_V, ., ("x", "y"))
end
drop y z
capture mata: G_BAD = G_V[1, 1]
scalar out_inval_rc = _rc
mata: st_strscalar("out_rng", rseed())
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("out_inval_rc", 3213)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_inval_rc"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec!["out_y".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::OomRecoverable => {
            let cat_occ = idx / MataFuzzCategory::ALL.len();
            let use_cross = opts.include_cross_oom && (cat_occ % 2 == 1);
            let oom_expr = if use_cross {
                "Z = cross(J(0, 100000000, 0), J(0, 100000000, 0))"
            } else {
                "Z = J(1000000000, 1000000000, 0)"
            };
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
void fz_oom()
{{
    real matrix Z
    {oom_expr}
}}
real scalar fz_after_oom(real scalar a) return(a + 42)
end
capture mata: fz_oom()
scalar out_oom_rc = _rc
mata: st_numscalar("out_after", fz_after_oom(7))
mata: st_strscalar("out_rng", rseed())
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("out_oom_rc", 3900)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_oom_rc"),
                    scalar_key::scalar("out_after"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec![],
                baseline_compatible: !use_cross,
                live_stata_compatible: false, // OOM sizing is machine-memory-dependent on Stata
            }
        }
        MataFuzzCategory::Interruption => {
            let trip = 15 + (rng.next_u64() % 40) as usize;
            let variant = pick(rng, 4);
            let script = match variant {
                0 => format!(
                    "real scalar fz_spin()\n{{\nreal scalar i\ni = 0\nwhile (1) {{\ni++\n}}\nreturn(i)\n}}\nz = fz_spin() // trip={trip}"
                ),
                1 => format!(
                    "real scalar fz_spin()\n{{\nreal scalar i\nfor (i = 1; i > 0; i++) {{\n}}\nreturn(i)\n}}\nz = fz_spin() // trip={trip}"
                ),
                2 => format!(
                    "real scalar fz_spin()\n{{\nreal scalar i\ni = 0\nTOP:\ni++\ngoto TOP\nreturn(i)\n}}\nz = fz_spin() // trip={trip}"
                ),
                _ => format!(
                    "real scalar fz_spin(real scalar n) return(fz_spin(n + 1))\nz = fz_spin(1) // trip={trip}"
                ),
            };
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 1,
                expected_caught_rcs: vec![],
                scalar_keys: vec![],
                matrix_keys: vec![],
                baseline_compatible: false,
                live_stata_compatible: false,
            }
        }
        MataFuzzCategory::RngStateSuccessAndError => {
            let n = 2 + pick(rng, 4);
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real matrix fz_rng_ok(real scalar n)
{{
    real matrix U, N
    real colvector P
    U = runiform(n, 2)
    N = rnormal(n, 2, 0, 1)
    P = jumble((1::n))
    return((U + N)[P, .])
}}
void fz_rng_err()
{{
    real matrix Bad
    Bad = runiform(2, 2) + J(3, 3, 1)
}}
G_R = fz_rng_ok({n})
st_matrix("out_m", G_R)
st_strscalar("out_rng_ok", rseed())
end
capture mata: fz_rng_err()
scalar out_err_rc = _rc
mata: st_strscalar("out_rng_err", rseed())
mata: st_numscalar("out_next_u", runiform(1, 1))
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: cat,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("out_err_rc", 3200)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_err_rc"),
                    scalar_key::scalar("out_rng_ok"),
                    scalar_key::scalar("out_rng_err"),
                    scalar_key::scalar("out_next_u"),
                ],
                matrix_keys: vec!["out_m".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        MataFuzzCategory::StatefulAliasing => gen_stateful_aliasing_case(idx, id, seed_num, rng),
        MataFuzzCategory::FusionLazyTranspose => {
            gen_fusion_lazy_transpose_case(idx, id, seed_num, rng)
        }
        MataFuzzCategory::ParallelLoops => gen_parallel_loops_case(idx, id, seed_num, rng),
    }
}

/// Stateful aliasing, receiver-mutation, escaped-pointer, and evaluation-order fuzzing templates.
fn gen_stateful_aliasing_case(
    idx: usize,
    id: String,
    seed_num: u64,
    rng: &mut SeededRng,
) -> MataFuzzCase {
    let v1 = fmt_real(rand_real(rng));
    let v2 = fmt_real(rand_real(rng));
    let v3 = fmt_real(rand_real(rng));
    let variant = (idx / MataFuzzCategory::ALL.len()) % 7;

    match variant {
        // Variant 0: Indexed/pointer method receiver `arr[k].m(mutate(arr))` + `p->m(mutate(arr))`
        // + nested struct member overwrite vs element overwrite.
        0 => {
            let n = 2 + pick(rng, 3);
            let k = 1 + pick(rng, n);
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
struct fz_SaLeaf {{
    real scalar x, y
}}
class fz_SaNode {{
    public:
        real scalar x
        struct fz_SaLeaf scalar leaf
        real scalar bump()
        real scalar bump_self()
}}
real scalar fz_SaNode::bump(real scalar d)
{{
    x = x + d
    leaf.x = leaf.x + d
    return(x * 10 + leaf.x)
}}
real scalar fz_SaNode::bump_self(class fz_SaNode rowvector arr, real scalar idx, real scalar d)
{{
    arr[idx] = fz_SaNode()
    arr[idx].x = {v2}
    arr[idx].leaf.x = {v3}
    x = x + d
    return(x)
}}
real scalar fz_sa_reset_elem(class fz_SaNode rowvector arr, real scalar idx)
{{
    arr[idx] = fz_SaNode()
    arr[idx].x = {v2}
    arr[idx].leaf.x = {v3}
    return(10)
}}
void fz_sa_v0()
{{
    class fz_SaNode rowvector arr
    pointer(class fz_SaNode scalar) scalar p
    arr = fz_SaNode(1, {n})
    arr[{k}].x = {v1}; arr[{k}].leaf.x = {v1} + 1
    st_numscalar("out_elem_ret", arr[{k}].bump(fz_sa_reset_elem(arr, {k})))
    st_numscalar("out_elem_x", arr[{k}].x)
    st_numscalar("out_elem_lx", arr[{k}].leaf.x)

    arr = fz_SaNode(1, {n})
    arr[{k}].x = {v1}; arr[{k}].leaf.x = {v1} + 1
    p = &(arr[{k}])
    st_numscalar("out_ptr_ret", p->bump(fz_sa_reset_elem(arr, {k})))
    st_numscalar("out_ptr_x", arr[{k}].x)

    arr = fz_SaNode(1, {n})
    arr[{k}].x = {v1}; arr[{k}].leaf.x = {v1} + 1
    st_numscalar("out_self_ret", arr[{k}].bump_self(arr, {k}, 10))
    st_numscalar("out_self_x", arr[{k}].x)
}}
void fz_sa_v0_untyped()
{{
    arr = fz_SaNode(1, {n})
    arr[{k}].x = {v1}; arr[{k}].leaf.x = {v1} + 1
    st_numscalar("out_u_elem_ret", arr[{k}].bump(fz_sa_reset_elem(arr, {k})))
    st_numscalar("out_u_elem_x", arr[{k}].x)

    arr = fz_SaNode(1, {n})
    arr[{k}].x = {v1}; arr[{k}].leaf.x = {v1} + 1
    p = &(arr[{k}])
    st_numscalar("out_u_ptr_ret", p->bump(fz_sa_reset_elem(arr, {k})))
    st_numscalar("out_u_ptr_x", arr[{k}].x)

    arr = fz_SaNode(1, {n})
    arr[{k}].x = {v1}; arr[{k}].leaf.x = {v1} + 1
    st_numscalar("out_u_self_ret", arr[{k}].bump_self(arr, {k}, 10))
    st_numscalar("out_u_self_x", arr[{k}].x)
}}
fz_sa_v0()
fz_sa_v0_untyped()
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::StatefulAliasing,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_elem_ret"),
                    scalar_key::scalar("out_elem_x"),
                    scalar_key::scalar("out_elem_lx"),
                    scalar_key::scalar("out_ptr_ret"),
                    scalar_key::scalar("out_ptr_x"),
                    scalar_key::scalar("out_self_ret"),
                    scalar_key::scalar("out_self_x"),
                    scalar_key::scalar("out_u_elem_ret"),
                    scalar_key::scalar("out_u_elem_x"),
                    scalar_key::scalar("out_u_ptr_ret"),
                    scalar_key::scalar("out_u_ptr_x"),
                    scalar_key::scalar("out_u_self_ret"),
                    scalar_key::scalar("out_u_self_x"),
                ],
                matrix_keys: vec![],
                baseline_compatible: false,
                live_stata_compatible: false,
            }
        }

        // Variant 1: Base-matrix resize/replace during subscript & submatrix evaluation +
        // `(*p)[k(v)]` + `A[|1, shrink(A)|]` + `rowshape(arr, ...)` pointer stability.
        1 => {
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
struct fz_SaCell {{
    real scalar x
}}
real scalar fz_sa_mut_vec(real rowvector v)
{{
    v = ({v2}, {v3}, {v1})
    return(2)
}}
real scalar fz_sa_shrink_mat(real matrix M)
{{
    M = ({v1}, {v2})
    return(2)
}}
void fz_sa_v1()
{{
    real rowvector v
    real matrix M
    pointer(real rowvector) scalar pv
    struct fz_SaCell matrix a
    pointer(real scalar) scalar px
    v = ({v1}, {v2}, {v3})
    pv = &v
    st_numscalar("out_deref_sub", (*pv)[fz_sa_mut_vec(v)])
    M = ({v1}, {v2}, {v3} \ {v3}, {v1}, {v2})
    st_numscalar("out_subm_shrink", M[|1, 1 \ 1, fz_sa_shrink_mat(M)|][1, 2])
    a = fz_SaCell(2, 2)
    a[1, 1].x = 11; a[1, 2].x = 12; a[2, 1].x = 21; a[2, 2].x = 22
    px = &(a[2, 1].x)
    a = rowshape(a, 4)
    st_numscalar("out_rs_pre", *px)
    *px = 99
    st_numscalar("out_rs_21", a[2, 1].x)
    st_numscalar("out_rs_31", a[3, 1].x)
}}
fz_sa_v1()
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::StatefulAliasing,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_deref_sub"),
                    scalar_key::scalar("out_subm_shrink"),
                    scalar_key::scalar("out_rs_pre"),
                    scalar_key::scalar("out_rs_21"),
                    scalar_key::scalar("out_rs_31"),
                ],
                matrix_keys: vec![],
                baseline_compatible: false,
                live_stata_compatible: false,
            }
        }

        // Variant 2: Pass-by-ref aliasing (`f(x, x)`, `J(n, n++, v)`, `A = A + A`, `x + bump(x)`).
        2 => {
            let n0 = 2 + pick(rng, 3);
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real scalar fz_sa_bump(real scalar x)
{{
    x = x + 3
    return(x)
}}
real scalar fz_sa_pair(real scalar a, real scalar b)
{{
    a = a + 5
    return(a * 10 + b)
}}
void fz_sa_v2()
{{
    real scalar x, n, r_expr, r_self
    real matrix A, B, Jm
    x = {v1}
    r_expr = x + fz_sa_bump(x)
    st_numscalar("out_ltr_expr", r_expr)
    st_numscalar("out_ltr_x", x)

    x = {v2}
    st_numscalar("out_pair_same", fz_sa_pair(x, x))
    st_numscalar("out_pair_x", x)

    n = {n0}
    Jm = J(n, n++, {v3})
    st_numscalar("out_j_rows", rows(Jm))
    st_numscalar("out_j_cols", cols(Jm))
    st_numscalar("out_j_n", n)

    A = ({v1}, {v2} \ {v2}, {v3})
    A = A + A
    B = A :* A
    r_self = sum(B)
    st_numscalar("out_self_sum", r_self)
}}
fz_sa_v2()
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::StatefulAliasing,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_ltr_expr"),
                    scalar_key::scalar("out_ltr_x"),
                    scalar_key::scalar("out_pair_same"),
                    scalar_key::scalar("out_pair_x"),
                    scalar_key::scalar("out_j_rows"),
                    scalar_key::scalar("out_j_cols"),
                    scalar_key::scalar("out_j_n"),
                    scalar_key::scalar("out_self_sum"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                // Pre-existing Rustata `80e836e` evaluates `x + f(x)` LHS-before-RHS and passes
                // `J(n, n++, v)` arg0 as `Arg::Slot(n)`, verified against frozen `80e836e` baseline.
                live_stata_compatible: false,
            }
        }

        // Variant 3: `isfleeting()` syntactic lvalue vs rvalue + unset local `rows(u)` +
        // failing `capture` preserving caller by-ref `A = A + B`.
        3 => {
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real scalar fz_sa_rows_unset()
{{
    real scalar n
    n = rows(u)
    return(n + cols(u))
}}
void fz_sa_bad_update(real matrix A)
{{
    real matrix B
    B = J(3, 3, 1)
    A = A + B
}}
void fz_sa_v3()
{{
    real matrix X
    X = ({v1}, {v2})
    st_numscalar("out_fl_loc", isfleeting(X))
    st_numscalar("out_fl_expr", isfleeting(X + X))
    st_numscalar("out_fl_assign", isfleeting(X = X :+ 1))
    st_numscalar("out_unset_rc", fz_sa_rows_unset())
    st_numscalar("out_x_sum", sum(X))
}}
fz_sa_v3()
fz_sa_A = ({v1}, {v2})
end
capture mata: fz_sa_bad_update(fz_sa_A)
scalar fuzz_bad_rc = _rc
mata: st_numscalar("out_a_preserved", sum(fz_sa_A))
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::StatefulAliasing,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("fuzz_bad_rc", 3200)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("fuzz_bad_rc"),
                    scalar_key::scalar("out_fl_loc"),
                    scalar_key::scalar("out_fl_expr"),
                    scalar_key::scalar("out_fl_assign"),
                    scalar_key::scalar("out_unset_rc"),
                    scalar_key::scalar("out_x_sum"),
                    scalar_key::scalar("out_a_preserved"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                // Pre-existing Rustata `isfleeting()` checks syntactic lvalue directly rather than caller-temp flag.
                live_stata_compatible: false,
            }
        }

        // Variant 4: Re-entrant `stata("mata: ...")` redefining functions mid-call.
        4 => {
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real scalar fz_sa_dyn(real scalar x) return(x + 1)
real scalar fz_sa_redef_arg(real scalar x)
{{
    stata("mata: real scalar fz_sa_dyn(real scalar z) return(z + 100)")
    return(x)
}}
real scalar fz_sa_call_redef()
{{
    real scalar a, b
    a = fz_sa_dyn({v1})
    b = fz_sa_dyn(fz_sa_redef_arg({v2}))
    return(a + b + fz_sa_dyn({v3}))
}}
st_numscalar("out_redef", fz_sa_call_redef())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::StatefulAliasing,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_redef"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                live_stata_compatible: false,
            }
        }

        // Variant 5: Untyped class instances (`c = MyClass()`), backward `goto` across `Decl`,
        // and `v[i++] = v[i] + tmp` single-evaluation parity.
        5 => {
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
class fz_SaDrop {{
    public:
        real scalar tag
        void destroy()
}}
void fz_SaDrop::destroy()
{{
    external real rowvector fz_sa_dlog
    fz_sa_dlog = (fz_sa_dlog, tag)
}}
void fz_sa_untyped_destroy()
{{
    a = 1
    b = fz_SaDrop()
    b.tag = 2
    a = fz_SaDrop()
    a.tag = 1
}}
real scalar fz_sa_goto_idx()
{{
    real scalar i, j, acc
    real rowvector v, w
    v = (10, 20, 30)
    w = (1, 2, 3)
    i = 1; j = 1; acc = 0
L_LOOP:
    real scalar tmp
    tmp = i * 2
    v[i++] = v[i] + tmp
    w[j] = w[j] + tmp
    j++
    acc = acc + tmp
    if (i <= 2) goto L_LOOP
    return(sum(v) + sum(w) + acc)
}}
fz_sa_dlog = J(1, 0, .)
fz_sa_untyped_destroy()
st_numscalar("out_dlen", cols(fz_sa_dlog))
st_numscalar("out_d1", fz_sa_dlog[1])
st_numscalar("out_d2", fz_sa_dlog[2])
st_numscalar("out_goto_idx", fz_sa_goto_idx())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::StatefulAliasing,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_dlen"),
                    scalar_key::scalar("out_d1"),
                    scalar_key::scalar("out_d2"),
                    scalar_key::scalar("out_goto_idx"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                live_stata_compatible: false,
            }
        }

        // Variant 6: Escaped member pointers, detached empty-path survival on callee teardown,
        // same-object self-assignment preservation vs. distinct-copy detachment.
        _ => {
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
struct fz_SaBox {{
    real scalar x
    real scalar y
}}
struct fz_SaOuter {{
    struct fz_SaBox scalar b
}}
struct fz_SaBox scalar fz_sa_setf(struct fz_SaBox scalar s, real scalar v)
{{
    s.y = v
    return(s)
}}
struct fz_SaBox scalar fz_sa_copyf(struct fz_SaBox scalar s)
{{
    struct fz_SaBox scalar t
    t = s
    return(t)
}}
struct fz_SaBox rowvector fz_sa_idv(struct fz_SaBox rowvector v)
{{
    return(v)
}}
void fz_sa_rep(real scalar a, struct fz_SaBox scalar s, real scalar k)
{{
    s = fz_SaBox()
    a = k
}}
void fz_sa_v6()
{{
    struct fz_SaBox scalar b, c
    struct fz_SaBox rowvector a
    struct fz_SaOuter scalar o, oc
    pointer scalar p

    b = fz_SaBox(); b.x = {v1}; p = &(b.x); fz_sa_rep(b.x, b, {v3})
    st_numscalar("out_det_p", *p); p = NULL

    b = fz_SaBox(); b.x = {v1}; p = &(b.x); b = fz_sa_setf(b, {v2}); b.x = 90
    st_numscalar("out_same_p", *p); *p = 91; st_numscalar("out_same_bx", b.x); st_numscalar("out_same_by", b.y)

    a = fz_SaBox(1, 3); a[2].x = {v1}; p = &(a[2].x); a = fz_sa_idv(a); a[2].x = 90
    st_numscalar("out_vec_p", *p); *p = 91; st_numscalar("out_vec_ax", a[2].x)

    o = fz_SaOuter(); o.b.x = {v1}; p = &(o.b.x); o.b = o.b; o.b.x = 90
    st_numscalar("out_nest_p", *p); *p = 91; st_numscalar("out_nest_x", o.b.x)

    b = fz_SaBox(); b.x = {v1}; p = &(b.x); b = fz_sa_copyf(b); b.x = 90
    st_numscalar("out_copy_p", *p); *p = 91; st_numscalar("out_copy_bx", b.x)

    b = fz_SaBox(); b.x = {v1}; c = b; p = &(b.x); b = c; b.x = 90
    st_numscalar("out_pre_p", *p); *p = 91; st_numscalar("out_pre_bx", b.x)

    o = fz_SaOuter(); o.b.x = {v1}; p = &(o.b.x); oc = o; o.b = oc.b; o.b.x = 90
    st_numscalar("out_oc_p", *p); *p = 91; st_numscalar("out_oc_x", o.b.x)
}}
fz_sa_v6()
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::StatefulAliasing,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_det_p"),
                    scalar_key::scalar("out_same_p"),
                    scalar_key::scalar("out_same_bx"),
                    scalar_key::scalar("out_same_by"),
                    scalar_key::scalar("out_vec_p"),
                    scalar_key::scalar("out_vec_ax"),
                    scalar_key::scalar("out_nest_p"),
                    scalar_key::scalar("out_nest_x"),
                    scalar_key::scalar("out_copy_p"),
                    scalar_key::scalar("out_copy_bx"),
                    scalar_key::scalar("out_pre_p"),
                    scalar_key::scalar("out_pre_bx"),
                    scalar_key::scalar("out_oc_p"),
                    scalar_key::scalar("out_oc_x"),
                ],
                matrix_keys: vec![],
                baseline_compatible: false,
                live_stata_compatible: true,
            }
        }
    }
}

/// T05 lane-masked fusion & expression-level lazy-transpose fuzzing templates covering
/// `(A op1 B) op2 C`, `C op2 (A op1 B)`, `colsum(X :* Y)`, `J(r,c,v) :<cmp> M`,
/// `mean(J(...) :<cmp> M)`, `select(X, a :<cmp> b)`, `A'*B`, `A*B'`, `A'*B'`, `A' :<op> B`,
/// `rowsum(A')`, `colsum(A')`, `mean(A')`, impure-operand snapshots, and builtin shadowing.
fn gen_fusion_lazy_transpose_case(
    idx: usize,
    id: String,
    seed_num: u64,
    rng: &mut SeededRng,
) -> MataFuzzCase {
    let variant = (idx / MataFuzzCategory::ALL.len()) % 4;
    let allow_missing = rng.next_u64().is_multiple_of(3);
    let r = rand_dim(rng, 17, false).max(1);
    let c = rand_dim(rng, 17, false).max(1);
    let k = rand_dim(rng, 17, false).max(1);

    match variant {
        0 => {
            // Lane-masked ternary chains (including overflow -> mul-by-0, div, cmp) + colsum(X:*Y)
            let a_lit = rand_matrix_lit(rng, r, c, allow_missing);
            let b_lit = rand_matrix_lit(rng, r, c, allow_missing);
            let c_lit = rand_matrix_lit(rng, r, c, allow_missing);
            let op1 = ["+", "-", ":+", ":-", ":*", ":/"][(rng.next_u64() as usize) % 6];
            let op2 =
                [":+", ":-", ":*", ":/", ":<=", ":>", ":==", ":!="][(rng.next_u64() as usize) % 8];
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
void fz_t05_v0() {{
    real matrix A, B, C, Z1, Z2, Z3, H1, H2, H3
    real rowvector cs
    A = {a_lit}
    B = {b_lit}
    C = {c_lit}
    Z1 = (A {op1} B) {op2} C
    Z2 = C {op2} (A {op1} B)
    cs = colsum(A :* B)
    H1 = (6e307, -6e307, -0.0, 1.5 \ 1e308, -1e308, 0.0, -2.5)
    H2 = (6e307, -6e307, -0.0, 2.5 \ 1e308, -1e308, -0.0, 3.5)
    H3 = (0.0, 0.0, 1.0, 2.0 \ 0.0, 0.0, -1.0, 4.0)
    Z3 = (H1 :+ H2) :* H3
    st_matrix("out_z1", Z1)
    st_matrix("out_z2", Z2)
    st_matrix("out_z3", Z3)
    st_matrix("out_cs", cs)
    st_numscalar("out_h_cmp", sum((H1 :+ H2) :<= H3))
    st_numscalar("out_h_div", sum((H1 :+ H2) :/ (H3 :+ 1)))
}}
fz_t05_v0()
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::FusionLazyTranspose,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_h_cmp"),
                    scalar_key::scalar("out_h_div"),
                ],
                matrix_keys: vec![
                    "out_z1".into(),
                    "out_z2".into(),
                    "out_z3".into(),
                    "out_cs".into(),
                ],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        1 => {
            // Lazy-transpose matmul (`A'*B`, `A'*b`, `A*B'`, `A'*B'`), elementwise, and reductions
            let a_lit = rand_matrix_lit(rng, k, r, allow_missing);
            let b_lit = rand_matrix_lit(rng, k, c, allow_missing);
            let d_lit = rand_matrix_lit(rng, c, k, allow_missing);
            let bv_lit = rand_matrix_lit(rng, k, 1, allow_missing);
            let e_lit = rand_matrix_lit(rng, r, k, allow_missing);
            let op_te = [":+", ":-", ":*", ":<=", ":>"][(rng.next_u64() as usize) % 5];
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real scalar fz_t05_mut(real matrix X) {{
    X = J(rows(X), cols(X), 7)
    return(2)
}}
void fz_t05_v1() {{
    real matrix A, B, D, E, M1, M2, M3, M4, Te1, Te2
    real colvector bv, rs
    real rowvector cs, mn
    A = {a_lit}
    B = {b_lit}
    D = {d_lit}
    bv = {bv_lit}
    E = {e_lit}
    M1 = A' * B
    M2 = A' * bv
    M3 = E * D'
    M4 = A' * D'
    Te1 = A' {op_te} E
    Te2 = E {op_te} A'
    rs = rowsum(A')
    cs = colsum(A')
    mn = mean(A')
    st_matrix("out_m1", M1)
    st_matrix("out_m2", M2)
    st_matrix("out_m3", M3)
    st_matrix("out_m4", M4)
    st_matrix("out_te1", Te1)
    st_matrix("out_te2", Te2)
    st_matrix("out_rs", rs)
    st_matrix("out_cs", cs)
    st_matrix("out_mn", mn)
    st_matrix("out_snap", A' * fz_t05_mut(A))
    st_numscalar("out_mut_sum", sum(A))
}}
fz_t05_v1()
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::FusionLazyTranspose,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_mut_sum"),
                ],
                matrix_keys: vec![
                    "out_m1".into(),
                    "out_m2".into(),
                    "out_m3".into(),
                    "out_m4".into(),
                    "out_te1".into(),
                    "out_te2".into(),
                    "out_rs".into(),
                    "out_cs".into(),
                    "out_mn".into(),
                    "out_snap".into(),
                ],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        2 => {
            // Fused `J(r, 1, rowvec) :<cmp> M`, `mean(J(...) :<cmp> M)`, `select(X, a :<cmp> b)`
            let m_lit = rand_matrix_lit(rng, r, c, allow_missing);
            let rv_lit = rand_matrix_lit(rng, 1, c, allow_missing);
            let sc_lit = rand_mata_atom(rng, allow_missing);
            let cmp1 = [":<=", ":<", ":>=", ":>", ":==", ":!="][(rng.next_u64() as usize) % 6];
            let cmp2 = [":<=", ":<", ":>=", ":>", ":==", ":!="][(rng.next_u64() as usize) % 6];
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
void fz_t05_v2() {{
    real matrix M, T1, T2, S1, S2
    real rowvector rv, mn1, mn2, mn3
    real scalar sv
    M = {m_lit}
    rv = {rv_lit}
    sv = {sc_lit}
    T1 = J(rows(M), 1, rv) {cmp1} M
    T2 = M {cmp2} J(rows(M), cols(M), sv)
    mn1 = mean(J(rows(M), 1, rv) {cmp1} M)
    mn2 = mean(M {cmp2} J(rows(M), 1, rv))
    mn3 = mean(J(rows(M), cols(M), sv) {cmp1} M)
    S1 = select(M, M[., 1] {cmp1} sv)
    S2 = select(M, rv {cmp2} sv)
    st_matrix("out_t1", T1)
    st_matrix("out_t2", T2)
    st_matrix("out_mn1", mn1)
    st_matrix("out_mn2", mn2)
    st_matrix("out_mn3", mn3)
    st_numscalar("out_s1r", rows(S1))
    st_numscalar("out_s1c", cols(S1))
    st_numscalar("out_s1s", sum(S1))
    st_numscalar("out_s2r", rows(S2))
    st_numscalar("out_s2c", cols(S2))
    st_numscalar("out_s2s", sum(S2))
}}
fz_t05_v2()
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::FusionLazyTranspose,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_s1r"),
                    scalar_key::scalar("out_s1c"),
                    scalar_key::scalar("out_s1s"),
                    scalar_key::scalar("out_s2r"),
                    scalar_key::scalar("out_s2c"),
                    scalar_key::scalar("out_s2s"),
                ],
                matrix_keys: vec![
                    "out_t1".into(),
                    "out_t2".into(),
                    "out_mn1".into(),
                    "out_mn2".into(),
                    "out_mn3".into(),
                ],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        _ => {
            // Builtin shadowing + error-before-RNG under capture
            let s1 = fmt_real(rand_real(rng));
            let s2 = fmt_real(rand_real(rng));
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real scalar fz_t05_bad_j() {{
    return(sum(mean(J(1e9, 1e9, 0) :<= runiform(1, 1))))
}}
real scalar fz_t05_bad_elem() {{
    real matrix A, B
    A = J(2, 3, {s1}); B = J(3, 2, {s2})
    return(sum((A :+ B) :* runiform(1, 1)))
}}
real scalar mean(real matrix X) return(sum(X) + 77)
real scalar fz_t05_bump(real scalar c) {{
    c = c + 1
    return(c)
}}
real scalar fz_t05_shadow() {{
    real scalar c
    real matrix M
    c = 0
    M = (1, 2 \ 3, 4)
    return(mean(J(2, 2, fz_t05_bump(c)) :<= M) * 10 + c)
}}
rseed({seed_num})
U_REF = runiform(1, 1)
rseed({seed_num})
end
capture mata: Z_BJ = fz_t05_bad_j()
scalar out_rc_j = _rc
mata: st_numscalar("out_rng_j", runiform(1, 1) == U_REF)
mata: rseed({seed_num})
capture mata: Z_BE = fz_t05_bad_elem()
scalar out_rc_e = _rc
mata: st_numscalar("out_rng_e", runiform(1, 1) == U_REF)
mata: st_numscalar("out_sh", fz_t05_shadow())
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::FusionLazyTranspose,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("out_rc_j", 3900), ("out_rc_e", 3200)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_rc_j"),
                    scalar_key::scalar("out_rng_j"),
                    scalar_key::scalar("out_rc_e"),
                    scalar_key::scalar("out_rng_e"),
                    scalar_key::scalar("out_sh"),
                ],
                matrix_keys: vec![],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
    }
}

/// Deterministic auto-parallel Mata `for`-loop fuzzing templates (6 variants):
/// disjoint outputs + missing27/-0.0, fixed-draw `mt64` MC/bootstrap/permutation + `rseed()`,
/// ordered reductions + live-out privates, deterministic error ordering under `capture`,
/// fail-closed adversarial negative mix, and synthetic `sdid`-style placebo/bootstrap matrix work.
fn gen_parallel_loops_case(
    idx: usize,
    id: String,
    seed_num: u64,
    rng: &mut SeededRng,
) -> MataFuzzCase {
    let variant = (idx / MataFuzzCategory::ALL.len()) % 6;
    let n = 48 + pick(rng, 48);
    let step = if (rng.next_u64() & 1) == 0 { 1 } else { 2 };
    let off = 2 + pick(rng, 4);

    match variant {
        0 => {
            // Variant 0: Disjoint row/col/single/affine outputs, missing tags `.a`..`.z`, `-0.0`,
            // upward & downward strides, helper calls.
            let down = (rng.next_u64() & 1) == 1;
            let hdr = if down {
                format!("for (i = n; i >= 1; i = i - {step})")
            } else {
                format!("for (i = 1; i <= n; i = i + {step})")
            };
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real rowvector fz_pl_row_work(real rowvector r, real scalar k) {{
    return((r[1] * k + sin(k * 0.17), r[2] - cos(k * 0.31), r[3], r[4] * 1.25))
}}
void fz_pl_v0(
    real scalar n,
    real matrix X,
    real matrix OUT_R,
    real matrix OUT_C,
    real colvector OUT_AFF,
    real scalar FINAL_I
) {{
    real scalar i
    real rowvector rw
    OUT_R = J(n, 4, .)
    OUT_C = J(4, n, .)
    OUT_AFF = J(n + {off}, 1, 0)
    {hdr} {{
        rw = fz_pl_row_work(X[i, .], i)
        OUT_R[i, .] = rw
        OUT_C[., i] = rw'
        OUT_AFF[i + {off}] = sum(rw)
    }}
    FINAL_I = i
}}
N = {n}
X = J(N, 4, 0)
for (k = 1; k <= N; k++) {{
    X[k, 1] = sin(k * 0.13)
    X[k, 2] = (mod(k, 9) == 0 ? -0.0 : cos(k * 0.29))
    X[k, 3] = (mod(k, 7) == 0 ? .a : (mod(k, 11) == 0 ? .z : k * 0.5))
    X[k, 4] = -k * 0.25
}}
OUT_R = . ; OUT_C = . ; OUT_AFF = . ; FINAL_I = .
fz_pl_v0(N, X, OUT_R, OUT_C, OUT_AFF, FINAL_I)
st_matrix("out_r", OUT_R)
st_matrix("out_c", OUT_C)
st_matrix("out_aff", OUT_AFF)
st_numscalar("out_fi", FINAL_I)
st_strscalar("out_rng", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::ParallelLoops,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_fi"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec!["out_r".into(), "out_c".into(), "out_aff".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        1 => {
            // Variant 1: Fixed-draw `mt64` RNG loops (`runiform`, `rnormal`, `unorder`, `jumble`,
            // `_jumble`, `rdiscrete`), nested fixed-trip inner loops, and helper calls + `rseed()`.
            let inner_k = 2 + pick(rng, 3);
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real scalar fz_pl_boot_one(real matrix Y, real colvector probs) {{
    real colvector idx
    real matrix Z, P
    idx = ceil(runiform(rows(Y), 1) :* rows(Y))
    Z = rnormal(rows(Y), cols(Y), 0, 1)
    P = Y
    _jumble(P)
    return(sum(Y[idx, .] :+ Z) + sum(P) + sum(rdiscrete(2, 2, probs)))
}}
void fz_pl_v1(real scalar B, real matrix Y, real colvector probs, real colvector OUT_B, real colvector OUT_P) {{
    real scalar b, j, acc
    real matrix Jm
    OUT_B = J(B, 1, .)
    for (b = 1; b <= B; b++) {{
        OUT_B[b] = fz_pl_boot_one(Y, probs)
    }}
    OUT_P = J(B, 1, .)
    for (b = 1; b <= B; b++) {{
        Jm = jumble(Y)
        acc = 0
        for (j = 1; j <= {inner_k}; j++) {{
            acc = acc + sum(runiform(3, 1)) + sum(rnormal(2, 1, 0, 1))
        }}
        OUT_P[b] = acc + sum(Jm) + sum(unorder(rows(Y)))
    }}
}}
Y = J(10, 3, 1.25) :+ (1::10) * (1..3) * 0.1
PROBS = (0.2 \ 0.3 \ 0.5)
OUT_B = . ; OUT_P = .
fz_pl_v1({n}, Y, PROBS, OUT_B, OUT_P)
st_matrix("out_b", OUT_B)
st_matrix("out_p", OUT_P)
st_numscalar("out_post_u", runiform(1, 1))
st_strscalar("out_rng", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::ParallelLoops,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_post_u"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec!["out_b".into(), "out_p".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        2 => {
            // Variant 2: Ordered reductions (`+`, `-`, `*`, `\`, conditional `cnt++`, fused
            // ternary, branching ternary RHS) + live-out must-def private + post-loop `iv`.
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
void fz_pl_v2(
    real scalar n,
    real colvector OUT_V,
    real scalar SUM_S,
    real scalar DIFF_S,
    real scalar PROD_S,
    real scalar FUSED_S,
    real scalar TERN_S,
    real scalar CNT_S,
    real matrix VJOIN_M,
    real scalar LAST_V,
    real scalar FINAL_I
) {{
    real scalar i, v, u
    OUT_V = J(n, 1, .)
    SUM_S = 0
    DIFF_S = 100
    PROD_S = 1
    FUSED_S = 0
    TERN_S = 0
    CNT_S = 0
    VJOIN_M = J(0, 2, .)
    for (i = 1; i <= n; i++) {{
        u = sum(runiform(2, 1))
        v = sin(i * 0.19) + u * 0.25
        OUT_V[i] = v
        SUM_S = SUM_S + v
        DIFF_S = DIFF_S - v * 0.1
        PROD_S = PROD_S * (1 + v * 0.005)
        FUSED_S = FUSED_S + (v * u)
        TERN_S = TERN_S + (mod(i, 2) == 0 ? v : -v)
        if (mod(i, 3) == 0) CNT_S++
        VJOIN_M = VJOIN_M \ (i, v)
        LAST_V = v
    }}
    FINAL_I = i
}}
OUT_V = . ; SUM_S = . ; DIFF_S = . ; PROD_S = . ; FUSED_S = .
TERN_S = . ; CNT_S = . ; VJOIN_M = . ; LAST_V = . ; FINAL_I = .
fz_pl_v2({n}, OUT_V, SUM_S, DIFF_S, PROD_S, FUSED_S, TERN_S, CNT_S, VJOIN_M, LAST_V, FINAL_I)
st_matrix("out_v", OUT_V)
st_matrix("out_vj", VJOIN_M)
st_numscalar("out_sum", SUM_S)
st_numscalar("out_diff", DIFF_S)
st_numscalar("out_prod", PROD_S)
st_numscalar("out_fused", FUSED_S)
st_numscalar("out_tern", TERN_S)
st_numscalar("out_cnt", CNT_S)
st_numscalar("out_last", LAST_V)
st_numscalar("out_fi", FINAL_I)
st_strscalar("out_rng", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::ParallelLoops,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_sum"),
                    scalar_key::scalar("out_diff"),
                    scalar_key::scalar("out_prod"),
                    scalar_key::scalar("out_fused"),
                    scalar_key::scalar("out_tern"),
                    scalar_key::scalar("out_cnt"),
                    scalar_key::scalar("out_last"),
                    scalar_key::scalar("out_fi"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec!["out_v".into(), "out_vj".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        3 => {
            // Variant 3: Deterministic error ordering under `capture` when multiple iterations
            // error (`k1 < k2`): exact `rc`, exact partial outputs `1..k1-1`, exact pre-error
            // side effects on `k1`, untouched `k1+1..n`, and exact `rseed()` post-state!
            let k1 = 10 + pick(rng, 12);
            let k2 = k1 + 12 + pick(rng, 10);
            let total_n = k2 + 16;
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
void fz_pl_err_multi(real scalar n, real colvector out, real scalar acc) {{
    real colvector probe
    real scalar i, u
    probe = J(5, 1, 1)
    for (i = 1; i <= n; i++) {{
        u = sum(runiform(3, 1))
        acc = acc + u
        if (i == {k1}) u = u + probe[9999]
        if (i == {k2}) u = u + probe[8888]
        out[i] = u
    }}
}}
OUT_E = J({total_n}, 1, 0)
ACC_E = 0
end
capture mata: fz_pl_err_multi({total_n}, OUT_E, ACC_E)
scalar out_err_rc = _rc
mata:
st_matrix("out_e", OUT_E)
st_numscalar("out_acc_e", ACC_E)
st_numscalar("out_next_u", runiform(1, 1))
st_strscalar("out_rng_err", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::ParallelLoops,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![("out_err_rc", 3301)],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_err_rc"),
                    scalar_key::scalar("out_acc_e"),
                    scalar_key::scalar("out_next_u"),
                    scalar_key::scalar("out_rng_err"),
                ],
                matrix_keys: vec!["out_e".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        4 => {
            // Variant 4: Fail-closed adversarial negative mix (carried dependency, by-ref aliasing
            // `f(A, A)`, conditional RNG draw, variable-draw `rbinomial`, `goto`, inner IV bump)
            // MUST fall back serially and stay 100% bit-identical across `Ast`, `1T`, `4T`, `8T`!
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
void fz_pl_alias(real scalar n, real colvector dst, real colvector src) {{
    real scalar i
    for (i = 2; i <= n; i++) {{
        dst[i] = src[i - 1] + 1
    }}
}}
real scalar fz_pl_bump(real scalar x) {{
    x = x + 1
    return(x)
}}
real colvector fz_pl_neg_mix(real scalar n) {{
    real colvector a, b, c
    real scalar i, j, s, u
    a = J(n, 1, 0)
    a[1] = 5
    fz_pl_alias(n, a, a)
    b = J(n, 1, 0)
    for (i = 1; i <= n; i++) {{
        u = 0
        if (mod(i, 2) == 0) u = sum(runiform(2, 1))
        b[i] = u + rbinomial(1, 1, 5, 0.4)
    }}
    c = J(n, 1, 0)
    for (i = 1; i <= n; i++) {{
        s = 0
        for (j = 1; j <= 6; j++) {{
            (void) fz_pl_bump(j)
            s = s + sum(runiform(1, 1))
        }}
        c[i] = s
    }}
    return(a :+ b :+ c)
}}
OUT_NEG = fz_pl_neg_mix(40)
st_matrix("out_neg", OUT_NEG)
st_strscalar("out_rng", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::ParallelLoops,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![scalar_key::scalar("fuzz_rc"), scalar_key::scalar("out_rng")],
                matrix_keys: vec!["out_neg".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
        _ => {
            // Variant 5: Synthetic `sdid`-style placebo / bootstrap matrix workload with fixed-draw
            // `runiform`, Frank-Wolfe simplex updates, and ridge-style `cross`/`invsym` per rep!
            let reps = 32 + pick(rng, 24);
            let script = format!(
                r#"clear all
set seed {seed_num}
mata:
real colvector fz_pl_fw_simplex(real matrix A, real colvector b, real scalar n_iter) {{
    real scalar n, it, idx_min, eta, denom
    real colvector w, grad, d, r
    real rowvector e
    n = cols(A)
    w = J(n, 1, 1 / n)
    for (it = 1; it <= n_iter; it++) {{
        r = A * w - b
        grad = A' * r
        idx_min = 1
        for (k = 2; k <= n; k++) {{
            if (grad[k] < grad[idx_min]) idx_min = k
        }}
        e = J(1, n, 0)
        e[idx_min] = 1
        d = e' - w
        denom = cross(A * d, A * d)
        if (denom > 1e-12) {{
            eta = -(r' * (A * d)) / denom
            if (eta < 0) eta = 0
            if (eta > 1) eta = 1
            w = w + eta * d
        }}
    }}
    return(w)
}}
real colvector fz_pl_sdid_boot(real matrix Y0, real matrix Y1, real scalar B) {{
    real colvector taus, idx, omega, y_tr_pre, y_tr_post
    real matrix Y0_b, Y1_b, A
    real scalar b, n0, t0
    n0 = rows(Y0)
    t0 = cols(Y0)
    taus = J(B, 1, .)
    for (b = 1; b <= B; b++) {{
        idx = ceil(runiform(n0, 1) :* n0)
        Y0_b = Y0[idx, .]
        Y1_b = Y1[idx, .]
        A = Y0_b'
        y_tr_pre = mean(Y0_b[1..3, .])'
        y_tr_post = mean(Y1_b[1..3, .])'
        omega = fz_pl_fw_simplex(A, y_tr_pre, 8)
        taus[b] = mean(y_tr_post) - mean(Y1_b' * omega) - (mean(y_tr_pre) - mean(Y0_b' * omega))
    }}
    return(taus)
}}
Y0 = rnormal(18, 12, 10, 2)
Y1 = rnormal(18, 5, 11, 2)
TAUS = fz_pl_sdid_boot(Y0, Y1, {reps})
st_matrix("out_taus", TAUS)
st_numscalar("out_se", sqrt(variance(TAUS)))
st_strscalar("out_rng", rseed())
end
capture scalar fuzz_done = 1
scalar fuzz_rc = _rc"#
            );
            MataFuzzCase {
                id,
                category: MataFuzzCategory::ParallelLoops,
                script,
                expected_rc: 0,
                expected_caught_rcs: vec![],
                scalar_keys: vec![
                    scalar_key::scalar("fuzz_rc"),
                    scalar_key::scalar("out_se"),
                    scalar_key::scalar("out_rng"),
                ],
                matrix_keys: vec!["out_taus".into()],
                baseline_compatible: true,
                live_stata_compatible: true,
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Minimal in-process host for extended-syntax & interruption cases
// ---------------------------------------------------------------------------------------------

struct MiniFuzzHost {
    scalars: BTreeMap<String, MataReal>,
    polls: Cell<usize>,
    trip_after: Option<usize>,
}

impl MiniFuzzHost {
    fn new(trip_after: Option<usize>) -> Self {
        Self {
            scalars: BTreeMap::new(),
            polls: Cell::new(0),
            trip_after,
        }
    }

    fn unused<T>(name: &str) -> MataResult<T> {
        Err(MataError::NotImplemented(name.into()))
    }
}

impl MataHost for MiniFuzzHost {
    fn dataset_revision(&self) -> u64 {
        0
    }
    fn structural_revision(&self) -> u64 {
        0
    }
    fn st_nobs(&self) -> usize {
        0
    }
    fn st_nvar(&self) -> usize {
        0
    }
    fn st_data(&self, _: &ObsSpec, _: &VarSpec, _: Option<&SelectVar>) -> MataResult<RealMatrix> {
        Self::unused("st_data")
    }
    fn st_sdata(
        &self,
        _: &ObsSpec,
        _: &VarSpec,
        _: Option<&SelectVar>,
    ) -> MataResult<StringMatrix> {
        Self::unused("st_sdata")
    }
    fn st_store(
        &mut self,
        _: &ObsSpec,
        _: &VarSpec,
        _: Option<&SelectVar>,
        _: &RealMatrix,
    ) -> MataResult<()> {
        Self::unused("st_store")
    }
    fn st_sstore(
        &mut self,
        _: &ObsSpec,
        _: &VarSpec,
        _: Option<&SelectVar>,
        _: &StringMatrix,
    ) -> MataResult<()> {
        Self::unused("st_sstore")
    }
    fn st_view(&self, _: &ObsSpec, _: &VarSpec, _: Option<&SelectVar>) -> MataResult<ViewHandle> {
        Self::unused("st_view")
    }
    fn st_sview(&self, _: &ObsSpec, _: &VarSpec, _: Option<&SelectVar>) -> MataResult<ViewHandle> {
        Self::unused("st_sview")
    }
    fn view_read(
        &self,
        _: &ViewHandle,
        _: Option<&[usize]>,
        _: Option<&[usize]>,
    ) -> MataResult<MataValue> {
        Self::unused("view_read")
    }
    fn view_write(
        &mut self,
        _: &ViewHandle,
        _: Option<&[usize]>,
        _: Option<&[usize]>,
        _: &MataValue,
    ) -> MataResult<()> {
        Self::unused("view_write")
    }
    fn st_addvar(&mut self, _: &[AddVarType], _: &[String], _: bool) -> MataResult<Vec<usize>> {
        Self::unused("st_addvar")
    }
    fn st_addobs(&mut self, _: usize, _: bool) -> MataResult<()> {
        Self::unused("st_addobs")
    }
    fn st_varindex(&self, _: &str, _: bool) -> MataResult<Option<usize>> {
        Ok(None)
    }
    fn st_varname(&self, _: usize) -> MataResult<String> {
        Self::unused("st_varname")
    }
    fn st_isnumvar(&self, _: &VarRef) -> MataResult<bool> {
        Self::unused("st_isnumvar")
    }
    fn st_isstrvar(&self, _: &VarRef) -> MataResult<bool> {
        Self::unused("st_isstrvar")
    }
    fn st_matrix(&self, _: &str) -> MataResult<Option<RealMatrix>> {
        Ok(None)
    }
    fn st_matrix_set(&mut self, _: &str, _: Option<&RealMatrix>) -> MataResult<()> {
        Self::unused("st_matrix")
    }
    fn st_replacematrix(&mut self, _: &str, _: &RealMatrix) -> MataResult<()> {
        Self::unused("st_replacematrix")
    }
    fn st_matrixrowstripe(&self, _: &str) -> MataResult<Option<MatrixStripe>> {
        Ok(None)
    }
    fn st_matrixcolstripe(&self, _: &str) -> MataResult<Option<MatrixStripe>> {
        Ok(None)
    }
    fn st_matrixrowstripe_set(
        &mut self,
        _: &str,
        _: Option<&[(String, String)]>,
    ) -> MataResult<()> {
        Self::unused("st_matrixrowstripe")
    }
    fn st_matrixcolstripe_set(
        &mut self,
        _: &str,
        _: Option<&[(String, String)]>,
    ) -> MataResult<()> {
        Self::unused("st_matrixcolstripe")
    }
    fn st_numscalar(&self, name: &str) -> MataResult<Option<MataReal>> {
        Ok(self.scalars.get(name).copied())
    }
    fn st_numscalar_set(&mut self, name: &str, value: Option<MataReal>) -> MataResult<()> {
        if let Some(v) = value {
            self.scalars.insert(name.to_string(), v);
        } else {
            self.scalars.remove(name);
        }
        Ok(())
    }
    fn st_strscalar(&self, _: &str) -> MataResult<Option<Vec<u8>>> {
        Ok(None)
    }
    fn st_strscalar_set(&mut self, _: &str, _: Option<&[u8]>) -> MataResult<()> {
        Ok(())
    }
    fn st_local(&self, _: &str) -> MataResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn st_local_set(&mut self, _: &str, _: &[u8]) -> MataResult<()> {
        Ok(())
    }
    fn st_global(&self, _: &str) -> MataResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn st_global_set(&mut self, _: &str, _: &[u8]) -> MataResult<()> {
        Ok(())
    }
    fn exec_stata(&mut self, _: &str, _: ExecStataOptions) -> MataResult<i32> {
        Ok(0)
    }
    fn write_output(&mut self, _: &str) {}
    fn write_error(&mut self, _: &str) {}
    fn record_mata_fn_trace(&mut self, _: &str, _: &str) {}
    fn is_interrupted(&self) -> bool {
        let n = self.polls.get() + 1;
        self.polls.set(n);
        self.trip_after.is_some_and(|limit| n > limit)
    }
    fn resolve_path(&self, path: &str) -> MataResult<PathBuf> {
        Ok(PathBuf::from(path))
    }
    fn rng_uniform(&mut self) -> f64 {
        0.5
    }
    fn rng_normal(&mut self) -> f64 {
        0.0
    }
    fn rng_set_seed(&mut self, _: u64) -> MataResult<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Reporting structures
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct MataFuzzFailure {
    pub case_id: String,
    pub category: MataFuzzCategory,
    pub left_label: String,
    pub right_label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ModeCounterSummary {
    pub ast_calls: u64,
    pub bytecode_calls: u64,
    pub quick_win_ops: u64,
    pub simd_ops: u64,
    pub fused_ops: u64,
    pub lazy_transpose_ops: u64,
    pub parallel_loops: u64,
    pub parallel_loop_iters: u64,
}

impl ModeCounterSummary {
    fn add(&mut self, c: &MataExecCounters) {
        self.ast_calls += c.ast_calls;
        self.bytecode_calls += c.bytecode_calls;
        self.quick_win_ops += c.quick_win_ops;
        self.simd_ops += c.simd_ops;
        self.fused_ops += c.fused_ops;
        self.lazy_transpose_ops += c.lazy_transpose_ops;
        self.parallel_loops += c.parallel_loops;
        self.parallel_loop_iters += c.parallel_loop_iters;
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CategoryStats {
    pub total: usize,
    pub passed: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct MataFuzzReport {
    pub seed: u64,
    pub total_cases: usize,
    pub passed_cases: usize,
    pub failures: Vec<MataFuzzFailure>,
    pub counters_by_mode: BTreeMap<String, ModeCounterSummary>,
    pub category_histogram: BTreeMap<String, CategoryStats>,
}

/// Verify that execution-path counters proved every requested engine actually fired.
pub fn verify_expected_counters(
    report: &MataFuzzReport,
    engines: &[MataEngineMode],
) -> Result<(), String> {
    for &engine in engines {
        let key = engine.as_str().to_string();
        let c = report.counters_by_mode.get(&key);
        let ok = match (engine, c) {
            (MataEngineMode::Ast, Some(c)) => {
                c.ast_calls > 0 && c.bytecode_calls == 0 && c.quick_win_ops > 0 && c.simd_ops > 0
            }
            (MataEngineMode::Bytecode, Some(c)) => {
                c.bytecode_calls > 0
                    && c.quick_win_ops > 0
                    && c.simd_ops > 0
                    && c.fused_ops > 0
                    && c.lazy_transpose_ops > 0
            }
            _ => false,
        };
        if !ok {
            return Err(format!(
                "execution counter verification failed for mode {key}: {c:?}"
            ));
        }
    }
    Ok(())
}

impl MataFuzzReport {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.failures.is_empty()
    }
}

impl fmt::Display for MataFuzzReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "MataEquivFuzz(seed=0x{:x}): {}/{} passed, {} failures",
            self.seed,
            self.passed_cases,
            self.total_cases,
            self.failures.len()
        )?;
        for (mode, c) in &self.counters_by_mode {
            writeln!(
                f,
                "  [{mode}] ast_calls={} bc_calls={} quick_win={} simd={} fused={} lazy_t={} par_loops={} par_iters={}",
                c.ast_calls,
                c.bytecode_calls,
                c.quick_win_ops,
                c.simd_ops,
                c.fused_ops,
                c.lazy_transpose_ops,
                c.parallel_loops,
                c.parallel_loop_iters
            )?;
        }
        writeln!(
            f,
            "  Coverage histogram ({} categories):",
            self.category_histogram.len()
        )?;
        for (cat, stats) in &self.category_histogram {
            writeln!(f, "    {cat:<28}: {}/{} passed", stats.passed, stats.total)?;
        }
        for fail in self.failures.iter().take(10) {
            writeln!(
                f,
                "  FAIL {} ({} vs {}): {}",
                fail.case_id, fail.left_label, fail.right_label, fail.reason
            )?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// In-process engine (`Ast` vs `Bytecode`) bit-identical runner
// ---------------------------------------------------------------------------------------------

/// Execute all `cases` across every requested `MataEngineMode` in-process and assert 100%
/// bit-identical outputs (`to_bits()`, missing tags, signed zeros, shapes, types, RNG state, rc).
pub fn run_in_process_matrix(
    seed: u64,
    cases: &[MataFuzzCase],
    engines: &[MataEngineMode],
) -> MataFuzzReport {
    let mut counters_by_mode: BTreeMap<String, ModeCounterSummary> = BTreeMap::new();
    let mut category_histogram: BTreeMap<String, CategoryStats> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut passed_cases = 0usize;
    let work_dir = std::env::temp_dir();

    if cases.is_empty() || engines.is_empty() {
        failures.push(MataFuzzFailure {
            case_id: "<empty-population>".to_string(),
            category: MataFuzzCategory::Missing27AndSignedZero,
            left_label: "population".to_string(),
            right_label: "runner".to_string(),
            reason: format!(
                "refusing empty in-process fuzz population (cases={}, engines={})",
                cases.len(),
                engines.len()
            ),
        });
        return MataFuzzReport {
            seed,
            total_cases: 0,
            passed_cases: 0,
            failures,
            counters_by_mode,
            category_histogram,
        };
    }

    for case in cases {
        let mut case_ok = true;
        let cat_entry = category_histogram
            .entry(case.category.as_str().to_string())
            .or_default();
        cat_entry.total += 1;
        match case.category {
            MataFuzzCategory::CompoundIndexedExtended => {
                let program = parse_program_with(case.script.as_bytes(), ParseOptions::extended())
                    .expect("extended Mata fuzz case must parse");
                let mut baseline: Option<(String, BTreeMap<String, u64>)> = None;
                for &engine in engines {
                    let label = engine.as_str().to_string();
                    let mut vm = MataVm::new();
                    vm.set_engine_mode(engine);
                    vm.set_collect_counters(true);
                    let mut host = MiniFuzzHost::new(None);
                    let res = vm.run_program(&mut host, &program, &RunOptions::abort());
                    counters_by_mode
                        .entry(label.clone())
                        .or_default()
                        .add(vm.exec_counters());
                    if let Err(err) = res {
                        failures.push(MataFuzzFailure {
                            case_id: case.id.clone(),
                            category: case.category,
                            left_label: label.clone(),
                            right_label: label,
                            reason: format!("unexpected runtime error: {err}"),
                        });
                        case_ok = false;
                        continue;
                    }
                    let bits: BTreeMap<String, u64> = host
                        .scalars
                        .into_iter()
                        .map(|(k, v)| (k, v.to_stata_double().to_bits()))
                        .collect();
                    match &baseline {
                        None => baseline = Some((label, bits)),
                        Some((blabel, bbits)) if bbits != &bits => {
                            failures.push(MataFuzzFailure {
                                case_id: case.id.clone(),
                                category: case.category,
                                left_label: blabel.clone(),
                                right_label: label,
                                reason: format!(
                                    "extended compound scalar bits mismatch: {bbits:?} vs {bits:?}"
                                ),
                            });
                            case_ok = false;
                        }
                        Some(_) => {}
                    }
                }
            }
            MataFuzzCategory::Interruption => {
                let trip = case
                    .script
                    .rsplit("trip=")
                    .next()
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .unwrap_or(25);
                for &engine in engines {
                    let label = engine.as_str().to_string();
                    let mut vm = MataVm::new();
                    vm.set_engine_mode(engine);
                    vm.set_collect_counters(true);
                    let mut host = MiniFuzzHost::new(Some(trip));
                    let err = vm.run(&mut host, &case.script, &RunOptions::abort());
                    counters_by_mode
                        .entry(label.clone())
                        .or_default()
                        .add(vm.exec_counters());
                    match err {
                        Err(e) if e.stata_rc() == 1 => {}
                        Err(e) => {
                            failures.push(MataFuzzFailure {
                                case_id: case.id.clone(),
                                category: case.category,
                                left_label: "r(1)".into(),
                                right_label: label,
                                reason: format!(
                                    "expected r(1) interrupt, got r({}): {e}",
                                    e.stata_rc()
                                ),
                            });
                            case_ok = false;
                        }
                        Ok(()) => {
                            failures.push(MataFuzzFailure {
                                case_id: case.id.clone(),
                                category: case.category,
                                left_label: "r(1)".into(),
                                right_label: label,
                                reason: "expected r(1) interrupt, completed normally".into(),
                            });
                            case_ok = false;
                        }
                    }
                }
            }
            _ => {
                let mut baseline: Option<(String, SessionBitSnap)> = None;
                for &engine in engines {
                    let label = engine.as_str().to_string();
                    let mut session = StataSession::with_id(&case.id, &work_dir);
                    session.mata_vm_mut().set_engine_mode(engine);
                    session.mata_vm_mut().set_collect_counters(true);
                    let rc = match session.run_script(&case.script) {
                        Ok(_) => session.last_rc(),
                        Err(e) => e.rc(),
                    };
                    counters_by_mode
                        .entry(label.clone())
                        .or_default()
                        .add(session.mata_vm().exec_counters());
                    if rc != case.expected_rc {
                        failures.push(MataFuzzFailure {
                            case_id: case.id.clone(),
                            category: case.category,
                            left_label: format!("expected_rc={}", case.expected_rc),
                            right_label: label.clone(),
                            reason: format!(
                                "unexpected return code r({rc}) (expected r({})) — silent bailout rejected",
                                case.expected_rc
                            ),
                        });
                        case_ok = false;
                    }
                    let snap = SessionBitSnap::capture(&session, rc);
                    for &(sc_name, want_rc) in &case.expected_caught_rcs {
                        let got = snap.scalars.get(sc_name);
                        let want = ScalarBitSnap::Float((want_rc as f64).to_bits());
                        if got != Some(&want) {
                            failures.push(MataFuzzFailure {
                                case_id: case.id.clone(),
                                category: case.category,
                                left_label: format!("{sc_name}=r({want_rc})"),
                                right_label: label.clone(),
                                reason: format!("caught error probe {sc_name} mismatch: got {got:?}, expected r({want_rc})"),
                            });
                            case_ok = false;
                        }
                    }
                    match &baseline {
                        None => baseline = Some((label, snap)),
                        Some((blabel, bsnap)) => {
                            if let Some(reason) = bsnap.diff(&snap) {
                                failures.push(MataFuzzFailure {
                                    case_id: case.id.clone(),
                                    category: case.category,
                                    left_label: blabel.clone(),
                                    right_label: label,
                                    reason,
                                });
                                case_ok = false;
                            }
                        }
                    }
                }
            }
        }
        if case_ok {
            passed_cases += 1;
            category_histogram
                .entry(case.category.as_str().to_string())
                .or_default()
                .passed += 1;
        }
    }

    MataFuzzReport {
        seed,
        total_cases: cases.len(),
        passed_cases,
        failures,
        counters_by_mode,
        category_histogram,
    }
}

/// Execute standard Stata/Mata fuzz `cases` across `Ast(1T)` and `Bytecode` at every requested
/// processor count in `thread_counts` (e.g. `&[1, 4, 8]`), asserting 100% bit-identical
/// [`SessionBitSnap`] outputs (`to_bits()`, missing tags, signed zeros, shapes, types, `rc`,
/// and `c(rngstate)`) across every thread count.
pub fn run_parallel_thread_parity(
    seed: u64,
    cases: &[MataFuzzCase],
    thread_counts: &[usize],
) -> MataFuzzReport {
    let mut counters_by_mode: BTreeMap<String, ModeCounterSummary> = BTreeMap::new();
    let mut category_histogram: BTreeMap<String, CategoryStats> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut passed_cases = 0usize;
    let work_dir = std::env::temp_dir();

    if cases.is_empty() || thread_counts.is_empty() {
        failures.push(MataFuzzFailure {
            case_id: "<empty-population>".to_string(),
            category: MataFuzzCategory::ParallelLoops,
            left_label: "population".to_string(),
            right_label: "runner".to_string(),
            reason: "refusing empty parallel-thread parity population".to_string(),
        });
        return MataFuzzReport {
            seed,
            total_cases: 0,
            passed_cases: 0,
            failures,
            counters_by_mode,
            category_histogram,
        };
    }

    for case in cases {
        if matches!(
            case.category,
            MataFuzzCategory::CompoundIndexedExtended | MataFuzzCategory::Interruption
        ) {
            continue;
        }
        let mut case_ok = true;
        let cat_entry = category_histogram
            .entry(case.category.as_str().to_string())
            .or_default();
        cat_entry.total += 1;

        let mut runs: Vec<(String, MataEngineMode, usize)> =
            Vec::with_capacity(thread_counts.len() + 1);
        runs.push(("ast_1t".to_string(), MataEngineMode::Ast, 1));
        for &t in thread_counts {
            runs.push((format!("bytecode_{t}t"), MataEngineMode::Bytecode, t.max(1)));
        }

        let mut baseline: Option<(String, SessionBitSnap)> = None;
        for (label, engine, procs) in runs {
            let mut session = StataSession::with_id(&case.id, &work_dir);
            let _ = session.set_processors(procs);
            session.mata_vm_mut().set_engine_mode(engine);
            session.mata_vm_mut().set_collect_counters(true);
            let rc = match session.run_script(&case.script) {
                Ok(_) => session.last_rc(),
                Err(e) => e.rc(),
            };
            counters_by_mode
                .entry(label.clone())
                .or_default()
                .add(session.mata_vm().exec_counters());
            if rc != case.expected_rc {
                failures.push(MataFuzzFailure {
                    case_id: case.id.clone(),
                    category: case.category,
                    left_label: format!("expected_rc={}", case.expected_rc),
                    right_label: label.clone(),
                    reason: format!(
                        "unexpected return code r({rc}) (expected r({}))",
                        case.expected_rc
                    ),
                });
                case_ok = false;
            }
            let snap = SessionBitSnap::capture(&session, rc);
            for &(sc_name, want_rc) in &case.expected_caught_rcs {
                let got = snap.scalars.get(sc_name);
                let want = ScalarBitSnap::Float((want_rc as f64).to_bits());
                if got != Some(&want) {
                    failures.push(MataFuzzFailure {
                        case_id: case.id.clone(),
                        category: case.category,
                        left_label: format!("{sc_name}=r({want_rc})"),
                        right_label: label.clone(),
                        reason: format!(
                            "caught error probe {sc_name} mismatch: got {got:?}, expected r({want_rc})"
                        ),
                    });
                    case_ok = false;
                }
            }
            match &baseline {
                None => baseline = Some((label, snap)),
                Some((blabel, bsnap)) => {
                    if let Some(reason) = bsnap.diff(&snap) {
                        failures.push(MataFuzzFailure {
                            case_id: case.id.clone(),
                            category: case.category,
                            left_label: blabel.clone(),
                            right_label: label,
                            reason,
                        });
                        case_ok = false;
                    }
                }
            }
        }

        if case_ok {
            passed_cases += 1;
            category_histogram
                .entry(case.category.as_str().to_string())
                .or_default()
                .passed += 1;
        }
    }

    MataFuzzReport {
        seed,
        total_cases: category_histogram.values().map(|s| s.total).sum(),
        passed_cases,
        failures,
        counters_by_mode,
        category_histogram,
    }
}

// ---------------------------------------------------------------------------------------------
// Cross-binary bit-identical comparison ($BASELINE_CLI vs candidate rustata-cli)
// ---------------------------------------------------------------------------------------------

fn compare_obs_bit_identical(a: &CapturedObservation, b: &CapturedObservation) -> Option<String> {
    if !a.completed || !b.completed {
        return Some(format!(
            "incomplete checkpoint: left.completed={}, right.completed={}",
            a.completed, b.completed
        ));
    }
    if a.observed_rc != b.observed_rc {
        return Some(format!(
            "rc mismatch: {} vs {}",
            a.observed_rc, b.observed_rc
        ));
    }
    if a.scalars.len() != b.scalars.len() {
        return Some(format!(
            "scalar count mismatch: {} vs {}",
            a.scalars.len(),
            b.scalars.len()
        ));
    }
    for (k, av) in &a.scalars {
        let Some(bv) = b.scalars.get(k) else {
            return Some(format!("missing scalar {k} in right"));
        };
        match (av, bv) {
            (ScalarValue::Float(x), ScalarValue::Float(y)) => {
                if x.to_bits() != y.to_bits() {
                    return Some(format!(
                        "scalar {k} bit mismatch: {x} (0x{:016x}) vs {y} (0x{:016x})",
                        x.to_bits(),
                        y.to_bits()
                    ));
                }
            }
            _ if av != bv => {
                return Some(format!("scalar {k} mismatch: {av:?} vs {bv:?}"));
            }
            _ => {}
        }
    }
    if a.matrices.len() != b.matrices.len() {
        return Some(format!(
            "matrix count mismatch: {} vs {}",
            a.matrices.len(),
            b.matrices.len()
        ));
    }
    for (k, am) in &a.matrices {
        let Some(bm) = b.matrices.get(k) else {
            return Some(format!("missing matrix {k} in right"));
        };
        if (am.rows, am.cols) != (bm.rows, bm.cols) {
            return Some(format!(
                "matrix {k} shape mismatch: {}x{} vs {}x{}",
                am.rows, am.cols, bm.rows, bm.cols
            ));
        }
        if am.values.len() != bm.values.len() {
            return Some(format!("matrix {k} len mismatch"));
        }
        for (i, (ac, bc)) in am.values.iter().zip(&bm.values).enumerate() {
            match (ac, bc) {
                (NumericCell::Finite(x), NumericCell::Finite(y)) => {
                    if x.to_bits() != y.to_bits() {
                        return Some(format!(
                            "matrix {k}[{i}] bit mismatch: {x} (0x{:016x}) vs {y} (0x{:016x})",
                            x.to_bits(),
                            y.to_bits()
                        ));
                    }
                }
                _ if ac != bc => {
                    return Some(format!("matrix {k}[{i}] mismatch: {ac:?} vs {bc:?}"));
                }
                _ => {}
            }
        }
    }
    None
}

fn build_batch_diff_case(batch_idx: usize, chunk: &[&MataFuzzCase]) -> DiffCase {
    let mut script = String::new();
    let mut scalar_keys = std::collections::BTreeSet::new();
    let mut matrix_keys = std::collections::BTreeSet::new();
    for (i, case) in chunk.iter().enumerate() {
        if i > 0 {
            script.push('\n');
        }
        script.push_str(&case.script);
        script.push_str("\n* @OBSERVE\n");
        for k in &case.scalar_keys {
            scalar_keys.insert(k.clone());
        }
        for m in &case.matrix_keys {
            matrix_keys.insert(m.clone());
        }
    }
    DiffCase::new(format!("mata_fuzz_batch_{batch_idx:04}"), script)
        .multi_checkpoint(true)
        .optional_scalars(scalar_keys)
        .optional_matrices(matrix_keys)
        .timeout_secs(120)
}

fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let digest = Sha256::digest(&bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

/// Fail-closed identity verification for cross-binary comparison:
/// - requires a non-empty 64-hex-digit `expected_baseline_sha256` matching the baseline binary, and
/// - rejects comparing a candidate binary against itself (same path OR identical SHA-256).
pub fn verify_baseline_identity(
    baseline_bin: &Path,
    candidate_bin: &Path,
    expected_baseline_sha256: &str,
) -> Result<(PathBuf, PathBuf, String, String), String> {
    let want = expected_baseline_sha256.trim().to_ascii_lowercase();
    if want.len() != 64 || !want.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid --baseline-sha256 {expected_baseline_sha256:?}: must be 64 hex chars (fail-closed)"
        ));
    }
    let baseline_bin = std::fs::canonicalize(baseline_bin)
        .map_err(|e| format!("canonicalize baseline {}: {e}", baseline_bin.display()))?;
    let candidate_bin = std::fs::canonicalize(candidate_bin)
        .map_err(|e| format!("canonicalize candidate {}: {e}", candidate_bin.display()))?;
    if baseline_bin == candidate_bin {
        return Err(format!(
            "refusing self-comparison: baseline and candidate resolve to the same binary {}",
            baseline_bin.display()
        ));
    }
    let base_sha = sha256_file_hex(&baseline_bin)?;
    let cand_sha = sha256_file_hex(&candidate_bin)?;
    if base_sha == cand_sha {
        return Err(format!(
            "refusing self-comparison: baseline ({}) and candidate ({}) have identical SHA-256 {base_sha}",
            baseline_bin.display(),
            candidate_bin.display()
        ));
    }
    if base_sha != want {
        return Err(format!(
            "baseline SHA-256 mismatch for {}: got {base_sha}, expected {want}",
            baseline_bin.display()
        ));
    }
    Ok((baseline_bin, candidate_bin, base_sha, cand_sha))
}

fn validate_expected_observables(
    case: &MataFuzzCase,
    obs: &CapturedObservation,
    side_label: &str,
) -> Option<String> {
    if !obs.completed {
        return Some(format!("{side_label}: checkpoint did not complete"));
    }
    if obs.observed_rc != case.expected_rc {
        return Some(format!(
            "{side_label}: rc mismatch: expected {}, got {}",
            case.expected_rc, obs.observed_rc
        ));
    }
    for k in &case.scalar_keys {
        if !obs.scalars.contains_key(k) {
            return Some(format!("{side_label}: missing expected scalar {k}"));
        }
    }
    for m in &case.matrix_keys {
        if !obs.matrices.contains_key(m) {
            return Some(format!("{side_label}: missing expected matrix {m}"));
        }
    }
    for &(sc_name, want_rc) in &case.expected_caught_rcs {
        let key = scalar_key::scalar(sc_name);
        let got = obs.scalars.get(&key);
        let want_bits = f64::from(want_rc).to_bits();
        let ok = matches!(
            got,
            Some(ScalarValue::Float(v)) if v.to_bits() == want_bits
        );
        if !ok {
            return Some(format!(
                "{side_label}: caught scalar {sc_name}: expected {want_rc}, got {got:?}"
            ));
        }
    }
    None
}

#[derive(Debug, Clone, Serialize)]
pub struct CrossBinaryReport {
    pub total_cases: usize,
    pub passed_cases: usize,
    pub failures: Vec<MataFuzzFailure>,
}

/// Fail-closed cross-binary bit-identical comparison (`$BASELINE_CLI` vs candidate `rustata-cli`)
/// requiring a pinned SHA-256, non-self binary, non-empty compatible population, clean EOF, and
/// exact observable/caught-rc checks.
pub fn run_cross_binary_matrix_verified(
    cases: &[MataFuzzCase],
    baseline_bin: &Path,
    candidate_bin: &Path,
    expected_baseline_sha256: &str,
    engines: &[MataEngineMode],
    batch_size: usize,
) -> Result<CrossBinaryReport, String> {
    let (baseline_bin, candidate_bin, _, _) =
        verify_baseline_identity(baseline_bin, candidate_bin, expected_baseline_sha256)?;
    let compat: Vec<&MataFuzzCase> = cases.iter().filter(|c| c.baseline_compatible).collect();
    if compat.is_empty() {
        return Err(
            "cross-binary comparison population is empty (0 baseline-compatible cases)".to_string(),
        );
    }
    if engines.is_empty() {
        return Err("cross-binary comparison requires at least one engine".to_string());
    }
    let batch_size = batch_size.max(1);
    let base_engine = RustataEngine::with_cli_binary(&baseline_bin);
    let mut failures = Vec::new();
    let mut passed_cases = 0usize;

    for (batch_idx, chunk) in compat.chunks(batch_size).enumerate() {
        let diff_case = build_batch_diff_case(batch_idx, chunk);
        let base_run = base_engine
            .execute_run(&diff_case)
            .map_err(|e| format!("baseline batch {batch_idx} failed: {e}"))?;
        if !base_run.eof_completed || base_run.eof_rc != 0 {
            return Err(format!(
                "baseline batch {batch_idx} did not reach clean EOF (eof_completed={}, eof_rc={})",
                base_run.eof_completed, base_run.eof_rc
            ));
        }
        if base_run.checkpoints.len() != chunk.len() {
            return Err(format!(
                "baseline batch {batch_idx} returned {} checkpoints for {} cases",
                base_run.checkpoints.len(),
                chunk.len()
            ));
        }

        let mut chunk_ok = vec![true; chunk.len()];
        for &engine in engines {
            let label = engine.as_str().to_string();
            let cand_engine = RustataEngine::with_cli_binary(&candidate_bin)
                .with_env("RUSTATA_MATA_ENGINE", engine.as_str());
            let cand_run = cand_engine
                .execute_run(&diff_case)
                .map_err(|e| format!("candidate({label}) batch {batch_idx} failed: {e}"))?;
            if !cand_run.eof_completed || cand_run.eof_rc != 0 {
                return Err(format!(
                    "candidate({label}) batch {batch_idx} did not reach clean EOF (eof_completed={}, eof_rc={})",
                    cand_run.eof_completed, cand_run.eof_rc
                ));
            }
            if cand_run.checkpoints.len() != chunk.len() {
                return Err(format!(
                    "candidate({label}) batch {batch_idx} returned {} checkpoints for {} cases",
                    cand_run.checkpoints.len(),
                    chunk.len()
                ));
            }
            for (i, case) in chunk.iter().enumerate() {
                if let Some(reason) =
                    validate_expected_observables(case, &base_run.checkpoints[i], "baseline")
                {
                    chunk_ok[i] = false;
                    failures.push(MataFuzzFailure {
                        case_id: case.id.clone(),
                        category: case.category,
                        left_label: "expected_obs".to_string(),
                        right_label: "baseline".to_string(),
                        reason,
                    });
                } else if let Some(reason) =
                    validate_expected_observables(case, &cand_run.checkpoints[i], &label)
                {
                    chunk_ok[i] = false;
                    failures.push(MataFuzzFailure {
                        case_id: case.id.clone(),
                        category: case.category,
                        left_label: "expected_obs".to_string(),
                        right_label: label.clone(),
                        reason,
                    });
                } else if let Some(reason) =
                    compare_obs_bit_identical(&base_run.checkpoints[i], &cand_run.checkpoints[i])
                {
                    chunk_ok[i] = false;
                    failures.push(MataFuzzFailure {
                        case_id: case.id.clone(),
                        category: case.category,
                        left_label: "baseline".to_string(),
                        right_label: label.clone(),
                        reason,
                    });
                }
            }
        }
        passed_cases += chunk_ok.into_iter().filter(|&ok| ok).count();
    }

    Ok(CrossBinaryReport {
        total_cases: compat.len(),
        passed_cases,
        failures,
    })
}

/// Batched live StataNow/SE 19.5 sampling against `candidate_bin` for up to `sample_count`
/// Stata-compatible generated cases (packs `batch_size` cases per multi-checkpoint `.do` run).
pub fn run_live_stata_sample(
    cases: &[MataFuzzCase],
    sample_count: usize,
    candidate_bin: &Path,
    batch_size: usize,
) -> Result<CrossBinaryReport, String> {
    let candidate_bin = std::fs::canonicalize(candidate_bin)
        .map_err(|e| format!("canonicalize candidate {}: {e}", candidate_bin.display()))?;
    let stata = LocalStataEngine::from_env().map_err(|e| format!("stata-se unavailable: {e}"))?;
    let cand = RustataEngine::with_cli_binary(&candidate_bin);
    let sample: Vec<&MataFuzzCase> = cases
        .iter()
        .filter(|c| {
            c.live_stata_compatible
                && (c.category == MataFuzzCategory::OverflowBandAndSpecials
                    || !c.script.contains("e307"))
        })
        .take(sample_count)
        .collect();
    if sample.is_empty() {
        return Err("live Stata sample population is empty (0 live-compatible cases)".to_string());
    }
    let batch_size = batch_size.max(1);
    let mut failures = Vec::new();
    let mut passed_cases = 0usize;

    for (batch_idx, chunk) in sample.chunks(batch_size).enumerate() {
        // Capture ALL observables (including `expected_caught_rcs` like `fuzz_empty_rc` and
        // `out_inval_rc`) on candidate first so every candidate-side caught return code and
        // completion invariant is verified independently BEFORE stripping Stata-excluded keys
        // (`rseed()` serialization strings and Rustata-vs-Stata caught rc differences) for
        // `compare_runs`.
        let full_cand_case = build_batch_diff_case(batch_idx, chunk);
        let mut live_scalar_keys = std::collections::BTreeSet::new();
        let mut live_matrix_keys = std::collections::BTreeSet::new();
        for case in chunk {
            for k in &case.scalar_keys {
                if k == "scalar(out_rng)"
                    || k == "scalar(out_rng_ok)"
                    || k == "scalar(out_rng_err)"
                    || k == "scalar(fuzz_empty_rc)"
                    || k == "scalar(out_inval_rc)"
                {
                    continue;
                }
                live_scalar_keys.insert(k.clone());
            }
            for m in &case.matrix_keys {
                live_matrix_keys.insert(m.clone());
            }
        }
        let live_diff_case = DiffCase::new(
            format!("mata_fuzz_live_{batch_idx:04}"),
            full_cand_case.do_script.clone(),
        )
        .multi_checkpoint(true)
        .optional_scalars(live_scalar_keys.clone())
        .optional_matrices(live_matrix_keys)
        .timeout_secs(120);

        let cr = cand
            .execute_run(&full_cand_case)
            .map_err(|e| format!("candidate failed on batch {batch_idx}: {e}"))?;
        if !cr.eof_completed || cr.eof_rc != 0 {
            return Err(format!(
                "candidate live batch {batch_idx} did not reach clean EOF (eof_completed={}, eof_rc={})",
                cr.eof_completed, cr.eof_rc
            ));
        }
        if cr.checkpoints.len() != chunk.len() {
            return Err(format!(
                "candidate batch {batch_idx} returned {} checkpoints for {} cases",
                cr.checkpoints.len(),
                chunk.len()
            ));
        }
        let mut cand_obs_err: Option<String> = None;
        for (i, case) in chunk.iter().enumerate() {
            if let Some(reason) =
                validate_expected_observables(case, &cr.checkpoints[i], "candidate")
            {
                cand_obs_err = Some(format!("case {}: {reason}", case.id));
                break;
            }
        }
        if let Some(reason) = cand_obs_err {
            failures.push(MataFuzzFailure {
                case_id: format!("live_batch_{batch_idx:04}"),
                category: chunk[0].category,
                left_label: "expected_obs".into(),
                right_label: "candidate".into(),
                reason,
            });
            continue;
        }

        let sr = stata
            .execute_run(&live_diff_case)
            .map_err(|e| format!("live stata failed on batch {batch_idx}: {e}"))?;
        if !sr.eof_completed || sr.eof_rc != 0 {
            return Err(format!(
                "live stata batch {batch_idx} did not reach clean EOF (eof_completed={}, eof_rc={})",
                sr.eof_completed, sr.eof_rc
            ));
        }
        if sr.checkpoints.len() != chunk.len() {
            return Err(format!(
                "live stata batch {batch_idx} returned {} checkpoints for {} cases",
                sr.checkpoints.len(),
                chunk.len()
            ));
        }
        if let Some((i, _)) = sr
            .checkpoints
            .iter()
            .enumerate()
            .find(|(_, c)| !c.completed)
        {
            failures.push(MataFuzzFailure {
                case_id: chunk[i].id.clone(),
                category: chunk[i].category,
                left_label: "stata-se".into(),
                right_label: "candidate".into(),
                reason: "live stata checkpoint did not complete".into(),
            });
            continue;
        }

        let mut cr_for_live = cr;
        for cp in &mut cr_for_live.checkpoints {
            cp.scalars.retain(|k, _| live_scalar_keys.contains(k));
        }
        match compare_runs(&live_diff_case, &sr, &cr_for_live) {
            Ok(()) => passed_cases += chunk.len(),
            Err(rep) => {
                failures.push(MataFuzzFailure {
                    case_id: format!("live_batch_{batch_idx:04}"),
                    category: chunk[0].category,
                    left_label: "stata-se".into(),
                    right_label: "candidate".into(),
                    reason: rep.to_string(),
                });
            }
        }
    }

    Ok(CrossBinaryReport {
        total_cases: sample.len(),
        passed_cases,
        failures,
    })
}

/// Time-boxed in-process burst runner: keeps generating deterministic stratified cases until
/// `duration_secs` elapses (or `min_cases` are run), returning the aggregated report.
pub fn run_in_process_burst(
    seed: u64,
    min_cases: usize,
    duration_secs: f64,
    opts: GeneratorOptions,
    engines: &[MataEngineMode],
) -> MataFuzzReport {
    use std::time::{Duration, Instant};

    let started = Instant::now();
    let deadline = Duration::from_secs_f64(duration_secs.max(0.0));
    let mut total_cases = 0usize;
    let mut passed_cases = 0usize;
    let mut failures = Vec::new();
    let mut counters_by_mode: BTreeMap<String, ModeCounterSummary> = BTreeMap::new();
    let mut category_histogram: BTreeMap<String, CategoryStats> = BTreeMap::new();
    let mut round = 0u64;
    let chunk_size = 64usize;

    loop {
        let batch_seed = seed.wrapping_add(round.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let cases = generate_mata_cases(batch_seed, chunk_size, opts);
        let rep = run_in_process_matrix(batch_seed, &cases, engines);
        total_cases += rep.total_cases;
        passed_cases += rep.passed_cases;
        failures.extend(rep.failures);
        for (mode, c) in rep.counters_by_mode {
            let entry = counters_by_mode.entry(mode).or_default();
            entry.ast_calls += c.ast_calls;
            entry.bytecode_calls += c.bytecode_calls;
            entry.quick_win_ops += c.quick_win_ops;
            entry.simd_ops += c.simd_ops;
            entry.fused_ops += c.fused_ops;
            entry.lazy_transpose_ops += c.lazy_transpose_ops;
            entry.parallel_loops += c.parallel_loops;
            entry.parallel_loop_iters += c.parallel_loop_iters;
        }
        for (cat, st) in rep.category_histogram {
            let entry = category_histogram.entry(cat).or_default();
            entry.total += st.total;
            entry.passed += st.passed;
        }
        round += 1;
        if !failures.is_empty() || (total_cases >= min_cases && started.elapsed() >= deadline) {
            break;
        }
    }

    MataFuzzReport {
        seed,
        total_cases,
        passed_cases,
        failures,
        counters_by_mode,
        category_histogram,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{MissingTag as SchemaMissingTag, StripedMatrix};

    fn sample_session_snap() -> SessionBitSnap {
        let mut scalars = BTreeMap::new();
        scalars.insert("x".into(), ScalarBitSnap::Float(1.0_f64.to_bits()));
        scalars.insert("m".into(), ScalarBitSnap::Missing(".a".into()));
        let mut matrices = BTreeMap::new();
        matrices.insert(
            "A".into(),
            MatrixBitSnap {
                rows: 1,
                cols: 2,
                cells: vec![
                    CellBitSnap::Finite(0.0_f64.to_bits()),
                    CellBitSnap::Missing(".a".into()),
                ],
            },
        );
        let mut mata_globals = BTreeMap::new();
        mata_globals.insert(
            "G".into(),
            MataValueBitSnap::Real {
                rows: 1,
                cols: 2,
                bits: vec![
                    MataReal::new(1.0).to_stata_double().to_bits(),
                    MataReal::new(0.0).to_stata_double().to_bits(),
                ],
            },
        );
        SessionBitSnap {
            rc: 0,
            rng_state: "XMT64_STATE_A".into(),
            scalars,
            matrices,
            mata_globals,
            anon_targets: BTreeMap::new(),
        }
    }

    fn sample_obs() -> CapturedObservation {
        let mut scalars = BTreeMap::new();
        scalars.insert("scalar(x)".into(), ScalarValue::Float(1.0));
        scalars.insert(
            "scalar(m)".into(),
            ScalarValue::Missing(SchemaMissingTag::A),
        );
        scalars.insert(
            "scalar(out_rng)".into(),
            ScalarValue::String("XMT64_A".into()),
        );
        let mut matrices = BTreeMap::new();
        matrices.insert(
            "A".into(),
            StripedMatrix {
                rows: 1,
                cols: 2,
                row_stripes: vec![("".into(), "r1".into())],
                col_stripes: vec![("".into(), "c1".into()), ("".into(), "c2".into())],
                values: vec![
                    NumericCell::Finite(0.0),
                    NumericCell::Missing(SchemaMissingTag::A),
                ],
            },
        );
        CapturedObservation {
            observed_rc: 0,
            scalars,
            matrices,
            sample: None,
            dataset: None,
            stdout: String::new(),
            output_files: BTreeMap::new(),
            completed: true,
        }
    }

    /// T00a mutation self-tests proving the comparator rejects all 6 required fault classes:
    /// (a) 1-ULP `to_bits()` diff, (b) `+0.0` vs `-0.0`, (c) `.a` vs `.b` missing-tag mismatch,
    /// (d) `mt64` RNG state drift, (e) return-code mismatch, and (f) zero hits on expected counter.
    #[test]
    fn fuzzer_comparator_rejects_all_six_mutation_classes() {
        let base = sample_session_snap();
        assert!(base.diff(&base).is_none());

        let base_obs = sample_obs();
        assert!(compare_obs_bit_identical(&base_obs, &base_obs).is_none());

        // (a) 1-ULP to_bits() diff
        let mut ulp_snap = base.clone();
        let one_plus_ulp = f64::from_bits(1.0_f64.to_bits() + 1);
        ulp_snap
            .scalars
            .insert("x".into(), ScalarBitSnap::Float(one_plus_ulp.to_bits()));
        assert!(
            base.diff(&ulp_snap).is_some(),
            "SessionBitSnap must reject 1-ULP scalar diff"
        );
        let mut ulp_obs = base_obs.clone();
        ulp_obs
            .scalars
            .insert("scalar(x)".into(), ScalarValue::Float(one_plus_ulp));
        assert!(
            compare_obs_bit_identical(&base_obs, &ulp_obs).is_some(),
            "compare_obs_bit_identical must reject 1-ULP diff"
        );

        // (b) +0.0 vs -0.0
        let mut negz_snap = base.clone();
        negz_snap.mata_globals.insert(
            "G".into(),
            MataValueBitSnap::Real {
                rows: 1,
                cols: 2,
                bits: vec![
                    MataReal::new(1.0).to_stata_double().to_bits(),
                    MataReal::new(-0.0).to_stata_double().to_bits(),
                ],
            },
        );
        assert!(
            base.diff(&negz_snap).is_some(),
            "SessionBitSnap must reject +0.0 vs -0.0"
        );
        let mut negz_obs = base_obs.clone();
        negz_obs.matrices.get_mut("A").unwrap().values[0] = NumericCell::Finite(-0.0);
        assert!(
            compare_obs_bit_identical(&base_obs, &negz_obs).is_some(),
            "compare_obs_bit_identical must reject +0.0 vs -0.0"
        );

        // (c) .a vs .b missing-tag mismatch
        let mut tag_snap = base.clone();
        tag_snap
            .scalars
            .insert("m".into(), ScalarBitSnap::Missing(".b".into()));
        assert!(
            base.diff(&tag_snap).is_some(),
            "SessionBitSnap must reject .a vs .b missing tag"
        );
        let mut tag_obs = base_obs.clone();
        tag_obs.scalars.insert(
            "scalar(m)".into(),
            ScalarValue::Missing(SchemaMissingTag::B),
        );
        assert!(
            compare_obs_bit_identical(&base_obs, &tag_obs).is_some(),
            "compare_obs_bit_identical must reject .a vs .b missing tag"
        );

        // (d) mt64 RNG state / draw-count drift
        let mut rng_snap = base.clone();
        rng_snap.rng_state = "XMT64_STATE_B".into();
        assert!(
            base.diff(&rng_snap).is_some(),
            "SessionBitSnap must reject mt64 RNG drift"
        );
        let mut rng_obs = base_obs.clone();
        rng_obs.scalars.insert(
            "scalar(out_rng)".into(),
            ScalarValue::String("XMT64_B".into()),
        );
        assert!(
            compare_obs_bit_identical(&base_obs, &rng_obs).is_some(),
            "compare_obs_bit_identical must reject RNG state drift"
        );

        // (e) return-code mismatch
        let mut rc_snap = base.clone();
        rc_snap.rc = 3200;
        assert!(
            base.diff(&rc_snap).is_some(),
            "SessionBitSnap must reject rc mismatch"
        );
        let mut rc_obs = base_obs.clone();
        rc_obs.observed_rc = 3200;
        assert!(
            compare_obs_bit_identical(&base_obs, &rc_obs).is_some(),
            "compare_obs_bit_identical must reject rc mismatch"
        );

        // (f) zero hits on ANY expected execution-path counter (start from a complete PASSING
        // 2-mode report so each single-field mutation proves that exact check fires, never masked
        // by a missing mode key).
        let engines = [MataEngineMode::Ast, MataEngineMode::Bytecode];
        let mut good_counters = BTreeMap::new();
        good_counters.insert(
            "ast".into(),
            ModeCounterSummary {
                ast_calls: 10,
                quick_win_ops: 5,
                simd_ops: 5,
                ..Default::default()
            },
        );
        good_counters.insert(
            "bytecode".into(),
            ModeCounterSummary {
                bytecode_calls: 10,
                quick_win_ops: 5,
                simd_ops: 5,
                fused_ops: 3,
                lazy_transpose_ops: 3,
                ..Default::default()
            },
        );
        let good_report = MataFuzzReport {
            seed: 1,
            total_cases: 1,
            passed_cases: 1,
            failures: vec![],
            counters_by_mode: good_counters,
            category_histogram: BTreeMap::new(),
        };
        assert!(
            verify_expected_counters(&good_report, &engines).is_ok(),
            "baseline 2-mode counter report must pass before single-field mutation"
        );
        type CounterMutator = (&'static str, fn(&mut BTreeMap<String, ModeCounterSummary>));
        let mutations: &[CounterMutator] = &[
            ("zero ast_calls", |m| {
                m.get_mut("ast").unwrap().ast_calls = 0
            }),
            ("nonzero ast bytecode_calls", |m| {
                m.get_mut("ast").unwrap().bytecode_calls = 1
            }),
            ("zero bytecode_calls", |m| {
                m.get_mut("bytecode").unwrap().bytecode_calls = 0
            }),
            ("zero bytecode simd_ops", |m| {
                m.get_mut("bytecode").unwrap().simd_ops = 0
            }),
            ("zero ast quick_win_ops", |m| {
                m.get_mut("ast").unwrap().quick_win_ops = 0
            }),
            ("zero bytecode fused_ops", |m| {
                m.get_mut("bytecode").unwrap().fused_ops = 0
            }),
            ("zero bytecode lazy_transpose_ops", |m| {
                m.get_mut("bytecode").unwrap().lazy_transpose_ops = 0
            }),
        ];
        for (label, mutate) in mutations {
            let mut mutated = good_report.clone();
            mutate(&mut mutated.counters_by_mode);
            assert!(
                verify_expected_counters(&mutated, &engines).is_err(),
                "verify_expected_counters must reject mutation: {label}"
            );
        }

        // (g) Fail-closed checkpoint completion, missing observable, and baseline identity checks.
        let mut incomplete_obs = base_obs.clone();
        incomplete_obs.completed = false;
        assert!(
            compare_obs_bit_identical(&incomplete_obs, &incomplete_obs).is_some(),
            "compare_obs_bit_identical must reject completed=false even when both sides agree"
        );
        let sample_case = MataFuzzCase {
            id: "unit_case".into(),
            category: MataFuzzCategory::Aliasing,
            script: String::new(),
            expected_rc: 0,
            expected_caught_rcs: vec![("x", 1)],
            scalar_keys: vec![scalar_key::scalar("x"), scalar_key::scalar("m")],
            matrix_keys: vec!["A".into()],
            baseline_compatible: true,
            live_stata_compatible: true,
        };
        assert!(validate_expected_observables(&sample_case, &base_obs, "cand").is_none());
        let mut missing_mat = base_obs.clone();
        missing_mat.matrices.clear();
        assert!(
            validate_expected_observables(&sample_case, &missing_mat, "cand").is_some(),
            "missing expected matrix observable must fail closed"
        );
        let mut bad_caught = base_obs.clone();
        bad_caught
            .scalars
            .insert(scalar_key::scalar("x"), ScalarValue::Float(0.0));
        assert!(
            validate_expected_observables(&sample_case, &bad_caught, "cand").is_some(),
            "wrong expected_caught_rcs scalar must fail closed"
        );
        // F6: fractional caught rc (e.g. 1.5 for expected 1) and -0.0 for 0 must fail closed.
        let mut frac_caught = base_obs.clone();
        frac_caught
            .scalars
            .insert(scalar_key::scalar("x"), ScalarValue::Float(1.5));
        assert!(
            validate_expected_observables(&sample_case, &frac_caught, "cand").is_some(),
            "fractional caught rc 1.5 must be rejected for expected 1"
        );
        let zero_rc_case = MataFuzzCase {
            expected_caught_rcs: vec![("x", 0)],
            ..sample_case.clone()
        };
        let mut negz_caught = base_obs.clone();
        negz_caught
            .scalars
            .insert(scalar_key::scalar("x"), ScalarValue::Float(-0.0));
        assert!(
            validate_expected_observables(&zero_rc_case, &negz_caught, "cand").is_some(),
            "-0.0 caught rc must be rejected for expected 0"
        );

        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("bin_a");
        let f2 = dir.path().join("bin_b");
        let f3 = dir.path().join("bin_c");
        std::fs::write(&f1, b"baseline-bytes").unwrap();
        std::fs::write(&f2, b"baseline-bytes").unwrap();
        std::fs::write(&f3, b"candidate-bytes").unwrap();
        let f1_sha = sha256_file_hex(&f1).unwrap();
        assert!(
            verify_baseline_identity(&f1, &f3, "").is_err(),
            "empty baseline SHA-256 must fail closed"
        );
        assert!(
            verify_baseline_identity(&f1, &f1, &f1_sha).is_err(),
            "same-path self-comparison must fail closed"
        );
        assert!(
            verify_baseline_identity(&f1, &f2, &f1_sha).is_err(),
            "same-hash self-comparison must fail closed"
        );
        assert!(verify_baseline_identity(&f1, &f3, &f1_sha).is_ok());
        assert!(
            verify_baseline_identity(&f1, &f3, "0000").is_err(),
            "wrong expected_baseline_sha256 must fail closed"
        );
        // F5: empty populations must fail closed.
        let empty_in_proc = run_in_process_matrix(1, &[], &engines);
        assert!(
            !empty_in_proc.is_ok(),
            "0-case in-process run must fail closed"
        );
        assert!(
            run_cross_binary_matrix_verified(&[], &f1, &f3, &f1_sha, &engines, 10).is_err(),
            "0-case cross-binary run must fail closed"
        );

        // F8: lossless logical pointer identity in AssocArray and pointer matrices.
        let mk_snap = |engine: MataEngineMode, script: &str| {
            let mut s = StataSession::new(std::env::temp_dir());
            s.mata_vm_mut().set_engine_mode(engine);
            s.run_script(script).unwrap();
            SessionBitSnap::capture(&s, 0)
        };
        let p_x = mk_snap(
            MataEngineMode::Ast,
            "mata:\nstruct S {\n    real scalar a, b\n}\nx = 1\ny = 2\ns = S()\nA = asarray_create(\"pointer\", 1)\nasarray(A, &x, 10)\nasarray(A, &s.a, 20)\nend\n",
        );
        let p_x_bc = mk_snap(
            MataEngineMode::Bytecode,
            "mata:\nstruct S {\n    real scalar a, b\n}\nx = 1\ny = 2\ns = S()\nA = asarray_create(\"pointer\", 1)\nasarray(A, &x, 10)\nasarray(A, &s.a, 20)\nend\n",
        );
        let p_y = mk_snap(
            MataEngineMode::Ast,
            "mata:\nstruct S {\n    real scalar a, b\n}\nx = 1\ny = 2\ns = S()\nA = asarray_create(\"pointer\", 1)\nasarray(A, &y, 10)\nasarray(A, &s.a, 20)\nend\n",
        );
        let p_sb = mk_snap(
            MataEngineMode::Ast,
            "mata:\nstruct S {\n    real scalar a, b\n}\nx = 1\ny = 2\ns = S()\nA = asarray_create(\"pointer\", 1)\nasarray(A, &x, 10)\nasarray(A, &s.b, 20)\nend\n",
        );
        assert!(
            p_x.diff(&p_x_bc).is_none(),
            "AST and Bytecode must produce identical canonical pointer AssocArray snapshots"
        );
        assert!(
            p_x.diff(&p_y).is_some(),
            "AssocArray {{&x => 10}} vs {{&y => 10}} must produce distinct snapshots"
        );
        assert!(
            p_x.diff(&p_sb).is_some(),
            "AssocArray {{&s.a => 20}} vs {{&s.b => 20}} must produce distinct snapshots"
        );
        // Anonymous pointer targets capture pointee contents cycle-safely.
        let p_anon1 = mk_snap(MataEngineMode::Ast, "mata: p = &(1 + 1)\n");
        let p_anon2 = mk_snap(MataEngineMode::Ast, "mata: p = &(1 + 2)\n");
        assert!(
            p_anon1.diff(&p_anon2).is_some(),
            "p = &(1+1) vs p = &(1+2) must produce distinct anonymous pointee snapshots"
        );
        let p_cycle = mk_snap(
            MataEngineMode::Ast,
            "mata:\np = &(1 + 1)\nq = &p\n*q = q\nend\n",
        );
        assert!(p_cycle.diff(&p_cycle).is_none());
    }
}
