//! Pure-Rust GIS shapefile ingestion (`spshape2dta`, `shp2dta`) and choropleth mapping (`spmap`).
//!
//! Clean-room binary parsing of the public ESRI Shapefile (`.shp`) and dBASE III/IV (`.dbf`)
//! specifications — zero C/GDAL dependencies, bounded allocations, and full `MemoryFs`/`wasm32`
//! compatibility through [`StataSession`]'s filesystem helpers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::commands::data_glue::detail_percentile;
use crate::commands::graphics::{parse_stata_width, record_custom_plot, resolve_stata_color};
use crate::commands::{
    eval_row_mask, extract_if_in, parse_options, split_options, split_quoted_tokens,
    unquote_stata_string,
};
use crate::dataset::{
    ColumnData, FixedStrColumn, MAX_FIXED_STR_WIDTH, MAX_STATA_BYTE, MAX_STATA_INT, MAX_STATA_LONG,
    MIN_STATA_BYTE, MIN_STATA_INT, MIN_STATA_LONG, PackedByte, PackedCol, PackedDouble, PackedInt,
    PackedLong, StataDataset, StataNum, StataValue, StataVariable, StrLValue,
};
use crate::plot::{LayerStyle, LegendPosition, LegendSpec, PlotKind, PlotLayer, PlotSpec};
use crate::session::{PathAccess, SessionError, StataSession};

const MAX_SHP_RECORDS: usize = 5_000_000;
const MAX_PARTS_PER_RECORD: usize = 500_000;
const MAX_POINTS_PER_RECORD: usize = 10_000_000;
const MAX_TOTAL_POINTS: usize = 50_000_000;

// =============================================================================================
// Clean-room ESRI .shp & dBASE .dbf parsers
// =============================================================================================

#[derive(Debug, Clone)]
enum ShapeGeom {
    Null,
    Point(f64, f64),
    MultiPoint(Vec<(f64, f64)>),
    PolyLine(Vec<Vec<(f64, f64)>>),
    Polygon(Vec<Vec<(f64, f64)>>),
}

#[derive(Debug, Clone)]
struct ShapeRecord {
    rec_header: [u8; 8],
    geom: ShapeGeom,
}

#[derive(Debug, Clone)]
struct Shapefile {
    shape_type: i32,
    records: Vec<ShapeRecord>,
}

impl Shapefile {
    fn is_parted(&self) -> bool {
        matches!(self.shape_type, 3 | 5 | 13 | 15 | 23 | 25)
    }
}

fn read_i32_be(bytes: &[u8], off: usize) -> Result<i32, SessionError> {
    let slice: [u8; 4] = bytes
        .get(off..off + 4)
        .ok_or_else(|| SessionError::runtime(610, "unexpected end of shapefile"))?
        .try_into()
        .map_err(|_| SessionError::runtime(610, "unexpected end of shapefile"))?;
    Ok(i32::from_be_bytes(slice))
}

fn read_i32_le(bytes: &[u8], off: usize) -> Result<i32, SessionError> {
    let slice: [u8; 4] = bytes
        .get(off..off + 4)
        .ok_or_else(|| SessionError::runtime(610, "unexpected end of shapefile"))?
        .try_into()
        .map_err(|_| SessionError::runtime(610, "unexpected end of shapefile"))?;
    Ok(i32::from_le_bytes(slice))
}

fn read_f64_le(bytes: &[u8], off: usize) -> Result<f64, SessionError> {
    let slice: [u8; 8] = bytes
        .get(off..off + 8)
        .ok_or_else(|| SessionError::runtime(610, "unexpected end of shapefile"))?
        .try_into()
        .map_err(|_| SessionError::runtime(610, "unexpected end of shapefile"))?;
    Ok(f64::from_le_bytes(slice))
}

fn parse_esri_shp(bytes: &[u8]) -> Result<Shapefile, SessionError> {
    if bytes.len() < 100 {
        return Err(SessionError::runtime(
            610,
            "invalid ESRI shapefile: header shorter than 100 bytes",
        ));
    }
    let file_code = read_i32_be(bytes, 0)?;
    if file_code != 9994 {
        return Err(SessionError::runtime(
            610,
            format!("invalid ESRI shapefile: unexpected file code {file_code}"),
        ));
    }
    let file_len_words = read_i32_be(bytes, 24)?;
    if file_len_words < 50 {
        return Err(SessionError::runtime(
            610,
            "invalid ESRI shapefile: header file length < 50 words",
        ));
    }
    let declared_end = (file_len_words as usize).checked_mul(2).ok_or_else(|| {
        SessionError::runtime(610, "invalid ESRI shapefile: file length overflow")
    })?;
    if declared_end > bytes.len() {
        return Err(SessionError::runtime(
            610,
            "invalid ESRI shapefile: file truncated before declared length",
        ));
    }
    let version = read_i32_le(bytes, 28)?;
    if version != 1000 {
        return Err(SessionError::runtime(
            610,
            format!("invalid ESRI shapefile: unsupported version {version}"),
        ));
    }
    let shape_type = read_i32_le(bytes, 32)?;
    if !matches!(
        shape_type,
        0 | 1 | 3 | 5 | 8 | 11 | 13 | 15 | 18 | 21 | 23 | 25 | 28
    ) {
        return Err(SessionError::runtime(
            610,
            format!("unsupported ESRI shape type {shape_type}"),
        ));
    }

    let mut records = Vec::new();
    let mut total_points = 0usize;
    let mut pos = 100usize;
    while pos < declared_end {
        if records.len() >= MAX_SHP_RECORDS {
            return Err(SessionError::runtime(
                610,
                "shapefile exceeds maximum supported record count",
            ));
        }
        let header_end = pos
            .checked_add(8)
            .ok_or_else(|| SessionError::runtime(610, "shapefile offset overflow"))?;
        if header_end > declared_end {
            return Err(SessionError::runtime(
                610,
                "invalid ESRI shapefile: truncated record header",
            ));
        }
        let mut rec_header = [0u8; 8];
        rec_header.copy_from_slice(&bytes[pos..header_end]);
        let content_words = read_i32_be(bytes, pos + 4)?;
        if content_words < 2 {
            return Err(SessionError::runtime(
                610,
                "invalid ESRI shapefile: record content shorter than shape type",
            ));
        }
        let content_bytes = (content_words as usize)
            .checked_mul(2)
            .ok_or_else(|| SessionError::runtime(610, "shapefile record size overflow"))?;
        let rec_end = header_end
            .checked_add(content_bytes)
            .ok_or_else(|| SessionError::runtime(610, "shapefile offset overflow"))?;
        if rec_end > declared_end {
            return Err(SessionError::runtime(
                610,
                "invalid ESRI shapefile: truncated record body",
            ));
        }
        let body = &bytes[header_end..rec_end];
        let rec_type = read_i32_le(body, 0)?;
        let geom = match rec_type {
            0 => ShapeGeom::Null,
            1 | 11 | 21 => {
                if body.len() < 20 {
                    return Err(SessionError::runtime(
                        610,
                        "invalid ESRI shapefile: truncated Point record",
                    ));
                }
                let x = read_f64_le(body, 4)?;
                let y = read_f64_le(body, 12)?;
                total_points = total_points.saturating_add(1);
                ShapeGeom::Point(x, y)
            }
            8 | 18 | 28 => {
                if body.len() < 40 {
                    return Err(SessionError::runtime(
                        610,
                        "invalid ESRI shapefile: truncated MultiPoint record",
                    ));
                }
                let n_pts = read_i32_le(body, 36)?;
                if n_pts < 0 || (n_pts as usize) > MAX_POINTS_PER_RECORD {
                    return Err(SessionError::runtime(
                        610,
                        "invalid ESRI shapefile: MultiPoint vertex count out of bounds",
                    ));
                }
                let n_pts = n_pts as usize;
                total_points = total_points
                    .checked_add(n_pts)
                    .filter(|&t| t <= MAX_TOTAL_POINTS)
                    .ok_or_else(|| {
                        SessionError::runtime(610, "shapefile exceeds maximum vertex budget")
                    })?;
                let pts_end = 40usize
                    .checked_add(
                        n_pts
                            .checked_mul(16)
                            .ok_or_else(|| SessionError::runtime(610, "vertex offset overflow"))?,
                    )
                    .ok_or_else(|| SessionError::runtime(610, "vertex offset overflow"))?;
                if pts_end > body.len() {
                    return Err(SessionError::runtime(
                        610,
                        "invalid ESRI shapefile: truncated MultiPoint coordinates",
                    ));
                }
                let mut pts = Vec::with_capacity(n_pts);
                for k in 0..n_pts {
                    let off = 40 + k * 16;
                    pts.push((read_f64_le(body, off)?, read_f64_le(body, off + 8)?));
                }
                ShapeGeom::MultiPoint(pts)
            }
            3 | 5 | 13 | 15 | 23 | 25 => {
                if body.len() < 44 {
                    return Err(SessionError::runtime(
                        610,
                        "invalid ESRI shapefile: truncated PolyLine/Polygon record",
                    ));
                }
                let n_parts = read_i32_le(body, 36)?;
                let n_pts = read_i32_le(body, 40)?;
                if n_parts < 0
                    || n_pts < 0
                    || (n_parts as usize) > MAX_PARTS_PER_RECORD
                    || (n_pts as usize) > MAX_POINTS_PER_RECORD
                {
                    return Err(SessionError::runtime(
                        610,
                        "invalid ESRI shapefile: part or vertex count out of bounds",
                    ));
                }
                let n_parts = n_parts as usize;
                let n_pts = n_pts as usize;
                total_points = total_points
                    .checked_add(n_pts)
                    .filter(|&t| t <= MAX_TOTAL_POINTS)
                    .ok_or_else(|| {
                        SessionError::runtime(610, "shapefile exceeds maximum vertex budget")
                    })?;
                let parts_bytes = n_parts
                    .checked_mul(4)
                    .ok_or_else(|| SessionError::runtime(610, "part offset overflow"))?;
                let pts_start = 44usize
                    .checked_add(parts_bytes)
                    .ok_or_else(|| SessionError::runtime(610, "part offset overflow"))?;
                let pts_bytes = n_pts
                    .checked_mul(16)
                    .ok_or_else(|| SessionError::runtime(610, "vertex offset overflow"))?;
                let pts_end = pts_start
                    .checked_add(pts_bytes)
                    .ok_or_else(|| SessionError::runtime(610, "vertex offset overflow"))?;
                if pts_end > body.len() {
                    return Err(SessionError::runtime(
                        610,
                        "invalid ESRI shapefile: truncated PolyLine/Polygon vertices",
                    ));
                }
                let mut part_starts = Vec::with_capacity(n_parts);
                for p in 0..n_parts {
                    let s = read_i32_le(body, 44 + p * 4)?;
                    if s < 0 || (s as usize) > n_pts {
                        return Err(SessionError::runtime(
                            610,
                            "invalid ESRI shapefile: part index out of bounds",
                        ));
                    }
                    part_starts.push(s as usize);
                }
                let mut all_pts = Vec::with_capacity(n_pts);
                for k in 0..n_pts {
                    let off = pts_start + k * 16;
                    all_pts.push((read_f64_le(body, off)?, read_f64_le(body, off + 8)?));
                }
                let mut rings = Vec::with_capacity(n_parts);
                for p in 0..n_parts {
                    let start = part_starts[p];
                    let end = if p + 1 < n_parts {
                        part_starts[p + 1]
                    } else {
                        n_pts
                    };
                    if start > end || end > n_pts {
                        return Err(SessionError::runtime(
                            610,
                            "invalid ESRI shapefile: non-monotonic part indices",
                        ));
                    }
                    rings.push(all_pts[start..end].to_vec());
                }
                if matches!(rec_type, 3 | 13 | 23) {
                    ShapeGeom::PolyLine(rings)
                } else {
                    ShapeGeom::Polygon(rings)
                }
            }
            other => {
                return Err(SessionError::runtime(
                    610,
                    format!("unsupported ESRI record shape type {other}"),
                ));
            }
        };
        records.push(ShapeRecord { rec_header, geom });
        pos = rec_end;
    }

    Ok(Shapefile {
        shape_type,
        records,
    })
}

