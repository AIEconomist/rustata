//! Exhaustive unit & multi-thread determinism tests for M2:
//! - Parallel CoW `retain_rows_with_threads` (in-place + CoW shared, all storage types, masks)
//! - Parallel `select_rows_with_threads` & `exec_expand` (uniform in-place, CoW, `if`/`in`, `gen`)
//! - Fused parallel `exec_append` & `concat_cast_columns` (promotions, `force`, `keep`, `gen`,
//!   CoW `preserve`/`restore`, fail-closed `r(106)` error)
//! - Zero-copy & parallel Merge-Path `exec_merge` (`1:1`, `m:1`, `1:m`, `m:m`, `keep()`,
//!   `assert()`, `update`, `update replace`, boundary-tie stress, 1T vs 4T vs 8T determinism)
//! - Zero-copy `exec_clonevar` (`Arc::ptr_eq` share + CoW mutation isolation + `if`/`in`)
//! - Redundant-sort-free `exec_isid, sort` (presorted, unsorted, `missok`, missing/dup `r(459)`)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustata_kernel::dataset::{
    ColumnData, FixedStrColumn, PackedByte, PackedCol, PackedDouble, PackedFloat, PackedInt,
    PackedLong, StataDataset, StataNum, StataStorageType, StataVariable, StrLValue,
    concat_cast_columns,
};
use rustata_kernel::session::{RowRestriction, StataMissing};
use rustata_kernel::{StataSession, execute_source};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let base = if std::path::Path::new("/var/tmp").is_dir() {
            PathBuf::from("/var/tmp")
        } else {
            std::env::temp_dir()
        };
        let pid = std::process::id();
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("rustata-aie177-m2-{tag}-{pid}-{seq}"));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state
}

fn build_all_types_dataset(n: usize) -> StataDataset {
    let mut ds = StataDataset::with_obs(n);
    let b: PackedCol<PackedByte> = (0..n)
        .map(|i| {
            if i % 97 == 0 {
                PackedByte::MISSING_DOT
            } else {
                PackedByte::finite(((i % 150) as i16 - 75) as i8)
            }
        })
        .collect();
    let i_col: PackedCol<PackedInt> = (0..n)
        .map(|i| PackedInt::finite((i % 20_000) as i16 - 10_000))
        .collect();
    let l: PackedCol<PackedLong> = (0..n).map(|i| PackedLong::finite(i as i32)).collect();
    let f: PackedCol<PackedFloat> = (0..n)
        .map(|i| {
            if i % 101 == 0 {
                PackedFloat::missing(StataMissing::A)
            } else {
                PackedFloat::finite((i as f32) * 0.25)
            }
        })
        .collect();
    let d: PackedCol<PackedDouble> = (0..n)
        .map(|i| PackedDouble::finite((i as f64) * 1.5 - 100.0))
        .collect();

    // Fixed string (`str12`) with some shortened values via `set_bytes` (stale padding bytes).
    let mut s12 = FixedStrColumn::with_capacity(12, n);
    for i in 0..n {
        s12.push_bytes(format!("FIXED_{:06}", i).as_bytes());
    }
    for i in (0..n).step_by(7) {
        s12.set_bytes(i, format!("S{}", i % 99).as_bytes());
    }

    // Arena string (`str64`) with dead slack bytes from `set_bytes` updates.
    let mut s64 = FixedStrColumn::with_capacity(64, n);
    for i in 0..n {
        if i % 11 == 0 {
            s64.push_bytes(b"");
        } else {
            s64.push_bytes(format!("ARENA_INITIAL_LONG_PAYLOAD_{i:08}").as_bytes());
        }
    }
    for i in (0..n).step_by(13) {
        s64.set_bytes(i, format!("UPDATED_ARENA_{i:08}_EXTRA_TAIL").as_bytes());
    }

    let strl: Vec<StrLValue> = (0..n)
        .map(|i| {
            if i % 29 == 0 {
                StrLValue::Binary(vec![b'b', 0, (i & 0xFF) as u8, b'z'])
            } else if i % 17 == 0 {
                StrLValue::Text(String::new())
            } else {
                StrLValue::Text(format!("STRL_{i}"))
            }
        })
        .collect();

    ds.add_variable(StataVariable::new("b", ColumnData::Byte(b)))
        .unwrap();
    ds.add_variable(StataVariable::new("i", ColumnData::Int(i_col)))
        .unwrap();
    ds.add_variable(StataVariable::new("l", ColumnData::Long(l)))
        .unwrap();
    ds.add_variable(StataVariable::new("f", ColumnData::Float(f)))
        .unwrap();
    ds.add_variable(StataVariable::new("d", ColumnData::Double(d)))
        .unwrap();
    ds.add_variable(StataVariable::new("s12", ColumnData::Str(s12)))
        .unwrap();
    ds.add_variable(StataVariable::new("s64", ColumnData::Str(s64)))
        .unwrap();
    ds.add_variable(StataVariable::new("strl", ColumnData::StrL(strl)))
        .unwrap();

    ds.set_active_sample(Some((0..n).map(|i| i % 3 == 0).collect()))
        .unwrap();
    let tri: Vec<Option<bool>> = (0..n)
        .map(|i| match i % 3 {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        })
        .collect();
    ds.set_stored_sample_tristate("m1", &tri).unwrap();
    ds
}

