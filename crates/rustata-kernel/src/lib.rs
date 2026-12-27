//! Pure-Rust Stata execution engine library.
//!
//! Zero Python delegates, zero external YAML admission matrices or `support_root`.

pub mod byte_text;
pub mod commands;
pub mod dataset;
pub mod estimation;
pub mod expr;
pub mod inspection;
pub mod mata_host;
pub mod parallel;
pub mod plot;
pub mod runtime;
pub mod session;
pub mod stata_parser;
pub mod state_root;

pub use dataset::{
    BYTE_MISSING_BASE, CHAR_TARGET_DTA, CHAR_TS_PANEL, CHAR_TS_VAR, ColumnData,
    DOUBLE_MISSING_BASE_BITS, DOUBLE_MISSING_MAX_BITS, DOUBLE_MISSING_STEP_BITS,
    FIXED_STR_INLINE_MAX_WIDTH, FLOAT_MISSING_BASE_BITS, FLOAT_MISSING_MAX_BITS,
    FLOAT_MISSING_STEP_BITS, FixedStr, FixedStrColumn, INT_MISSING_BASE, LONG_MISSING_BASE,
    MAX_FIXED_STR_WIDTH, MAX_STATA_BYTE, MAX_STATA_DOUBLE, MAX_STATA_FLOAT, MAX_STATA_INT,
    MAX_STATA_LONG, MIN_STATA_BYTE, MIN_STATA_DOUBLE, MIN_STATA_FLOAT, MIN_STATA_INT,
    MIN_STATA_LONG, MergeCountEntry, MergeCountKind, MergeCounts, PackedByte, PackedCol,
    PackedDouble, PackedFloat, PackedInt, PackedLong, PackedNum, PanelDeclaration, PanelGap,
    StataDataset, StataNum, StataStorageType, StataValue, StataVariable, StrLValue, TypedNum,
    first_panel_gap, merge_column_counts, panel_declaration, read_dta, write_dta,
    write_dta_checked,
};
pub use inspection::{
    CandidateEntrypoint, EntrypointKind, FindingKind, InspectionFinding, InventoryError,
    ProjectAssetKind, ProjectInventory, ProjectInventoryEntry,
};
pub use plot::{
    AxisSpec, AxisTick, CoefEntry, HistogramBin, HistogramScale, LayerStyle, LegendPosition,
    LegendSpec, Orientation, PlotKind, PlotLayer, PlotPanel, PlotSpec, SERIES_PALETTE_SLOTS,
};
pub use runtime::expr::ByGroupContext;
pub use runtime::{
    ByPrefix, ado_loader, control_flow, execute_source, expr_ext, macros, source, split_by_prefix,
};
pub use session::{
    CURRENT_TRANSCRIPT_SCHEMA_VERSION, CancelToken, ColumnHistogram, ColumnSummary,
    CommunityDispatchPolicy, ExecutionOutcome, ExecutionTraceEntry, INTERRUPTED_RC, MatrixCell,
    MemoryDirEntry, MemoryFs, MissingTagCount, NETWORK_DENIED_PREFIX, NETWORK_DENIED_RC,
    NetworkPolicy, OFFLINE_ENV, OutputSink, PathAccess, PathDenied, PersistedTranscript,
    ProgramClass, ProgramLine, ReturnStore, SHELL_DENIED_PREFIX, SHELL_DENIED_RC,
    SessionCheckpoint, SessionError, ShellPolicy, StataMatrix, StataMissing, StataScalar,
    StataSession, StoredEstimateSlot, TraceKind, TranscriptEntry, TranscriptOrigin, UserProgram,
    VIRTUAL_ADO_ROOT, VIRTUAL_TEMP_ROOT, VIRTUAL_WORKSPACE_ROOT, ValueCount,
    WORKSPACE_DENIED_PREFIX, WORKSPACE_DENIED_RC, WorkspaceDelta, WorkspaceDeltaMeta,
    WorkspaceFileMeta, WorkspaceRootPolicy, append_transcript_entries, env_offline_enabled,
    format_stata_number, load_transcript, reserve_session_sequence, save_transcript,
    transcript_path, validate_session_id,
};
pub use stata_parser::{
    CommandArgument, CommandOption, CommandPrefix, CommandRestriction, DiagnosticKind,
    DiagnosticSeverity, ParsedCommandNode, ParsedScript, ParserDiagnostic, PrefixKind,
    RestrictionKind, SourceContext, SourcePosition, SourceSpan, StataParser, parse_command_shape,
};
pub use state_root::StateRoot;