fn is_valid_coord(v: f64) -> bool {
    v.is_finite() && v > -1e38
}

/// Compute `(cx, cy)` centroid for a single shapefile geometry, matching Stata's area-weighted
/// shoelace formula for multi-ring polygons.
fn shape_centroid(geom: &ShapeGeom) -> (Option<f64>, Option<f64>) {
    match geom {
        ShapeGeom::Null => (None, None),
        ShapeGeom::Point(x, y) => {
            if is_valid_coord(*x) && is_valid_coord(*y) {
                (Some(*x), Some(*y))
            } else {
                (None, None)
            }
        }
        ShapeGeom::MultiPoint(pts) => mean_vertex(pts.iter().copied()),
        ShapeGeom::PolyLine(parts) => {
            let mut sum_len = 0.0f64;
            let mut sum_x = 0.0f64;
            let mut sum_y = 0.0f64;
            for part in parts {
                for w in part.windows(2) {
                    let (x0, y0) = w[0];
                    let (x1, y1) = w[1];
                    if !(is_valid_coord(x0)
                        && is_valid_coord(y0)
                        && is_valid_coord(x1)
                        && is_valid_coord(y1))
                    {
                        continue;
                    }
                    let seg = (x1 - x0).hypot(y1 - y0);
                    if seg > 0.0 {
                        sum_len += seg;
                        sum_x += 0.5 * (x0 + x1) * seg;
                        sum_y += 0.5 * (y0 + y1) * seg;
                    }
                }
            }
            if sum_len > 0.0 {
                (Some(sum_x / sum_len), Some(sum_y / sum_len))
            } else {
                mean_vertex(parts.iter().flat_map(|p| p.iter().copied()))
            }
        }
        ShapeGeom::Polygon(rings) => {
            let mut total_area2 = 0.0f64;
            let mut cx_num = 0.0f64;
            let mut cy_num = 0.0f64;
            for ring in rings {
                if ring.len() < 3 {
                    continue;
                }
                let mut a2 = 0.0f64;
                let mut rx = 0.0f64;
                let mut ry = 0.0f64;
                let n = ring.len();
                for i in 0..n {
                    let (x0, y0) = ring[i];
                    let (x1, y1) = ring[(i + 1) % n];
                    if !(is_valid_coord(x0)
                        && is_valid_coord(y0)
                        && is_valid_coord(x1)
                        && is_valid_coord(y1))
                    {
                        continue;
                    }
                    let cross = x0 * y1 - x1 * y0;
                    a2 += cross;
                    rx += (x0 + x1) * cross;
                    ry += (y0 + y1) * cross;
                }
                total_area2 += a2;
                cx_num += rx;
                cy_num += ry;
            }
            if total_area2.abs() > 1e-15 {
                let cx = cx_num / (3.0 * total_area2);
                let cy = cy_num / (3.0 * total_area2);
                if cx.is_finite() && cy.is_finite() {
                    return (Some(cx), Some(cy));
                }
            }
            mean_vertex(rings.iter().flat_map(|r| r.iter().copied()))
        }
    }
}

fn mean_vertex<I: Iterator<Item = (f64, f64)>>(iter: I) -> (Option<f64>, Option<f64>) {
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    let mut n = 0usize;
    for (x, y) in iter {
        if is_valid_coord(x) && is_valid_coord(y) {
            sx += x;
            sy += y;
            n += 1;
        }
    }
    if n == 0 {
        (None, None)
    } else {
        (Some(sx / n as f64), Some(sy / n as f64))
    }
}

#[derive(Debug, Clone)]
struct DbfFieldDesc {
    raw_name: String,
    stata_name: String,
    field_type: u8,
    length: usize,
    decimals: u8,
    offset_in_record: usize,
}

#[derive(Debug, Clone)]
struct DbfTable {
    n_records: usize,
    columns: Vec<StataVariable>,
}

/// Convert a Gregorian civil date `(year, month, day)` to Stata's `%td` daily date (days since
/// 1960-01-01), returning `None` for invalid dates.
fn civil_to_stata_td(y: i32, m: u32, d: u32) -> Option<i32> {
    if !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let is_leap = (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0);
    let max_d = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if d > max_d {
        return None;
    }
    // Howard Hinnant's days-from-civil algorithm (days since 1970-01-01).
    let y_adj = i64::from(y) - i64::from(m <= 2);
    let era = y_adj.div_euclid(400);
    let yoe = (y_adj - era * 400) as u64;
    let doy = (153 * (u64::from(m) + if m > 2 { 0 } else { 12 } - 3) + 2) / 5 + u64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_since_1970 = era * 146_097 + doe as i64 - 719_468;
    // 1960-01-01 is -3653 days before 1970-01-01 (1960, 1964, 1968 were leap years).
    i32::try_from(days_since_1970 + 3653).ok()
}

fn sanitize_dbf_var_name(raw: &str, used: &mut HashSet<String>) -> String {
    let mut base = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            base.push(ch);
        } else {
            base.push('_');
        }
    }
    if base.is_empty() || base.as_bytes()[0].is_ascii_digit() {
        base.insert(0, '_');
    }
    if base.len() > 32 {
        base.truncate(32);
    }
    if used.insert(base.clone()) {
        return base;
    }
    for suffix in 1..10_000usize {
        let s = format!("_{suffix}");
        let prefix_len = 32usize.saturating_sub(s.len()).min(base.len());
        let cand = format!("{}{s}", &base[..prefix_len]);
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    base
}

fn decode_dbf_text(raw: &[u8]) -> String {
    let trimmed_end = raw
        .iter()
        .rposition(|&b| b != b' ' && b != 0)
        .map_or(0, |idx| idx + 1);
    let slice = &raw[..trimmed_end];
    match std::str::from_utf8(slice) {
        Ok(s) => s.to_string(),
        Err(_) => slice.iter().map(|&b| char::from(b)).collect(),
    }
}

fn make_dataset(vars: Vec<StataVariable>) -> Result<StataDataset, SessionError> {
    let n = vars.first().map_or(0, StataVariable::len);
    let mut ds = StataDataset::new();
    if n > 0 {
        ds.set_obs(n)?;
    }
    for v in vars {
        ds.add_variable(v)?;
    }
    Ok(ds)
}

fn non_empty_label(label: String) -> Option<String> {
    (!label.is_empty()).then_some(label)
}

fn cell_f64(val: StataValue) -> Option<f64> {
    match val {
        StataValue::Numeric(StataNum::Finite(v)) if v.is_finite() => Some(v),
        _ => None,
    }
}

fn build_int_or_double_column(
    name: String,
    label: String,
    values: &[Option<f64>],
    width: usize,
    decimals: u8,
) -> StataVariable {
    let mut all_int = decimals == 0;
    let mut min_i = i64::MAX;
    let mut max_i = i64::MIN;
    let mut has_any = false;
    if all_int {
        for &v in values {
            if let Some(x) = v {
                has_any = true;
                if x.fract() != 0.0
                    || x < f64::from(MIN_STATA_LONG)
                    || x > f64::from(MAX_STATA_LONG)
                {
                    all_int = false;
                    break;
                }
                let xi = x as i64;
                min_i = min_i.min(xi);
                max_i = max_i.max(xi);
            }
        }
    }
    let fmt = format!("%{}.{}f", width.clamp(1, 20), decimals.min(12));
    if all_int {
        if !has_any || (min_i >= i64::from(MIN_STATA_BYTE) && max_i <= i64::from(MAX_STATA_BYTE)) {
            let col: PackedCol<PackedByte> = values
                .iter()
                .map(|v| match v {
                    Some(x) => PackedByte::finite(*x as i8),
                    None => PackedByte::MISSING_DOT,
                })
                .collect();
            return StataVariable::with_metadata(
                name,
                non_empty_label(label),
                fmt,
                None,
                ColumnData::Byte(col),
            );
        }
        if min_i >= i64::from(MIN_STATA_INT) && max_i <= i64::from(MAX_STATA_INT) {
            let col: PackedCol<PackedInt> = values
                .iter()
                .map(|v| match v {
                    Some(x) => PackedInt::finite(*x as i16),
                    None => PackedInt::MISSING_DOT,
                })
                .collect();
            return StataVariable::with_metadata(
                name,
                non_empty_label(label),
                fmt,
                None,
                ColumnData::Int(col),
            );
        }
        let col: PackedCol<PackedLong> = values
            .iter()
            .map(|v| match v {
                Some(x) => PackedLong::finite(*x as i32),
                None => PackedLong::MISSING_DOT,
            })
            .collect();
        return StataVariable::with_metadata(
            name,
            non_empty_label(label),
            fmt,
            None,
            ColumnData::Long(col),
        );
    }

    let col: PackedCol<PackedDouble> = values
        .iter()
        .map(|v| match v {
            Some(x) => PackedDouble::from_f64_lossy(*x),
            None => PackedDouble::MISSING_DOT,
        })
        .collect();
    StataVariable::with_metadata(
        name,
        non_empty_label(label),
        fmt,
        None,
        ColumnData::Double(col),
    )
}

fn build_id_column(name: &str, label: &str, ids: &[usize]) -> StataVariable {
    let max_id = ids.iter().copied().max().unwrap_or(0);
    let data = if max_id <= MAX_STATA_BYTE as usize {
        ColumnData::Byte(ids.iter().map(|&v| PackedByte::finite(v as i8)).collect())
    } else if max_id <= MAX_STATA_INT as usize {
        ColumnData::Int(ids.iter().map(|&v| PackedInt::finite(v as i16)).collect())
    } else {
        ColumnData::Long(ids.iter().map(|&v| PackedLong::finite(v as i32)).collect())
    };
    StataVariable::with_metadata(
        name,
        non_empty_label(label.to_string()),
        "%12.0g",
        None,
        data,
    )
}

fn build_double_column(name: &str, label: &str, values: Vec<Option<f64>>) -> StataVariable {
    let data: PackedCol<PackedDouble> = values
        .into_iter()
        .map(|v| match v {
            Some(x) => PackedDouble::from_f64_lossy(x),
            None => PackedDouble::MISSING_DOT,
        })
        .collect();
    StataVariable::with_metadata(
        name,
        non_empty_label(label.to_string()),
        "%10.0g",
        None,
        ColumnData::Double(data),
    )
}

