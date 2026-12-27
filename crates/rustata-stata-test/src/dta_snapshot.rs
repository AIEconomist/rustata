use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use dta::stata::dta::dta_error::{DtaError, FormatErrorKind, Section};
use dta::stata::dta::dta_reader::DtaReader;
use dta::stata::dta::long_string_ref::LongStringRef;
use dta::stata::dta::long_string_table::LongStringTable;
use dta::stata::dta::release::Release;
use dta::stata::dta::value::Value;
use dta::stata::dta::value_label_table::ValueLabelTable;
use dta::stata::dta::variable_type::VariableType;
use dta::stata::missing_value::MissingValue;
use dta::stata::stata_byte::StataByte;
use dta::stata::stata_double::StataDouble;
use dta::stata::stata_float::StataFloat;
use dta::stata::stata_int::StataInt;
use dta::stata::stata_long::StataLong;

use crate::DifferentialError;
use crate::schema::{
    CellValue, DatasetSnapshot, MissingTag, NumericCell, StataStorageType, VariableSnapshot,
};

const MAX_INITIAL_ROW_RESERVE: usize = 65_536;

enum RawCell {
    Resolved(CellValue),
    StrLRef(LongStringRef),
}

/// Parse a Stata `.dta` file into a full `DatasetSnapshot` using pure-Rust `dta 0.6`.
///
/// Preserves numeric storage types (`byte`, `int`, `long`, `float`, `double`), all 27 missing
/// tags (`.` and `.a`–`.z`), `str#` fixed strings (including raw non-UTF-8 byte strings from
/// Stata V118+ byte truncation), text and binary `strL` payloads, dataset and variable labels,
/// display formats, value label tables, sort keys, and characteristics (`_dta[...]` and
/// variable characteristics).
pub fn read_dta_snapshot(path: &Path) -> Result<DatasetSnapshot, DifferentialError> {
    let raw_bytes =
        fs::read(path).map_err(|e| dta_err(path, format!("failed to read .dta: {e}")))?;
    match read_dta_snapshot_from_bytes(&raw_bytes, path, None) {
        Ok(snap) => Ok(snap),
        Err(ReadOutcome::InvalidFixedStringEncoding) => {
            read_dta_snapshot_with_raw_fixed_strings(&raw_bytes, path)
        }
        Err(ReadOutcome::Fatal(err)) => Err(err),
    }
}

enum ReadOutcome {
    InvalidFixedStringEncoding,
    Fatal(DifferentialError),
}

