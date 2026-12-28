//! Canonical built-in argument mutation and side-effect contracts.
//!
//! Every registered Mata built-in carries a [`BuiltinMeta`] declaring:
//! 1. [`ArgModeSpec`]: per-arity argument mutation contract (`ReadOnly`, `InspectsLvalue`,
//!    `ViewTarget`, `MutateSlot(u32)`, or `MutateRefRequired(u32)`).
//! 2. [`BuiltinEffects`]: bitflags describing host reads/writes, RNG draws, Stata re-entry,
//!    user callbacks, and stateful VM runtime access (files, regex captures, timers, globals).
//!
//! Fail-safe invariant: any unannotated entry in `register_builtins!` defaults to
//! [`BuiltinMeta::CONSERVATIVE_DEFAULT`] (`MutateSlot(u32::MAX)`, all side-effect flags set,
//! `explicit: false`), so newly added built-ins can never silently borrow mutating arguments.
//! The unit test suite additionally asserts that every live registered built-in has
//! `meta.explicit == true`.

/// Per-call argument mutation mode resolved for a specific argument count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinArgMode {
    /// Built-in only reads its arguments; never calls `c.set` or `c.arg_mut` and does not inspect
    /// argument lvalue/rvalue status. Safe for zero-copy [`crate::vm::Arg::ReadOnlyRef`].
    ReadOnly,
    /// Built-in never mutates arguments, but inspects whether an argument is a temporary rvalue
    /// vs. variable lvalue (`isfleeting()`). Safe for [`crate::vm::Arg::ReadOnlyRef`] carrying the
    /// exact syntactic `fleeting: bool` flag.
    InspectsLvalue,
    /// Built-in binds argument `0` to a dataset view (`st_view`, `st_sview`, `st_subview`,
    /// `panelsubview`) via `c.set(0, MataValue::View(_))`.
    ViewTarget,
    /// Built-in may call `c.set(i, ...)` for any argument index `i` whose bit `(1u32 << i)` is set.
    /// The conservative sentinel `MutateSlot(u32::MAX)` permits both `c.set` and `c.arg_mut`.
    MutateSlot(u32),
    /// Built-in calls `c.arg_mut(i)` for any argument index `i` whose bit `(1u32 << i)` is set
    /// (requiring a variable/member lvalue and raising `r(3011)` on rvalue temporaries, e.g.
    /// `asarray` 3-arg insert, `asarray_remove`, `asarray_notfound` 2-arg).
    MutateRefRequired(u32),
}

impl BuiltinArgMode {
    /// Whether `c.set(arg_idx, ...)` is permitted under this contract.
    #[inline]
    #[must_use]
    pub(crate) const fn allows_set(self, arg_idx: usize) -> bool {
        if arg_idx >= 32 {
            return false;
        }
        match self {
            Self::ReadOnly | Self::InspectsLvalue | Self::MutateRefRequired(_) => false,
            Self::ViewTarget => arg_idx == 0,
            Self::MutateSlot(mask) => (mask & (1u32 << arg_idx)) != 0,
        }
    }

    /// Whether `c.arg_mut(arg_idx)` is permitted under this contract.
    #[inline]
    #[must_use]
    pub(crate) const fn allows_arg_mut(self, arg_idx: usize) -> bool {
        if arg_idx >= 32 {
            return false;
        }
        match self {
            Self::MutateRefRequired(mask) => (mask & (1u32 << arg_idx)) != 0,
            Self::MutateSlot(u32::MAX) => true,
            _ => false,
        }
    }

    /// Whether the built-in may receive borrowed [`crate::vm::Arg::ReadOnlyRef`] arguments without
    /// promoting locals to `SlotStore` slots.
    #[inline]
    #[must_use]
    pub(crate) const fn allows_readonly_ref(self) -> bool {
        matches!(self, Self::ReadOnly | Self::InspectsLvalue)
    }

    /// Bitmask of argument positions that may be mutated (`c.set` or `c.arg_mut`).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    #[inline]
    #[must_use]
    pub(crate) const fn mutated_mask(self) -> u32 {
        match self {
            Self::ReadOnly | Self::InspectsLvalue => 0,
            Self::ViewTarget => 1 << 0,
            Self::MutateSlot(mask) | Self::MutateRefRequired(mask) => mask,
        }
    }
}