#[test]
fn retain_rows_with_threads_cow_and_unique_bit_identical() {
    let n = 50_000usize;
    let base = build_all_types_dataset(n);
    // Prime verified sort cache on `l` (which is strictly ascending `0..n`).
    assert!(
        base.sort_order_for_keys_with_threads(&[2], 0, n, 1)
            .is_none()
    );

    let mut rng = 0x1122_3344_5566_7788u64;
    let random_mask: Vec<bool> = (0..n).map(|_| (lcg(&mut rng) >> 63) == 1).collect();
    let all_true = vec![true; n];
    let all_false = vec![false; n];
    let first_only: Vec<bool> = (0..n).map(|i| i == 0).collect();

    for (label, mask) in [
        ("random_50pct", &random_mask),
        ("all_true", &all_true),
        ("all_false", &all_false),
        ("first_only", &first_only),
    ] {
        // CoW shared path (refcount > 1 because `base` is still alive).
        let mut cow_1t = base.clone();
        let mut cow_4t = base.clone();
        let mut cow_8t = base.clone();
        assert!(Arc::ptr_eq(
            &base.variable("d").unwrap().data_arc(),
            &cow_1t.variable("d").unwrap().data_arc()
        ));

        cow_1t.retain_rows_with_threads(mask, 1).unwrap();
        cow_4t.retain_rows_with_threads(mask, 4).unwrap();
        cow_8t.retain_rows_with_threads(mask, 8).unwrap();
        assert_eq!(cow_1t, cow_4t, "{label}: cow 1t vs 4t mismatch");
        assert_eq!(cow_1t, cow_8t, "{label}: cow 1t vs 8t mismatch");

        if label == "all_true" {
            // Fast path skips touching column buffers when every row survives.
            assert!(Arc::ptr_eq(
                &base.variable("d").unwrap().data_arc(),
                &cow_1t.variable("d").unwrap().data_arc()
            ));
        }

        // Verify exact row contents against `base` + kept positions.
        let kept_rows: Vec<usize> = mask
            .iter()
            .enumerate()
            .filter_map(|(i, &k)| k.then_some(i))
            .collect();
        assert_eq!(cow_1t.n_obs(), kept_rows.len());
        for (dst, &src) in kept_rows.iter().enumerate() {
            assert_eq!(
                cow_1t.variable("l").unwrap().data().get_num(dst),
                base.variable("l").unwrap().data().get_num(src)
            );
            assert_eq!(
                cow_1t.variable("s12").unwrap().data().str_bytes_at(dst),
                base.variable("s12").unwrap().data().str_bytes_at(src)
            );
            assert_eq!(
                cow_1t.variable("s64").unwrap().data().str_bytes_at(dst),
                base.variable("s64").unwrap().data().str_bytes_at(src)
            );
            assert_eq!(
                cow_1t.variable("strl").unwrap().data().str_bytes_at(dst),
                base.variable("strl").unwrap().data().str_bytes_at(src)
            );
            assert_eq!(
                cow_1t.active_sample().unwrap()[dst],
                base.active_sample().unwrap()[src]
            );
        }
        let base_tri = base.stored_sample_tristate("m1").unwrap();
        let cow_tri = cow_1t.stored_sample_tristate("m1").unwrap();
        assert_eq!(cow_tri.len(), kept_rows.len());
        for (dst, &src) in kept_rows.iter().enumerate() {
            assert_eq!(cow_tri[dst], base_tri[src]);
        }

        // Uniquely owned path (fresh dataset -> refcount == 1 -> in-place branchless compaction).
        let mut uniq_1t = build_all_types_dataset(n);
        let mut uniq_8t = build_all_types_dataset(n);
        uniq_1t.retain_rows_with_threads(mask, 1).unwrap();
        uniq_8t.retain_rows_with_threads(mask, 8).unwrap();
        assert_eq!(uniq_1t, cow_1t, "{label}: unique 1t vs cow 1t mismatch");
        assert_eq!(uniq_8t, cow_1t, "{label}: unique 8t vs cow 1t mismatch");

        // Preserves verified ascending order on `l`.
        assert!(
            uniq_8t
                .sort_order_for_keys_with_threads(&[2], 0, uniq_8t.n_obs(), 1)
                .is_none()
        );
        // Missingness hint `Some(false)` on `d` stays `Some(false)` after filtering.
        assert_eq!(
            uniq_8t
                .variable("d")
                .unwrap()
                .data()
                .known_num_has_missing(),
            Some(false)
        );
    }

    // Empty dataset edge case & mask length error.
    let mut empty = build_all_types_dataset(0);
    empty.retain_rows_with_threads(&[], 4).unwrap();
    assert_eq!(empty.n_obs(), 0);
    assert!(empty.retain_rows_with_threads(&[true], 4).is_err());
}