fn parse_dbf(bytes: &[u8], reserved_names: &[&str]) -> Result<DbfTable, SessionError> {
    if bytes.len() < 33 {
        return Err(SessionError::runtime(
            610,
            "invalid .dbf file: header shorter than 33 bytes",
        ));
    }
    let n_records = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let header_len = u16::from_le_bytes(bytes[8..10].try_into().unwrap()) as usize;
    let record_len = u16::from_le_bytes(bytes[10..12].try_into().unwrap()) as usize;
    if header_len < 33 || header_len > bytes.len() || record_len == 0 {
        return Err(SessionError::runtime(
            610,
            "invalid .dbf file: malformed header or record length",
        ));
    }
    if n_records > MAX_SHP_RECORDS {
        return Err(SessionError::runtime(
            610,
            "invalid .dbf file: record count exceeds maximum supported limit",
        ));
    }
    let records_bytes = n_records
        .checked_mul(record_len)
        .ok_or_else(|| SessionError::runtime(610, "invalid .dbf file: table size overflow"))?;
    let table_end = header_len
        .checked_add(records_bytes)
        .ok_or_else(|| SessionError::runtime(610, "invalid .dbf file: table size overflow"))?;
    if table_end > bytes.len() {
        return Err(SessionError::runtime(
            610,
            "invalid .dbf file: file truncated before record data end",
        ));
    }

    let mut used_names: HashSet<String> = reserved_names.iter().map(|s| (*s).to_string()).collect();
    let mut fields = Vec::new();
    let mut off = 32usize;
    let mut rec_off = 1usize; // byte 0 is record deletion flag
    while off < header_len && bytes[off] != 0x0D {
        if off + 32 > header_len {
            return Err(SessionError::runtime(
                610,
                "invalid .dbf file: truncated field descriptor",
            ));
        }
        let name_bytes = &bytes[off..off + 11];
        let nul = name_bytes.iter().position(|&b| b == 0).unwrap_or(11);
        let raw_name = String::from_utf8_lossy(&name_bytes[..nul])
            .trim()
            .to_string();
        let field_type = bytes[off + 11];
        let length = usize::from(bytes[off + 16]);
        let decimals = bytes[off + 17];
        if length == 0 || rec_off + length > record_len {
            return Err(SessionError::runtime(
                610,
                format!("invalid .dbf field '{raw_name}': length exceeds record size"),
            ));
        }
        let stata_name = sanitize_dbf_var_name(&raw_name, &mut used_names);
        fields.push(DbfFieldDesc {
            raw_name,
            stata_name,
            field_type,
            length,
            decimals,
            offset_in_record: rec_off,
        });
        rec_off += length;
        off += 32;
    }

    let mut columns = Vec::with_capacity(fields.len());
    for field in &fields {
        match field.field_type {
            b'N' | b'F' => {
                let mut vals = Vec::with_capacity(n_records);
                for r in 0..n_records {
                    let start = header_len + r * record_len + field.offset_in_record;
                    let raw = &bytes[start..start + field.length];
                    let text = std::str::from_utf8(raw).unwrap_or("").trim();
                    if text.is_empty() || text.bytes().all(|b| b == b'*') {
                        vals.push(None);
                    } else if let Ok(v) = text.parse::<f64>()
                        && v.is_finite()
                    {
                        vals.push(Some(v));
                    } else {
                        vals.push(None);
                    }
                }
                columns.push(build_int_or_double_column(
                    field.stata_name.clone(),
                    field.raw_name.clone(),
                    &vals,
                    field.length,
                    field.decimals,
                ));
            }
            b'D' => {
                let mut vals: Vec<Option<i32>> = Vec::with_capacity(n_records);
                let mut fits_i16 = true;
                for r in 0..n_records {
                    let start = header_len + r * record_len + field.offset_in_record;
                    let raw = &bytes[start..start + field.length];
                    let text = std::str::from_utf8(raw).unwrap_or("").trim();
                    let parsed = if text.len() == 8 && text.bytes().all(|b| b.is_ascii_digit()) {
                        let y = text[0..4].parse::<i32>().ok();
                        let m = text[4..6].parse::<u32>().ok();
                        let d = text[6..8].parse::<u32>().ok();
                        match (y, m, d) {
                            (Some(y), Some(m), Some(d)) => civil_to_stata_td(y, m, d),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if let Some(v) = parsed
                        && (v < i32::from(MIN_STATA_INT) || v > i32::from(MAX_STATA_INT))
                    {
                        fits_i16 = false;
                    }
                    vals.push(parsed);
                }
                if fits_i16 {
                    let data = vals
                        .into_iter()
                        .map(|v| match v {
                            Some(x) => PackedInt::finite(x as i16),
                            None => PackedInt::MISSING_DOT,
                        })
                        .collect();
                    columns.push(StataVariable::with_metadata(
                        field.stata_name.clone(),
                        non_empty_label(field.raw_name.clone()),
                        "%td",
                        None,
                        ColumnData::Int(data),
                    ));
                } else {
                    let data = vals
                        .into_iter()
                        .map(|v| match v {
                            Some(x) => PackedLong::finite(x),
                            None => PackedLong::MISSING_DOT,
                        })
                        .collect();
                    columns.push(StataVariable::with_metadata(
                        field.stata_name.clone(),
                        non_empty_label(field.raw_name.clone()),
                        "%td",
                        None,
                        ColumnData::Long(data),
                    ));
                }
            }
            _ => {
                // Character ('C'), Logical ('L'), and fallback string fields.
                let mut strings = Vec::with_capacity(n_records);
                let mut max_len = 0usize;
                for r in 0..n_records {
                    let start = header_len + r * record_len + field.offset_in_record;
                    let raw = &bytes[start..start + field.length];
                    let s = decode_dbf_text(raw);
                    max_len = max_len.max(s.len());
                    strings.push(s);
                }
                let width = max_len.max(1);
                if width <= usize::from(MAX_FIXED_STR_WIDTH) {
                    let col = FixedStrColumn::from_bytes_iter(
                        width as u16,
                        strings.iter().map(String::as_bytes),
                    );
                    let fmt = format!("%{}s", width.max(9));
                    columns.push(StataVariable::with_metadata(
                        field.stata_name.clone(),
                        non_empty_label(field.raw_name.clone()),
                        fmt,
                        None,
                        ColumnData::Str(col),
                    ));
                } else {
                    let data = strings.into_iter().map(StrLValue::Text).collect();
                    columns.push(StataVariable::with_metadata(
                        field.stata_name.clone(),
                        non_empty_label(field.raw_name.clone()),
                        "%9s",
                        None,
                        ColumnData::StrL(data),
                    ));
                }
            }
        }
    }

    Ok(DbfTable { n_records, columns })
}

fn strip_ci_extension(path: &Path, exts: &[&str]) -> PathBuf {
    let matches = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| exts.iter().any(|x| *x == e));
    if matches {
        // Strips only the final `.ext` component, preserving earlier dots like `counties.2024`.
        path.with_extension("")
    } else {
        path.to_path_buf()
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn resolve_shapefile_pair(
    session: &StataSession,
    raw_path: &str,
) -> Result<(PathBuf, PathBuf, String), SessionError> {
    let trimmed = unquote_stata_string(raw_path.trim())?;
    if trimmed.is_empty() {
        return Err(SessionError::syntax("shapefile path required"));
    }
    let lexical = session.lexical_path(&trimmed);
    let stem_path = strip_ci_extension(&lexical, &["shp", "dbf"]);
    let shp_path = append_suffix(&stem_path, ".shp");
    let dbf_path = append_suffix(&stem_path, ".dbf");
    let shp_auth = session.authorize_path(&shp_path, PathAccess::Read)?;
    let dbf_auth = session.authorize_path(&dbf_path, PathAccess::Read)?;
    if !session.fs_exists(&shp_auth) {
        return Err(SessionError::runtime(
            601,
            format!("file {} not found", shp_path.display()),
        ));
    }
    if !session.fs_exists(&dbf_auth) {
        return Err(SessionError::runtime(
            601,
            format!("file {} not found", dbf_path.display()),
        ));
    }
    let default_stem = stem_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "shape".to_string());
    Ok((shp_auth, dbf_auth, default_stem))
}

fn normalize_path_for_collision(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    let mut has_root = false;
    let mut prefix: Option<std::ffi::OsString> = None;
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => prefix = Some(p.as_os_str().to_os_string()),
            Component::RootDir => {
                has_root = true;
                stack.clear();
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !stack.is_empty() && stack.last().is_some_and(|s| s != "..") {
                    stack.pop();
                } else if !has_root {
                    stack.push("..".into());
                }
            }
            Component::Normal(s) => stack.push(s.to_os_string()),
        }
    }
    let mut out = PathBuf::new();
    if let Some(p) = prefix {
        out.push(p);
    }
    if has_root {
        out.push(std::path::MAIN_SEPARATOR_STR);
    }
    for s in stack {
        out.push(s);
    }
    // Canonicalize the parent directory when it exists on disk so symlink / relative aliases
    // collapse identically.
    if let (Some(parent), Some(fname)) = (out.parent(), out.file_name())
        && let Ok(canon_parent) = std::fs::canonicalize(parent)
    {
        return canon_parent.join(fname);
    }
    out
}

fn ensure_dta_extension(path: &Path) -> PathBuf {
    let is_dta = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| e == "dta");
    if is_dta {
        path.to_path_buf()
    } else {
        append_suffix(path, ".dta")
    }
}

fn opt_is(name: &str, full: &str, min: usize) -> bool {
    name.len() >= min && full.starts_with(name)
}

fn build_coordinates_dataset(
    shp: &Shapefile,
    include_sp_cols: bool,
) -> Result<StataDataset, SessionError> {
    let mut ids: Vec<usize> = Vec::new();
    let mut xs: Vec<Option<f64>> = Vec::new();
    let mut ys: Vec<Option<f64>> = Vec::new();
    let mut rec_headers: Vec<StrLValue> = Vec::new();
    let mut orders: Vec<usize> = Vec::new();
    let parted = shp.is_parted();

    for (idx, rec) in shp.records.iter().enumerate() {
        let id = idx + 1;
        let hdr = StrLValue::Binary(rec.rec_header.to_vec());
        match &rec.geom {
            ShapeGeom::Null => {}
            ShapeGeom::Point(x, y) => {
                ids.push(id);
                xs.push(is_valid_coord(*x).then_some(*x));
                ys.push(is_valid_coord(*y).then_some(*y));
                if include_sp_cols {
                    rec_headers.push(hdr);
                    if parted {
                        orders.push(1);
                    }
                }
            }
            ShapeGeom::MultiPoint(pts) => {
                for (k, &(x, y)) in pts.iter().enumerate() {
                    ids.push(id);
                    xs.push(is_valid_coord(x).then_some(x));
                    ys.push(is_valid_coord(y).then_some(y));
                    if include_sp_cols {
                        rec_headers.push(hdr.clone());
                        if parted {
                            orders.push(k + 1);
                        }
                    }
                }
            }
            ShapeGeom::PolyLine(parts) | ShapeGeom::Polygon(parts) => {
                let mut ord = 0usize;
                for part in parts {
                    // Stata spshape2dta & shp2dta convention: separator row `(_ID, ., .)` before
                    // every polygon/polyline part/ring.
                    ord += 1;
                    ids.push(id);
                    xs.push(None);
                    ys.push(None);
                    if include_sp_cols {
                        rec_headers.push(hdr.clone());
                        orders.push(ord);
                    }
                    for &(x, y) in part {
                        ord += 1;
                        ids.push(id);
                        xs.push(is_valid_coord(x).then_some(x));
                        ys.push(is_valid_coord(y).then_some(y));
                        if include_sp_cols {
                            rec_headers.push(hdr.clone());
                            orders.push(ord);
                        }
                    }
                }
            }
        }
    }

    let mut vars = vec![
        build_id_column("_ID", "", &ids),
        build_double_column("_X", "", xs),
        build_double_column("_Y", "", ys),
    ];
    if include_sp_cols {
        vars.push(StataVariable::with_metadata(
            "rec_header",
            None,
            "%9s",
            None,
            ColumnData::StrL(rec_headers),
        ));
        if parted {
            vars.push(build_id_column("shape_order", "", &orders));
        }
    }
    let mut ds = make_dataset(vars)?;
    if include_sp_cols && parted {
        ds.set_sort_keys(vec!["_ID".to_string()]);
    }
    ds.mark_clean();
    Ok(ds)
}

