//! Exhaustive unit & multi-thread determinism tests for M1:
//! - Parallel partitioned MSD/LSD radix sort (`threads = 1` vs `4` vs `8` bit-identical)
//! - `u64` prefix-key packing (`str1..str8`, `str9+` fixed & Arena, `StrL` text & binary NULs)
//! - Packed multi-key integer tuples (`<= 32b`, `<= 64b`, `<= 128b`, 3-key `(int, long, int)` &
//!   `(long, long, long)`) + general multi-key fallback
//! - Parallel partitioned FxHash CSR grouping (`threads = 1` vs `4` vs `8` bit-identical)
//! - `O(1)` `StataDataset::sort_keys()` identity fast path & mutator invalidation soundness
//! - 2-pass L2-blocked bijection permutation (unique + CoW shared, 1T + 8T)

use std::cmp::Ordering;
use std::sync::Arc;

use rustata_kernel::dataset::{
    ColumnData, FixedStrColumn, MAX_STATA_BYTE, MAX_STATA_DOUBLE, MAX_STATA_FLOAT, MAX_STATA_INT,
    MAX_STATA_LONG, MIN_STATA_BYTE, MIN_STATA_DOUBLE, MIN_STATA_FLOAT, MIN_STATA_INT,
    MIN_STATA_LONG, PackedByte, PackedCol, PackedDouble, PackedFloat, PackedInt, PackedLong,
    StataDataset, StataNum, StataValue, StataVariable, StrLValue,
};
use rustata_kernel::session::StataMissing;

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state
}