fn read_dta_snapshot_from_bytes(
    bytes: &[u8],
    path: &Path,
    raw_fixed_override: Option<BTreeMap<usize, Vec<Vec<u8>>>>,
) -> Result<DatasetSnapshot, ReadOutcome> {
    let mut char_reader = DtaReader::new()
        .from_reader(Cursor::new(bytes))
        .read_header()
        .map_err(|e| ReadOutcome::Fatal(dta_err(path, format!("failed to read .dta header: {e}"))))?
        .read_schema()
        .map_err(|e| {
            ReadOutcome::Fatal(dta_err(path, format!("failed to read .dta schema: {e}")))
        })?;

    let header = char_reader.header().clone();
    let release = header.release();
    let dataset_label = non_empty_string(header.dataset_label());
    let n_obs = usize::try_from(header.observation_count()).map_err(|_| {
        ReadOutcome::Fatal(dta_err(
            path,
            "observation count overflows usize".to_string(),
        ))
    })?;

    let mut characteristics: BTreeMap<(String, String), String> = BTreeMap::new();
    while let Some(ch) = char_reader.read_characteristic().map_err(|e| {
        ReadOutcome::Fatal(dta_err(path, format!("failed to read characteristic: {e}")))
    })? {
        characteristics.insert(
            (
                ch.target().as_variable_name().to_string(),
                ch.name().to_string(),
            ),
            ch.value().to_string(),
        );
    }

    let mut record_reader = char_reader.into_record_reader().map_err(|e| {
        ReadOutcome::Fatal(dta_err(
            path,
            format!("failed to enter record section: {e}"),
        ))
    })?;
    let schema = record_reader.schema().clone();
    let encoding = record_reader.encoding();
    let var_count = schema.variables().len();

    let initial_cap = n_obs.min(MAX_INITIAL_ROW_RESERVE);
    let mut raw_columns: Vec<Vec<RawCell>> = (0..var_count)
        .map(|_| Vec::with_capacity(initial_cap))
        .collect();

    let mut observed_rows = 0usize;
    loop {
        match record_reader.read_record() {
            Ok(Some(record)) => {
                let values = record.values();
                if values.len() != var_count {
                    return Err(ReadOutcome::Fatal(dta_err(
                        path,
                        format!(
                            "row {observed_rows} has {} values, expected {var_count}",
                            values.len()
                        ),
                    )));
                }
                for (col_idx, value) in values.iter().enumerate() {
                    raw_columns[col_idx].push(convert_raw_value(value));
                }
                observed_rows += 1;
            }
            Ok(None) => break,
            Err(ref err)
                if raw_fixed_override.is_none()
                    && release >= Release::V117
                    && is_record_string_encoding_error(err) =>
            {
                return Err(ReadOutcome::InvalidFixedStringEncoding);
            }
            Err(e) => {
                return Err(ReadOutcome::Fatal(dta_err(
                    path,
                    format!("failed to read observation {observed_rows}: {e}"),
                )));
            }
        }
    }

    if observed_rows != n_obs {
        return Err(ReadOutcome::Fatal(dta_err(
            path,
            format!("header declares {n_obs} observations but read {observed_rows}"),
        )));
    }

    let mut long_string_reader = record_reader.into_long_string_reader().map_err(|e| {
        ReadOutcome::Fatal(dta_err(path, format!("failed to enter strL section: {e}")))
    })?;
    let mut strl_table = LongStringTable::for_reading();
    long_string_reader
        .read_remaining_into(&mut strl_table)
        .map_err(|e| {
            ReadOutcome::Fatal(dta_err(path, format!("failed to read strL section: {e}")))
        })?;

    let mut value_label_reader = long_string_reader.into_value_label_reader().map_err(|e| {
        ReadOutcome::Fatal(dta_err(
            path,
            format!("failed to enter value-label section: {e}"),
        ))
    })?;
    let mut vlab_table = ValueLabelTable::new();
    value_label_reader
        .read_remaining_into(&mut vlab_table)
        .map_err(|e| {
            ReadOutcome::Fatal(dta_err(path, format!("failed to read value labels: {e}")))
        })?;

    let mut variables = Vec::with_capacity(var_count);
    for (col_idx, (var, raw_col)) in schema.variables().iter().zip(raw_columns).enumerate() {
        let resolved: Vec<CellValue> = if let Some(raw_col_bytes) =
            raw_fixed_override.as_ref().and_then(|m| m.get(&col_idx))
        {
            raw_col_bytes
                .iter()
                .map(|bytes| match std::str::from_utf8(bytes) {
                    Ok(valid) => CellValue::Str(valid.to_string()),
                    Err(_) => CellValue::StrBytes(bytes.clone()),
                })
                .collect()
        } else {
            let mut resolved = Vec::with_capacity(raw_col.len());
            for (row_idx, raw_cell) in raw_col.into_iter().enumerate() {
                match raw_cell {
                    RawCell::Resolved(cell) => resolved.push(cell),
                    RawCell::StrLRef(ls_ref) => {
                        if ls_ref.variable() == 0 && ls_ref.observation() == 0 {
                            resolved.push(CellValue::StrLText(String::new()));
                        } else if let Some(entry) = strl_table.get(&ls_ref) {
                            if entry.is_binary() {
                                resolved.push(CellValue::StrLBinary(entry.data().to_vec()));
                            } else {
                                let decoded = entry.data_str(encoding).ok_or_else(|| {
                                    ReadOutcome::Fatal(dta_err(
                                        path,
                                        format!(
                                            "invalid text encoding in strL for variable {:?} row {row_idx}",
                                            var.name()
                                        ),
                                    ))
                                })?;
                                resolved.push(CellValue::StrLText(decoded.into_owned()));
                            }
                        } else {
                            return Err(ReadOutcome::Fatal(dta_err(
                                path,
                                format!(
                                    "dangling strL reference ({}, {}) for variable {:?} row {row_idx}",
                                    ls_ref.variable(),
                                    ls_ref.observation(),
                                    var.name()
                                ),
                            )));
                        }
                    }
                }
            }
            resolved
        };

        variables.push(VariableSnapshot {
            name: var.name().to_string(),
            storage_type: convert_storage_type(var.variable_type()),
            label: non_empty_string(var.label()),
            display_format: var.format().to_string(),
            value_label_name: non_empty_string(var.value_label_name()),
            values: resolved,
        });
    }

    // `dta 0.6` exposes 0-based variable indices in `schema.sort_order()`.
    let mut sort_keys = Vec::with_capacity(schema.sort_order().len());
    for &zero_based in schema.sort_order() {
        let idx = zero_based as usize;
        let var = variables.get(idx).ok_or_else(|| {
            ReadOutcome::Fatal(dta_err(
                path,
                format!(
                    "sort_order index {idx} out of bounds for {} variables",
                    variables.len()
                ),
            ))
        })?;
        sort_keys.push(var.name.clone());
    }

    let mut value_labels: BTreeMap<String, BTreeMap<i32, String>> = BTreeMap::new();
    for set in vlab_table.iter() {
        let mut entries = BTreeMap::new();
        for entry in set.entries() {
            entries.insert(entry.value(), entry.label().to_string());
        }
        value_labels.insert(set.name().to_string(), entries);
    }

    Ok(DatasetSnapshot {
        dataset_label,
        n_obs,
        variables,
        value_labels,
        characteristics,
        sort_keys,
        unordered_tie_keys: None,
    })
}