// =============================================================================================
// spshape2dta
// =============================================================================================

/// Execute `spshape2dta <stem> [, saving(<name>) replace]`.
///
/// Black-box Stata 19.5 parity:
/// - Does NOT accept `clear` (`r(198): option clear not allowed`).
/// - Leaves the dataset in memory untouched.
/// - Writes `<out>.dta` (`_ID`, `_CX`, `_CY`, `.dbf` fields, sorted by `_ID`) and
///   `<out>_shp.dta` (`_ID`, `_X`, `_Y`, `rec_header`, plus `shape_order` for parted shapes).
/// - Fails with `r(601)` on missing `.shp`/`.dbf` and `r(602)` if either output exists without
///   `replace`.
pub fn exec_spshape2dta(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let tokens = split_quoted_tokens(main.trim())?;
    let raw_stem = match tokens.as_slice() {
        [one] => one.as_str(),
        [] => return Err(SessionError::syntax("spshape2dta: shapefile name required")),
        _ => return Err(SessionError::syntax("spshape2dta: invalid syntax")),
    };

    let mut saving_stem: Option<String> = None;
    let mut replace = false;
    for opt in parse_options(opts_raw)? {
        let n = opt.name.as_str();
        if opt_is(n, "saving", 2) {
            let arg = opt
                .arg
                .as_deref()
                .ok_or_else(|| SessionError::runtime(198, "option saving() requires a filename"))?;
            let (inner_name, inner_opts) = split_options(arg);
            let name = unquote_stata_string(inner_name.trim())?;
            if name.is_empty() {
                return Err(SessionError::runtime(198, "option saving() invalid"));
            }
            for sub in parse_options(inner_opts)? {
                if opt_is(&sub.name, "replace", 3) && sub.arg.is_none() {
                    replace = true;
                } else {
                    return Err(SessionError::option_not_allowed(&sub.name));
                }
            }
            saving_stem = Some(name);
        } else if n == "replace" && opt.arg.is_none() {
            replace = true;
        } else {
            return Err(SessionError::option_not_allowed(&opt.name));
        }
    }

    let (shp_path, dbf_path, default_stem) = resolve_shapefile_pair(session, raw_stem)?;
    let out_base = saving_stem.unwrap_or(default_stem);
    let out_base_lex = session.lexical_path(&out_base);
    let out_stem = strip_ci_extension(&out_base_lex, &["dta"]);
    let dta_path = append_suffix(&out_stem, ".dta");
    let shp_dta_path = append_suffix(&out_stem, "_shp.dta");

    let dta_auth = session.authorize_path(&dta_path, PathAccess::Write)?;
    let shp_dta_auth = session.authorize_path(&shp_dta_path, PathAccess::Write)?;
    if normalize_path_for_collision(&dta_auth) == normalize_path_for_collision(&shp_dta_auth) {
        return Err(SessionError::runtime(
            198,
            "spshape2dta output files cannot specify the same path",
        ));
    }
    if !replace {
        if session.fs_exists(&shp_dta_auth) {
            return Err(SessionError::runtime(
                602,
                format!("file {} already exists", shp_dta_path.display()),
            ));
        }
        if session.fs_exists(&dta_auth) {
            return Err(SessionError::runtime(
                602,
                format!("file {} already exists", dta_path.display()),
            ));
        }
    }

    let shp_bytes = session.fs_read_bytes(&shp_path).map_err(|e| {
        SessionError::runtime(601, format!("cannot read {}: {e}", shp_path.display()))
    })?;
    let dbf_bytes = session.fs_read_bytes(&dbf_path).map_err(|e| {
        SessionError::runtime(601, format!("cannot read {}: {e}", dbf_path.display()))
    })?;

    let shp = parse_esri_shp(&shp_bytes)?;
    let dbf = parse_dbf(&dbf_bytes, &["_ID", "_CX", "_CY"])?;
    if dbf.n_records != shp.records.len() {
        return Err(SessionError::runtime(
            610,
            format!(
                "shapefile/dbf record count mismatch ({} in .shp vs {} in .dbf)",
                shp.records.len(),
                dbf.n_records
            ),
        ));
    }

    let n = shp.records.len();
    let ids: Vec<usize> = (1..=n).collect();
    let mut cxs = Vec::with_capacity(n);
    let mut cys = Vec::with_capacity(n);
    for rec in &shp.records {
        let (cx, cy) = shape_centroid(&rec.geom);
        cxs.push(cx);
        cys.push(cy);
    }

    let mut attr_vars = Vec::with_capacity(3 + dbf.columns.len());
    attr_vars.push(build_id_column("_ID", "Spatial-unit ID", &ids));
    attr_vars.push(build_double_column(
        "_CX",
        "x-coordinate of area centroid",
        cxs,
    ));
    attr_vars.push(build_double_column(
        "_CY",
        "y-coordinate of area centroid",
        cys,
    ));
    attr_vars.extend(dbf.columns);
    let mut attr_ds = make_dataset(attr_vars)?;
    attr_ds.set_sort_keys(vec!["_ID".to_string()]);
    attr_ds.mark_clean();

    let coord_ds = build_coordinates_dataset(&shp, true)?;

    session.fs_write_dta(&coord_ds, &shp_dta_auth, replace)?;
    session.fs_write_dta(&attr_ds, &dta_auth, replace)?;

    session.write_output_line("  (importing .shp file)");
    session.write_output_line("  (importing .dbf file)");
    session.write_output_line("  (creating _ID spatial-unit id)");
    session.write_output_line("  (creating _CX coordinate)");
    session.write_output_line("  (creating _CY coordinate)");
    session.write_output_line(&format!("  file {} created", shp_dta_path.display()));
    session.write_output_line(&format!("  file {} created", dta_path.display()));
    Ok(())
}

// =============================================================================================
// shp2dta (SSC clean-room pure-Rust implementation)
// =============================================================================================

/// Execute `shp2dta using <file.shp>, database(<db.dta>) coordinates(<coord.dta>)
/// [genid(<newvar>) gencentroids(<stub>) replace]`.
pub fn exec_shp2dta(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let tokens = split_quoted_tokens(main.trim())?;
    let raw_file = match tokens.as_slice() {
        [kw, path] if kw.eq_ignore_ascii_case("using") => path.as_str(),
        [one] => one.as_str(),
        _ => {
            return Err(SessionError::syntax(
                "shp2dta: syntax is shp2dta using filename, database(name) coordinates(name)",
            ));
        }
    };

    let mut database: Option<String> = None;
    let mut coordinates: Option<String> = None;
    let mut genid: Option<String> = None;
    let mut gencentroids: Option<String> = None;
    let mut replace = false;

    for opt in parse_options(opts_raw)? {
        let n = opt.name.as_str();
        if opt_is(n, "database", 2) {
            let v = unquote_stata_string(opt.arg.as_deref().unwrap_or("").trim())?;
            if v.is_empty() {
                return Err(SessionError::runtime(198, "option database() invalid"));
            }
            database = Some(v);
        } else if opt_is(n, "coordinates", 2) {
            let v = unquote_stata_string(opt.arg.as_deref().unwrap_or("").trim())?;
            if v.is_empty() {
                return Err(SessionError::runtime(198, "option coordinates() invalid"));
            }
            coordinates = Some(v);
        } else if opt_is(n, "genid", 4) {
            let v = opt.arg.as_deref().unwrap_or("").trim().to_string();
            if !is_valid_stata_name(&v) {
                return Err(SessionError::runtime(
                    198,
                    format!("genid({v}) invalid name"),
                ));
            }
            genid = Some(v);
        } else if opt_is(n, "gencentroids", 4) {
            let v = opt.arg.as_deref().unwrap_or("").trim().to_string();
            if v.is_empty() || !is_valid_stata_name(&format!("x_{v}")) {
                return Err(SessionError::runtime(
                    198,
                    format!("gencentroids({v}) invalid stub"),
                ));
            }
            gencentroids = Some(v);
        } else if opt_is(n, "replace", 3) && opt.arg.is_none() {
            replace = true;
        } else {
            return Err(SessionError::option_not_allowed(&opt.name));
        }
    }

    let db_raw =
        database.ok_or_else(|| SessionError::runtime(198, "option database() required"))?;
    let coord_raw =
        coordinates.ok_or_else(|| SessionError::runtime(198, "option coordinates() required"))?;

    let (shp_path, dbf_path, _) = resolve_shapefile_pair(session, raw_file)?;
    let db_path = ensure_dta_extension(&session.lexical_path(&db_raw));
    let coord_path = ensure_dta_extension(&session.lexical_path(&coord_raw));
    let db_auth = session.authorize_path(&db_path, PathAccess::Write)?;
    let coord_auth = session.authorize_path(&coord_path, PathAccess::Write)?;
    if normalize_path_for_collision(&db_auth) == normalize_path_for_collision(&coord_auth) {
        return Err(SessionError::runtime(
            198,
            "database() and coordinates() cannot specify the same file",
        ));
    }

    if !replace {
        if session.fs_exists(&db_auth) {
            return Err(SessionError::runtime(
                602,
                format!("file {} already exists", db_path.display()),
            ));
        }
        if session.fs_exists(&coord_auth) {
            return Err(SessionError::runtime(
                602,
                format!("file {} already exists", coord_path.display()),
            ));
        }
    }

    let shp_bytes = session.fs_read_bytes(&shp_path).map_err(|e| {
        SessionError::runtime(601, format!("cannot read {}: {e}", shp_path.display()))
    })?;
    let dbf_bytes = session.fs_read_bytes(&dbf_path).map_err(|e| {
        SessionError::runtime(601, format!("cannot read {}: {e}", dbf_path.display()))
    })?;

    let shp = parse_esri_shp(&shp_bytes)?;
    let dbf = parse_dbf(&dbf_bytes, &[])?;
    if dbf.n_records != shp.records.len() {
        return Err(SessionError::runtime(
            610,
            format!(
                "shapefile/dbf record count mismatch ({} in .shp vs {} in .dbf)",
                shp.records.len(),
                dbf.n_records
            ),
        ));
    }

    let existing_names: HashSet<String> = dbf.columns.iter().map(|c| c.name.clone()).collect();
    if let Some(id_name) = &genid
        && existing_names.contains(id_name)
    {
        return Err(SessionError::runtime(
            110,
            format!("variable {id_name} already exists in dbf file"),
        ));
    }
    if let Some(stub) = &gencentroids {
        let xname = format!("x_{stub}");
        let yname = format!("y_{stub}");
        if existing_names.contains(&xname) || existing_names.contains(&yname) {
            return Err(SessionError::runtime(
                110,
                format!("centroid variable {xname}/{yname} already exists in dbf file"),
            ));
        }
    }

    let n = shp.records.len();
    let mut db_vars = Vec::with_capacity(dbf.columns.len() + 3);
    if let Some(id_name) = &genid {
        let ids: Vec<usize> = (1..=n).collect();
        db_vars.push(build_id_column(id_name, "", &ids));
    }
    if let Some(stub) = &gencentroids {
        let mut cxs = Vec::with_capacity(n);
        let mut cys = Vec::with_capacity(n);
        for rec in &shp.records {
            let (cx, cy) = shape_centroid(&rec.geom);
            cxs.push(cx);
            cys.push(cy);
        }
        db_vars.push(build_double_column(&format!("x_{stub}"), "", cxs));
        db_vars.push(build_double_column(&format!("y_{stub}"), "", cys));
    }
    db_vars.extend(dbf.columns);

    let mut db_ds = make_dataset(db_vars)?;
    if let Some(id_name) = &genid {
        db_ds.set_sort_keys(vec![id_name.clone()]);
    }
    db_ds.mark_clean();
    let coord_ds = build_coordinates_dataset(&shp, false)?;

    session.fs_write_dta(&db_ds, &db_auth, replace)?;
    session.fs_write_dta(&coord_ds, &coord_auth, replace)?;
    Ok(())
}