fn reference_sort_perm(ds: &StataDataset, cols: &[usize], start: usize, end: usize) -> Vec<usize> {
    let mut perm: Vec<usize> = (0..ds.n_obs()).collect();
    perm[start..end].sort_by(|&a, &b| {
        for &c in cols {
            let ord = ds.variables()[c].data().cmp_rows(a, b);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        Ordering::Equal
    });
    perm
}

fn build_rich_dataset(n: usize) -> StataDataset {
    let mut rng = 0xDEAD_BEEF_CAFE_BABEu64;
    let mut b_vals = Vec::with_capacity(n);
    let mut i_vals = Vec::with_capacity(n);
    let mut l_vals = Vec::with_capacity(n);
    let mut l2_vals = Vec::with_capacity(n);
    let mut l3_vals = Vec::with_capacity(n);
    let mut f_vals = Vec::with_capacity(n);
    let mut d_vals = Vec::with_capacity(n);
    let mut d2_vals = Vec::with_capacity(n);
    let mut d3_vals = Vec::with_capacity(n);
    let mut s4 = FixedStrColumn::with_capacity(4, n);
    let mut s8 = FixedStrColumn::with_capacity(8, n);
    let mut s24 = FixedStrColumn::with_capacity(24, n);
    let mut s64 = FixedStrColumn::with_capacity(64, n);
    let mut strl_txt = Vec::with_capacity(n);
    let mut strl_bin = Vec::with_capacity(n);
    let mut all_eq = Vec::with_capacity(n);
    let mut skewed_d = Vec::with_capacity(n);

    for idx in 0..n {
        let r1 = lcg(&mut rng);
        let r2 = lcg(&mut rng);
        let r3 = lcg(&mut rng);
        let m_idx = idx % 27;

        // Byte with extremes & all 27 missing codes
        b_vals.push(match idx % 31 {
            0 => PackedByte::finite(MIN_STATA_BYTE),
            1 => PackedByte::finite(0),
            2 => PackedByte::finite(MAX_STATA_BYTE),
            3..=6 => PackedByte::missing(StataMissing::ALL[m_idx]),
            _ => PackedByte::finite(((r1 >> 56) as i8).clamp(MIN_STATA_BYTE, MAX_STATA_BYTE)),
        });

        // Int (`firm`-like 1..=500 + extremes + missing)
        i_vals.push(match idx % 41 {
            0 => PackedInt::finite(MIN_STATA_INT),
            1 => PackedInt::finite(MAX_STATA_INT),
            2 => PackedInt::missing(StataMissing::ALL[m_idx]),
            _ => PackedInt::finite(((r1 >> 40) % 500) as i16 - 250),
        });

        // Longs
        l_vals.push(match idx % 43 {
            0 => PackedLong::finite(MIN_STATA_LONG),
            1 => PackedLong::finite(MAX_STATA_LONG),
            2 => PackedLong::missing(StataMissing::ALL[m_idx]),
            _ => PackedLong::finite(((r2 >> 32) % 2_000) as i32 - 1_000),
        });
        l2_vals.push(PackedLong::finite(((r2 >> 16) % 100) as i32 - 50));
        l3_vals.push(PackedLong::finite(((r3 >> 32) % 30) as i32));

        // Float with subnormals, -0.0, +0.0, extremes, all 27 missings
        f_vals.push(match idx % 37 {
            0 => PackedFloat::finite(MIN_STATA_FLOAT),
            1 => PackedFloat::finite(-f32::MIN_POSITIVE),
            2 => PackedFloat::finite(-f32::from_bits(1)), // negative subnormal
            3 => PackedFloat::finite(-0.0),
            4 => PackedFloat::finite(0.0),
            5 => PackedFloat::finite(f32::from_bits(1)), // positive subnormal
            6 => PackedFloat::finite(f32::MIN_POSITIVE),
            7 => PackedFloat::finite(MAX_STATA_FLOAT),
            8..=10 => PackedFloat::missing(StataMissing::ALL[m_idx]),
            _ => PackedFloat::finite((((r1 >> 24) % 4000) as f32 - 2000.0) * 0.125),
        });

        // Double with subnormals, -0.0, +0.0, Gaussian-clustered exponents, extremes, missings
        d_vals.push(match idx % 39 {
            0 => PackedDouble::finite(MIN_STATA_DOUBLE),
            1 => PackedDouble::finite(-f64::MIN_POSITIVE),
            2 => PackedDouble::finite(-f64::from_bits(1)), // negative subnormal
            3 => PackedDouble::finite(-0.0),
            4 => PackedDouble::finite(0.0),
            5 => PackedDouble::finite(f64::from_bits(1)), // positive subnormal
            6 => PackedDouble::finite(f64::MIN_POSITIVE),
            7 => PackedDouble::finite(MAX_STATA_DOUBLE),
            8..=10 => PackedDouble::missing(StataMissing::ALL[m_idx]),
            _ => {
                // Clustered around [-4, 4] like rnormal() so top byte hits only 4 buckets
                let u = ((r1 >> 11) as f64) / ((1u64 << 53) as f64);
                let v = ((r2 >> 11) as f64) / ((1u64 << 53) as f64);
                PackedDouble::finite((u + v - 1.0) * 3.5)
            }
        });
        d2_vals.push(match idx % 17 {
            0 => PackedDouble::MISSING_DOT,
            1 => PackedDouble::missing(StataMissing::Z),
            _ => PackedDouble::finite((((r3 >> 20) % 25) as f64) * 0.5 - 6.0),
        });
        d3_vals.push(PackedDouble::finite(((r3 >> 8) % 10) as f64));

        // str4 (<= 32b, including empty & raw high-bit non-UTF-8 bytes)
        match idx % 11 {
            0 => s4.push_bytes(b""),
            1 => s4.push_bytes(&[0xC3]),
            2 => s4.push_bytes(&[0xFF, 0x80, 0x01]),
            3 => s4.push_bytes(b"a"),
            4 => s4.push_bytes(b"ab"),
            _ => {
                let tag = format!("k{:03}", (r1 >> 16) % 200);
                s4.push_bytes(tag.as_bytes());
            }
        }

        // str8 (exact 8-byte boundary, prefixes)
        match idx % 9 {
            0 => s8.push_bytes(b""),
            1 => s8.push_bytes(b"ABCDEFG"),
            2 => s8.push_bytes(b"ABCDEFGH"),
            3 => s8.push_bytes(b"ABCDEFG\xFF"),
            _ => {
                let tag = format!("S{:07}", (r2 >> 20) % 1500);
                s8.push_bytes(tag.as_bytes());
            }
        }

        // str24 (inline Fixed, shared 8-byte & 16-byte prefixes + exact 8 vs 9 byte prefixes)
        match idx % 13 {
            0 => s24.push_bytes(b""),
            1 => s24.push_bytes(b"SHARED00"),
            2 => s24.push_bytes(b"SHARED00A"),
            3 => s24.push_bytes(b"SHARED00_SECOND8_Z"),
            4..=7 => {
                // Force deep shared 16-byte prefix tie-breaks across > 128 rows
                let tag = format!("SHARED00_PREFIX_{:04}", (r1 >> 12) % 40);
                s24.push_bytes(tag.as_bytes());
            }
            _ => {
                let tag = format!("REC_{:04}_{:04}", (r2 >> 10) % 50, (r3 >> 10) % 500);
                s24.push_bytes(tag.as_bytes());
            }
        }

        // str64 (Arena storage, long shared prefixes + non-UTF-8)
        match idx % 10 {
            0 => s64.push_bytes(b""),
            1 => s64.push_bytes(&[0xC3, 0xFE, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07]),
            2..=5 => {
                let tag = format!("LONG_SHARED_ARENA_PREFIX_0123456789_{:05}", (r1 >> 8) % 300);
                s64.push_bytes(tag.as_bytes());
            }
            _ => {
                let tag = format!("ARENA_{:06}_TAIL", (r3 >> 16) % 2000);
                s64.push_bytes(tag.as_bytes());
            }
        }

        // StrL text-only (long shared prefixes)
        strl_txt.push(if idx % 7 == 0 {
            StrLValue::Text(String::new())
        } else {
            StrLValue::Text(format!("STRL_COMMON_PFX_{:05}", (r2 >> 14) % 120))
        });

        // StrL with Binary embedded NULs (`[b'a'] < [b'a', 0] < [b'a', 0, 0] < [b'a', 1]`)
        strl_bin.push(match idx % 8 {
            0 => StrLValue::Binary(vec![]),
            1 => StrLValue::Binary(vec![b'a']),
            2 => StrLValue::Binary(vec![b'a', 0]),
            3 => StrLValue::Binary(vec![b'a', 0, 0]),
            4 => StrLValue::Binary(vec![b'a', 1]),
            5 => StrLValue::Binary(vec![b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h', 0]),
            6 => StrLValue::Text("abcdefgh".to_string()),
            _ => StrLValue::Binary(vec![
                b'p',
                b'f',
                b'x',
                0,
                ((r1 >> 8) % 16) as u8,
                ((r1 >> 16) % 16) as u8,
            ]),
        });

        all_eq.push(PackedLong::finite(42));
        skewed_d.push(if idx % 20 == 0 {
            PackedDouble::finite(((r1 >> 20) % 1000) as f64)
        } else {
            PackedDouble::finite(1.0)
        });
    }

    let mut ds = StataDataset::with_obs(n);
    let cols: Vec<(&str, ColumnData)> = vec![
        ("b", ColumnData::Byte(b_vals.into())),            // 0
        ("i", ColumnData::Int(i_vals.into())),             // 1
        ("l", ColumnData::Long(l_vals.into())),            // 2
        ("l2", ColumnData::Long(l2_vals.into())),          // 3
        ("l3", ColumnData::Long(l3_vals.into())),          // 4
        ("f", ColumnData::Float(f_vals.into())),           // 5
        ("d", ColumnData::Double(d_vals.into())),          // 6
        ("d2", ColumnData::Double(d2_vals.into())),        // 7
        ("d3", ColumnData::Double(d3_vals.into())),        // 8
        ("s4", ColumnData::Str(s4)),                       // 9
        ("s8", ColumnData::Str(s8)),                       // 10
        ("s24", ColumnData::Str(s24)),                     // 11
        ("s64", ColumnData::Str(s64)),                     // 12
        ("strl_txt", ColumnData::StrL(strl_txt)),          // 13
        ("strl_bin", ColumnData::StrL(strl_bin)),          // 14
        ("all_eq", ColumnData::Long(all_eq.into())),       // 15
        ("skewed_d", ColumnData::Double(skewed_d.into())), // 16
    ];
    for (name, data) in cols {
        ds.add_variable(StataVariable::new(name, data)).unwrap();
    }
    ds
}

#[test]
fn sort_order_mt_bit_identical_across_all_types_and_sizes() {
    let key_sets: &[&[usize]] = &[
        &[0],        // single Byte
        &[1],        // single Int
        &[2],        // single Long
        &[5],        // single Float (with subnormals, -0.0, all 27 missings)
        &[6],        // single Double (clustered exponents, subnormals, -0.0, missings)
        &[9],        // single str4 (<=32b + non-UTF-8)
        &[10],       // single str8 (<=64b)
        &[11],       // single str24 (Fixed str9+, deep shared prefixes)
        &[12],       // single str64 (Arena str9+)
        &[13],       // single StrL text-only
        &[14],       // single StrL binary embedded NULs
        &[15],       // all-equal keys (diff == 0)
        &[16],       // 95%-skewed double keys
        &[0, 1],     // 2-key packed <= 32b (byte, int)
        &[2, 1],     // 2-key packed <= 64b (long, int)
        &[1, 2, 1],  // duplicate key inside 3-key tuple
        &[1, 2, 0],  // 3-key packed <= 64b (int, long, byte)
        &[2, 3, 4],  // 3-key packed <= 128b (long, long, long)
        &[6, 7],     // 2-key packed <= 128b (double, double)
        &[6, 1, 0],  // 3-key packed <= 128b (double, int, byte)
        &[2, 9],     // mixed numeric + str4 (<= 64b)
        &[6, 10],    // mixed double + str8 (<= 128b)
        &[6, 7, 8],  // general > 128b (3 doubles)
        &[11, 6, 2], // general mixed str24 + double + long
        &[14, 2],    // general mixed binary StrL + long
    ];

    for &n in &[0usize, 1, 2, 127, 128, 129, 4_096, 40_000] {
        let ds = build_rich_dataset(n);
        for &keys in key_sets {
            let p1 = ds.sort_order_for_keys_with_threads(keys, 0, n, 1);
            let p4 = ds.sort_order_for_keys_with_threads(keys, 0, n, 4);
            let p8 = ds.sort_order_for_keys_with_threads(keys, 0, n, 8);
            assert_eq!(p1, p4, "1t vs 4t mismatch for n={n}, keys={keys:?}");
            assert_eq!(p1, p8, "1t vs 8t mismatch for n={n}, keys={keys:?}");

            if n <= 4_096
                || matches!(
                    keys,
                    &[6] | &[11] | &[14] | &[1, 2, 0] | &[2, 3, 4] | &[11, 6, 2]
                )
            {
                let expected = reference_sort_perm(&ds, keys, 0, n);
                let is_id = expected.iter().enumerate().all(|(i, &r)| i == r);
                match p1 {
                    None => assert!(is_id, "returned None on unsorted data n={n}, keys={keys:?}"),
                    Some(ref actual) => {
                        assert_eq!(
                            actual, &expected,
                            "sort order mismatch n={n}, keys={keys:?}"
                        );
                    }
                }
            }
        }

        // Subrange sort test (`start..end_excl` strictly inside `0..n`)
        if n >= 40_000 {
            let (s, e) = (777, 39_123);
            for &keys in &[
                &[6][..],
                &[11][..],
                &[1, 2, 0][..],
                &[14][..],
                &[11, 6, 2][..],
            ] {
                let p1 = ds.sort_order_for_keys_with_threads(keys, s, e, 1);
                let p8 = ds.sort_order_for_keys_with_threads(keys, s, e, 8);
                assert_eq!(p1, p8, "subrange 1t vs 8t mismatch keys={keys:?}");
                let expected = reference_sort_perm(&ds, keys, s, e);
                assert_eq!(p1.unwrap(), expected, "subrange mismatch keys={keys:?}");
            }
        }
    }
}

#[test]
fn row_groups_mt_bit_identical_across_all_types_and_sources() {
    let key_sets: &[&[usize]] = &[
        &[],         // empty key list
        &[0],        // Byte
        &[1],        // Int
        &[2],        // Long
        &[5],        // Float
        &[6],        // Double
        &[9],        // str4
        &[10],       // str8
        &[11],       // str24 (parallel partitioned FxHash CSR)
        &[12],       // str64 Arena (parallel partitioned FxHash CSR)
        &[13],       // StrL text
        &[14],       // StrL binary embedded NULs
        &[15],       // all-equal (1 group)
        &[0, 1],     // 2-key <= 32b
        &[2, 1],     // 2-key <= 64b
        &[1, 2, 0],  // 3-key <= 64b
        &[2, 3, 4],  // 3-key <= 128b
        &[6, 7],     // 2-key double <= 128b
        &[6, 7, 8],  // general > 128b (parallel partitioned FxHash CSR)
        &[11, 6, 2], // general mixed (parallel partitioned FxHash CSR)
        &[14, 2],    // general mixed binary StrL + long
    ];

    for &n in &[0usize, 1, 2, 129, 40_000] {
        let ds = build_rich_dataset(n);
        for &keys in key_sets {
            let g1 = ds.group_all_rows_sorted_with_threads(keys, 1);
            let g4 = ds.group_all_rows_sorted_with_threads(keys, 4);
            let g8 = ds.group_all_rows_sorted_with_threads(keys, 8);
            assert_eq!(g1, g4, "all-rows 1t vs 4t mismatch n={n}, keys={keys:?}");
            assert_eq!(g1, g8, "all-rows 1t vs 8t mismatch n={n}, keys={keys:?}");
            assert_eq!(g1.total_rows(), n);

            // Verify strict ascending Stata order between consecutive groups AND ascending row
            // indices inside each group.
            if n > 0 && !keys.is_empty() {
                for gi in 0..g1.len() {
                    let grp = g1.group(gi);
                    assert!(!grp.is_empty());
                    assert!(grp.windows(2).all(|w| w[0] < w[1]));
                    if gi > 0 {
                        let prev_row = g1.first_row(gi - 1);
                        let cur_row = g1.first_row(gi);
                        let mut ord = Ordering::Equal;
                        for &c in keys {
                            ord = ds.variables()[c].data().cmp_rows(prev_row, cur_row);
                            if ord != Ordering::Equal {
                                break;
                            }
                        }
                        assert_eq!(
                            ord,
                            Ordering::Less,
                            "groups out of order at gi={gi}, keys={keys:?}"
                        );
                    }
                }
            }
        }

        // Also test `group_rows_sorted_with_threads` on an out-of-order subset slice!
        if n == 40_000 {
            let subset: Vec<usize> = (0..n).rev().step_by(1).take(35_000).collect();
            for &keys in &[
                &[6][..],
                &[11][..],
                &[14][..],
                &[1, 2, 0][..],
                &[11, 6, 2][..],
            ] {
                let g1 = ds.group_rows_sorted_with_threads(keys, &subset, 1);
                let g8 = ds.group_rows_sorted_with_threads(keys, &subset, 8);
                assert_eq!(g1, g8, "subset 1t vs 8t mismatch keys={keys:?}");
                assert_eq!(g1.total_rows(), subset.len());
            }
        }
    }
}

#[test]
fn sort_keys_o1_fast_path_and_mutator_invalidation_soundness() {
    let mut ds = StataDataset::with_obs(5);
    ds.add_variable(StataVariable::new(
        "a",
        ColumnData::Long(
            [1, 1, 2, 2, 3]
                .into_iter()
                .map(PackedLong::finite)
                .collect(),
        ),
    ))
    .unwrap();
    ds.add_variable(StataVariable::new(
        "b",
        ColumnData::Long(
            [10, 20, 10, 20, 10]
                .into_iter()
                .map(PackedLong::finite)
                .collect(),
        ),
    ))
    .unwrap();
    ds.add_variable(StataVariable::new(
        "c",
        ColumnData::Long(
            [5, 4, 3, 2, 1]
                .into_iter()
                .map(PackedLong::finite)
                .collect(),
        ),
    ))
    .unwrap();
    ds.set_sort_keys(vec!["a".into(), "b".into()]);

    // Prefix & duplicate-key O(1) skips.
    assert!(ds.sort_order_for_keys_with_threads(&[0], 0, 5, 1).is_none());
    assert!(
        ds.sort_order_for_keys_with_threads(&[0, 1], 0, 5, 8)
            .is_none()
    );
    assert!(
        ds.sort_order_for_keys_with_threads(&[0, 0, 1], 0, 5, 1)
            .is_none()
    );
    assert!(
        ds.sort_order_for_keys_with_threads(&[0, 1], 1, 4, 1)
            .is_none()
    );
    // Non-prefix (`c` is unsorted) MUST NOT skip!
    assert!(ds.sort_order_for_keys_with_threads(&[2], 0, 5, 1).is_some());
    assert!(
        ds.sort_order_for_keys_with_threads(&[0, 2], 0, 5, 1)
            .is_some()
    );

    // `retain_rows` preserves `sort_keys` (subsequence of sorted sequence stays sorted).
    let mut kept = ds.clone();
    kept.retain_rows(&[true, false, true, false, true]).unwrap();
    assert_eq!(kept.sort_keys(), &["a".to_string(), "b".to_string()]);
    assert!(kept.sort_order_for_keys(&[0, 1], 0, 3).is_none());

    // `set_cell` on `b` truncates `sort_keys` to `["a"]`; making `b` unsorted forces re-sort!
    let mut m1 = ds.clone();
    m1.set_cell("b", 0, StataValue::Numeric(StataNum::Finite(99.0)))
        .unwrap();
    assert_eq!(m1.sort_keys(), &["a".to_string()]);
    assert!(m1.sort_order_for_keys(&[0], 0, 5).is_none());
    assert_eq!(
        m1.sort_order_for_keys(&[0, 1], 0, 5),
        Some(vec![1, 0, 2, 3, 4])
    );

    // `replace_variable_data` on `a` clears `sort_keys`.
    let mut m2 = ds.clone();
    m2.replace_variable_data(
        "a",
        ColumnData::Long(
            [5, 4, 3, 2, 1]
                .into_iter()
                .map(PackedLong::finite)
                .collect(),
        ),
    )
    .unwrap();
    assert!(m2.sort_keys().is_empty());
    assert_eq!(
        m2.sort_order_for_keys(&[0], 0, 5),
        Some(vec![4, 3, 2, 1, 0])
    );

    // `set_obs` preserves finite/`.` leading `sort_keys` (appending `.` stays sorted) while
    // truncating at any key whose last row is an extended missing (`.a`..`.z`) or non-empty string.
    let mut m3 = ds.clone();
    m3.set_obs(7).unwrap();
    assert_eq!(m3.sort_keys(), &["a".to_string(), "b".to_string()]);
    assert!(m3.sort_order_for_keys(&[0, 1], 0, 7).is_none());

    let mut m3_ext = ds.clone();
    m3_ext
        .set_cell(
            "a",
            4,
            StataValue::Numeric(StataNum::Missing(rustata_kernel::session::StataMissing::A)),
        )
        .unwrap();
    m3_ext.set_sort_keys(vec!["a".into(), "b".into()]);
    m3_ext.set_obs(7).unwrap();
    assert!(m3_ext.sort_keys().is_empty());
    assert_eq!(
        m3_ext.sort_order_for_keys(&[0], 0, 7),
        Some(vec![0, 1, 2, 3, 5, 6, 4])
    );

    // `permute_rows` clears `sort_keys`.
    let mut m4 = ds.clone();
    m4.permute_rows(&[4, 3, 2, 1, 0]).unwrap();
    assert!(m4.sort_keys().is_empty());
    assert_eq!(
        m4.sort_order_for_keys(&[0, 1], 0, 5),
        Some(vec![4, 3, 2, 1, 0])
    );

    // `rename_variable` updates `sort_keys` in place.
    let mut m5 = ds.clone();
    m5.rename_variable("a", "a_new").unwrap();
    assert_eq!(m5.sort_keys(), &["a_new".to_string(), "b".to_string()]);
    assert!(m5.sort_order_for_keys(&[0, 1], 0, 5).is_none());

    // `select_rows` clears `sort_keys`.
    let m6 = ds.select_rows(&[4, 2, 0]).unwrap();
    assert!(m6.sort_keys().is_empty());
    assert_eq!(m6.sort_order_for_keys(&[0], 0, 3), Some(vec![2, 1, 0]));
}

#[test]
fn l2_blocked_permute_matches_reference_across_all_types_unique_and_cow() {
    // Exceed `L2_PERM_MIN_ROWS` (131_072) so the 2-pass L2-blocked bijection schedule activates.
    let n = 140_000usize;
    let mut rng = 0x1234_5678_9ABC_DEF0u64;
    let mut ds = StataDataset::with_obs(n);

    let b: PackedCol<PackedByte> = (0..n)
        .map(|i| PackedByte::finite(((i % 200) as i16 - 100) as i8))
        .collect();
    let i_col: PackedCol<PackedInt> = (0..n)
        .map(|i| PackedInt::finite((i % 30_000) as i16))
        .collect();
    let l: PackedCol<PackedLong> = (0..n).map(|i| PackedLong::finite(i as i32)).collect();
    let f: PackedCol<PackedFloat> = (0..n)
        .map(|i| {
            if i == 100 {
                PackedFloat::MISSING_DOT
            } else {
                PackedFloat::finite(i as f32 * 0.25)
            }
        })
        .collect();
    let d: PackedCol<PackedDouble> = (0..n)
        .map(|i| PackedDouble::finite(i as f64 * 0.5))
        .collect();
    let s12 = ColumnData::fixed_strings(12, (0..n).map(|i| format!("F{:07}", i)));
    let s64 = ColumnData::fixed_strings(64, (0..n).map(|i| format!("ARENA_ROW_{:07}", i)));
    let strl: Vec<StrLValue> = (0..n)
        .map(|i| {
            if i % 50 == 0 {
                StrLValue::Binary(vec![b'x', 0, (i & 0xFF) as u8])
            } else {
                StrLValue::Text(format!("L{i}"))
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
    ds.add_variable(StataVariable::new("s12", s12)).unwrap();
    ds.add_variable(StataVariable::new("s64", s64)).unwrap();
    ds.add_variable(StataVariable::new("strl", ColumnData::StrL(strl)))
        .unwrap();
    ds.set_active_sample(Some((0..n).map(|i| i % 3 == 0).collect()))
        .unwrap();

    // Fisher-Yates random bijection.
    let mut perm: Vec<usize> = (0..n).collect();
    for k in (1..n).rev() {
        let j = (lcg(&mut rng) as usize) % (k + 1);
        perm.swap(k, j);
    }

    // 1. Unique-ownership 1T & 8T must match exact row mapping.
    let mut ds_1t = ds.clone();
    // Break Arc sharing for `ds_1t` by building fresh unique clones via select_rows? Better: test
    // CoW-shared path with `snap = ds.clone()`, and test unique path on an unshared dataset!
    let snap = ds.clone();
    assert!(Arc::ptr_eq(
        &ds.variable("d").unwrap().data_arc(),
        &snap.variable("d").unwrap().data_arc()
    ));

    // CoW shared 1T
    ds_1t.permute_rows_unchecked_with_threads(&perm, 1);
    // CoW shared 8T
    let mut ds_8t = ds.clone();
    ds_8t.permute_rows_unchecked_with_threads(&perm, 8);
    assert_eq!(ds_1t, ds_8t);
    // Snapshot untouched!
    assert_eq!(
        snap.variable("l").unwrap().data().get_num(0),
        Some(StataNum::Finite(0.0))
    );
    assert_eq!(
        ds_1t.variable("l").unwrap().data().get_num(0),
        Some(StataNum::Finite(perm[0] as f64))
    );
    assert_eq!(
        ds_1t.variable("s12").unwrap().data().str_bytes_at(12_345),
        snap.variable("s12")
            .unwrap()
            .data()
            .str_bytes_at(perm[12_345])
    );
    assert_eq!(
        ds_1t.variable("s64").unwrap().data().str_bytes_at(54_321),
        snap.variable("s64")
            .unwrap()
            .data()
            .str_bytes_at(perm[54_321])
    );
    assert_eq!(
        ds_1t.variable("strl").unwrap().data().str_bytes_at(99_999),
        snap.variable("strl")
            .unwrap()
            .data()
            .str_bytes_at(perm[99_999])
    );
    assert_eq!(
        ds_1t.active_sample().unwrap()[42],
        snap.active_sample().unwrap()[perm[42]]
    );

    // Drop `snap`, `ds`, `ds_8t`, then permute uniquely-owned `ds_1t` back by inverse perm!
    drop(ds_8t);
    let mut inv = vec![0usize; n];
    for (dst, &src) in perm.iter().enumerate() {
        inv[src] = dst;
    }
    // `ds_1t` now has refcount 1 on every column -> exercises L2 in-place path!
    ds_1t.permute_rows_unchecked_with_threads(&inv, 8);
    assert_eq!(ds_1t, snap);
    // And verify 1T unique L2 in-place path too!
    ds_1t.permute_rows_unchecked_with_threads(&perm, 1);
    ds_1t.permute_rows_unchecked_with_threads(&inv, 1);
    assert_eq!(ds_1t, snap);
    // Verify missingness hint preserved (no missing in `d`, has missing in `f`).
    assert_eq!(
        ds_1t.variable("d").unwrap().data().known_num_has_missing(),
        Some(false)
    );
    assert_eq!(
        ds_1t.variable("f").unwrap().data().known_num_has_missing(),
        Some(true)
    );
}

#[test]
fn recast_force_and_unverified_sort_keys_never_skip_required_sort() {
    use rustata_kernel::{StataSession, execute_source};

    // 1. `recast byte x, force` turns -200 into `.`, which must sort AFTER `1`.
    let mut s1 = StataSession::new(".");
    execute_source(
        &mut s1,
        "recast_byte.do",
        "set obs 2\ngen double x = cond(_n==1,-200,1)\nsort x\nrecast byte x, force\nsort x\n",
        None,
    )
    .unwrap();
    let x = s1.dataset().variable("x").unwrap().data();
    assert_eq!(x.get_num(0), Some(StataNum::Finite(1.0)));
    assert_eq!(x.get_num(1), Some(StataNum::Missing(StataMissing::Dot)));

    // 2. `recast int x, force` turns out-of-range values into `.` and must re-sort `id`.
    let mut s2 = StataSession::new(".");
    execute_source(
        &mut s2,
        "recast_int.do",
        "set obs 6\n\
         gen long id = _n\n\
         gen double x = cond(_n==1, -40000, cond(_n==6, 40000, _n))\n\
         sort x id\n\
         recast int x, force\n\
         sort x\n",
        None,
    )
    .unwrap();
    let id2: Vec<f64> = (0..6)
        .map(|r| {
            let StataNum::Finite(v) = s2
                .dataset()
                .variable("id")
                .unwrap()
                .data()
                .get_num(r)
                .unwrap()
            else {
                panic!("expected finite id");
            };
            v
        })
        .collect();
    assert_eq!(id2, vec![2.0, 3.0, 4.0, 5.0, 1.0, 6.0]);

    // 3. `recast float a, force` collapses distinct leading keys, so secondary key `b` must sort.
    let mut s3 = StataSession::new(".");
    execute_source(
        &mut s3,
        "recast_float.do",
        "set obs 4\n\
         gen long id = _n\n\
         gen double a = 1 + _n * 1e-12\n\
         gen long b = 5 - _n\n\
         sort a b\n\
         recast float a, force\n\
         sort a b\n",
        None,
    )
    .unwrap();
    let id3: Vec<f64> = (0..4)
        .map(|r| {
            let StataNum::Finite(v) = s3
                .dataset()
                .variable("id")
                .unwrap()
                .data()
                .get_num(r)
                .unwrap()
            else {
                panic!("expected finite id");
            };
            v
        })
        .collect();
    assert_eq!(id3, vec![4.0, 3.0, 2.0, 1.0]);

    // 4. `recast str2 s, force` truncates leading string keys, so secondary key `b` must sort.
    let mut s4 = StataSession::new(".");
    execute_source(
        &mut s4,
        "recast_str.do",
        "set obs 4\n\
         gen long id = _n\n\
         gen str4 s = \"aa\" + string(_n)\n\
         gen long b = 5 - _n\n\
         sort s b\n\
         recast str2 s, force\n\
         sort s b\n",
        None,
    )
    .unwrap();
    let id4: Vec<f64> = (0..4)
        .map(|r| {
            let StataNum::Finite(v) = s4
                .dataset()
                .variable("id")
                .unwrap()
                .data()
                .get_num(r)
                .unwrap()
            else {
                panic!("expected finite id");
            };
            v
        })
        .collect();
    assert_eq!(id4, vec![4.0, 3.0, 2.0, 1.0]);

    // 5. Public `set_sort_keys` on unsorted data or before adding the named column is fail-closed.
    let mut ds = StataDataset::with_obs(4);
    ds.set_sort_keys(vec!["x".into()]);
    ds.add_variable(StataVariable::new(
        "x",
        ColumnData::Long([3, 1, 4, 2].into_iter().map(PackedLong::finite).collect()),
    ))
    .unwrap();
    assert_eq!(
        ds.sort_order_for_keys_with_threads(&[0], 0, 4, 1),
        Some(vec![1, 3, 0, 2])
    );
    assert_eq!(
        ds.sort_order_for_keys_with_threads(&[0], 0, 4, 4),
        Some(vec![1, 3, 0, 2])
    );
}

#[test]
fn long_shared_prefix_strl_and_str2045_do_not_overflow_stack() {
    // 300 rows sharing an 80 KiB prefix (exceeds the 2 MiB worker stack threshold if unbounded)
    // plus an all-identical 64 KiB run and a binary embedded-NUL 64 KiB run.
    let n = 300usize;
    let shared_80k = "A".repeat(80_000);
    let text_vals: Vec<StrLValue> = (0..n)
        .map(|i| StrLValue::Text(format!("{shared_80k}{:04}", 1000 - i)))
        .collect();
    let equal_64k = "B".repeat(65_536);
    let equal_vals: Vec<StrLValue> = (0..n).map(|_| StrLValue::Text(equal_64k.clone())).collect();
    let bin_prefix = vec![b'C'; 65_536];
    let bin_vals: Vec<StrLValue> = (0..n)
        .map(|i| {
            let mut v = bin_prefix.clone();
            v.push(0);
            v.push((255 - (i % 256)) as u8);
            v.push((i / 256) as u8);
            StrLValue::Binary(v)
        })
        .collect();
    let s2045_prefix = "Z".repeat(2000);
    let s2045 = ColumnData::fixed_strings(
        2045,
        (0..n).map(|i| format!("{s2045_prefix}{:04}", 1000 - i)),
    );

    let mut ds = StataDataset::with_obs(n);
    ds.add_variable(StataVariable::new("t", ColumnData::StrL(text_vals)))
        .unwrap();
    ds.add_variable(StataVariable::new("eq", ColumnData::StrL(equal_vals)))
        .unwrap();
    ds.add_variable(StataVariable::new("bin", ColumnData::StrL(bin_vals)))
        .unwrap();
    ds.add_variable(StataVariable::new("s2045", s2045)).unwrap();

    for col in [0usize, 1, 2, 3] {
        let ref_perm = reference_sort_perm(&ds, &[col], 0, n);
        let expected = if ref_perm.iter().enumerate().all(|(i, &r)| i == r) {
            None
        } else {
            Some(ref_perm)
        };
        let p1 = ds.sort_order_for_keys_with_threads(&[col], 0, n, 1);
        let p8 = ds.sort_order_for_keys_with_threads(&[col], 0, n, 8);
        assert_eq!(p1, expected, "1t mismatch for long-prefix col={col}");
        assert_eq!(p8, expected, "8t mismatch for long-prefix col={col}");
    }

    // Parallel-scale long shared prefix (`35_000 > PARALLEL_SORT_THRESHOLD = 32_768`) so the
    // 8-thread path executes the real parallel radix + LCP suffix fallback on 2 MiB worker stacks.
    let n_par = 35_000usize;
    let p_strl_prefix = "P".repeat(2_000);
    let p_strl: Vec<StrLValue> = (0..n_par)
        .map(|i| StrLValue::Text(format!("{p_strl_prefix}{:06}", (n_par - i) % 10_000)))
        .collect();
    let p_s2045_prefix = "Q".repeat(1_900);
    let p_s2045 = ColumnData::fixed_strings(
        2045,
        (0..n_par).map(|i| format!("{p_s2045_prefix}{:06}", (n_par - i) % 10_000)),
    );
    let mut ds_par = StataDataset::with_obs(n_par);
    ds_par
        .add_variable(StataVariable::new("p_strl", ColumnData::StrL(p_strl)))
        .unwrap();
    ds_par
        .add_variable(StataVariable::new("p_s2045", p_s2045))
        .unwrap();

    for col in [0usize, 1] {
        let ref_perm = reference_sort_perm(&ds_par, &[col], 0, n_par);
        let p1 = ds_par
            .sort_order_for_keys_with_threads(&[col], 0, n_par, 1)
            .expect("unsorted");
        let p8 = ds_par
            .sort_order_for_keys_with_threads(&[col], 0, n_par, 8)
            .expect("unsorted");
        assert_eq!(
            p1, ref_perm,
            "1t mismatch for parallel long-prefix col={col}"
        );
        assert_eq!(
            p8, ref_perm,
            "8t mismatch for parallel long-prefix col={col}"
        );

        let g1 = ds_par.group_all_rows_sorted_with_threads(&[col], 1);
        let g8 = ds_par.group_all_rows_sorted_with_threads(&[col], 8);
        assert_eq!(g1, g8, "group 1t vs 8t mismatch for long-prefix col={col}");
    }
}

#[test]
fn nested_parallel_buckets_duplicate_slice_stale_fixed_padding_and_usize_max_threads() {
    // 1. Nested parallel radix buckets: 70,000 rows all sharing the top 3 bytes of a `long` key,
    // plus a 2-key `(const_long, varying_double)` where every bucket exceeds PARALLEL_SORT_THRESHOLD.
    let n = 70_000usize;
    let mut rng = 0xCAFE_BABE_1234_5678u64;
    let mut ds = StataDataset::with_obs(n);
    let same_hi: PackedCol<PackedLong> = (0..n)
        .map(|_| PackedLong::finite(0x1234_5600 | ((lcg(&mut rng) & 0xFF) as i32)))
        .collect();
    let const_lead: PackedCol<PackedLong> = (0..n).map(|_| PackedLong::finite(42)).collect();
    let dbl_trail: PackedCol<PackedDouble> = (0..n)
        .map(|_| PackedDouble::finite((lcg(&mut rng) % 10_000) as f64 * 0.125))
        .collect();

    // Fixed-width `str12` with shortened values via `set_bytes` (leaving stale trailing padding).
    let mut fixed_pad = FixedStrColumn::with_capacity(12, n);
    for i in 0..n {
        fixed_pad.push_bytes(format!("ZZZZZZZZ{:04}", i % 997).as_bytes());
    }
    for i in (0..n).step_by(3) {
        let short = format!("AA{}", i % 17);
        fixed_pad.set_bytes(i, short.as_bytes());
    }
    for i in (1..n).step_by(5) {
        fixed_pad.set_bytes(i, b"");
    }

    ds.add_variable(StataVariable::new("same_hi", ColumnData::Long(same_hi)))
        .unwrap();
    ds.add_variable(StataVariable::new("lead", ColumnData::Long(const_lead)))
        .unwrap();
    ds.add_variable(StataVariable::new("trail", ColumnData::Double(dbl_trail)))
        .unwrap();
    ds.add_variable(StataVariable::new("pad_str", ColumnData::Str(fixed_pad)))
        .unwrap();

    for keys in [&[0usize][..], &[1, 2][..], &[3][..], &[1, 3][..]] {
        let ref_perm = reference_sort_perm(&ds, keys, 0, n);
        let expected = if ref_perm.iter().enumerate().all(|(i, &r)| i == r) {
            None
        } else {
            Some(ref_perm)
        };
        let p1 = ds.sort_order_for_keys_with_threads(keys, 0, n, 1);
        let p8 = ds.sort_order_for_keys_with_threads(keys, 0, n, 8);
        assert_eq!(p1, expected, "1t mismatch for keys={keys:?}");
        assert_eq!(p8, expected, "8t mismatch for keys={keys:?}");
    }

    // 2. Duplicate-containing `RowSource::Slice` crossing `PARALLEL_GROUP_THRESHOLD` compared
    // against an independent stable reference (exact group membership and intra-group order).
    let mut dup_slice: Vec<usize> = Vec::with_capacity(40_000);
    for _ in 0..40_000 {
        dup_slice.push((lcg(&mut rng) as usize) % 2_000);
    }
    for keys in [&[0usize][..], &[1, 2][..], &[3][..], &[1, 3][..]] {
        let g1 = ds.group_rows_sorted_with_threads(keys, &dup_slice, 1);
        let g8 = ds.group_rows_sorted_with_threads(keys, &dup_slice, 8);
        assert_eq!(g1, g8, "duplicate-slice 1t vs 8t mismatch keys={keys:?}");

        // Independent stable reference on `dup_slice`: sort positions by key, preserving input
        // position order for ties, then split on key change.
        let mut ref_pos: Vec<usize> = (0..dup_slice.len()).collect();
        ref_pos.sort_by(|&pa, &pb| {
            let ra = dup_slice[pa];
            let rb = dup_slice[pb];
            for &c in keys {
                let ord = ds.variables()[c].data().cmp_rows(ra, rb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            pa.cmp(&pb)
        });
        let ref_rows: Vec<usize> = ref_pos.iter().map(|&p| dup_slice[p]).collect();
        let mut ref_offsets = vec![0usize];
        for i in 1..ref_rows.len() {
            let prev = ref_rows[i - 1];
            let cur = ref_rows[i];
            let eq = keys
                .iter()
                .all(|&c| ds.variables()[c].data().cmp_rows(prev, cur) == Ordering::Equal);
            if !eq {
                ref_offsets.push(i);
            }
        }
        ref_offsets.push(ref_rows.len());
        assert_eq!(g1.offsets(), ref_offsets.as_slice());
        assert_eq!(g1.row_order(), ref_rows.as_slice());
    }

    // 3. Oversized `threads = usize::MAX` must never overflow or panic.
    let g_max = ds.group_all_rows_sorted_with_threads(&[1, 3], usize::MAX);
    let g_ref = ds.group_all_rows_sorted_with_threads(&[1, 3], 1);
    assert_eq!(g_max, g_ref);
    let p_max = ds.sort_order_for_keys_with_threads(&[1, 2], 0, n, usize::MAX);
    let p_ref = ds.sort_order_for_keys_with_threads(&[1, 2], 0, n, 1);
    assert_eq!(p_max, p_ref);
}

#[test]
fn l2_blocked_permute_u32_local_dsts_path_is_exact() {
    // `block_size > 65_536` activates `LocalDsts::U32` when `N > 64 * 65_536 = 4_194_304`.
    // Two 1-byte columns keep memory compact (~16 MiB total) and finish quickly.
    let n = 4_200_000usize;
    let mut ds = StataDataset::with_obs(n);
    let a: PackedCol<PackedByte> = (0..n)
        .map(|i| PackedByte::finite(((i % 100) as i8) - 50))
        .collect();
    let b: PackedCol<PackedByte> = (0..n)
        .map(|i| PackedByte::finite((((i / 100) % 100) as i8) - 50))
        .collect();
    ds.add_variable(StataVariable::new("a", ColumnData::Byte(a)))
        .unwrap();
    ds.add_variable(StataVariable::new("b", ColumnData::Byte(b)))
        .unwrap();

    // Coprime stride bijection: perm[i] = (i * 1_000_003 + 17) % n (gcd(1_000_003, 4_200_000) == 1).
    let perm: Vec<usize> = (0..n).map(|i| (i * 1_000_003 + 17) % n).collect();
    let mut inv = vec![0usize; n];
    for (dst, &src) in perm.iter().enumerate() {
        inv[src] = dst;
    }

    ds.permute_rows_unchecked_with_threads(&perm, 4);
    {
        let ColumnData::Byte(a_col) = ds.variable("a").unwrap().data() else {
            panic!("expected byte");
        };
        let ColumnData::Byte(b_col) = ds.variable("b").unwrap().data() else {
            panic!("expected byte");
        };
        for (dst, &src) in perm.iter().enumerate() {
            assert_eq!(
                a_col[dst],
                PackedByte::finite(((src % 100) as i8) - 50),
                "forward permute mismatch in col a at dst={dst}"
            );
            assert_eq!(
                b_col[dst],
                PackedByte::finite((((src / 100) % 100) as i8) - 50),
                "forward permute mismatch in col b at dst={dst}"
            );
        }
    }

    ds.permute_rows_unchecked_with_threads(&inv, 1);
    {
        let ColumnData::Byte(a_col) = ds.variable("a").unwrap().data() else {
            panic!("expected byte");
        };
        let ColumnData::Byte(b_col) = ds.variable("b").unwrap().data() else {
            panic!("expected byte");
        };
        for row in 0..n {
            assert_eq!(
                a_col[row],
                PackedByte::finite(((row % 100) as i8) - 50),
                "inverse permute mismatch in col a at row={row}"
            );
            assert_eq!(
                b_col[row],
                PackedByte::finite((((row / 100) % 100) as i8) - 50),
                "inverse permute mismatch in col b at row={row}"
            );
        }
    }
}

/// Several keys that need more than one pass, and one long text: whichever way the row count and
/// the number of groups choose, the groups are those of a stable sort that compares value by value.
#[test]
fn text_and_wide_keys_match_a_stable_sort_with_few_and_many_groups() {
    let text = |t: String| StrLValue::Text(t);
    for (n, rows_per_group) in [
        (150usize, 2usize),
        (2_500, 1),
        (2_500, 9),
        (2_500, 200),
        (40_000, 1),
        (40_000, 12),
        (40_000, 400),
    ] {
        let mut rng = 0x1234_5678_9ABC_DEF1u64;
        let group: Vec<usize> = (0..n)
            .map(|_| (lcg(&mut rng) >> 33) as usize % (n / rows_per_group))
            .collect();
        let of_group =
            |f: &dyn Fn(usize) -> String| -> Vec<String> { group.iter().map(|&g| f(g)).collect() };
        let double = |(row, g): (usize, &usize)| match (g % 9, row % 2) {
            (0, 0) => PackedDouble::finite(0.0),
            (0, _) => PackedDouble::finite(-0.0),
            (1, _) => PackedDouble::missing(StataMissing::ALL[g % 27]),
            _ => PackedDouble::finite((g % 50) as f64 / 7.0),
        };
        let binary = |row: usize| match row % 4 {
            0 => StrLValue::Binary(vec![0; row % 13]),
            1 => StrLValue::Binary(vec![b'a', 0, 0, 0, 0, 0, 0, 0, 0, (row % 3) as u8]),
            _ => text(format!("a{}", row % 5)),
        };
        let doubles: PackedCol<PackedDouble> = group.iter().enumerate().map(double).collect();
        let descending = (0..n).map(|row| PackedLong::finite((n - row) as i32));
        let cycle = (0..n).map(|row| PackedByte::finite((row % 30) as i8));
        let cols = [
            ColumnData::fixed_strings(12, of_group(&|g| format!("id{g}"))), // 0
            ColumnData::fixed_strings(24, of_group(&|g| format!("the same start {g}"))), // 1
            ColumnData::fixed_strings(9, of_group(&|g| format!("ab{}", " ".repeat(g % 5)))), // 2
            ColumnData::fixed_strings(10, vec!["one value"; n]),            // 3
            ColumnData::Long(descending.collect()),                         // 4
            ColumnData::Byte(cycle.collect()),                              // 5
            ColumnData::Double(doubles),                                    // 6
            ColumnData::StrL((0..n).map(binary).collect()),                 // 7
            ColumnData::StrL(group.iter().map(|g| text(format!("{}", g % 3))).collect()), // 8
        ];
        let mut ds = StataDataset::with_obs(n);
        for (i, data) in cols.into_iter().enumerate() {
            ds.add_variable(StataVariable::new(format!("v{i}"), data))
                .unwrap();
        }
        let all: Vec<usize> = (0..n).collect();
        // Two thirds of the rows, in an order of their own.
        let mut some: Vec<usize> = (0..n).filter(|row| row % 3 > 0).collect();
        some.sort_by_key(|&row| (row * 7_919) % 10_007);

        for keys in [
            &[0usize][..],
            &[1],
            &[0, 4],
            &[0, 5],
            &[5, 1],
            &[1, 6],
            &[2, 0],
            &[3, 4],
            &[3, 5],
            &[2, 8, 6],
            &[7, 0],
            &[3, 2, 1, 5],
            &[6, 6, 6],
            &[5, 6, 8, 7, 0, 4],
        ] {
            let cmp = |a: usize, b: usize| {
                keys.iter()
                    .map(|&k| ds.variables()[k].data().cmp_rows(a, b))
                    .find(|ord| ord.is_ne())
                    .unwrap_or(Ordering::Equal)
            };
            for rows in [&all, &some] {
                let mut order = rows.clone();
                order.sort_by(|&a, &b| cmp(a, b));
                let starts = (1..order.len()).filter(|&i| cmp(order[i - 1], order[i]).is_ne());
                let offsets: Vec<usize> = std::iter::once(0)
                    .chain(starts)
                    .chain([order.len()])
                    .collect();
                for threads in [1, 4] {
                    let groups = ds.group_rows_sorted_with_threads(keys, rows, threads);
                    let what = format!("n={n}, {rows_per_group} rows each, {keys:?}, {threads}");
                    assert!(groups.row_order() == order, "row order: {what}");
                    assert!(groups.offsets() == offsets, "groups: {what}");
                    if rows.len() == n {
                        let whole = ds.group_all_rows_sorted_with_threads(keys, threads);
                        assert!(groups == whole, "all rows: {what}");
                    }
                }
            }
        }
    }
}