/// Fallback for V117+ files where Stata stored non-UTF-8 raw bytes inside a fixed-width `str#`
/// slot (for example `gen str1 s = "é"` storing `[0xC3]`). Extracts the exact raw NUL-terminated
/// bytes of every `FixedString` column from `<data>` and zeroes those slots on a working copy so
/// `dta 0.6` still parses every numeric column, missing tag, `strL`, characteristic, and value
/// label with full fidelity.
fn read_dta_snapshot_with_raw_fixed_strings(
    raw_bytes: &[u8],
    path: &Path,
) -> Result<DatasetSnapshot, DifferentialError> {
    let char_reader = DtaReader::new()
        .from_reader(Cursor::new(raw_bytes))
        .read_header()
        .map_err(|e| dta_err(path, format!("failed to read .dta header: {e}")))?
        .read_schema()
        .map_err(|e| dta_err(path, format!("failed to read .dta schema: {e}")))?;

    let n_obs = usize::try_from(char_reader.header().observation_count())
        .map_err(|_| dta_err(path, "observation count overflows usize".to_string()))?;
    let byte_order = char_reader.header().byte_order();
    let schema = char_reader.schema().clone();

    let (records_start, row_len, col_offsets) =
        locate_xml_data_layout(raw_bytes, &schema, byte_order, n_obs, path)?;

    let mut masked = raw_bytes.to_vec();
    let mut overrides: BTreeMap<usize, Vec<Vec<u8>>> = BTreeMap::new();
    for (col_idx, var) in schema.variables().iter().enumerate() {
        if let VariableType::FixedString(width) = var.variable_type() {
            let w = usize::from(width);
            let col_off = col_offsets[col_idx];
            let mut col_bytes = Vec::with_capacity(n_obs.min(MAX_INITIAL_ROW_RESERVE));
            for row in 0..n_obs {
                let start = records_start + row * row_len + col_off;
                let end = start + w;
                let slice = &raw_bytes[start..end];
                let nul_end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                col_bytes.push(slice[..nul_end].to_vec());
                masked[start..end].fill(0);
            }
            overrides.insert(col_idx, col_bytes);
        }
    }

    match read_dta_snapshot_from_bytes(&masked, path, Some(overrides)) {
        Ok(snap) => Ok(snap),
        Err(ReadOutcome::Fatal(err)) => Err(err),
        Err(ReadOutcome::InvalidFixedStringEncoding) => Err(dta_err(
            path,
            "unexpected fixed-string encoding failure after raw masking".to_string(),
        )),
    }
}