#[test]
fn select_rows_and_expand_mt_cow_and_edge_cases() {
    let n = 40_000usize;
    let ds = build_all_types_dataset(n);

    // 1. `select_rows_with_threads` (duplicates, reversed, empty, OOB error).
    let picks: Vec<usize> = (0..n)
        .rev()
        .step_by(2)
        .chain((0..5_000).map(|i| i * 3 % n))
        .collect();
    let s1 = ds.select_rows_with_threads(&picks, 1).unwrap();
    let s8 = ds.select_rows_with_threads(&picks, 8).unwrap();
    assert_eq!(s1, s8);
    assert_eq!(s1.n_obs(), picks.len());
    for (dst, &src) in picks.iter().enumerate() {
        assert_eq!(
            s1.variable("l").unwrap().data().get_num(dst),
            ds.variable("l").unwrap().data().get_num(src)
        );
        assert_eq!(
            s1.variable("s64").unwrap().data().str_bytes_at(dst),
            ds.variable("s64").unwrap().data().str_bytes_at(src)
        );
        assert_eq!(
            s1.variable("strl").unwrap().data().str_bytes_at(dst),
            ds.variable("strl").unwrap().data().str_bytes_at(src)
        );
    }
    assert_eq!(ds.select_rows_with_threads(&[], 4).unwrap().n_obs(), 0);
    assert!(ds.select_rows_with_threads(&[n], 4).is_err());

    // 2. End-to-end `expand` at 1T vs 8T: truly unique ownership (`Arc::strong_count == 1`, no
    //    external dataset clones -> exercises `Arc::get_mut` in-place expansion), CoW via
    //    `preserve`/`restore`, `if`/`in`, `generate()`, row-dependent `BoundNumExpr`, and no-ops.
    let mut sess_1t = StataSession::new(".");
    sess_1t.set_processors(1).unwrap();
    sess_1t.set_dataset(build_all_types_dataset(n));
    assert_eq!(
        Arc::strong_count(&sess_1t.dataset().variable("d").unwrap().data_arc()),
        2 // 1 in dataset + 1 temporary clone here -> uniquely owned inside session!
    );

    let mut sess_8t = StataSession::new(".");
    sess_8t.set_processors(8).unwrap();
    sess_8t.set_dataset(build_all_types_dataset(n));
    assert_eq!(
        Arc::strong_count(&sess_8t.dataset().variable("d").unwrap().data_arc()),
        2
    );

    let script = "\
        preserve\n\
        expand 3, gen(dup3)\n\
        assert _N == 120000\n\
        count if dup3 == 0\n\
        assert r(N) == 40000\n\
        count if dup3 == 1\n\
        assert r(N) == 80000\n\
        restore\n\
        assert _N == 40000\n\
        expand 2\n\
        assert _N == 80000\n\
        expand 1\n\
        assert _N == 80000\n\
        expand 0\n\
        assert _N == 80000\n\
        expand -2\n\
        assert _N == 80000\n\
        expand .\n\
        assert _N == 80000\n\
        expand 2 in 1/500\n\
        assert _N == 80500\n\
        expand cond(mod(_n, 10) == 0, 3, 1) if _n <= 1000, gen(dup_cond)\n\
        assert _N == 80700\n";
    execute_source(&mut sess_1t, "expand_1t.do", script, None).unwrap();
    execute_source(&mut sess_8t, "expand_8t.do", script, None).unwrap();
    assert_eq!(sess_1t.dataset(), sess_8t.dataset());

    // Verify independent row values after `expand 2` + `expand 2 in 1/500`:
    // row `n` is the 1st copy of row `0` from `expand 2`.
    assert_eq!(
        sess_1t.dataset().variable("l").unwrap().data().get_num(n),
        Some(StataNum::Finite(0.0))
    );
    assert_eq!(
        sess_1t
            .dataset()
            .variable("s64")
            .unwrap()
            .data()
            .str_bytes_at(n + 1),
        ds.variable("s64").unwrap().data().str_bytes_at(1)
    );

    // String expression in `expand` still fails cleanly with `r(109)` and leaves data intact.
    let before_n = sess_1t.dataset().n_obs();
    let err = execute_source(&mut sess_1t, "expand_err.do", "expand s12\n", None).unwrap_err();
    assert_eq!(err.rc(), 109);
    assert_eq!(sess_1t.dataset().n_obs(), before_n);
}