/// Arity-dependent argument mutation specification for a Mata built-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArgModeSpec {
    /// Same [`BuiltinArgMode`] at every arity.
    Fixed(BuiltinArgMode),
    /// `ReadOnly` when `argc < min_mut_arity`, and `mode` when `argc >= min_mut_arity`.
    MutateFromArity {
        min_mut_arity: u8,
        mode: BuiltinArgMode,
    },
    /// Always mutates `base_mask` via `MutateSlot`, and additionally mutates `extra_mask` when
    /// `argc >= extra_arity`.
    MutateBasePlusFromArity {
        base_mask: u32,
        extra_arity: u8,
        extra_mask: u32,
    },
}

impl ArgModeSpec {
    /// Resolve the concrete [`BuiltinArgMode`] for a call with `argc` arguments.
    #[inline]
    #[must_use]
    pub(crate) const fn mode_for_arity(self, argc: usize) -> BuiltinArgMode {
        match self {
            Self::Fixed(mode) => mode,
            Self::MutateFromArity {
                min_mut_arity,
                mode,
            } => {
                if argc >= min_mut_arity as usize {
                    mode
                } else {
                    BuiltinArgMode::ReadOnly
                }
            }
            Self::MutateBasePlusFromArity {
                base_mask,
                extra_arity,
                extra_mask,
            } => {
                if argc >= extra_arity as usize {
                    BuiltinArgMode::MutateSlot(base_mask | extra_mask)
                } else {
                    BuiltinArgMode::MutateSlot(base_mask)
                }
            }
        }
    }
}

/// Side-effect bitflags for a Mata built-in (`0 == PURE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct BuiltinEffects(u16);

impl BuiltinEffects {
    /// Referentially transparent given its inputs (no host/RNG/re-entry/callback/runtime state).
    pub(crate) const PURE: Self = Self(0);
    /// Reads Stata host state (dataset, scalars, matrices, macros, cwd, filesystem, c-class).
    pub(crate) const READS_HOST: Self = Self(1 << 0);
    /// Mutates Stata host state (dataset, scalars, matrices, macros, display output, filesystem).
    pub(crate) const WRITES_HOST: Self = Self(1 << 1);
    /// Consumes or mutates the random number generator state.
    pub(crate) const DRAWS_RNG: Self = Self(1 << 2);
    /// Re-enters the Stata command interpreter (`stata()`, `_stata()`).
    pub(crate) const REENTERS_STATA: Self = Self(1 << 3);
    /// Invokes a user-defined Mata callback (`optimize()`, `_optimize()`).
    pub(crate) const INVOKES_CALLBACK: Self = Self(1 << 4);
    /// Reads or mutates VM-internal runtime state (open files, regex captures, timers, globals,
    /// caller `args()`).
    pub(crate) const STATEFUL_RUNTIME: Self = Self(1 << 5);

    /// Conservative union of all side-effect flags (used by `CONSERVATIVE_DEFAULT`).
    pub(crate) const ALL: Self = Self(
        Self::READS_HOST.0
            | Self::WRITES_HOST.0
            | Self::DRAWS_RNG.0
            | Self::REENTERS_STATA.0
            | Self::INVOKES_CALLBACK.0
            | Self::STATEFUL_RUNTIME.0,
    );

    #[inline]
    #[must_use]
    pub(crate) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    #[must_use]
    pub(crate) const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    #[inline]
    #[must_use]
    pub(crate) const fn is_pure(self) -> bool {
        self.0 == 0
    }

    /// True iff this built-in has ONLY [`Self::DRAWS_RNG`] and zero other side-effect flags
    /// (host reads/writes, Stata re-entry, callbacks, or stateful runtime).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    #[inline]
    #[must_use]
    pub(crate) const fn is_only_rng(self) -> bool {
        self.0 == Self::DRAWS_RNG.0
    }
}