fn locate_xml_data_layout(
    bytes: &[u8],
    schema: &dta::stata::dta::schema::Schema,
    byte_order: dta::stata::dta::byte_order::ByteOrder,
    n_obs: usize,
    path: &Path,
) -> Result<(usize, usize, Vec<usize>), DifferentialError> {
    let read_u64 = |off: usize| -> u64 {
        let arr: [u8; 8] = bytes[off..off + 8].try_into().expect("8 bytes");
        match byte_order {
            dta::stata::dta::byte_order::ByteOrder::LittleEndian => u64::from_le_bytes(arr),
            dta::stata::dta::byte_order::ByteOrder::BigEndian => u64::from_be_bytes(arr),
        }
    };
    let mut search_from = 0usize;
    let table_start = loop {
        let Some(rel) = find_subslice(&bytes[search_from..], b"</header><map>") else {
            return Err(dta_err(
                path,
                "cannot locate </header><map> in V117+ file".to_string(),
            ));
        };
        let map_pos = search_from + rel + b"</header>".len();
        let candidate = map_pos + b"<map>".len();
        if candidate + 14 * 8 <= bytes.len()
            && read_u64(candidate) == 0
            && read_u64(candidate + 8) as usize == map_pos
        {
            break candidate;
        }
        search_from = map_pos;
    };

    let data_tag_pos = read_u64(table_start + 9 * 8) as usize;
    if !bytes
        .get(data_tag_pos..)
        .is_some_and(|s| s.starts_with(b"<data>"))
    {
        return Err(dta_err(
            path,
            "DTA <map> slot 9 does not point to <data>".to_string(),
        ));
    }
    let records_start = data_tag_pos + b"<data>".len();

    let mut offsets = Vec::with_capacity(schema.variables().len());
    let mut running = 0usize;
    for var in schema.variables() {
        offsets.push(running);
        running += variable_byte_width(var.variable_type());
    }
    let total_data_bytes = running
        .checked_mul(n_obs)
        .ok_or_else(|| dta_err(path, "data section byte size overflow".to_string()))?;
    if records_start + total_data_bytes > bytes.len() {
        return Err(dta_err(
            path,
            "truncated <data> section for header observation count".to_string(),
        ));
    }
    Ok((records_start, running, offsets))
}