#[test]
fn fused_parallel_append_promotions_cow_and_fail_closed() {
    // 1. Direct `concat_cast_columns` across promotion ladder + Arena strings + StrL + None fills.
    let c_byte = ColumnData::Byte(
        [PackedByte::finite(1), PackedByte::MISSING_DOT]
            .into_iter()
            .collect(),
    );
    let c_long = ColumnData::Long(
        [
            PackedLong::finite(100_000),
            PackedLong::missing(StataMissing::B),
        ]
        .into_iter()
        .collect(),
    );
    let c_float = ColumnData::Float([PackedFloat::finite(1.5)].into_iter().collect());
    let num_out = concat_cast_columns(
        &[Some(&c_byte), None, Some(&c_long), Some(&c_float)],
        &[2, 2, 2, 1],
        StataStorageType::Double,
    )
    .unwrap();
    assert_eq!(num_out.len(), 7);
    assert_eq!(num_out.get_num(0), Some(StataNum::Finite(1.0)));
    assert_eq!(
        num_out.get_num(1),
        Some(StataNum::Missing(StataMissing::Dot))
    );
    assert_eq!(
        num_out.get_num(2),
        Some(StataNum::Missing(StataMissing::Dot))
    );
    assert_eq!(
        num_out.get_num(3),
        Some(StataNum::Missing(StataMissing::Dot))
    );
    assert_eq!(num_out.get_num(4), Some(StataNum::Finite(100_000.0)));
    assert_eq!(num_out.get_num(5), Some(StataNum::Missing(StataMissing::B)));
    assert_eq!(num_out.get_num(6), Some(StataNum::Finite(1.5)));

    let s_fixed = ColumnData::fixed_strings(8, ["alpha", "beta"]);
    let s_arena = ColumnData::fixed_strings(48, ["gamma_long_string_value"]);
    let str_out = concat_cast_columns(
        &[Some(&s_fixed), None, Some(&s_arena)],
        &[2, 1, 1],
        StataStorageType::Str(48),
    )
    .unwrap();
    assert_eq!(str_out.str_bytes_at(0), Some(b"alpha".as_slice()));
    assert_eq!(str_out.str_bytes_at(1), Some(b"beta".as_slice()));
    assert_eq!(str_out.str_bytes_at(2), Some(b"".as_slice()));
    assert_eq!(
        str_out.str_bytes_at(3),
        Some(b"gamma_long_string_value".as_slice())
    );

    let strl_out = concat_cast_columns(
        &[Some(&s_fixed), Some(&s_arena)],
        &[2, 1],
        StataStorageType::StrL,
    )
    .unwrap();
    assert_eq!(strl_out.storage_type(), StataStorageType::StrL);
    assert_eq!(
        strl_out.str_bytes_at(2),
        Some(b"gamma_long_string_value".as_slice())
    );

    // Type mismatch error.
    assert!(concat_cast_columns(&[Some(&c_byte)], &[2], StataStorageType::Str(8)).is_err());

    // 2. End-to-end multi-file parallel `exec_append` (`N = 40_000` per file, 1T vs 8T).
    let tmp = TempDirGuard::new("append");
    let f1 = tmp.path().join("f1.dta");
    let f2 = tmp.path().join("f2.dta");
    let f_bad = tmp.path().join("f_bad.dta");

    let mut ds1 = build_all_types_dataset(20_000);
    // Promote `b` to `int` in f1 and widen `s12` to `str20` in f1.
    ds1.recast_variable_data(
        "b",
        ColumnData::Int(
            (0..20_000)
                .map(|i| PackedInt::finite((i % 500) as i16))
                .collect(),
        ),
    )
    .unwrap();
    ds1.recast_variable_data(
        "s12",
        ColumnData::fixed_strings(20, (0..20_000).map(|i| format!("WIDENED_F1_{i:06}"))),
    )
    .unwrap();
    ds1.add_variable(StataVariable::new(
        "extra_f1",
        ColumnData::Long((0..20_000i32).map(PackedLong::finite).collect()),
    ))
    .unwrap();
    ds1.write_dta(&f1).unwrap();

    let mut ds2 = build_all_types_dataset(15_000);
    ds2.recast_variable_data(
        "s12",
        ColumnData::fixed_strings(48, (0..15_000).map(|i| format!("ARENA_PROMOTED_F2_{i:06}"))),
    )
    .unwrap();
    ds2.write_dta(&f2).unwrap();

    // File with string `l` (type mismatch against numeric `l` in master).
    let mut ds_bad = StataDataset::with_obs(10);
    ds_bad
        .add_variable(StataVariable::new(
            "l",
            ColumnData::fixed_strings(4, (0..10).map(|i| format!("x{i}"))),
        ))
        .unwrap();
    ds_bad.write_dta(&f_bad).unwrap();

    let expected_master = build_all_types_dataset(20_000);
    // Build truly unshared master datasets for `s1` and `s8` (no external `Arc` refs) so the
    // `Arc::try_unwrap` in-place buffer-reuse path runs on the post-restore `append`!
    let mut s1 = StataSession::new(tmp.path());
    s1.set_processors(1).unwrap();
    s1.set_dataset(build_all_types_dataset(20_000));
    assert_eq!(
        Arc::strong_count(&s1.dataset().variable("d").unwrap().data_arc()),
        2
    );

    let mut s8 = StataSession::new(tmp.path());
    s8.set_processors(8).unwrap();
    s8.set_dataset(build_all_types_dataset(20_000));
    assert_eq!(
        Arc::strong_count(&s8.dataset().variable("d").unwrap().data_arc()),
        2
    );

    // Fail-closed check 1: `r(106)` without `force` must leave `master` completely untouched!
    let err =
        execute_source(&mut s1, "append_err.do", "append using f_bad.dta\n", None).unwrap_err();
    assert_eq!(err.rc(), 106);
    assert_eq!(s1.dataset(), &expected_master);

    // Fail-closed check 2 (P0 regression): `generate(extra_f1)` colliding with a kept
    // using-only variable in `f1.dta` must return `r(110)` AND leave `master` bit-identical
    // (both with and without `force`, at 1T and 8T)!
    for (sess, tag) in [(&mut s1, "1t"), (&mut s8, "8t")] {
        let err_plain = execute_source(
            sess,
            &format!("append_gen_r110_{tag}.do"),
            "append using f1.dta, generate(extra_f1)\n",
            None,
        )
        .unwrap_err();
        assert_eq!(err_plain.rc(), 110, "{tag}: expected r(110)");
        assert_eq!(
            sess.dataset(),
            &expected_master,
            "{tag}: master mutated after r(110) on append, generate()"
        );

        let err_force = execute_source(
            sess,
            &format!("append_gen_force_r110_{tag}.do"),
            "append using f1.dta, force generate(extra_f1)\n",
            None,
        )
        .unwrap_err();
        assert_eq!(err_force.rc(), 110, "{tag}: expected r(110) with force");
        assert_eq!(
            sess.dataset(),
            &expected_master,
            "{tag}: master mutated after r(110) on append, force generate()"
        );
    }

    // `keep()` excluding `extra_f1` allows `generate(extra_f1)` to succeed cleanly and drops
    // unkept using-only variables.
    let mut s_keep = StataSession::new(tmp.path());
    s_keep.set_processors(4).unwrap();
    s_keep.set_dataset(build_all_types_dataset(20_000));
    execute_source(
        &mut s_keep,
        "append_keep_gen.do",
        "append using f1.dta, keep(l b) generate(extra_f1)\n",
        None,
    )
    .unwrap();
    assert_eq!(s_keep.dataset().n_obs(), 40_000);
    assert_eq!(
        s_keep
            .dataset()
            .variable("extra_f1")
            .unwrap()
            .data()
            .get_num(0),
        Some(StataNum::Finite(0.0))
    );
    assert_eq!(
        s_keep
            .dataset()
            .variable("extra_f1")
            .unwrap()
            .data()
            .get_num(20_000),
        Some(StataNum::Finite(1.0))
    );
    // `s12` was NOT in `keep(l b)` so rows from `f1` are empty `""`, and `s12` stayed `str12`.
    assert_eq!(
        s_keep.dataset().variable("s12").unwrap().storage_type(),
        StataStorageType::Str(12)
    );
    assert_eq!(
        s_keep
            .dataset()
            .variable("s12")
            .unwrap()
            .data()
            .str_bytes_at(20_000),
        Some(b"".as_slice())
    );

    // CoW `preserve` + `append using f1 f2, gen(src)` + `restore` + unique in-place `append` + `force`.
    let script = "\
        preserve\n\
        append using f1.dta f2.dta, generate(src)\n\
        assert _N == 55000\n\
        count if src == 0\n\
        assert r(N) == 20000\n\
        count if src == 1\n\
        assert r(N) == 20000\n\
        count if src == 2\n\
        assert r(N) == 15000\n\
        restore\n\
        assert _N == 20000\n\
        append using f1.dta f2.dta f_bad.dta, force generate(src2)\n\
        assert _N == 55010\n";
    execute_source(&mut s1, "append_1t.do", script, None).unwrap();
    execute_source(&mut s8, "append_8t.do", script, None).unwrap();
    assert_eq!(s1.dataset(), s8.dataset());
    assert_eq!(
        s1.dataset().variable("b").unwrap().storage_type(),
        StataStorageType::Int
    );
    assert_eq!(
        s1.dataset().variable("s12").unwrap().storage_type(),
        StataStorageType::Str(48)
    );
    // Forced mismatch rows in `f_bad.dta` must be missing `.` in `l`.
    for r in 55_000..55_010 {
        assert_eq!(
            s1.dataset().variable("l").unwrap().data().get_num(r),
            Some(StataNum::Missing(StataMissing::Dot))
        );
    }
}