/// Static per-call `mt64` RNG draw contract for a Mata built-in.
///
/// Only built-ins whose exact draw count and stream kind (`rng_uniform` vs `rng_normal`) can be
/// proven statically from loop-invariant arguments are admitted for fixed-draw pre-draw; all
/// rejection-sampling, data-dependent, or stateful RNG built-ins fail closed.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinRngContract {
    /// `runiform(r, c [, a, b])` / `uniform(r, c [, a, b])`: exactly `r * c` uniform draws.
    UniformMatrix { r_arg: u8, c_arg: u8 },
    /// `rnormal(r, c, m, s)`: exactly `r * c` standard-normal draws.
    NormalMatrix { r_arg: u8, c_arg: u8 },
    /// `unorder(n)`: exactly `n` uniform draws.
    UniformCount { n_arg: u8 },
    /// `jumble(X)` / `_jumble(X)`: exactly `rows(X)` uniform draws.
    UniformRowsOf { mat_arg: u8 },
    /// `rdiscrete(r, c, p)`: exactly `2 * r * c` uniform draws.
    UniformDoubleMatrix { r_arg: u8, c_arg: u8 },
}

/// Canonical parallel-loop eligibility classification for a registered Mata built-in.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinParallelSafety {
    /// Referentially transparent (zero host/RNG/re-entry/callback/runtime state).
    /// `mutated_arg_mask` indicates argument positions (`1 << i`) that may be mutated in place.
    Pure { mutated_arg_mask: u32 },
    /// Pure except for a statically certified fixed-draw `mt64` RNG contract.
    FixedRng {
        mutated_arg_mask: u32,
        rng: BuiltinRngContract,
    },
    /// Impure (host I/O, host formatter, Stata state/re-entry, callbacks, stateful runtime,
    /// variable-draw RNG, or unannotated conservative default). Must fail closed and run serially.
    Disallowed,
}

/// Complete effect and argument-mutation contract attached to every registered built-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BuiltinMeta {
    pub(crate) arg_mode: ArgModeSpec,
    pub(crate) effects: BuiltinEffects,
    /// `true` iff explicitly annotated in `register_builtins!`; `false` ONLY on the fail-safe
    /// [`Self::CONSERVATIVE_DEFAULT`].
    pub(crate) explicit: bool,
}

impl Default for BuiltinMeta {
    #[inline]
    fn default() -> Self {
        Self::CONSERVATIVE_DEFAULT
    }
}

impl BuiltinMeta {
    /// Fail-safe default for any unannotated built-in: promotes every argument to a slot and
    /// assumes all side effects.
    pub(crate) const CONSERVATIVE_DEFAULT: Self = Self {
        arg_mode: ArgModeSpec::Fixed(BuiltinArgMode::MutateSlot(u32::MAX)),
        effects: BuiltinEffects::ALL,
        explicit: false,
    };

    /// Pure, read-only built-in (zero argument mutations, zero side effects).
    pub(crate) const PURE_READONLY: Self = Self {
        arg_mode: ArgModeSpec::Fixed(BuiltinArgMode::ReadOnly),
        effects: BuiltinEffects::PURE,
        explicit: true,
    };

    #[inline]
    #[must_use]
    pub(crate) const fn explicit(arg_mode: ArgModeSpec, effects: BuiltinEffects) -> Self {
        Self {
            arg_mode,
            effects,
            explicit: true,
        }
    }

    #[inline]
    #[must_use]
    pub(crate) const fn readonly(effects: BuiltinEffects) -> Self {
        Self::explicit(ArgModeSpec::Fixed(BuiltinArgMode::ReadOnly), effects)
    }

    #[inline]
    #[must_use]
    pub(crate) const fn mutate_slot(mask: u32, effects: BuiltinEffects) -> Self {
        Self::explicit(
            ArgModeSpec::Fixed(BuiltinArgMode::MutateSlot(mask)),
            effects,
        )
    }

    #[inline]
    #[must_use]
    pub(crate) const fn mutate_from(
        min_mut_arity: u8,
        mode: BuiltinArgMode,
        effects: BuiltinEffects,
    ) -> Self {
        Self::explicit(
            ArgModeSpec::MutateFromArity {
                min_mut_arity,
                mode,
            },
            effects,
        )
    }