const fn variable_byte_width(vt: VariableType) -> usize {
    match vt {
        VariableType::Byte => 1,
        VariableType::Int => 2,
        VariableType::Long | VariableType::Float => 4,
        VariableType::Double | VariableType::LongString => 8,
        VariableType::FixedString(w) => w as usize,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn is_record_string_encoding_error(err: &DtaError) -> bool {
    match err {
        DtaError::Format(fmt_err) => {
            fmt_err.section() == Section::Records
                && matches!(fmt_err.kind(), FormatErrorKind::InvalidEncoding { .. })
        }
        DtaError::Io {
            section: Section::Records,
            source,
        } => source.to_string().contains("invalid string encoding"),
        _ => false,
    }
}

fn dta_err(path: &Path, message: String) -> DifferentialError {
    DifferentialError::EngineFailure {
        engine: "dta-snapshot".to_string(),
        message: format!("{}: {message}", path.display()),
    }
}

fn non_empty_string(raw: &str) -> Option<String> {
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

const fn convert_storage_type(vt: VariableType) -> StataStorageType {
    match vt {
        VariableType::Byte => StataStorageType::Byte,
        VariableType::Int => StataStorageType::Int,
        VariableType::Long => StataStorageType::Long,
        VariableType::Float => StataStorageType::Float,
        VariableType::Double => StataStorageType::Double,
        VariableType::FixedString(width) => StataStorageType::Str(width),
        VariableType::LongString => StataStorageType::StrL,
    }
}

fn convert_raw_value(value: &Value<'_>) -> RawCell {
    match value {
        Value::Byte(StataByte::Present(v)) => {
            RawCell::Resolved(CellValue::Numeric(NumericCell::Finite(f64::from(*v))))
        }
        Value::Byte(StataByte::Missing(m)) => RawCell::Resolved(CellValue::Numeric(
            NumericCell::Missing(convert_missing(*m)),
        )),
        Value::Int(StataInt::Present(v)) => {
            RawCell::Resolved(CellValue::Numeric(NumericCell::Finite(f64::from(*v))))
        }
        Value::Int(StataInt::Missing(m)) => RawCell::Resolved(CellValue::Numeric(
            NumericCell::Missing(convert_missing(*m)),
        )),
        Value::Long(StataLong::Present(v)) => {
            RawCell::Resolved(CellValue::Numeric(NumericCell::Finite(f64::from(*v))))
        }
        Value::Long(StataLong::Missing(m)) => RawCell::Resolved(CellValue::Numeric(
            NumericCell::Missing(convert_missing(*m)),
        )),
        Value::Float(StataFloat::Present(v)) => {
            RawCell::Resolved(CellValue::Numeric(NumericCell::Finite(f64::from(*v))))
        }
        Value::Float(StataFloat::Missing(m)) => RawCell::Resolved(CellValue::Numeric(
            NumericCell::Missing(convert_missing(*m)),
        )),
        Value::Double(StataDouble::Present(v)) => {
            RawCell::Resolved(CellValue::Numeric(NumericCell::Finite(*v)))
        }
        Value::Double(StataDouble::Missing(m)) => RawCell::Resolved(CellValue::Numeric(
            NumericCell::Missing(convert_missing(*m)),
        )),
        Value::String(s) => RawCell::Resolved(CellValue::Str(s.as_ref().to_string())),
        Value::LongStringRef(ls_ref) => RawCell::StrLRef(*ls_ref),
    }
}

const fn convert_missing(missing: MissingValue) -> MissingTag {
    match missing {
        MissingValue::System => MissingTag::Dot,
        MissingValue::A => MissingTag::A,
        MissingValue::B => MissingTag::B,
        MissingValue::C => MissingTag::C,
        MissingValue::D => MissingTag::D,
        MissingValue::E => MissingTag::E,
        MissingValue::F => MissingTag::F,
        MissingValue::G => MissingTag::G,
        MissingValue::H => MissingTag::H,
        MissingValue::I => MissingTag::I,
        MissingValue::J => MissingTag::J,
        MissingValue::K => MissingTag::K,
        MissingValue::L => MissingTag::L,
        MissingValue::M => MissingTag::M,
        MissingValue::N => MissingTag::N,
        MissingValue::O => MissingTag::O,
        MissingValue::P => MissingTag::P,
        MissingValue::Q => MissingTag::Q,
        MissingValue::R => MissingTag::R,
        MissingValue::S => MissingTag::S,
        MissingValue::T => MissingTag::T,
        MissingValue::U => MissingTag::U,
        MissingValue::V => MissingTag::V,
        MissingValue::W => MissingTag::W,
        MissingValue::X => MissingTag::X,
        MissingValue::Y => MissingTag::Y,
        MissingValue::Z => MissingTag::Z,
    }
}