#[test]
fn merge_parallel_merge_path_keep_assert_update_and_cow_determinism() {
    let tmp = TempDirGuard::new("merge");
    let using_11 = tmp.path().join("u11.dta");
    let using_m1 = tmp.path().join("um1.dta");
    let using_mm = tmp.path().join("umm.dta");

    // Build 50,000-row datasets crossing PARALLEL_GROUP_THRESHOLD (32,768) and
    // PARALLEL_MERGE_CELL_THRESHOLD, with interleaved master-only, matched, and using-only keys
    // so Merge-Path cuts hit ties, gaps, and multi-row groups across all partitions.
    let n = 50_000usize;
    let mut master = StataDataset::with_obs(n);
    // Master keys: even numbers 0, 2, 4, ... plus every 3rd odd key for dense matches & gaps.
    let m_key: Vec<i32> = (0..n)
        .map(|i| {
            if i % 5 == 0 {
                (i * 2 + 1) as i32
            } else {
                (i * 2) as i32
            }
        })
        .collect();
    let m_shared1: PackedCol<PackedDouble> = (0..n)
        .map(|i| {
            if i % 7 == 0 {
                PackedDouble::MISSING_DOT
            } else {
                PackedDouble::finite(i as f64)
            }
        })
        .collect();
    let m_shared2 = ColumnData::fixed_strings(
        16,
        (0..n).map(|i| {
            if i % 11 == 0 {
                String::new()
            } else {
                format!("M_{i:06}")
            }
        }),
    );
    let m_only: PackedCol<PackedLong> =
        (0..n).map(|i| PackedLong::finite((i as i32) * 3)).collect();

    master
        .add_variable(StataVariable::new(
            "id",
            ColumnData::Long(m_key.iter().map(|&v| PackedLong::finite(v)).collect()),
        ))
        .unwrap();
    master
        .add_variable(StataVariable::new("sh1", ColumnData::Double(m_shared1)))
        .unwrap();
    master
        .add_variable(StataVariable::new("sh2", m_shared2))
        .unwrap();
    master
        .add_variable(StataVariable::new("m_only", ColumnData::Long(m_only)))
        .unwrap();
    master
        .set_active_sample(Some((0..n).map(|i| i % 2 == 0).collect()))
        .unwrap();
    let master_tri: Vec<Option<bool>> = (0..n)
        .map(|i| match i % 3 {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        })
        .collect();
    master
        .set_stored_sample_tristate("est_m", &master_tri)
        .unwrap();

    // Multi-row master for `m:1` and `m:m` scenarios (50,000 rows with 2..3 rows per key).
    let mut master_many = StataDataset::with_obs(n);
    master_many
        .add_variable(StataVariable::new(
            "id",
            ColumnData::Long(
                (0..n)
                    .map(|i| PackedLong::finite(((i / 3) * 2) as i32))
                    .collect(),
            ),
        ))
        .unwrap();
    master_many
        .add_variable(StataVariable::new(
            "sh1",
            ColumnData::Double(
                (0..n)
                    .map(|i| {
                        if i % 5 == 0 {
                            PackedDouble::MISSING_DOT
                        } else {
                            PackedDouble::finite(i as f64)
                        }
                    })
                    .collect(),
            ),
        ))
        .unwrap();
    master_many
        .add_variable(StataVariable::new(
            "m_idx",
            ColumnData::Long((0..n).map(|i| PackedLong::finite(i as i32)).collect()),
        ))
        .unwrap();

    // 1:1 using dataset with exact overlapping & disjoint keys.
    let mut u11 = StataDataset::with_obs(n);
    let u_key: Vec<i32> = (0..n)
        .map(|i| {
            if i % 4 == 0 {
                (i * 2 + 1) as i32
            } else {
                (i * 2) as i32
            }
        })
        .collect();
    u11.add_variable(StataVariable::new(
        "id",
        ColumnData::Long(u_key.iter().map(|&v| PackedLong::finite(v)).collect()),
    ))
    .unwrap();
    u11.add_variable(StataVariable::new(
        "sh1",
        ColumnData::Double(
            (0..n)
                .map(|i| {
                    if i % 13 == 0 {
                        PackedDouble::MISSING_DOT
                    } else {
                        PackedDouble::finite((i as f64) + 1000.0)
                    }
                })
                .collect(),
        ),
    ))
    .unwrap();
    u11.add_variable(StataVariable::new(
        "sh2",
        ColumnData::fixed_strings(20, (0..n).map(|i| format!("U_WIDE_{i:06}"))),
    ))
    .unwrap();
    u11.add_variable(StataVariable::new(
        "u_only",
        ColumnData::Long((0..n).map(|i| PackedLong::finite(i as i32)).collect()),
    ))
    .unwrap();
    u11.write_dta(&using_11).unwrap();

    // 100% identity-matched 1:1 using dataset (exercises `m_is_identity && u_is_identity`).
    let mut um1 = StataDataset::with_obs(n);
    um1.add_variable(StataVariable::new(
        "id",
        ColumnData::Long(m_key.iter().map(|&v| PackedLong::finite(v)).collect()),
    ))
    .unwrap();
    um1.add_variable(StataVariable::new(
        "u_ident",
        ColumnData::Double(
            (0..n)
                .map(|i| PackedDouble::finite(i as f64 * 0.5))
                .collect(),
        ),
    ))
    .unwrap();
    um1.write_dta(&using_m1).unwrap();

    // Many-to-many using dataset (phase-2 rows).
    let mut umm = StataDataset::with_obs(20_000);
    umm.add_variable(StataVariable::new(
        "id",
        ColumnData::Long(
            (0..20_000i32)
                .map(|i| PackedLong::finite((i / 3) * 2))
                .collect(),
        ),
    ))
    .unwrap();
    umm.add_variable(StataVariable::new(
        "sh1",
        ColumnData::Double(
            (0..20_000)
                .map(|i| PackedDouble::finite((i as f64) + 500.0))
                .collect(),
        ),
    ))
    .unwrap();
    umm.add_variable(StataVariable::new(
        "u_mm",
        ColumnData::Long((0..20_000i32).map(PackedLong::finite).collect()),
    ))
    .unwrap();
    umm.write_dta(&using_mm).unwrap();

    let scenarios_unique = [
        "merge 1:1 id using u11.dta",
        "merge 1:1 id using u11.dta, keep(match)",
        "merge 1:1 id using u11.dta, keep(master match) nogen",
        "merge 1:1 id using u11.dta, keep(using)",
        "merge 1:1 id using u11.dta, update",
        "merge 1:1 id using u11.dta, update replace keep(match match_update match_conflict)",
        "merge 1:1 id using um1.dta, assert(match) keep(match)",
        "merge 1:m id using umm.dta",
        "merge 1:m id using umm.dta, keep(match)",
    ];

    for cmd in scenarios_unique {
        let mut s1 = StataSession::new(tmp.path());
        s1.set_processors(1).unwrap();
        s1.set_dataset(master.clone());

        let mut s4 = StataSession::new(tmp.path());
        s4.set_processors(4).unwrap();
        s4.set_dataset(master.clone());

        let mut s8 = StataSession::new(tmp.path());
        s8.set_processors(8).unwrap();
        s8.set_dataset(master.clone());

        execute_source(&mut s1, "m1.do", cmd, None).unwrap();
        execute_source(&mut s4, "m4.do", cmd, None).unwrap();
        execute_source(&mut s8, "m8.do", cmd, None).unwrap();
        assert_eq!(s1.dataset(), s4.dataset(), "1t vs 4t mismatch on: {cmd}");
        assert_eq!(s1.dataset(), s8.dataset(), "1t vs 8t mismatch on: {cmd}");
    }

    // `m:1` and `m:m` scenarios (1T vs 4T vs 8T bit-identical).
    let scenarios_many = [
        "merge m:1 id using u11.dta",
        "merge m:1 id using u11.dta, keep(match)",
        "merge m:1 id using u11.dta, update replace",
        "merge m:m id using umm.dta",
        "merge m:m id using umm.dta, update replace",
    ];
    for cmd in scenarios_many {
        let mut s1 = StataSession::new(tmp.path());
        s1.set_processors(1).unwrap();
        s1.set_dataset(master_many.clone());

        let mut s4 = StataSession::new(tmp.path());
        s4.set_processors(4).unwrap();
        s4.set_dataset(master_many.clone());

        let mut s8 = StataSession::new(tmp.path());
        s8.set_processors(8).unwrap();
        s8.set_dataset(master_many.clone());

        execute_source(&mut s1, "mm1.do", cmd, None).unwrap();
        execute_source(&mut s4, "mm4.do", cmd, None).unwrap();
        execute_source(&mut s8, "mm8.do", cmd, None).unwrap();
        assert_eq!(s1.dataset(), s4.dataset(), "1t vs 4t mismatch on: {cmd}");
        assert_eq!(s1.dataset(), s8.dataset(), "1t vs 8t mismatch on: {cmd}");
    }

    // Independent correctness check on `merge 1:1 id using u11.dta`: exact `_merge` counts,
    // row-level values, and tri-state `stored_sample` (`est_m`) propagation.
    let mut s_check = StataSession::new(tmp.path());
    s_check.set_processors(8).unwrap();
    s_check.set_dataset(master.clone());
    execute_source(
        &mut s_check,
        "m_indep.do",
        "merge 1:1 id using u11.dta\n",
        None,
    )
    .unwrap();
    let m_set: std::collections::HashSet<i32> = m_key.iter().copied().collect();
    let u_set: std::collections::HashSet<i32> = u_key.iter().copied().collect();
    let expected_matched = m_set.intersection(&u_set).count();
    let expected_m_only = m_set.len() - expected_matched;
    let expected_u_only = u_set.len() - expected_matched;
    let ds_out = s_check.dataset();
    assert_eq!(
        ds_out.n_obs(),
        expected_matched + expected_m_only + expected_u_only
    );
    let mut code_counts = [0usize; 6];
    let merge_col = ds_out.variable("_merge").unwrap().data();
    let id_col = ds_out.variable("id").unwrap().data();
    let m_only_col = ds_out.variable("m_only").unwrap().data();
    let u_only_col = ds_out.variable("u_only").unwrap().data();
    let tri_out = ds_out.stored_sample_tristate("est_m").unwrap();
    assert_eq!(tri_out.len(), ds_out.n_obs());
    for (row, &tri_val) in tri_out.iter().enumerate() {
        let code = match merge_col.get_num(row).unwrap() {
            StataNum::Finite(v) => v as usize,
            _ => panic!("unexpected missing _merge at row {row}"),
        };
        code_counts[code] += 1;
        let id_val = match id_col.get_num(row).unwrap() {
            StataNum::Finite(v) => v as i32,
            _ => panic!("unexpected missing id"),
        };
        match code {
            1 => {
                assert!(m_set.contains(&id_val) && !u_set.contains(&id_val));
                assert!(matches!(
                    u_only_col.get_num(row),
                    Some(StataNum::Missing(_))
                ));
                let m_orig = match m_only_col.get_num(row).unwrap() {
                    StataNum::Finite(v) => (v as usize) / 3,
                    _ => panic!("unexpected missing m_only"),
                };
                assert_eq!(tri_val, master_tri[m_orig]);
            }
            2 => {
                assert!(!m_set.contains(&id_val) && u_set.contains(&id_val));
                assert!(matches!(
                    m_only_col.get_num(row),
                    Some(StataNum::Missing(_))
                ));
                // Using-only rows MUST have `None` (missing `.`) in stored estimation samples.
                assert_eq!(tri_val, None);
            }
            3 => {
                assert!(m_set.contains(&id_val) && u_set.contains(&id_val));
                let m_orig = match m_only_col.get_num(row).unwrap() {
                    StataNum::Finite(v) => (v as usize) / 3,
                    _ => panic!("unexpected missing m_only"),
                };
                assert_eq!(tri_val, master_tri[m_orig]);
                assert!(matches!(u_only_col.get_num(row), Some(StataNum::Finite(_))));
            }
            _ => panic!("unexpected _merge code {code} without update"),
        }
    }
    assert_eq!(code_counts[1], expected_m_only);
    assert_eq!(code_counts[2], expected_u_only);
    assert_eq!(code_counts[3], expected_matched);

    // `assert(match) keep(match)` failure must leave the FULL unfiltered merged dataset in memory
    // before returning `r(9)` (matching Stata 19.5!).
    let mut s_assert = StataSession::new(tmp.path());
    s_assert.set_processors(4).unwrap();
    s_assert.set_dataset(master.clone());
    let err = execute_source(
        &mut s_assert,
        "m_assert.do",
        "merge 1:1 id using u11.dta, assert(match) keep(match)\n",
        None,
    )
    .unwrap_err();
    assert_eq!(err.rc(), 9);
    // Unfiltered merged dataset has strictly more than `n` rows because `u11` has using-only rows.
    assert!(s_assert.dataset().n_obs() > n);

    // CoW `preserve` + identity `merge` + mutation isolation.
    let mut s_cow = StataSession::new(tmp.path());
    s_cow.set_processors(8).unwrap();
    s_cow.set_dataset(master.clone());
    execute_source(
        &mut s_cow,
        "m_cow.do",
        "preserve\nmerge 1:1 id using um1.dta, nogen\nreplace m_only = -999 in 1\nrestore\n",
        None,
    )
    .unwrap();
    assert_eq!(
        s_cow
            .dataset()
            .variable("m_only")
            .unwrap()
            .data()
            .get_num(0),
        Some(StataNum::Finite(0.0))
    );

    // Positional `merge ..., update` into a 0-variable master crossing
    // `PARALLEL_MERGE_CELL_THRESHOLD` (`u11.dta` has 50,000 rows × 4 vars = 200,000 cells) must
    // not panic in `par_chunks(0)` at `threads > 1` and must match 1T bit-identically.
    for cmd in [
        "clear\nmerge 1:1 _n using u11.dta, update\n",
        "clear\nmerge using u11.dta, update\n",
    ] {
        let mut s_empty_1t = StataSession::new(tmp.path());
        s_empty_1t.set_processors(1).unwrap();
        execute_source(&mut s_empty_1t, "m_empty_1t.do", cmd, None).unwrap();

        let mut s_empty_2t = StataSession::new(tmp.path());
        s_empty_2t.set_processors(2).unwrap();
        execute_source(&mut s_empty_2t, "m_empty_2t.do", cmd, None).unwrap();

        let mut s_empty_8t = StataSession::new(tmp.path());
        s_empty_8t.set_processors(8).unwrap();
        execute_source(&mut s_empty_8t, "m_empty_8t.do", cmd, None).unwrap();

        assert_eq!(s_empty_1t.dataset().n_obs(), n);
        assert_eq!(s_empty_1t.dataset(), s_empty_2t.dataset());
        assert_eq!(s_empty_1t.dataset(), s_empty_8t.dataset());
    }
}