/// Evict all retained Mata `ScratchPool` buffers across live VMs. Returns `true` iff at least one
/// retained byte was freed (signaling that a failed allocation is worth retrying once).
#[inline]
pub fn evict_mata_scratch_pools() -> bool {
    rustata_mata::value::evict_scratch_pools()
}

/// Process-wide [`std::alloc::GlobalAlloc`] wrapper over [`std::alloc::System`] that transparently
/// evicts retained Mata `ScratchPool` buffers and retries once on any allocation failure.
///
/// Hot path (non-null allocation) adds a single predicted-not-taken null check; the eviction helper
/// uses `try_lock` only and performs zero heap allocations, preventing any re-entry deadlock.
pub struct EvictingSystemAlloc;

impl EvictingSystemAlloc {
    #[cold]
    #[inline(never)]
    unsafe fn evict_and_alloc(layout: std::alloc::Layout) -> *mut u8 {
        use std::alloc::GlobalAlloc as _;
        if evict_mata_scratch_pools() {
            // SAFETY: caller upholds `GlobalAlloc::alloc` preconditions.
            unsafe { std::alloc::System.alloc(layout) }
        } else {
            std::ptr::null_mut()
        }
    }

    #[cold]
    #[inline(never)]
    unsafe fn evict_and_alloc_zeroed(layout: std::alloc::Layout) -> *mut u8 {
        use std::alloc::GlobalAlloc as _;
        if evict_mata_scratch_pools() {
            // SAFETY: caller upholds `GlobalAlloc::alloc_zeroed` preconditions.
            unsafe { std::alloc::System.alloc_zeroed(layout) }
        } else {
            std::ptr::null_mut()
        }
    }

    #[cold]
    #[inline(never)]
    unsafe fn evict_and_realloc(
        ptr: *mut u8,
        layout: std::alloc::Layout,
        new_size: usize,
    ) -> *mut u8 {
        use std::alloc::GlobalAlloc as _;
        if evict_mata_scratch_pools() {
            // SAFETY: failed `System.realloc` left `ptr` valid and untouched; caller upholds
            // `GlobalAlloc::realloc` preconditions.
            unsafe { std::alloc::System.realloc(ptr, layout, new_size) }
        } else {
            std::ptr::null_mut()
        }
    }
}

// SAFETY: Every method delegates directly to `std::alloc::System` with identical layout/pointer
// contracts; on null return, `evict_mata_scratch_pools()` drops only unrelated pooled Mata scratch
// buffers via `try_lock` (never allocating) before retrying the exact same `System` call once.
unsafe impl std::alloc::GlobalAlloc for EvictingSystemAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: caller upholds `GlobalAlloc::alloc` preconditions.
        let ptr = unsafe { std::alloc::System.alloc(layout) };
        if !ptr.is_null() {
            return ptr;
        }
        // SAFETY: same layout preconditions.
        unsafe { Self::evict_and_alloc(layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: caller upholds `GlobalAlloc::alloc_zeroed` preconditions.
        let ptr = unsafe { std::alloc::System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            return ptr;
        }
        // SAFETY: same layout preconditions.
        unsafe { Self::evict_and_alloc_zeroed(layout) }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        // SAFETY: caller upholds `GlobalAlloc::realloc` preconditions.
        let new_ptr = unsafe { std::alloc::System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            return new_ptr;
        }
        // SAFETY: failed `System.realloc` preserved `ptr`; same preconditions.
        unsafe { Self::evict_and_realloc(ptr, layout, new_size) }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: caller upholds `GlobalAlloc::dealloc` preconditions.
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
}