fn is_valid_stata_name(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && s.len() <= 32
}

// =============================================================================================
// spmap (pure-Rust native choropleth map renderer)
// =============================================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClMethod {
    Quantile,
    EqInt,
    Custom,
    Unique,
    StdDev,
    Boxplot,
}

#[derive(Debug, Default)]
struct PointOverlaySpec {
    data: String,
    xcoord: String,
    ycoord: String,
    by: Option<String>,
    fcolors: Vec<String>,
    ocolors: Vec<String>,
    size: Option<f64>,
    legenda_on: bool,
    legtitle: Option<String>,
    leglabels: Vec<String>,
    select_expr: Option<(bool, String)>, // (is_keep, if_expr)
}

#[derive(Debug, Default)]
struct PolygonOverlaySpec {
    data: String,
    fcolor: Option<String>,
    ocolor: Option<String>,
    osize: Option<f64>,
}

#[derive(Debug, Default)]
struct LabelOverlaySpec {
    data: String,
    xcoord: String,
    ycoord: String,
    label_var: String,
    color: Option<String>,
    size: Option<f64>,
}

/// Execute `spmap [attribute] using <coord.dta> [if] [in], id(<idvar>) [options]`.
#[allow(clippy::too_many_lines)]
pub fn exec_spmap(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let (head, if_expr, in_range) = extract_if_in(main)?;
    let head_tokens = split_quoted_tokens(head.trim())?;
    let (attr_var, coord_raw) = match head_tokens.as_slice() {
        [kw, path] if kw.eq_ignore_ascii_case("using") => (None, path.as_str()),
        [var, kw, path] if kw.eq_ignore_ascii_case("using") => (Some(var.as_str()), path.as_str()),
        _ => {
            return Err(SessionError::syntax(
                "spmap: syntax is spmap [attribute] using basemap.dta [if] [in], id(varname) [options]",
            ));
        }
    };

    let mut id_var: Option<String> = None;
    let mut clmethod = ClMethod::Quantile;
    let mut clnumber: usize = 4;
    let mut clbreaks: Vec<f64> = Vec::new();
    let mut fcolor_raw: Option<String> = None;
    let mut ocolor_raw: Option<String> = None;
    let mut osize_raw: Option<String> = None;
    let mut ndfcolor: String = "#ECEFF3".to_string();
    let mut ndocolor: Option<String> = None;
    let mut ndlabel: String = "No data".to_string();
    let mut legend_show: Option<bool> = None;
    let mut legorder_hilo = false;
    let mut legcount = false;
    let mut legtitle: Option<String> = None;
    let mut title: Option<String> = None;
    let mut subtitle: Option<String> = None;
    let mut note: Option<String> = None;
    let mut name_opt: Option<(String, bool)> = None;
    let mut saving_opt: Option<(String, bool)> = None;
    let mut point_overlays: Vec<PointOverlaySpec> = Vec::new();
    let mut poly_overlays: Vec<PolygonOverlaySpec> = Vec::new();
    let mut label_overlays: Vec<LabelOverlaySpec> = Vec::new();

    for opt in parse_options(opts_raw)? {
        let n = opt.name.as_str();
        let arg = opt.arg.as_deref().map(str::trim);
        if n == "id" {
            let v = arg.unwrap_or("");
            if v.is_empty() {
                return Err(SessionError::runtime(198, "option id() invalid"));
            }
            id_var = Some(v.to_string());
        } else if opt_is(n, "clmethod", 3) {
            let m = arg.unwrap_or("").to_ascii_lowercase();
            clmethod = match m.as_str() {
                s if s.starts_with('q') => ClMethod::Quantile,
                s if s.starts_with('e') => ClMethod::EqInt,
                s if s.starts_with('c') => ClMethod::Custom,
                s if s.starts_with('u') => ClMethod::Unique,
                s if s.starts_with('s') => ClMethod::StdDev,
                s if s.starts_with('b') => ClMethod::Boxplot,
                _ => {
                    return Err(SessionError::runtime(198, format!("clmethod({m}) invalid")));
                }
            };
        } else if opt_is(n, "clnumber", 3) {
            let raw = arg.unwrap_or("");
            let k = raw
                .parse::<usize>()
                .map_err(|_| SessionError::runtime(198, format!("clnumber({raw}) invalid")))?;
            if !(2..=99).contains(&k) {
                return Err(SessionError::runtime(
                    198,
                    "clnumber() must be between 2 and 99",
                ));
            }
            clnumber = k;
        } else if opt_is(n, "clbreaks", 3) {
            let raw = arg.unwrap_or("");
            clbreaks = parse_numlist_simple(raw)?;
            if clbreaks.len() < 2 {
                return Err(SessionError::runtime(
                    198,
                    "clbreaks() requires at least 2 numbers",
                ));
            }
        } else if opt_is(n, "fcolor", 2) {
            fcolor_raw = arg.map(str::to_string);
        } else if opt_is(n, "ocolor", 2) {
            ocolor_raw = arg.map(str::to_string);
        } else if opt_is(n, "osize", 2) {
            osize_raw = arg.map(str::to_string);
        } else if opt_is(n, "ndfcolor", 3) {
            if let Some(a) = arg
                && let Some(c) = resolve_color_or_none(a)
            {
                ndfcolor = c;
            }
        } else if opt_is(n, "ndocolor", 3) {
            if let Some(a) = arg {
                ndocolor = resolve_color_or_none(a);
            }
        } else if opt_is(n, "ndlabel", 3) {
            if let Some(a) = arg {
                ndlabel = unquote_stata_string(a)?;
            }
        } else if opt_is(n, "legend", 3) {
            let a = arg.unwrap_or("").to_ascii_lowercase();
            let toks: Vec<&str> = a.split_whitespace().collect();
            if toks.contains(&"off") {
                legend_show = Some(false);
            } else if toks.contains(&"on") || !toks.is_empty() {
                legend_show = Some(true);
            }
        } else if opt_is(n, "legorder", 4) {
            let a = arg.unwrap_or("").to_ascii_lowercase();
            legorder_hilo = a.starts_with("hi");
        } else if opt_is(n, "legcount", 4) {
            legcount = true;
        } else if opt_is(n, "legtitle", 4) {
            if let Some(a) = arg {
                let s = extract_title_text(a)?;
                if !s.is_empty() {
                    legtitle = Some(s);
                }
            }
        } else if opt_is(n, "title", 2) {
            if let Some(a) = arg {
                let s = extract_title_text(a)?;
                if !s.is_empty() {
                    title = Some(s);
                }
            }
        } else if opt_is(n, "subtitle", 3) {
            if let Some(a) = arg {
                let s = extract_title_text(a)?;
                if !s.is_empty() {
                    subtitle = Some(s);
                }
            }
        } else if n == "note" || n == "caption" {
            if let Some(a) = arg {
                let s = extract_title_text(a)?;
                if !s.is_empty() {
                    note = Some(s);
                }
            }
        } else if n == "name" {
            if let Some(a) = arg {
                name_opt = Some(parse_name_or_saving(a)?);
            }
        } else if opt_is(n, "saving", 2) {
            if let Some(a) = arg {
                saving_opt = Some(parse_name_or_saving(a)?);
            }
        } else if opt_is(n, "point", 3) {
            if let Some(a) = arg {
                point_overlays.push(parse_point_overlay(a)?);
            }
        } else if opt_is(n, "polygon", 4) {
            if let Some(a) = arg {
                poly_overlays.push(parse_polygon_overlay(a)?);
            }
        } else if opt_is(n, "label", 3)
            && let Some(a) = arg
        {
            label_overlays.push(parse_label_overlay(a)?);
        }
        // Tolerate cosmetic spmap/twoway options (e.g. legstyle, graphregion, plotregion,
        // scalebar, arrow, line, diagram, format, nodraw, etc.) gracefully.
    }

    let id_var = id_var.ok_or_else(|| SessionError::runtime(198, "option id() required"))?;
    let resolved_id = resolve_single_var(session, &id_var)?;
    let resolved_attr = match attr_var {
        Some(v) => Some(resolve_single_var(session, v)?),
        None => None,
    };

    // Load basemap coordinates .dta (`_ID`, `_X`, `_Y`).
    let coord_clean = unquote_stata_string(coord_raw)?;
    let coord_path = ensure_dta_extension(&session.lexical_path(&coord_clean));
    let coord_auth = session.authorize_path(&coord_path, PathAccess::Read)?;
    let coord_ds = session.fs_read_dta(&coord_auth)?;
    let poly_by_id = extract_polygons_by_id(&coord_ds)?;
    if poly_by_id.is_empty() {
        return Err(SessionError::runtime(2000, "no polygon coordinates found"));
    }

    // Read in-memory IDs and optional attribute under [if] [in].
    let mask = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;
    let id_col = session
        .dataset()
        .variable(&resolved_id)
        .ok_or_else(|| SessionError::runtime(111, format!("variable {resolved_id} not found")))?;
    let n_obs = session.dataset().n_obs();

    let mut spec = PlotSpec::new("", PlotKind::Twoway);
    spec.command = Some(format!("spmap {rest}"));
    spec.title = title;
    spec.subtitle = subtitle.or(legtitle);
    spec.note = note;
    spec.metadata.insert("map_mode".into(), json!(true));

    let mut subpaths = serde_json::Map::new();
    let mut area_opts = serde_json::Map::new();
    let mut legend_labels: Vec<String> = Vec::new();

    let default_outline = ocolor_raw
        .as_deref()
        .and_then(|s| parse_color_list(s).into_iter().next())
        .unwrap_or_else(|| "#4A5361".to_string());
    let outline_width = osize_raw
        .as_deref()
        .and_then(parse_spmap_width)
        .unwrap_or(0.6);

    if let Some(attr_name) = &resolved_attr {
        let attr_var_ref = session
            .dataset()
            .variable(attr_name)
            .ok_or_else(|| SessionError::runtime(111, format!("variable {attr_name} not found")))?;
        let is_str_attr = attr_var_ref.storage_type().is_string();
        let val_label_name = attr_var_ref.value_label_name.clone();

        // Map polygon ID -> attribute value.
        let mut num_by_id: HashMap<i64, Option<f64>> = HashMap::new();
        let mut str_by_id: HashMap<i64, Option<String>> = HashMap::new();
        for (row, &keep) in mask.iter().enumerate().take(n_obs) {
            if !keep {
                continue;
            }
            let Some(id_f) = id_col.data().get(row).and_then(cell_f64) else {
                continue;
            };
            let id_key = id_f.round() as i64;
            if is_str_attr {
                let s = attr_var_ref.data().get(row).and_then(|v| match v {
                    StataValue::Str(s) if !s.is_empty() => Some(s),
                    _ => None,
                });
                str_by_id.insert(id_key, s);
            } else {
                let v = attr_var_ref.data().get(row).and_then(cell_f64);
                num_by_id.insert(id_key, v);
            }
        }

        // Build classes: `(label, polygon_ids)`.
        let mut classes: Vec<(String, Vec<i64>)> = Vec::new();
        let mut nodata_ids: Vec<i64> = Vec::new();

        if is_str_attr {
            let mut groups: BTreeMap<String, Vec<i64>> = BTreeMap::new();
            for &pid in poly_by_id.keys() {
                match str_by_id.get(&pid).and_then(|v| v.as_ref()) {
                    Some(s) => groups.entry(s.clone()).or_default().push(pid),
                    None => nodata_ids.push(pid),
                }
            }
            for (lbl, pids) in groups {
                let label = if legcount {
                    format!("{lbl} ({})", pids.len())
                } else {
                    lbl
                };
                classes.push((label, pids));
            }
        } else {
            let mut vals: Vec<f64> = poly_by_id
                .keys()
                .filter_map(|pid| num_by_id.get(pid).copied().flatten())
                .filter(|v| v.is_finite())
                .collect();
            vals.sort_by(f64::total_cmp);

            if vals.is_empty() {
                nodata_ids.extend(poly_by_id.keys().copied());
            } else if clmethod == ClMethod::Unique {
                let mut distinct: Vec<f64> = vals.clone();
                distinct.dedup();
                for dv in distinct {
                    let pids: Vec<i64> = poly_by_id
                        .keys()
                        .copied()
                        .filter(|pid| {
                            num_by_id
                                .get(pid)
                                .copied()
                                .flatten()
                                .is_some_and(|v| v == dv)
                        })
                        .collect();
                    let base_lbl = val_label_name
                        .as_deref()
                        .and_then(|vl| session.dataset().value_labels().get(vl))
                        .and_then(|tbl| {
                            if dv.fract() == 0.0 {
                                tbl.get(&(dv as i32)).cloned()
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| fmt_break(dv));
                    let lbl = if legcount {
                        format!("{base_lbl} ({})", pids.len())
                    } else {
                        base_lbl
                    };
                    classes.push((lbl, pids));
                }
                for &pid in poly_by_id.keys() {
                    if num_by_id.get(&pid).copied().flatten().is_none() {
                        nodata_ids.push(pid);
                    }
                }
            } else {
                let breaks = compute_class_breaks(&vals, clmethod, clnumber, &clbreaks);
                let k = breaks.len().saturating_sub(1).max(1);
                let mut bins: Vec<Vec<i64>> = vec![Vec::new(); k];
                for &pid in poly_by_id.keys() {
                    let Some(v) = num_by_id.get(&pid).copied().flatten() else {
                        nodata_ids.push(pid);
                        continue;
                    };
                    let mut matched_bin: Option<usize> = None;
                    for b in 0..k {
                        let lo = breaks[b];
                        let hi = breaks[b + 1];
                        let in_bin = if b == 0 {
                            v >= lo && v <= hi
                        } else {
                            v > lo && v <= hi
                        };
                        if in_bin {
                            matched_bin = Some(b);
                            break;
                        }
                    }
                    if let Some(bin) = matched_bin {
                        bins[bin].push(pid);
                    } else if clmethod == ClMethod::Custom {
                        // Values outside explicit `clbreaks()` are unclassified (No data),
                        // never mislabeled into the first/last interval.
                        nodata_ids.push(pid);
                    } else if v < breaks[0] {
                        bins[0].push(pid);
                    } else {
                        bins[k - 1].push(pid);
                    }
                }
                for (b, pids) in bins.into_iter().enumerate() {
                    let lo = breaks[b];
                    let hi = breaks[b + 1];
                    let base = if b == 0 {
                        format!("[{}, {}]", fmt_break(lo), fmt_break(hi))
                    } else {
                        format!("({}, {}]", fmt_break(lo), fmt_break(hi))
                    };
                    let lbl = if legcount {
                        format!("{base} ({})", pids.len())
                    } else {
                        base
                    };
                    classes.push((lbl, pids));
                }
            }
        }

        // Resolve class fill colors and outline colors.
        let n_classes = classes.len().max(1);
        let fill_colors = resolve_spmap_palette(fcolor_raw.as_deref(), n_classes);
        let outline_colors = ocolor_raw
            .as_deref()
            .map(parse_color_list)
            .unwrap_or_default();

        // Render No-data polygons first (underneath classified polygons).
        if !nodata_ids.is_empty() {
            let (pts, starts) = collect_polygon_points(&poly_by_id, &nodata_ids);
            if !pts.is_empty() {
                let idx = spec.layers.len();
                if !starts.is_empty() {
                    subpaths.insert(idx.to_string(), json!(starts));
                }
                let nd_stroke = ndocolor.as_deref().unwrap_or(&default_outline);
                area_opts.insert(
                    idx.to_string(),
                    json!({
                        "nodropbase": true,
                        "line_color": nd_stroke,
                    }),
                );
                let lbl = if legcount {
                    format!("{ndlabel} ({})", nodata_ids.len())
                } else {
                    ndlabel.clone()
                };
                legend_labels.push(lbl.clone());
                spec.layers.push(PlotLayer::Area {
                    label: Some(lbl),
                    points: pts,
                    baseline: 0.0,
                    panel: None,
                    style: LayerStyle {
                        color: Some(ndfcolor.clone()),
                        line_width: Some(outline_width),
                        fill_opacity: Some(1.0),
                        ..LayerStyle::default()
                    },
                    palette_slot: Some((idx % 8) as u8),
                });
            }
        }

        let order_indices: Vec<usize> = if legorder_hilo {
            (0..classes.len()).rev().collect()
        } else {
            (0..classes.len()).collect()
        };
        for ci in order_indices {
            let (lbl, pids) = &classes[ci];
            let (pts, starts) = collect_polygon_points(&poly_by_id, pids);
            if pts.is_empty() {
                continue;
            }
            let idx = spec.layers.len();
            if !starts.is_empty() {
                subpaths.insert(idx.to_string(), json!(starts));
            }
            let fill = fill_colors
                .get(ci)
                .cloned()
                .unwrap_or_else(|| "#2953B4".to_string());
            let stroke = outline_colors
                .get(ci)
                .or_else(|| outline_colors.first())
                .cloned()
                .unwrap_or_else(|| default_outline.clone());
            area_opts.insert(
                idx.to_string(),
                json!({
                    "nodropbase": true,
                    "line_color": stroke,
                }),
            );
            legend_labels.push(lbl.clone());
            spec.layers.push(PlotLayer::Area {
                label: Some(lbl.clone()),
                points: pts,
                baseline: 0.0,
                panel: None,
                style: LayerStyle {
                    color: Some(fill),
                    line_width: Some(outline_width),
                    fill_opacity: Some(1.0),
                    ..LayerStyle::default()
                },
                palette_slot: Some((ci % 8) as u8),
            });
        }
    } else {
        // Base map without attribute variable: render all polygons matching in-memory IDs
        // (or all polygons in coord.dta if memory is empty/unfiltered).
        let mut active_ids: Vec<i64> = Vec::new();
        if n_obs > 0 {
            let mut seen = HashSet::new();
            for (row, &keep) in mask.iter().enumerate().take(n_obs) {
                if !keep {
                    continue;
                }
                if let Some(id_f) = id_col.data().get(row).and_then(cell_f64) {
                    let key = id_f.round() as i64;
                    if poly_by_id.contains_key(&key) && seen.insert(key) {
                        active_ids.push(key);
                    }
                }
            }
        }
        if n_obs == 0 && if_expr.is_none() && in_range.is_none() {
            active_ids.extend(poly_by_id.keys().copied());
        }
        let (pts, starts) = collect_polygon_points(&poly_by_id, &active_ids);
        let base_fill = fcolor_raw
            .as_deref()
            .and_then(|s| parse_color_list(s).into_iter().next())
            .unwrap_or_else(|| "#F3F5F8".to_string());
        let idx = spec.layers.len();
        if !starts.is_empty() {
            subpaths.insert(idx.to_string(), json!(starts));
        }
        area_opts.insert(
            idx.to_string(),
            json!({
                "nodropbase": true,
                "line_color": default_outline,
            }),
        );
        legend_labels.push(String::new());
        spec.layers.push(PlotLayer::Area {
            label: None,
            points: pts,
            baseline: 0.0,
            panel: None,
            style: LayerStyle {
                color: Some(base_fill),
                line_width: Some(outline_width),
                fill_opacity: Some(1.0),
                ..LayerStyle::default()
            },
            palette_slot: Some(0),
        });
    }

    // Optional polygon overlays.
    for poly_ov in &poly_overlays {
        let ov_path = ensure_dta_extension(&session.lexical_path(&poly_ov.data));
        let ov_auth = session.authorize_path(&ov_path, PathAccess::Read)?;
        let ov_ds = session.fs_read_dta(&ov_auth)?;
        let ov_polys = extract_polygons_by_id(&ov_ds)?;
        let all_ids: Vec<i64> = ov_polys.keys().copied().collect();
        let (pts, starts) = collect_polygon_points(&ov_polys, &all_ids);
        if !pts.is_empty() {
            let idx = spec.layers.len();
            if !starts.is_empty() {
                subpaths.insert(idx.to_string(), json!(starts));
            }
            area_opts.insert(
                idx.to_string(),
                json!({
                    "nodropbase": true,
                    "line_color": poly_ov.ocolor.as_deref().unwrap_or("#14181F"),
                }),
            );
            legend_labels.push(String::new());
            spec.layers.push(PlotLayer::Area {
                label: None,
                points: pts,
                baseline: 0.0,
                panel: None,
                style: LayerStyle {
                    color: Some(poly_ov.fcolor.clone().unwrap_or_else(|| "none".to_string())),
                    line_width: Some(poly_ov.osize.unwrap_or(1.0)),
                    fill_opacity: Some(1.0),
                    ..LayerStyle::default()
                },
                palette_slot: Some(7),
            });
        }
    }

    // Optional point overlays (`point(data(...) xcoord(...) ycoord(...) ...)`).
    let mut has_point_legend = false;
    for pt_ov in &point_overlays {
        let pt_path = ensure_dta_extension(&session.lexical_path(&pt_ov.data));
        let pt_auth = session.authorize_path(&pt_path, PathAccess::Read)?;
        let pt_ds = session.fs_read_dta(&pt_auth)?;
        let pt_mask = eval_overlay_select(session, &pt_ds, pt_ov.select_expr.as_ref())?;
        let xcol = pt_ds.variable(&pt_ov.xcoord).ok_or_else(|| {
            SessionError::runtime(111, format!("variable {} not found", pt_ov.xcoord))
        })?;
        let ycol = pt_ds.variable(&pt_ov.ycoord).ok_or_else(|| {
            SessionError::runtime(111, format!("variable {} not found", pt_ov.ycoord))
        })?;

        let mut groups: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
        let by_col = pt_ov.by.as_deref().and_then(|b| pt_ds.variable(b));
        for (r, &keep) in pt_mask.iter().enumerate().take(pt_ds.n_obs()) {
            if !keep {
                continue;
            }
            let (Some(x), Some(y)) = (
                xcol.data().get(r).and_then(cell_f64),
                ycol.data().get(r).and_then(cell_f64),
            ) else {
                continue;
            };
            if !(x.is_finite() && y.is_finite()) {
                continue;
            }
            let key = match by_col {
                Some(col) => match col.data().get(r) {
                    Some(StataValue::Str(s)) => s,
                    Some(StataValue::Numeric(StataNum::Finite(v))) => col
                        .value_label_name
                        .as_deref()
                        .and_then(|vl| pt_ds.value_labels().get(vl))
                        .and_then(|tbl| {
                            if v.fract() == 0.0 {
                                tbl.get(&(v as i32)).cloned()
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| fmt_break(v)),
                    _ => continue,
                },
                None => pt_ov
                    .legtitle
                    .clone()
                    .unwrap_or_else(|| "Points".to_string()),
            };
            groups.entry(key).or_default().push((x, y));
        }

        let default_pt_colors = [
            "#C55638", "#2953B4", "#2BA19D", "#B49100", "#7E3E75", "#325909",
        ];
        for (gi, (gkey, pts)) in groups.into_iter().enumerate() {
            if pts.is_empty() {
                continue;
            }
            let col = pt_ov
                .fcolors
                .get(gi)
                .or_else(|| pt_ov.fcolors.first())
                .or_else(|| pt_ov.ocolors.get(gi))
                .cloned()
                .unwrap_or_else(|| default_pt_colors[gi % default_pt_colors.len()].to_string());
            let lbl = pt_ov.leglabels.get(gi).cloned().unwrap_or(gkey);
            if pt_ov.legenda_on {
                has_point_legend = true;
                legend_labels.push(lbl.clone());
            } else {
                legend_labels.push(String::new());
            }
            spec.layers.push(PlotLayer::Scatter {
                label: pt_ov.legenda_on.then_some(lbl),
                points: pts,
                panel: None,
                style: LayerStyle {
                    color: Some(col),
                    ..LayerStyle::default()
                },
                palette_slot: Some((gi % 8) as u8),
            });
        }
    }

    // Optional label overlays -> rendered via gr_edit_texts data-coordinate labels.
    if !label_overlays.is_empty() {
        let mut texts = Vec::new();
        for lbl_ov in &label_overlays {
            let l_path = ensure_dta_extension(&session.lexical_path(&lbl_ov.data));
            let l_auth = session.authorize_path(&l_path, PathAccess::Read)?;
            let l_ds = session.fs_read_dta(&l_auth)?;
            let xcol = l_ds.variable(&lbl_ov.xcoord).ok_or_else(|| {
                SessionError::runtime(111, format!("variable {} not found", lbl_ov.xcoord))
            })?;
            let ycol = l_ds.variable(&lbl_ov.ycoord).ok_or_else(|| {
                SessionError::runtime(111, format!("variable {} not found", lbl_ov.ycoord))
            })?;
            let tcol = l_ds.variable(&lbl_ov.label_var).ok_or_else(|| {
                SessionError::runtime(111, format!("variable {} not found", lbl_ov.label_var))
            })?;
            for r in 0..l_ds.n_obs() {
                let (Some(x), Some(y)) = (
                    xcol.data().get(r).and_then(cell_f64),
                    ycol.data().get(r).and_then(cell_f64),
                ) else {
                    continue;
                };
                let text = match tcol.data().get(r) {
                    Some(StataValue::Str(s)) if !s.trim().is_empty() => s.trim().to_string(),
                    Some(StataValue::Numeric(StataNum::Finite(v))) => fmt_break(v),
                    _ => continue,
                };
                texts.push(json!({
                    "x": x,
                    "y": y,
                    "text": text,
                    "color": lbl_ov.color.as_deref().unwrap_or("#14181F"),
                    "size": lbl_ov.size.unwrap_or(9.0),
                    "anchor": "middle",
                }));
            }
        }
        if !texts.is_empty() {
            spec.metadata.insert("gr_edit_texts".into(), json!(texts));
        }
    }

    if !subpaths.is_empty() {
        spec.metadata
            .insert("subpath_starts".into(), serde_json::Value::Object(subpaths));
    }
    if !area_opts.is_empty() {
        spec.metadata
            .insert("area_opts".into(), serde_json::Value::Object(area_opts));
    }

    let legend_order: Vec<usize> = legend_labels
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.is_empty())
        .map(|(i, _)| i)
        .collect();
    let show_legend = legend_show
        .unwrap_or((resolved_attr.is_some() || has_point_legend) && !legend_order.is_empty());
    spec.legend = LegendSpec {
        show: show_legend,
        position: LegendPosition::Bottom,
        labels: legend_labels,
        cols: None,
        rows: None,
    };
    spec.metadata
        .insert("legend_order".into(), json!(legend_order));
    spec.metadata
        .insert("series_count".into(), json!(spec.layers.len()));

    record_custom_plot(session, spec, name_opt, saving_opt)
}

fn resolve_single_var(session: &StataSession, raw: &str) -> Result<String, SessionError> {
    let vars = crate::commands::resolve_varlist(session.dataset(), raw, false)?;
    if vars.len() != 1 {
        return Err(SessionError::runtime(
            198,
            format!("invalid variable {raw}"),
        ));
    }
    Ok(vars.into_iter().next().unwrap())
}

type PolygonMap = BTreeMap<i64, Vec<Vec<(f64, f64)>>>;

fn extract_polygons_by_id(ds: &StataDataset) -> Result<PolygonMap, SessionError> {
    let id_col = ds
        .variable("_ID")
        .ok_or_else(|| SessionError::runtime(111, "variable _ID not found in coordinates file"))?;
    let x_col = ds
        .variable("_X")
        .ok_or_else(|| SessionError::runtime(111, "variable _X not found in coordinates file"))?;
    let y_col = ds
        .variable("_Y")
        .ok_or_else(|| SessionError::runtime(111, "variable _Y not found in coordinates file"))?;

    let mut out: PolygonMap = BTreeMap::new();
    let mut cur_id: Option<i64> = None;
    let mut cur_ring: Vec<(f64, f64)> = Vec::new();

    let flush = |out: &mut PolygonMap, cur_id: Option<i64>, cur_ring: &mut Vec<(f64, f64)>| {
        if let Some(id) = cur_id
            && !cur_ring.is_empty()
        {
            out.entry(id).or_default().push(std::mem::take(cur_ring));
        } else {
            cur_ring.clear();
        }
    };

    for r in 0..ds.n_obs() {
        let Some(id_f) = id_col.data().get(r).and_then(cell_f64) else {
            flush(&mut out, cur_id, &mut cur_ring);
            cur_id = None;
            continue;
        };
        let id = id_f.round() as i64;
        if cur_id != Some(id) {
            flush(&mut out, cur_id, &mut cur_ring);
            cur_id = Some(id);
        }
        let x = x_col.data().get(r).and_then(cell_f64);
        let y = y_col.data().get(r).and_then(cell_f64);
        match (x, y) {
            (Some(xv), Some(yv)) if xv.is_finite() && yv.is_finite() => {
                cur_ring.push((xv, yv));
            }
            _ => {
                flush(&mut out, cur_id, &mut cur_ring);
            }
        }
    }
    flush(&mut out, cur_id, &mut cur_ring);
    Ok(out)
}

fn collect_polygon_points(polys: &PolygonMap, ids: &[i64]) -> (Vec<(f64, f64)>, Vec<usize>) {
    let mut pts = Vec::new();
    let mut starts = Vec::new();
    for &id in ids {
        let Some(rings) = polys.get(&id) else {
            continue;
        };
        for ring in rings {
            if ring.len() < 2 {
                continue;
            }
            if !pts.is_empty() {
                starts.push(pts.len());
            }
            pts.extend_from_slice(ring);
        }
    }
    (pts, starts)
}

fn compute_class_breaks(
    sorted_vals: &[f64],
    method: ClMethod,
    clnumber: usize,
    custom: &[f64],
) -> Vec<f64> {
    let min_v = sorted_vals[0];
    let max_v = *sorted_vals.last().unwrap();
    if min_v == max_v {
        return vec![min_v, max_v];
    }
    let mut breaks = match method {
        ClMethod::Custom if custom.len() >= 2 => {
            let mut b = custom.to_vec();
            b.sort_by(f64::total_cmp);
            b
        }
        ClMethod::EqInt => {
            let k = clnumber.max(1);
            let step = (max_v - min_v) / k as f64;
            (0..=k)
                .map(|i| {
                    if i == k {
                        max_v
                    } else {
                        min_v + step * i as f64
                    }
                })
                .collect()
        }
        ClMethod::StdDev => {
            let n = sorted_vals.len() as f64;
            let mean = sorted_vals.iter().sum::<f64>() / n;
            let var = if sorted_vals.len() > 1 {
                sorted_vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0)
            } else {
                0.0
            };
            let sd = var.sqrt();
            if sd <= 0.0 {
                vec![min_v, max_v]
            } else {
                let mut b = vec![min_v];
                for m in [-1.5, -0.5, 0.5, 1.5] {
                    let v = mean + m * sd;
                    if v > min_v && v < max_v {
                        b.push(v);
                    }
                }
                b.push(max_v);
                b
            }
        }
        ClMethod::Boxplot => {
            let q1 = detail_percentile(sorted_vals, 25.0);
            let q2 = detail_percentile(sorted_vals, 50.0);
            let q3 = detail_percentile(sorted_vals, 75.0);
            let iqr = q3 - q1;
            let lo_adj = (q1 - 1.5 * iqr).max(min_v);
            let hi_adj = (q3 + 1.5 * iqr).min(max_v);
            let mut b = vec![min_v];
            for v in [lo_adj, q1, q2, q3, hi_adj] {
                if v > min_v && v < max_v {
                    b.push(v);
                }
            }
            b.push(max_v);
            b
        }
        _ => {
            // Quantile (default)
            let k = clnumber.max(1);
            let mut b = Vec::with_capacity(k + 1);
            b.push(min_v);
            for i in 1..k {
                b.push(detail_percentile(sorted_vals, 100.0 * i as f64 / k as f64));
            }
            b.push(max_v);
            b
        }
    };
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|a, b| (*a - *b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0));
    if breaks.len() < 2 {
        vec![min_v, max_v]
    } else {
        breaks
    }
}

fn fmt_break(v: f64) -> String {
    if v.fract().abs() < 1e-9 && v.abs() < 1e12 {
        format!("{v:.0}")
    } else if v.abs() >= 100.0 {
        format!("{v:.1}")
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn resolve_color_or_none(raw: &str) -> Option<String> {
    let t = raw.trim().trim_matches('"').to_ascii_lowercase();
    if t == "none" {
        Some("none".to_string())
    } else {
        resolve_stata_color(raw)
    }
}

fn parse_color_list(raw: &str) -> Vec<String> {
    let Ok(tokens) = split_quoted_tokens(raw.trim()) else {
        return Vec::new();
    };
    tokens
        .into_iter()
        .filter_map(|t| resolve_color_or_none(&t))
        .collect()
}

fn parse_spmap_width(raw: &str) -> Option<f64> {
    let first = raw
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if first == "none" {
        return Some(0.0);
    }
    parse_stata_width(&first).map(|w| (w * 0.55).clamp(0.3, 4.0))
}

fn resolve_spmap_palette(raw: Option<&str>, k: usize) -> Vec<String> {
    let k = k.max(1);
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return interpolate_palette(&["#EFF3FF", "#BDD7E7", "#6BAED6", "#3182BD", "#08519C"], k);
    };
    let lower = text.to_ascii_lowercase();
    let stops: Option<&[&str]> = match lower.as_str() {
        "blues" | "blues2" => Some(&["#EFF3FF", "#BDD7E7", "#6BAED6", "#3182BD", "#08519C"]),
        "greens" | "greens2" => Some(&["#EDF8E9", "#BAE4B3", "#74C476", "#31A354", "#006D2C"]),
        "reds" => Some(&["#FEE5D9", "#FCAE91", "#FB6A4A", "#DE2D26", "#A50F15"]),
        "oranges" => Some(&["#FEEDDE", "#FDBE85", "#FD8D3C", "#E6550D", "#A63603"]),
        "purples" => Some(&["#F2F0F7", "#CBC9E2", "#9E9AC8", "#756BB1", "#54278F"]),
        "greys" | "greys2" | "grays" | "grays2" => {
            Some(&["#F7F7F7", "#CCCCCC", "#969696", "#636363", "#252525"])
        }
        "heat" | "ylorrd" => Some(&["#FFFFB2", "#FECC5C", "#FD8D3C", "#F03B20", "#BD0026"]),
        "ylgnbu" => Some(&["#FFFFCC", "#A1DAB4", "#41B6C4", "#2C7FB8", "#253494"]),
        "bugn" => Some(&["#EDF8FB", "#B2E2E2", "#66C2A4", "#2CA25F", "#006D2C"]),
        "burd" | "rdylbu" => Some(&["#2C7BB6", "#ABD9E9", "#FFFFBF", "#FDAE61", "#D7191C"]),
        "rainbow" => Some(&["#3B528B", "#21918C", "#5EC962", "#FDE725", "#D73027"]),
        "terrain" | "topological" => Some(&["#336633", "#669944", "#CCBB66", "#BB8855", "#EFEFEF"]),
        "paired" => Some(&[
            "#A6CEE3", "#1F78B4", "#B2DF8A", "#33A02C", "#FB9A99", "#E31A1C", "#FDBF6F", "#FF7F00",
        ]),
        "set1" => Some(&[
            "#E41A1C", "#377EB8", "#4DAF4A", "#984EA3", "#FF7F00", "#A65628",
        ]),
        "set2" => Some(&[
            "#66C2A5", "#FC8D62", "#8DA0CB", "#E78AC3", "#A6D854", "#FFD92F",
        ]),
        "set3" => Some(&[
            "#8DD3C7", "#FFFFB3", "#BEBADA", "#FB8072", "#80B1D3", "#FDB462",
        ]),
        _ => None,
    };
    if let Some(stops) = stops {
        return interpolate_palette(stops, k);
    }
    let explicit = parse_color_list(text);
    if !explicit.is_empty() {
        let mut out = Vec::with_capacity(k);
        for i in 0..k {
            out.push(explicit[i % explicit.len()].clone());
        }
        return out;
    }
    interpolate_palette(&["#EFF3FF", "#BDD7E7", "#6BAED6", "#3182BD", "#08519C"], k)
}

fn parse_hex_rgb(hex: &str) -> (f64, f64, f64) {
    let h = hex.trim_start_matches('#');
    if h.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        )
    {
        return (f64::from(r), f64::from(g), f64::from(b));
    }
    (41.0, 83.0, 180.0)
}

fn interpolate_palette(stops: &[&str], k: usize) -> Vec<String> {
    if k == 1 {
        return vec![stops[stops.len() / 2].to_string()];
    }
    let rgbs: Vec<(f64, f64, f64)> = stops.iter().map(|s| parse_hex_rgb(s)).collect();
    let mut out = Vec::with_capacity(k);
    for i in 0..k {
        let t = i as f64 / (k - 1) as f64;
        let scaled = t * (rgbs.len() - 1) as f64;
        let lo = (scaled.floor() as usize).min(rgbs.len() - 1);
        let hi = (lo + 1).min(rgbs.len() - 1);
        let frac = scaled - lo as f64;
        let r = (rgbs[lo].0 + frac * (rgbs[hi].0 - rgbs[lo].0)).round() as u8;
        let g = (rgbs[lo].1 + frac * (rgbs[hi].1 - rgbs[lo].1)).round() as u8;
        let b = (rgbs[lo].2 + frac * (rgbs[hi].2 - rgbs[lo].2)).round() as u8;
        out.push(format!("#{r:02x}{g:02x}{b:02x}"));
    }
    out
}

fn parse_numlist_simple(raw: &str) -> Result<Vec<f64>, SessionError> {
    let mut out = Vec::new();
    for tok in raw.split_whitespace() {
        let v = tok.parse::<f64>().map_err(|_| {
            SessionError::runtime(198, format!("invalid number '{tok}' in numlist"))
        })?;
        if !v.is_finite() {
            return Err(SessionError::runtime(198, "non-finite value in numlist"));
        }
        out.push(v);
    }
    Ok(out)
}

fn extract_title_text(raw: &str) -> Result<String, SessionError> {
    let (head, _) = split_options(raw);
    let tokens = split_quoted_tokens(head.trim())?;
    let mut parts = Vec::new();
    for tok in tokens {
        parts.push(unquote_stata_string(&tok)?);
    }
    Ok(parts.join(" ").trim().to_string())
}

fn parse_name_or_saving(raw: &str) -> Result<(String, bool), SessionError> {
    let (head, opts) = split_options(raw);
    let name = unquote_stata_string(head.trim())?;
    if name.is_empty() {
        return Err(SessionError::runtime(198, "name/saving filename required"));
    }
    let mut replace = false;
    for opt in parse_options(opts)? {
        if opt_is(&opt.name, "replace", 3) {
            replace = true;
        }
    }
    Ok((name, replace))
}

fn parse_point_overlay(raw: &str) -> Result<PointOverlaySpec, SessionError> {
    let mut ov = PointOverlaySpec::default();
    for opt in parse_options(raw)? {
        let n = opt.name.as_str();
        let arg = opt.arg.as_deref().map(str::trim).unwrap_or("");
        if opt_is(n, "data", 2) {
            ov.data = unquote_stata_string(arg)?;
        } else if opt_is(n, "xcoord", 2) {
            ov.xcoord = arg.to_string();
        } else if opt_is(n, "ycoord", 2) {
            ov.ycoord = arg.to_string();
        } else if n == "by" {
            ov.by = Some(arg.to_string());
        } else if opt_is(n, "fcolor", 2) {
            ov.fcolors = parse_color_list(arg);
        } else if opt_is(n, "ocolor", 2) {
            ov.ocolors = parse_color_list(arg);
        } else if opt_is(n, "size", 2) {
            ov.size = parse_spmap_width(arg);
        } else if opt_is(n, "legenda", 4) {
            ov.legenda_on = arg.eq_ignore_ascii_case("on");
        } else if opt_is(n, "legtitle", 4) {
            ov.legtitle = Some(extract_title_text(arg)?);
        } else if opt_is(n, "leglabel", 4) {
            ov.leglabels = split_quoted_tokens(arg)?
                .into_iter()
                .filter_map(|t| unquote_stata_string(&t).ok())
                .collect();
        } else if opt_is(n, "select", 3) {
            let trimmed = arg.trim();
            let lower = trimmed.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("keep if ") {
                let expr = trimmed[trimmed.len() - rest.len()..].trim().to_string();
                ov.select_expr = Some((true, expr));
            } else if let Some(rest) = lower.strip_prefix("drop if ") {
                let expr = trimmed[trimmed.len() - rest.len()..].trim().to_string();
                ov.select_expr = Some((false, expr));
            }
        }
    }
    if ov.data.is_empty() || ov.xcoord.is_empty() || ov.ycoord.is_empty() {
        return Err(SessionError::runtime(
            198,
            "spmap point() requires data(), xcoord(), and ycoord()",
        ));
    }
    Ok(ov)
}

fn parse_polygon_overlay(raw: &str) -> Result<PolygonOverlaySpec, SessionError> {
    let mut ov = PolygonOverlaySpec::default();
    for opt in parse_options(raw)? {
        let n = opt.name.as_str();
        let arg = opt.arg.as_deref().map(str::trim).unwrap_or("");
        if opt_is(n, "data", 2) {
            ov.data = unquote_stata_string(arg)?;
        } else if opt_is(n, "fcolor", 2) {
            ov.fcolor = resolve_color_or_none(arg);
        } else if opt_is(n, "ocolor", 2) {
            ov.ocolor = resolve_color_or_none(arg);
        } else if opt_is(n, "osize", 2) {
            ov.osize = parse_spmap_width(arg);
        }
    }
    if ov.data.is_empty() {
        return Err(SessionError::runtime(
            198,
            "spmap polygon() requires data()",
        ));
    }
    Ok(ov)
}

fn parse_label_overlay(raw: &str) -> Result<LabelOverlaySpec, SessionError> {
    let mut ov = LabelOverlaySpec::default();
    for opt in parse_options(raw)? {
        let n = opt.name.as_str();
        let arg = opt.arg.as_deref().map(str::trim).unwrap_or("");
        if opt_is(n, "data", 2) {
            ov.data = unquote_stata_string(arg)?;
        } else if opt_is(n, "xcoord", 2) {
            ov.xcoord = arg.to_string();
        } else if opt_is(n, "ycoord", 2) {
            ov.ycoord = arg.to_string();
        } else if opt_is(n, "label", 3) {
            ov.label_var = arg.to_string();
        } else if opt_is(n, "color", 3) {
            ov.color = resolve_stata_color(arg);
        } else if opt_is(n, "size", 2) {
            ov.size = arg
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0);
        }
    }
    if ov.data.is_empty() || ov.xcoord.is_empty() || ov.ycoord.is_empty() || ov.label_var.is_empty()
    {
        return Err(SessionError::runtime(
            198,
            "spmap label() requires data(), xcoord(), ycoord(), and label()",
        ));
    }
    Ok(ov)
}