#[test]
fn clonevar_zero_copy_cow_and_isid_sort_parity() {
    // 1. `clonevar` O(1) zero-copy Arc sharing + CoW mutation isolation + `if`/`in` masking.
    let mut ds = StataDataset::with_obs(1_000);
    let mut x_var = StataVariable::new(
        "x",
        ColumnData::Double((0..1_000).map(|i| PackedDouble::finite(i as f64)).collect()),
    );
    x_var.label = Some("X label".to_string());
    x_var.display_format = "%12.2f".to_string();
    x_var.value_label_name = Some("xlbl".to_string());
    ds.add_variable(x_var).unwrap();
    ds.define_value_label("xlbl", BTreeMap::from([(1, "one".to_string())]));
    ds.set_characteristic("x", "note1", "important");
    ds.add_variable(StataVariable::new(
        "s",
        ColumnData::fixed_strings(12, (0..1_000).map(|i| format!("V{i:04}"))),
    ))
    .unwrap();

    let mut sess = StataSession::new(".");
    sess.set_dataset(ds);
    execute_source(
        &mut sess,
        "cv1.do",
        "clonevar y = x\nclonevar s2 = s\n",
        None,
    )
    .unwrap();
    assert!(Arc::ptr_eq(
        &sess.dataset().variable("x").unwrap().data_arc(),
        &sess.dataset().variable("y").unwrap().data_arc()
    ));
    assert!(Arc::ptr_eq(
        &sess.dataset().variable("s").unwrap().data_arc(),
        &sess.dataset().variable("s2").unwrap().data_arc()
    ));
    assert_eq!(
        sess.dataset().variable("y").unwrap().label.as_deref(),
        Some("X label")
    );
    assert_eq!(
        sess.dataset().variable("y").unwrap().display_format,
        "%12.2f"
    );
    assert_eq!(
        sess.dataset().characteristic("y", "note1"),
        Some("important")
    );

    // Mutating `y` must trigger CoW without mutating `x`!
    execute_source(&mut sess, "cv_mut.do", "replace y = -42 in 1\n", None).unwrap();
    assert!(!Arc::ptr_eq(
        &sess.dataset().variable("x").unwrap().data_arc(),
        &sess.dataset().variable("y").unwrap().data_arc()
    ));
    assert_eq!(
        sess.dataset().variable("x").unwrap().data().get_num(0),
        Some(StataNum::Finite(0.0))
    );
    assert_eq!(
        sess.dataset().variable("y").unwrap().data().get_num(0),
        Some(StataNum::Finite(-42.0))
    );

    // `clonevar` with `if` / `in` masks excluded rows cleanly.
    execute_source(
        &mut sess,
        "cv_mask.do",
        "clonevar z = x in 1/10\nclonevar sm = s if x < 5\n",
        None,
    )
    .unwrap();
    assert_eq!(
        sess.dataset().variable("z").unwrap().data().get_num(9),
        Some(StataNum::Finite(9.0))
    );
    assert_eq!(
        sess.dataset().variable("z").unwrap().data().get_num(10),
        Some(StataNum::Missing(StataMissing::Dot))
    );
    assert_eq!(
        sess.dataset()
            .variable("sm")
            .unwrap()
            .data()
            .str_bytes_at(4),
        Some(b"V0004".as_slice())
    );
    assert_eq!(
        sess.dataset()
            .variable("sm")
            .unwrap()
            .data()
            .str_bytes_at(5),
        Some(b"".as_slice())
    );

    // Unqualified `clonevar` under an active `session.row_restriction()` must NOT Arc-share
    // out-of-restriction rows.
    let restricted_mask: Vec<bool> = (0..1_000).map(|i| i % 2 == 0).collect();
    sess.set_row_restriction(Some(RowRestriction::Mask(restricted_mask)));
    execute_source(
        &mut sess,
        "cv_restricted.do",
        "clonevar x_res = x\nclonevar s_res = s\n",
        None,
    )
    .unwrap();
    sess.set_row_restriction(None);
    assert!(!Arc::ptr_eq(
        &sess.dataset().variable("x").unwrap().data_arc(),
        &sess.dataset().variable("x_res").unwrap().data_arc()
    ));
    assert!(!Arc::ptr_eq(
        &sess.dataset().variable("s").unwrap().data_arc(),
        &sess.dataset().variable("s_res").unwrap().data_arc()
    ));
    for r in 0..20 {
        if r % 2 == 0 {
            assert_eq!(
                sess.dataset().variable("x_res").unwrap().data().get_num(r),
                Some(StataNum::Finite(r as f64))
            );
            assert_eq!(
                sess.dataset()
                    .variable("s_res")
                    .unwrap()
                    .data()
                    .str_bytes_at(r),
                Some(format!("V{r:04}").as_bytes())
            );
        } else {
            assert_eq!(
                sess.dataset().variable("x_res").unwrap().data().get_num(r),
                Some(StataNum::Missing(StataMissing::Dot))
            );
            assert_eq!(
                sess.dataset()
                    .variable("s_res")
                    .unwrap()
                    .data()
                    .str_bytes_at(r),
                Some(b"".as_slice())
            );
        }
    }

    // 2. `isid, sort` (zero-obs, unsorted, presorted, multi-key, missing/dup rejection,
    //    `missok`, 1T vs 8T).
    let mut zero_ds = StataDataset::with_obs(0);
    zero_ds
        .add_variable(StataVariable::new("k", ColumnData::Long(PackedCol::new())))
        .unwrap();
    let mut s_zero = StataSession::new(".");
    s_zero.set_dataset(zero_ds);
    execute_source(&mut s_zero, "isid_zero.do", "isid k, sort\n", None).unwrap();
    assert_eq!(s_zero.dataset().sort_keys(), &["k".to_string()]);
    let n = 40_000usize;
    let mut isid_ds = StataDataset::with_obs(n);
    isid_ds
        .add_variable(StataVariable::new(
            "k1",
            ColumnData::Long(
                (0..n)
                    .map(|i| PackedLong::finite(((n - 1 - i) / 4) as i32))
                    .collect(),
            ),
        ))
        .unwrap();
    isid_ds
        .add_variable(StataVariable::new(
            "k2",
            ColumnData::Int(
                (0..n)
                    .map(|i| PackedInt::finite((3 - (i % 4)) as i16))
                    .collect(),
            ),
        ))
        .unwrap();
    isid_ds
        .add_variable(StataVariable::new(
            "payload",
            ColumnData::Long((0..n).map(|i| PackedLong::finite(i as i32)).collect()),
        ))
        .unwrap();

    let mut is1 = StataSession::new(".");
    is1.set_processors(1).unwrap();
    is1.set_dataset(isid_ds.clone());

    let mut is8 = StataSession::new(".");
    is8.set_processors(8).unwrap();
    is8.set_dataset(isid_ds.clone());

    execute_source(&mut is1, "isid1.do", "isid k1 k2, sort\n", None).unwrap();
    execute_source(&mut is8, "isid8.do", "isid k1 k2, sort\n", None).unwrap();
    assert_eq!(is1.dataset(), is8.dataset());
    assert_eq!(
        is1.dataset().sort_keys(),
        &["k1".to_string(), "k2".to_string()]
    );
    // Already sorted now -> `sort_order_for_keys_with_threads` is an O(1) verified no-op!
    assert!(
        is1.dataset()
            .sort_order_for_keys_with_threads(&[0, 1], 0, n, 1)
            .is_none()
    );
    // Re-running `isid k1 k2, sort` on already-sorted data takes identity path cleanly.
    execute_source(&mut is8, "isid_presorted.do", "isid k1 k2, sort\n", None).unwrap();
    assert_eq!(is1.dataset(), is8.dataset());

    // Duplicate key rejected with `r(459)`.
    let dup_err = execute_source(&mut is1, "isid_dup.do", "isid k1\n", None).unwrap_err();
    assert_eq!(dup_err.rc(), 459);

    // Missing value rejected without `missok`, accepted with `missok`.
    let mut miss_ds = StataDataset::with_obs(3);
    miss_ds
        .add_variable(StataVariable::new(
            "k",
            ColumnData::Long(
                [
                    PackedLong::finite(2),
                    PackedLong::MISSING_DOT,
                    PackedLong::finite(1),
                ]
                .into_iter()
                .collect(),
            ),
        ))
        .unwrap();
    let mut s_miss = StataSession::new(".");
    s_miss.set_dataset(miss_ds);
    assert_eq!(
        execute_source(&mut s_miss, "m_err.do", "isid k\n", None)
            .unwrap_err()
            .rc(),
        459
    );
    execute_source(&mut s_miss, "m_ok.do", "isid k, missok sort\n", None).unwrap();
    assert_eq!(
        s_miss.dataset().variable("k").unwrap().data().get_num(0),
        Some(StataNum::Finite(1.0))
    );
    assert_eq!(
        s_miss.dataset().variable("k").unwrap().data().get_num(1),
        Some(StataNum::Finite(2.0))
    );
    assert_eq!(
        s_miss.dataset().variable("k").unwrap().data().get_num(2),
        Some(StataNum::Missing(StataMissing::Dot))
    );
}