    #[inline]
    #[must_use]
    pub(crate) const fn mutate_base_plus(
        base_mask: u32,
        extra_arity: u8,
        extra_mask: u32,
        effects: BuiltinEffects,
    ) -> Self {
        Self::explicit(
            ArgModeSpec::MutateBasePlusFromArity {
                base_mask,
                extra_arity,
                extra_mask,
            },
            effects,
        )
    }

    /// Classify whether a registered built-in `name` called with `argc` arguments is safe to
    /// execute inside an auto-parallelized Mata `for` loop.
    ///
    /// Fail-closed invariants:
    /// - Any unannotated (`!explicit`) or `argc > 16` built-in returns [`BuiltinParallelSafety::Disallowed`].
    /// - `sprintf` is disallowed because it delegates numeric formatting to `host.format_real(...)`.
    /// - Any built-in touching host state, Stata re-entry, callbacks, views, or stateful runtime
    ///   returns [`BuiltinParallelSafety::Disallowed`].
    /// - `DRAWS_RNG` built-ins are admitted ONLY when they have zero other effect flags AND match
    ///   an audited fixed-draw `mt64` contract (`runiform`/`uniform`, `rnormal`, `unorder`,
    ///   `jumble`/`_jumble`, `rdiscrete`). Variable-draw / rejection-sampling RNG built-ins
    ///   (`runiformint`, `rbinomial`, `rbeta`, `rgamma`) and `rseed` fail closed.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    #[inline]
    #[must_use]
    pub(crate) fn parallel_safety(self, name: &str, argc: usize) -> BuiltinParallelSafety {
        if !self.explicit || argc > 16 || name == "sprintf" {
            return BuiltinParallelSafety::Disallowed;
        }
        let arg_mode = self.arg_mode.mode_for_arity(argc);
        if matches!(arg_mode, BuiltinArgMode::ViewTarget) {
            return BuiltinParallelSafety::Disallowed;
        }
        let mutated_arg_mask = arg_mode.mutated_mask();
        if self.effects.is_pure() {
            return BuiltinParallelSafety::Pure { mutated_arg_mask };
        }
        if self.effects.is_only_rng() {
            let rng = match (name, argc) {
                ("runiform" | "uniform", 2 | 4) => {
                    Some(BuiltinRngContract::UniformMatrix { r_arg: 0, c_arg: 1 })
                }
                ("rnormal", 4) => Some(BuiltinRngContract::NormalMatrix { r_arg: 0, c_arg: 1 }),
                ("unorder", 1) => Some(BuiltinRngContract::UniformCount { n_arg: 0 }),
                ("jumble" | "_jumble", 1) => Some(BuiltinRngContract::UniformRowsOf { mat_arg: 0 }),
                ("rdiscrete", 3) => {
                    Some(BuiltinRngContract::UniformDoubleMatrix { r_arg: 0, c_arg: 1 })
                }
                _ => None,
            };
            if let Some(rng) = rng {
                return BuiltinParallelSafety::FixedRng {
                    mutated_arg_mask,
                    rng,
                };
            }
        }
        BuiltinParallelSafety::Disallowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stdlib::lookup_builtin;

    #[test]
    fn parallel_safety_classifies_pure_fixed_rng_and_disallowed_builtins() {
        // Conservative default always fails closed.
        assert_eq!(
            BuiltinMeta::CONSERVATIVE_DEFAULT.parallel_safety("sum", 1),
            BuiltinParallelSafety::Disallowed
        );

        // Pure read-only builtins.
        for (name, argc) in [
            ("sum", 1),
            ("cross", 2),
            ("invsym", 1),
            ("colsum", 1),
            ("rows", 1),
            ("mean", 1),
            ("J", 3),
            ("date", 2),
            ("date", 3),
            ("clock", 2),
            ("Clock", 2),
            ("mdy", 3),
            ("year", 1),
            ("month", 1),
            ("day", 1),
            ("dofc", 1),
            ("cofd", 1),
            ("monthly", 2),
            ("quarterly", 2),
            ("yearly", 2),
            ("substr", 3),
            ("usubstr", 3),
            ("strpos", 2),
            ("ustrpos", 2),
            ("subinstr", 4),
            ("subinword", 4),
            ("pathbasename", 1),
            ("pathsuffix", 1),
            ("pathrmsuffix", 1),
            ("pathisabs", 1),
            ("pathisurl", 1),
            ("pathjoin", 2),
            ("pathresolve", 2),
            ("byteorder", 0),
            ("issymmetriconly", 1),
            ("hqrdq", 2),
            ("hqrdq1", 2),
            ("hqrdr", 1),
            ("hqrdr1", 1),
            ("hqrdmultq", 4),
            ("hqrdmultq", 5),
            ("hqrdmultq1t", 3),
            ("hqrdmultq1t", 4),
            ("st_islmname", 1),
            ("hash1", 1),
            ("hash1", 2),
            ("hash1", 3),
            ("frombase", 2),
            ("inbase", 2),
            ("inbase", 3),
            ("tokens", 1),
            ("tokens", 2),
        ] {
            let entry = lookup_builtin(name).unwrap_or_else(|| panic!("missing builtin {name}"));
            assert_eq!(
                entry.meta.parallel_safety(entry.name, argc),
                BuiltinParallelSafety::Pure {
                    mutated_arg_mask: 0
                },
                "expected pure readonly for {name}/{argc}"
            );
        }

        // Pure mutating builtins carry exact mutated_arg_mask.
        let qrd = lookup_builtin("qrd").unwrap();
        assert_eq!(
            qrd.meta.parallel_safety(qrd.name, 3),
            BuiltinParallelSafety::Pure {
                mutated_arg_mask: (1 << 1) | (1 << 2)
            }
        );
        for (name, argc, mask) in [
            ("qrdp", 4, (1 << 1) | (1 << 2) | (1 << 3)),
            ("hqrd", 4, (1 << 1) | (1 << 2) | (1 << 3)),
            ("_hqrd", 3, (1 << 0) | (1 << 1) | (1 << 2)),
            ("hqrdp", 5, (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4)),
            ("_hqrdp", 4, (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3)),
            ("_hqrdq1", 2, 1 << 0),
            ("inbase", 4, 1 << 3),
        ] {
            let entry = lookup_builtin(name).unwrap_or_else(|| panic!("missing builtin {name}"));
            assert_eq!(
                entry.meta.parallel_safety(entry.name, argc),
                BuiltinParallelSafety::Pure {
                    mutated_arg_mask: mask
                },
                "expected pure mutating mask {mask:#b} for {name}/{argc}"
            );
        }
        let sort_ip = lookup_builtin("_sort").unwrap();
        assert_eq!(
            sort_ip.meta.parallel_safety(sort_ip.name, 2),
            BuiltinParallelSafety::Pure {
                mutated_arg_mask: 1 << 0
            }
        );
        let pathsplit = lookup_builtin("pathsplit").unwrap();
        assert_eq!(
            pathsplit.meta.parallel_safety(pathsplit.name, 3),
            BuiltinParallelSafety::Pure {
                mutated_arg_mask: (1 << 1) | (1 << 2)
            }
        );
        let strtoreal_ip = lookup_builtin("_strtoreal").unwrap();
        assert_eq!(
            strtoreal_ip.meta.parallel_safety(strtoreal_ip.name, 2),
            BuiltinParallelSafety::Pure {
                mutated_arg_mask: 1 << 1
            }
        );
        for name in ["_lowertriangle", "_uppertriangle", "_sublowertriangle"] {
            let entry = lookup_builtin(name).unwrap();
            for argc in [1, 2] {
                assert_eq!(
                    entry.meta.parallel_safety(entry.name, argc),
                    BuiltinParallelSafety::Pure {
                        mutated_arg_mask: 1 << 0
                    },
                    "expected pure mutating slot 0 for {name}/{argc}"
                );
            }
        }

        // Audited fixed-draw RNG builtins.
        for (name, argc, expected_mask, expected_rng) in [
            (
                "runiform",
                2,
                0,
                BuiltinRngContract::UniformMatrix { r_arg: 0, c_arg: 1 },
            ),
            (
                "runiform",
                4,
                0,
                BuiltinRngContract::UniformMatrix { r_arg: 0, c_arg: 1 },
            ),
            (
                "uniform",
                2,
                0,
                BuiltinRngContract::UniformMatrix { r_arg: 0, c_arg: 1 },
            ),
            (
                "rnormal",
                4,
                0,
                BuiltinRngContract::NormalMatrix { r_arg: 0, c_arg: 1 },
            ),
            (
                "unorder",
                1,
                0,
                BuiltinRngContract::UniformCount { n_arg: 0 },
            ),
            (
                "jumble",
                1,
                0,
                BuiltinRngContract::UniformRowsOf { mat_arg: 0 },
            ),
            (
                "_jumble",
                1,
                1 << 0,
                BuiltinRngContract::UniformRowsOf { mat_arg: 0 },
            ),
            (
                "rdiscrete",
                3,
                0,
                BuiltinRngContract::UniformDoubleMatrix { r_arg: 0, c_arg: 1 },
            ),
        ] {
            let entry = lookup_builtin(name).unwrap();
            assert_eq!(
                entry.meta.parallel_safety(entry.name, argc),
                BuiltinParallelSafety::FixedRng {
                    mutated_arg_mask: expected_mask,
                    rng: expected_rng,
                },
                "expected FixedRng for {name}/{argc}"
            );
        }

        // Wrong arities for fixed-draw RNG builtins must fail closed (including runiform/uniform
        // with 3 args, which always errors before drawing).
        for name in ["runiform", "uniform"] {
            let entry = lookup_builtin(name).unwrap();
            for bad_argc in [1, 3, 5] {
                assert_eq!(
                    entry.meta.parallel_safety(entry.name, bad_argc),
                    BuiltinParallelSafety::Disallowed,
                    "expected Disallowed for {name}/{bad_argc}"
                );
            }
        }

        // Variable-draw RNG, host I/O, Stata re-entry, callbacks, stateful runtime, sprintf all fail closed.
        for (name, argc) in [
            ("runiformint", 4),
            ("rbinomial", 4),
            ("rbeta", 4),
            ("rgamma", 4),
            ("rpoisson", 3),
            ("rt", 3),
            ("rseed", 0),
            ("rseed", 1),
            ("uniformseed", 0),
            ("uniformseed", 1),
            ("sprintf", 2),
            ("strofreal", 1),
            ("printf", 1),
            ("display", 1),
            ("st_data", 2),
            ("st_store", 3),
            ("st_view", 3),
            ("st_select", 3),
            ("st_numscalar", 1),
            ("st_local", 1),
            ("stata", 1),
            ("_stata", 1),
            ("optimize", 1),
            ("fopen", 2),
            ("regexm", 2),
            ("args", 0),
            ("findexternal", 1),
            ("c", 1),
            ("more", 0),
            ("setmore", 0),
            ("setmore", 1),
            ("stataversion", 0),
            ("callersversion", 0),
            ("statasetversion", 0),
            ("statasetversion", 1),
            ("displayflush", 0),
            ("displayas", 1),
            ("direxternal", 1),
            ("now", 0),
            ("today", 0),
            ("st_vlexists", 1),
            ("st_vldir", 0),
            ("st_vlmap", 2),
            ("st_vlload", 3),
            ("st_vlsearch", 2),
            ("st_vlmodify", 3),
            ("st_vldrop", 1),
            ("pathlist", 0),
            ("pathsubsysdir", 1),
            ("dir", 3),
            ("dir", 4),
            ("mkdir", 1),
            ("_mkdir", 1),
            ("rmdir", 1),
            ("_rmdir", 1),
            ("chdir", 1),
            ("_chdir", 1),
        ] {
            let entry = lookup_builtin(name).unwrap_or_else(|| panic!("missing builtin {name}"));
            assert_eq!(
                entry.meta.parallel_safety(entry.name, argc),
                BuiltinParallelSafety::Disallowed,
                "expected Disallowed for {name}/{argc}"
            );
        }
    }
}