fn eval_overlay_select(
    session: &mut StataSession,
    ds: &StataDataset,
    select_expr: Option<&(bool, String)>,
) -> Result<Vec<bool>, SessionError> {
    let Some((is_keep, expr)) = select_expr else {
        return Ok(vec![true; ds.n_obs()]);
    };
    // Evaluate directly inside the caller's confined session (temporarily swapping the active
    // dataset) so workspace confinement, ExecutionPolicy, MemoryFs, and macros are preserved.
    let saved_ds = std::mem::replace(session.dataset_mut(), ds.clone());
    let mask_res = eval_row_mask(session, Some(expr), None);
    *session.dataset_mut() = saved_ds;
    let mut mask = mask_res?;
    if !is_keep {
        for m in &mut mask {
            *m = !*m;
        }
    }
    Ok(mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Classes that `spmap, clmethod(quantile)` drew in Stata 19.5.
    #[test]
    fn quantile_classes_average_at_a_tie() {
        let mut values: Vec<f64> = (1..=10).map(|i| f64::from(i * i)).collect();
        values[9] = 1000.0;
        let breaks = |k| compute_class_breaks(&values, ClMethod::Quantile, k, &[]);
        assert_eq!(breaks(4), [1.0, 9.0, 30.5, 64.0, 1000.0]);
        assert_eq!(breaks(5), [1.0, 6.5, 20.5, 42.5, 72.5, 1000.0]);
        assert_eq!(breaks(3), [1.0, 16.0, 49.0, 1000.0]);
    }
}
