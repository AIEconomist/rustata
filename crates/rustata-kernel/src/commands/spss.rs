//! `import spss`: SPSS system files (`.sav`, and `.zsav` with zlib blocks) of either byte order.
//!
//! The file layout follows the public description in the PSPP developer guide. What Stata makes of
//! a file (names, formats, storage types, labels, missing values, return codes) was measured on
//! StataNow 19.5 with made-up files. Files or features that are not covered stop with `r(199)`,
//! damaged ones with `r(692)` as in Stata; nothing is loaded in part.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use crate::commands::io::resolve_classic_default_ext;
use crate::commands::vars_egen::smallest_integer_type;
use crate::commands::{
    InBound, InRange, eval_row_mask, extract_if_in, is_reserved_stata_name,
    is_valid_stata_name_syntax, parse_options, split_options, split_quoted_tokens,
    unquote_stata_string,
};
use crate::dataset::{
    ColumnData, FixedStrColumn, PackedCol, PackedDouble, StataDataset, StataNum, StataVariable,
    StrLValue, cast_column,
};
use crate::session::{SessionError, StataScalar, StataSession};

type Res<T> = Result<T, SessionError>;

fn damaged(why: &str) -> SessionError {
    SessionError::runtime(692, format!("file is not a valid SPSS data file ({why})"))
}

fn unsupported(what: &str) -> SessionError {
    SessionError::runtime(199, format!("import spss: {what} not supported"))
}

/// One line for each code page: its number and its last characters up to byte 0xFF, as Stata
/// converts them. Bytes from 0x80 on that come before those keep their number.
const CODE_PAGES: &str = "\
1250 €\u{81}‚\u{83}„…†‡\u{88}‰Š‹ŚŤŽŹ\u{90}‘’“”•–—\u{98}™š›śťžź\u{a0}ˇ˘Ł¤Ą¦§¨©Ş«¬\u{ad}®Ż°±˛ł´µ¶·¸ąş»Ľ˝ľżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙
1251 ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—\u{98}™љ›њќћџ\u{a0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{ad}®Ї°±Ііґµ¶·ё№є»јЅѕїАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя
1252 €\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ\u{a0}¡¢£¤¥¦§¨©ª«¬\u{ad}®¯°±²³´µ¶·¸¹º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞßàáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ
1253 €\u{81}‚ƒ„…†‡\u{88}‰\u{8a}‹\u{8c}\u{8d}\u{8e}\u{8f}\u{90}‘’“”•–—\u{98}™\u{9a}›\u{9c}\u{9d}\u{9e}\u{9f}\u{a0}΅Ά£¤¥¦§¨©ª«¬\u{ad}®―°±²³΄µ¶·ΈΉΊ»Ό½ΎΏΐΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡ\u{fffd}ΣΤΥΦΧΨΩΪΫάέήίΰαβγδεζηθικλμνξοπρςστυφχψωϊϋόύώ\u{fffd}
1254 €\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}\u{8e}\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}\u{9e}Ÿ\u{a0}¡¢£¤¥¦§¨©ª«¬\u{ad}®¯°±²³´µ¶·¸¹º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏĞÑÒÓÔÕÖ×ØÙÚÛÜİŞßàáâãäåæçèéêëìíîïğñòóôõö÷øùúûüışÿ
1255 €\u{81}‚ƒ„…†‡ˆ‰\u{8a}‹\u{8c}\u{8d}\u{8e}\u{8f}\u{90}‘’“”•–—˜™\u{9a}›\u{9c}\u{9d}\u{9e}\u{9f}\u{a0}¡¢£₪¥¦§¨©×«¬\u{ad}®¯°±²³´µ¶·¸¹÷»¼½¾¿\u{5b0}\u{5b1}\u{5b2}\u{5b3}\u{5b4}\u{5b5}\u{5b6}\u{5b7}\u{5b8}\u{5b9}\u{fffd}\u{5bb}\u{5bc}\u{5bd}\u{5be}\u{5bf}\u{5c0}\u{5c1}\u{5c2}\u{5c3}\u{5f0}\u{5f1}\u{5f2}\u{5f3}\u{5f4}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{5d0}\u{5d1}\u{5d2}\u{5d3}\u{5d4}\u{5d5}\u{5d6}\u{5d7}\u{5d8}\u{5d9}\u{5da}\u{5db}\u{5dc}\u{5dd}\u{5de}\u{5df}\u{5e0}\u{5e1}\u{5e2}\u{5e3}\u{5e4}\u{5e5}\u{5e6}\u{5e7}\u{5e8}\u{5e9}\u{5ea}\u{fffd}\u{fffd}\u{200e}\u{200f}\u{fffd}
1256 €\u{67e}‚ƒ„…†‡ˆ‰\u{679}‹Œ\u{686}\u{698}\u{688}\u{6af}‘’“”•–—\u{6a9}™\u{691}›œ\u{200c}\u{200d}\u{6ba}\u{a0}،¢£¤¥¦§¨©\u{6be}«¬\u{ad}®¯°±²³´µ¶·¸¹\u{61b}»¼½¾\u{61f}\u{6c1}\u{621}\u{622}\u{623}\u{624}\u{625}\u{626}\u{627}\u{628}\u{629}\u{62a}\u{62b}\u{62c}\u{62d}\u{62e}\u{62f}\u{630}\u{631}\u{632}\u{633}\u{634}\u{635}\u{636}×\u{637}\u{638}\u{639}\u{63a}\u{640}\u{641}\u{642}\u{643}à\u{644}â\u{645}\u{646}\u{647}\u{648}çèéêë\u{649}\u{64a}îï\u{64b}\u{64c}\u{64d}\u{64e}ô\u{64f}\u{650}÷\u{651}ù\u{652}ûü\u{200e}\u{200f}\u{6d2}
1257 €\u{81}‚\u{83}„…†‡\u{88}‰\u{8a}‹\u{8c}¨ˇ¸\u{90}‘’“”•–—\u{98}™\u{9a}›\u{9c}¯˛\u{9f}\u{a0}\u{fffd}¢£¤\u{fffd}¦§Ø©Ŗ«¬\u{ad}®Æ°±²³´µ¶·ø¹ŗ»¼½¾æĄĮĀĆÄÅĘĒČÉŹĖĢĶĪĻŠŃŅÓŌÕÖ×ŲŁŚŪÜŻŽßąįāćäåęēčéźėģķīļšńņóōõö÷ųłśūüżž˙
28592 \u{a0}Ą˘Ł¤ĽŚ§¨ŠŞŤŹ\u{ad}ŽŻ°ą˛ł´ľśˇ¸šşťź˝žżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙
28595 \u{a0}ЁЂЃЄЅІЇЈЉЊЋЌ\u{ad}ЎЏАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя№ёђѓєѕіїјљњћќ§ўџ
28597 \u{a0}‘’£€₯¦§¨©ͺ«¬\u{ad}\u{fffd}―°±²³΄΅Ά·ΈΉΊ»Ό½ΎΏΐΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡ\u{fffd}ΣΤΥΦΧΨΩΪΫάέήίΰαβγδεζηθικλμνξοπρςστυφχψωϊϋόύώ\u{fffd}
28599 \u{a0}¡¢£¤¥¦§¨©ª«¬\u{ad}®¯°±²³´µ¶·¸¹º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏĞÑÒÓÔÕÖ×ØÙÚÛÜİŞßàáâãäåæçèéêëìíîïğñòóôõö÷øùúûüışÿ
28605 \u{a0}¡¢£€¥Š§š©ª«¬\u{ad}®¯°±²³Žµ¶·ž¹º»ŒœŸ¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞßàáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ";

#[derive(Default)]
struct CodePage {
    /// 0 when the file does not say.
    number: i32,
    /// The characters of the bytes from 0x80 on; `None` when there is no table.
    high: Option<Vec<char>>,
}

impl CodePage {
    fn new(number: i32) -> Self {
        let latin1 = (0x80..=0xff_u8).map(char::from);
        let high = match number {
            20127 => Some(vec!['\u{fffd}'; 128]),
            28591 => Some(latin1.collect()),
            _ => CODE_PAGES.lines().find_map(|line| {
                let listed = line.strip_prefix(&format!("{number} "))?;
                let same = 128 - listed.chars().count();
                Some(latin1.clone().take(same).chain(listed.chars()).collect())
            }),
        };
        Self { number, high }
    }

    /// The code page named in `encoding()`.
    fn named(name: &str) -> Res<Self> {
        let key = name.to_ascii_lowercase().replace(['-', '_'], "");
        let after = |prefix| key.strip_prefix(prefix)?.parse::<i32>().ok();
        let number = match key.as_str() {
            "utf8" => Some(65001),
            "ascii" | "usascii" => Some(20127),
            "latin1" => Some(28591),
            "latin2" => Some(28592),
            "latin5" => Some(28599),
            "latin9" => Some(28605),
            _ => (after("windows").or_else(|| after("cp")))
                .or_else(|| Some(28590 + after("iso8859")?)),
        };
        let others = "utf gb big5 shift sjis euc koi8 ibm mac iso";
        let error = if others.split(' ').any(|o| key.starts_with(o)) {
            unsupported(&format!("encoding({name}) is"))
        } else {
            damaged(&format!("unknown encoding {name}"))
        };
        number.map(Self::new).ok_or(error)
    }

    /// Text in UTF-8 without trailing blanks; bytes without a meaning become U+FFFD.
    fn decode(&self, raw: &[u8]) -> Res<String> {
        let raw = trimmed(raw);
        if matches!(self.number, 0 | 65001) || raw.is_ascii() {
            return Ok(String::from_utf8_lossy(raw).into_owned());
        }
        let high = self.high.as_ref();
        let high = high.ok_or_else(|| unsupported(&format!("code page {} is", self.number)))?;
        let char_of = |&b: &u8| match b {
            0x80.. => high[usize::from(b) - 0x80],
            _ => char::from(b),
        };
        Ok(raw.iter().map(char_of).collect())
    }
}

/// The bytes of a file with its byte order.
#[derive(Clone, Copy, Default)]
struct Bytes<'a> {
    data: &'a [u8],
    pos: usize,
    big_endian: bool,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.pos.checked_add(n);
        let out = end.and_then(|end| self.data.get(self.pos..end));
        self.pos = self.pos.saturating_add(n);
        out.ok_or_else(|| damaged("it ends too early"))
    }

    fn cell<const N: usize>(&mut self) -> Res<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }

    fn i32(&mut self) -> Res<i32> {
        let raw = self.cell()?;
        Ok(i32::from_le_bytes(self.ordered(raw)))
    }

    /// A length or a count: a 32-bit integer that is not negative.
    fn len(&mut self) -> Res<usize> {
        usize::try_from(self.i32()?).map_err(|_| damaged("negative length"))
    }

    /// A 64-bit file position.
    fn offset(&mut self) -> Res<usize> {
        let raw = self.cell()?;
        usize::try_from(u64::from_le_bytes(self.ordered(raw)))
            .map_err(|_| damaged("position out of range"))
    }

    fn number(&self, raw: [u8; 8]) -> f64 {
        f64::from_le_bytes(self.ordered(raw))
    }

    /// Bytes of the file as little-endian ones, or the other way round.
    fn ordered<const N: usize>(&self, mut raw: [u8; N]) -> [u8; N] {
        if self.big_endian {
            raw.reverse();
        }
        raw
    }
}

#[derive(Default)]
struct SpssVar {
    short: Vec<u8>,
    name: Vec<u8>,
    label: Vec<u8>,
    /// 0 for a numeric variable.
    width: usize,
    /// Where its bytes start in a case: one place for each 255 bytes of a longer string.
    parts: Vec<usize>,
    /// Print format: type, width, decimals.
    format: (u8, u8, u8),
    /// User-missing numbers as closed ranges.
    missing: Vec<(f64, f64)>,
    missing_text: Vec<Vec<u8>>,
    label_set: Option<usize>,
}

#[derive(Default)]
struct SpssFile<'a> {
    bytes: Bytes<'a>,
    vars: Vec<SpssVar>,
    /// The variable that starts at each 8-byte element of a case.
    elements: Vec<Option<usize>>,
    /// Value labels by Stata code, and whether Stata defines the set when another one follows.
    label_sets: Vec<(BTreeMap<i32, Vec<u8>>, bool)>,
    file_label: &'a [u8],
    documents: Vec<&'a [u8]>,
    page: CodePage,
    /// 0 none, 1 bytecode, 2 bytecode in zlib blocks.
    compression: i32,
    bias: f64,
    n_cases: i32,
    sysmis: f64,
}

/// Without blanks and NULs at the end.
fn trimmed(raw: &[u8]) -> &[u8] {
    let end = raw.iter().rposition(|&b| b != b' ' && b != 0);
    &raw[..end.map_or(0, |i| i + 1)]
}

/// Read everything before the cases; `bytes` is then at the first case.
fn read_dictionary(data: &[u8]) -> Res<SpssFile<'_>> {
    let mut b = Bytes {
        data,
        ..Bytes::default()
    };
    if !matches!(b.take(4)?, b"$FL2" | b"$FL3") {
        return Err(damaged("no SPSS header"));
    }
    b.take(60)?;
    // The layout code is a small number, so its bytes show their order.
    b.big_endian = data.get(64) == Some(&0);
    let layout = b.i32()?;
    b.take(4)?;
    let compression = b.i32()?;
    if !matches!((layout, compression), (2 | 3, 0..=2)) {
        return Err(damaged("unknown layout or compression"));
    }
    b.take(4)?;
    let n_cases = b.i32()?;
    let bias = b.cell()?;
    b.take(17)?;
    let file_label = b.take(64)?;
    b.take(3)?;
    let mut file = SpssFile {
        bias: b.number(bias),
        bytes: b,
        file_label,
        compression,
        n_cases,
        sysmis: -f64::MAX,
        ..SpssFile::default()
    };
    loop {
        match file.bytes.i32()? {
            2 => read_variable(&mut file)?,
            3 => read_value_labels(&mut file)?,
            6 => {
                for _ in 0..file.bytes.len()? {
                    file.documents.push(file.bytes.take(80)?);
                }
            }
            7 => read_extension(&mut file)?,
            999 => break,
            _ => return Err(damaged("unknown record")),
        }
    }
    file.bytes.take(4)?;
    Ok(file)
}

fn read_variable(file: &mut SpssFile<'_>) -> Res<()> {
    let b = &mut file.bytes;
    let width = b.len()?;
    let has_label = b.i32()? != 0;
    let n_missing = b.i32()?;
    let print = b.i32()?.to_be_bytes();
    if width > 255 || !matches!(n_missing, -3 | -2 | 0..=3) {
        return Err(damaged("variable"));
    }
    b.take(4)?;
    let at = file.elements.len() * 8;
    let short = trimmed(b.take(8)?).to_vec();
    let mut var = SpssVar {
        name: short.clone(),
        short,
        width,
        parts: vec![at],
        format: (print[1], print[2], print[3]),
        ..SpssVar::default()
    };
    if has_label {
        let n = b.len()?;
        var.label = b.take(n.next_multiple_of(4))?[..n].to_vec();
    }
    for i in 0..n_missing.abs() {
        let raw = b.cell()?;
        let value = b.number(raw);
        match (width, i) {
            (1.., _) => var.missing_text.push(trimmed(&raw).to_vec()),
            // A negative count stands for a range and perhaps one more value.
            (_, 1) if n_missing < 0 => var.missing[0].1 = value,
            _ => var.missing.push((value, value)),
        }
    }
    file.elements.push(Some(file.vars.len()));
    file.vars.push(var);
    // A longer string has one more record for each further 8 bytes.
    for _ in 1..width.div_ceil(8) {
        if [b.i32()?, b.i32()?, b.i32()?, b.i32()?] != [2, -1, 0, 0] {
            return Err(damaged("incomplete string variable"));
        }
        b.take(16)?;
        file.elements.push(None);
    }
    Ok(())
}

/// A set of value labels (record 3) and the variables that use it (record 4).
fn read_value_labels(file: &mut SpssFile<'_>) -> Res<()> {
    let b = &mut file.bytes;
    let mut entries = Vec::new();
    for _ in 0..b.len()? {
        let value = b.cell()?;
        let n = usize::from(b.take(1)?[0]);
        // The length byte and the text together fill whole 8-byte units.
        let text = b.take((n + 1).next_multiple_of(8) - 1)?;
        entries.push((b.number(value), text[..n].to_vec()));
    }
    if b.i32()? != 4 {
        return Err(damaged("value labels without variables"));
    }
    let mut numeric = false;
    for _ in 0..b.len()? {
        let element = b.len()?.wrapping_sub(1);
        let Some(&Some(var)) = file.elements.get(element) else {
            return Err(damaged("value labels of an unknown variable"));
        };
        if let Some(var) = file.vars.get_mut(var).filter(|v| v.width == 0) {
            numeric = true;
            var.label_set = Some(file.label_sets.len());
        }
    }
    // Stata keeps the labels of whole numbers up to its missing value `.`.
    let codes = -2_147_483_647.0..=2_147_483_621.0;
    let usable = |(v, _): &(f64, _)| numeric && v.fract() == 0.0 && codes.contains(v);
    // When it cannot use the first code of a set, it starts the set again with each label.
    let n = entries.len();
    let good_start = entries.first().is_some_and(usable);
    entries.drain(..if good_start { 0 } else { n.saturating_sub(1) });
    entries.retain(usable);
    let defined = good_start || n > 1 && entries.is_empty();
    let set = entries.into_iter().map(|(v, text)| (v as i32, text));
    file.label_sets.push((set.collect(), defined));
    Ok(())
}

fn read_extension(file: &mut SpssFile<'_>) -> Res<()> {
    let (subtype, size) = (file.bytes.i32()?, file.bytes.len()?);
    let n = file.bytes.len()?;
    let body = file.bytes.take(size.saturating_mul(n))?;
    let mut b = file.bytes;
    (b.data, b.pos) = (body, 0);
    // `KEY=value` items, separated by tabs.
    let items = body.split(|&c| c == b'\t').filter_map(|item| {
        let at = item.iter().position(|&c| c == b'=')?;
        Some((trimmed(&item[..at]), trimmed(&item[at + 1..])))
    });
    match subtype {
        3 => {
            b.take(16)?;
            if b.i32()? != 1 {
                return Err(unsupported("a floating-point format other than IEEE is"));
            }
            b.take(8)?;
            file.page = match b.i32()? {
                2 | 3 => CodePage::new(1252),
                code if code < 437 => return Err(damaged("unknown character code")),
                code => CodePage::new(code),
            };
        }
        4 => file.sysmis = b.cell().map(|raw| b.number(raw))?,
        13 => {
            for (key, name) in items.filter(|(_, name)| !name.is_empty()) {
                if let Some(var) = file.vars.iter_mut().find(|v| v.short == key) {
                    var.name = name.to_vec();
                }
            }
        }
        // Very long strings: all parts but the last are 255 bytes wide and stand for 252 bytes.
        14 => {
            for (key, width) in items {
                let width = String::from_utf8_lossy(width).parse().unwrap_or(0_usize);
                let n = width.div_ceil(252);
                let before = file.vars.iter().take_while(|v| v.short != key).count();
                let strings = file.vars[before..].iter().take_while(|v| v.width > 0);
                if n == 0 || strings.count() < n {
                    return Err(damaged("very long string"));
                }
                let rest = file.vars.drain(before + 1..before + n);
                let parts: Vec<_> = rest.flat_map(|v| v.parts).collect();
                file.vars[before].parts.extend(parts);
                file.vars[before].width = width;
            }
        }
        // Value labels of long strings: Stata defines empty sets.
        21 => {
            while b.pos < body.len() {
                long_string_var(&mut b, &mut file.vars)?;
                b.take(4)?;
                let labels = b.len()?;
                for _ in 0..labels.saturating_mul(2) {
                    let n = b.len()?;
                    b.take(n)?;
                }
                file.label_sets.push((BTreeMap::new(), labels > 1));
            }
        }
        22 => {
            while b.pos < body.len() {
                let var = long_string_var(&mut b, &mut file.vars)?;
                let n = b.take(1)?[0];
                let width = b.len()?;
                for _ in 0..n {
                    var.missing_text.push(trimmed(b.take(width)?).to_vec());
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// The variable named next in a record about long strings.
fn long_string_var<'v>(b: &mut Bytes<'_>, vars: &'v mut [SpssVar]) -> Res<&'v mut SpssVar> {
    let n = b.len()?;
    let name = trimmed(b.take(n)?);
    let var = vars.iter_mut().find(|v| v.name == name);
    var.ok_or_else(|| damaged("long string of an unknown variable"))
}

/// The zlib blocks of a `.zsav` file with their inflated sizes; `b` is at the 24-byte block header.
fn zlib_blocks(mut b: Bytes<'_>) -> Res<Vec<(&[u8], usize)>> {
    b.take(8)?;
    let mut next = b.pos + 16;
    b.pos = b.offset()?;
    b.take(20)?;
    let mut blocks = Vec::new();
    for _ in 0..b.len()? {
        b.take(8)?;
        let (at, size, packed) = (b.offset()?, b.len()?, b.len()?);
        // Blocks follow each other. One is 4 MB large in the files of SPSS.
        let block = b.data.get(at..at.saturating_add(packed));
        let block = block.filter(|_| at == next && size <= 1 << 26);
        blocks.push((block.ok_or_else(|| damaged("block directory"))?, size));
        next = at + packed;
    }
    Ok(blocks)
}

/// Inflate one zlib stream of known size. The deflate decoder of the kernel is inside the `zip`
/// crate, so the stream is read as the member of an archive. The checksum of the archive is never
/// reached; that of the stream is tested here.
fn inflate(zlib: &[u8], size: usize) -> Option<Vec<u8>> {
    let deflated = zlib.get(2..zlib.len().checked_sub(4)?)?;
    let start = u16::from_be_bytes([zlib[0], zlib[1]]);
    // Deflate with a window of at most 32 KB and without a preset dictionary.
    let known = start & 0x8f20 == 0x0800 && start.is_multiple_of(31);
    let packed = u32::try_from(deflated.len()).ok()?.to_le_bytes();
    let plain = u32::try_from(size).ok()?.to_le_bytes();
    // Version, flags, method 8, time, date, checksum, both sizes, lengths of name and extra field.
    let start = b"PK\x03\x04\x14\0\0\0\x08\0\0\0\x21\0\0\0\0\0";
    let header = [&start[..], &packed, &plain, b"\x01\0\0\0z"].concat();
    let mut archive = header.chain(deflated);
    let member = zip::read::read_zipfile_from_stream(&mut archive).ok()??;
    let mut out = Vec::new();
    member.take(size as u64).read_to_end(&mut out).ok()?;
    let (low, high) = out.iter().fold((1u32, 0u32), |(low, high), &byte| {
        let low = (low + u32::from(byte)) % 65521;
        (low, (high + low) % 65521)
    });
    let checksum = (high << 16 | low).to_be_bytes();
    (known && out.len() == size && zlib.ends_with(&checksum)).then_some(out)
}

/// Reads the 8-byte cells of the cases.
struct Cells<'a> {
    file: &'a SpssFile<'a>,
    /// The rest of the file or the current zlib block, and the position in it.
    data: (Cow<'a, [u8]>, usize),
    blocks: std::vec::IntoIter<(&'a [u8], usize)>,
    /// Bytecodes of the current group and the next one to use.
    codes: ([u8; 8], usize),
}

impl Cells<'_> {
    /// The next 8 bytes as they are stored, or `None` at the end of the data.
    fn stored(&mut self) -> Res<Option<[u8; 8]>> {
        let (data, at) = &mut self.data;
        while data.len() < *at + 8 {
            let Some((block, size)) = self.blocks.next() else {
                return Ok(None);
            };
            let plain = inflate(block, size).ok_or_else(|| damaged("compressed block"))?;
            (*data, *at) = ([&data[*at..], &plain].concat().into(), 0);
        }
        *at += 8;
        Ok(data[*at - 8..*at].try_into().ok())
    }

    /// The next cell, or `None` at the end of the data.
    fn next(&mut self) -> Res<Option<[u8; 8]>> {
        if self.file.compression == 0 {
            return self.stored();
        }
        let value = loop {
            if self.codes.1 == 8 {
                let Some(codes) = self.stored()? else {
                    return Ok(None);
                };
                self.codes = (codes, 0);
            }
            self.codes.1 += 1;
            match self.codes.0[self.codes.1 - 1] {
                0 => {}
                252 => return Ok(None),
                253 => return self.stored(),
                254 => return Ok(Some(*b"        ")),
                255 => break self.file.sysmis,
                code => break f64::from(code) - self.file.bias,
            }
        };
        Ok(Some(self.file.bytes.ordered(value.to_le_bytes())))
    }
}

/// The values of one variable.
enum Column {
    Numbers(PackedCol<PackedDouble>),
    /// All texts in a row and where each of them ends.
    Texts(Vec<u8>, Vec<usize>),
}

/// Columns of the same length, and that length.
type Table = (Vec<Column>, usize);

/// The variables in `wanted` for the cases in `keep`.
fn read_cases(file: &SpssFile, wanted: &[usize], keep: Option<&[bool]>) -> Res<Table> {
    let new_column = |&i: &usize| match file.vars[i].width {
        0 => Column::Numbers(PackedCol::new()),
        _ => Column::Texts(Vec::new(), Vec::new()),
    };
    let mut columns: Vec<Column> = wanted.iter().map(new_column).collect();
    let (data, blocks) = match file.compression {
        2 => (&[][..], zlib_blocks(file.bytes)?),
        _ => (&file.bytes.data[file.bytes.pos..], Vec::new()),
    };
    let mut cells = Cells {
        file,
        data: (data.into(), 0),
        blocks: blocks.into_iter(),
        codes: ([0; 8], 8),
    };
    let mut case = vec![0; file.elements.len() * 8];
    let mut text = Vec::new();
    let (mut read, mut kept) = (0, 0);
    'cases: while usize::try_from(file.n_cases).map_or(true, |n| read < n) {
        for to in case.chunks_exact_mut(8) {
            match cells.next()? {
                Some(cell) => to.copy_from_slice(&cell),
                None if file.n_cases < 0 => break 'cases,
                None => return Err(damaged("it ends too early")),
            }
        }
        read += 1;
        if keep.is_some_and(|keep| !keep[read - 1]) {
            continue;
        }
        kept += 1;
        for (&i, column) in wanted.iter().zip(&mut columns) {
            let var = &file.vars[i];
            match column {
                Column::Numbers(values) => {
                    let at = var.parts[0];
                    let raw = case[at..at + 8].try_into().expect("eight bytes");
                    values.push(to_stata(var, file.bytes.number(raw), file.sysmis));
                }
                Column::Texts(bytes, ends) => {
                    let raw = var.parts.iter().flat_map(|&p| case[p..].iter().take(255));
                    text.clear();
                    text.extend(raw.take(var.width));
                    if file.page.high.is_some() {
                        text.truncate(text.iter().position(|&c| c == 0).unwrap_or(var.width));
                    }
                    text.retain(|&c| c != 0);
                    text.truncate(trimmed(&text).len());
                    if var.missing_text.contains(&text) {
                        text.clear();
                    }
                    // Stata cuts text that has become too long for its field in UTF-8.
                    let limit = bytes.len() + field(var.width);
                    if file.page.number == 0 {
                        bytes.extend_from_slice(&text);
                    } else {
                        bytes.extend_from_slice(file.page.decode(&text)?.as_bytes());
                    }
                    bytes.truncate(limit);
                    ends.push(bytes.len());
                }
            }
        }
    }
    Ok((columns, kept))
}

/// Bytes that a string of the file gets in Stata.
fn field(width: usize) -> usize {
    width.next_multiple_of(if width > 255 { 1 } else { 8 })
}

/// A number of the file in Stata's units.
fn to_stata(var: &SpssVar, x: f64, sysmis: f64) -> PackedDouble {
    if x == sysmis || var.missing.iter().any(|&(lo, hi)| lo <= x && x <= hi) {
        return PackedDouble::MISSING_DOT;
    }
    let (kind, w, d) = var.format;
    let y = match kind {
        28..=30 if date_format(kind, w, d).is_none() => x,
        // SPSS counts seconds from 14 October 1582.
        20..=24 | 28..=30 | 38..=40 => x * 1000.0 - 11_903_760_000_000.0,
        25 => x * 1000.0,
        _ => x,
    };
    StataNum::from_f64(y).to_packed_double()
}

impl Column {
    /// The column in the smallest type that holds it, and the display format of a string.
    fn finish(self, file_width: usize) -> Res<(ColumnData, String)> {
        let (bytes, ends) = match self {
            Self::Numbers(values) => {
                let column = ColumnData::Double(values);
                let values: Vec<_> = (0..column.len()).map_while(|i| column.get_num(i)).collect();
                // Without observations Stata makes a `double`.
                let small = smallest_integer_type(&values).filter(|_| !values.is_empty());
                let column = small.map_or(Ok(column.clone()), |kind| cast_column(&column, kind));
                return Ok((column?, String::new()));
            }
            Self::Texts(bytes, ends) => (bytes, ends),
        };
        let starts = std::iter::once(&0).chain(&ends);
        let texts = starts.zip(&ends).map(|(&a, &b)| &bytes[a..b]);
        // Stata starts with the whole field and makes it narrower when no text needs it.
        let longest = texts.clone().map(<[u8]>::len).max();
        let (width, shown) = match longest.filter(|&n| n < field(file_width)) {
            Some(longest) => (longest.max(1), longest.max(9)),
            None => (field(file_width), file_width),
        };
        if width > 2045 {
            let text = |t: &[u8]| StrLValue::Text(String::from_utf8_lossy(t).into_owned());
            return Ok((ColumnData::StrL(texts.map(text).collect()), "%9s".into()));
        }
        let column = FixedStrColumn::from_bytes_iter(width as u16, texts);
        Ok((ColumnData::Str(column), format!("%{shown}s")))
    }
}

/// The Stata display format of an SPSS print format. Stata knows certain widths and decimals of
/// each type and shows all others with `%10.0g`.
fn display_format((kind, w, d): (u8, u8, u8)) -> Res<String> {
    let starts_3_or_9 = matches!(w.to_string().as_bytes()[0], b'3' | b'9');
    Ok(match (kind, w, d) {
        (5, ..) if d < w => format!("%{w}.{d}f"),
        (3, ..) if d < w => format!("%{w}.{d}fc"),
        (31 | 32, ..) if 0 < d && d < w => format!("%{w}.{d}f"),
        (17, ..) if 0 < d && d < w => format!("%{w}.{d}e"),
        (16, 1.., 0) => format!("%0{w}.0f"),
        (4, 7 | 9 | 11 | 15 | 19, 2) => format!("%{w}.2fc"),
        (4, 6 | 8 | 12 | 16, _) => format!("%{w}.0fc"),
        (4, 2 | 20..=29, _) => "%2.0fc".into(),
        (4, 3 | 4 | 30..=40, _) => "%3.0fc".into(),
        (33..=35, 8, 2) => "%12.2gc".into(),
        (36 | 37, 8, 2) => "%12.0gc".into(),
        (26 | 27, ..) if starts_3_or_9 => format!("%{}.0f", kind - 25),
        (1 | 2 | 6..=12 | 15, ..) => {
            return Err(unsupported(&format!("a number in print format {kind} is")));
        }
        _ => date_format(kind, w, d).unwrap_or("%10.0g").into(),
    })
}

fn date_format(kind: u8, w: u8, d: u8) -> Option<&'static str> {
    Some(match (kind, w) {
        (20 | 23 | 24 | 38 | 39, 9) => "%tcDD-Mon-YY",
        (20 | 23 | 24 | 38 | 39, 11) => "%tcDD-Mon-CCYY",
        (23, 8) => "%tcNN/DD/YY",
        (23, 10) => "%tcNN/DD/CCYY",
        (24, 5) => "%tcYYJJJ",
        (24, 7) => "%tcCCYYJJJ",
        (38, 8) => "%tcDD.NN.YY",
        (38, 10) => "%tcDD.NN.CCYY",
        (39, 8) => "%tcYY/NN/DD",
        (39, 10) => "%tcCCYY/NN/DD",
        (28, 6) => "%tcMon_YY",
        (28, 8) => "%tcMon_CCYY",
        (29, 6) => "%tcq_!Q_YY",
        (29, 8) => "%tcq_!Q_CCYY",
        (30, 8) => "%tcww_!W!K_YY",
        (30, 10) => "%tcww_!W!K_CCYY",
        (21 | 22 | 25 | 40, 5) => "%tcmm:SS",
        (21 | 22 | 25 | 40, 8) if d == 2 => "%tcmm:SS.ss",
        (21 | 22 | 25 | 40, 8) => "%tchH:MM:SS",
        (21 | 22 | 25 | 40, 11) if d == 2 => "%tchH:MM:SS.ss",
        (22, 16) => "%tcCCYY-NN-DD_HH:MM",
        (22, 17) => "%tcdd-Mon-CCYY_HH:MM",
        (22, 19) => "%tcCCYY-NN-DD_HH:MM:SS",
        (22, 20) => "%tcdd-Mon-CCYY_HH:MM:SS",
        (22, 22) if d == 2 => "%tcCCYY-NN-DD_HH:MM:SS.ss",
        (22, 23) if d == 2 => "%tcdd-Mon-CCYY_HH:MM:SS.ss",
        (25, 9) => "%tcjjj_HH:MM",
        (25, 12) => "%tcjjj_HH:MM:SS",
        (25, 15) if d == 2 => "%tcjjj_HH:MM:SS.ss",
        _ => return None,
    })
}

#[derive(Default)]
struct Options {
    clear: bool,
    zsav: bool,
    /// First letter of the word in `case()`.
    case: Option<char>,
    encoding: Option<String>,
}

fn read_options(raw: &str) -> Res<Options> {
    const CASES: [&str; 3] = ["lower", "upper", "preserve"];
    let mut out = Options::default();
    let mut seen = HashSet::new();
    for opt in parse_options(raw)? {
        let name = match opt.name.as_str() {
            short if short.len() >= 3 && "encoding".starts_with(short) => "encoding",
            name => name,
        };
        let arg = opt.arg.as_deref().map(unquote_stata_string).transpose()?;
        let first = seen.insert(name.to_string());
        match (name, arg.as_deref().map(str::trim)) {
            _ if !first => return Err(SessionError::syntax(format!("option {name} repeated"))),
            ("clear", None) => out.clear = true,
            ("zsav", None) => out.zsav = true,
            ("case" | "encoding", Some("")) => {}
            ("case", Some(word)) if CASES.iter().any(|c| c.starts_with(word)) => {
                out.case = word.chars().next();
            }
            ("encoding", Some(page)) => out.encoding = Some(page.to_string()),
            _ => return Err(SessionError::syntax(format!("option {name} not allowed"))),
        }
    }
    Ok(out)
}

/// The text before the word `using` and the text after it.
fn split_using(main: &str) -> Option<(&str, &str)> {
    main.match_indices("using").find_map(|(at, word)| {
        let (before, after) = (&main[..at], &main[at + word.len()..]);
        let alone = before.is_empty() || before.ends_with(char::is_whitespace);
        let ends = after.is_empty() || after.starts_with(|c: char| c.is_whitespace() || c == '"');
        let quoted = before.matches('"').count() % 2 == 1;
        (alone && ends && !quoted).then_some((before, after))
    })
}

/// Whether a condition looks at the position of an observation. Stata tests such a condition
/// case by case on the observations kept so far.
fn uses_position(condition: &str) -> bool {
    let outside: String = condition.split('"').step_by(2).collect();
    let mut words = outside.split(|c: char| !c.is_alphanumeric() && c != '_');
    let mut after_sum = outside.split("sum").skip(1);
    outside.contains('[')
        || words.any(|w| matches!(w, "_n" | "_N"))
        || after_sum.any(|rest| rest.trim_start().starts_with('('))
}

/// `import spss [namelist] [if] [in] using filename [, options]` and `import spss filename`.
pub fn exec_import_spss(session: &mut StataSession, rest: &str) -> Res<()> {
    let (main, raw_options) = split_options(rest);
    let options = read_options(raw_options)?;
    let with_using = split_using(main);
    let (head, file) = with_using.unwrap_or(("", main));
    let raw_path = match split_quoted_tokens(file)?.as_slice() {
        [one] => unquote_stata_string(one)?,
        [] if with_using.is_some() => return Err(SessionError::runtime(601, "file not found")),
        [_, ..] if with_using.is_some() => return Err(SessionError::syntax("invalid syntax")),
        _ => String::new(),
    };
    if raw_path.is_empty() {
        return Err(SessionError::runtime(100, "using required"));
    }
    let (names, condition, range) = extract_if_in(head)?;
    let extension = if options.zsav { ".zsav" } else { ".sav" };
    let path = session.resolve_read_path(resolve_classic_default_ext(&raw_path, extension).0)?;
    let shown = path.display();
    if !session.fs_exists(&path) || session.fs_is_dir(&path) {
        let error = format!("file {shown} not found");
        return Err(SessionError::runtime(601, error));
    }
    let memory = session.dataset();
    let empty = memory.n_vars() == 0 && memory.n_obs() == 0 && memory.value_labels().is_empty();
    if !options.clear && !empty {
        return Err(SessionError::runtime(4, "no; data in memory would be lost"));
    }
    // From here on a failure leaves no data in memory.
    session.set_dataset(StataDataset::new());
    let cannot = |e| SessionError::runtime(603, format!("file {shown} could not be opened: {e}"));
    let data = session.fs_read_bytes(&path).map_err(cannot)?;
    let result = load(session, &data, options, &names, condition.as_deref(), range);
    session.set_dataset(StataDataset::new());
    let dataset = result?;
    let (k, n) = (dataset.n_vars(), dataset.n_obs());
    session.set_dataset(dataset);
    let results = session.r_returns_mut();
    results.clear();
    results.set_scalar("N", StataScalar::from_f64(n as f64));
    results.set_scalar("k", StataScalar::from_f64(k as f64));
    session.write_output_line(&format!("({k} vars, {n} obs)"));
    Ok(())
}

fn load(
    session: &mut StataSession,
    data: &[u8],
    options: Options,
    names: &str,
    condition: Option<&str>,
    range: Option<InRange>,
) -> Res<StataDataset> {
    let mut file = read_dictionary(data)?;
    if let Some(encoding) = options.encoding {
        file.page = CodePage::named(&encoding)?;
    }
    // Names count as written in the file. Stata has no ranges here (`a-c` is `a c`) and skips
    // names that the file does not have, unless none is left.
    let asked = names.split(|c: char| c.is_whitespace() || matches!(c, '-' | '(' | ')'));
    let asked: HashSet<&str> = asked.filter(|w| !w.is_empty()).collect();
    let (mut wanted, mut file_names) = (Vec::new(), Vec::new());
    for (i, var) in file.vars.iter().enumerate() {
        let name = file.page.decode(&var.name)?;
        if asked.is_empty() || asked.contains(name.as_str()) {
            wanted.push(i);
            file_names.push(name);
        }
    }
    if wanted.is_empty() {
        return Err(SessionError::runtime(111, "no variables found"));
    }
    if file.n_cases < 0 && file.compression == 0 {
        // Stata loads no observations from such a file.
        return Err(unsupported("an uncompressed file without a case count is"));
    }
    let stata_names = stata_names(&file_names);
    let (mut columns, mut n) = read_cases(&file, &wanted, None)?;
    if condition.is_some() || range.is_some() {
        if condition.is_some_and(uses_position) {
            return Err(unsupported("if with _n, _N, sum() or subscripts is"));
        }
        let mut bounds = range.iter().flat_map(|r| [r.start, r.end]);
        if bounds.any(|bound| matches!(bound, InBound::Index(..=0))) {
            return Err(SessionError::syntax("observation numbers out of range"));
        }
        let mut all = StataDataset::with_obs(n);
        for ((&i, name), column) in wanted.iter().zip(&stata_names).zip(columns) {
            let (data, _) = column.finish(file.vars[i].width)?;
            all.add_variable(StataVariable::new(name.clone(), data))?;
        }
        session.set_dataset(all);
        let keep = eval_row_mask(session, condition, range.as_ref())?;
        (columns, n) = read_cases(&file, &wanted, Some(&keep))?;
    }

    let mut out = StataDataset::with_obs(n);
    for (((&i, file_name), stata_name), column) in
        (wanted.iter().zip(&file_names).zip(&stata_names)).zip(columns)
    {
        let var = &file.vars[i];
        let name = match options.case {
            Some('l') => stata_name.to_ascii_lowercase(),
            Some('u') => stata_name.to_ascii_uppercase(),
            _ => stata_name.clone(),
        };
        let reserved = options.case == Some('l') && is_reserved_stata_name(&name);
        if reserved || out.variable_index(&name).is_some() {
            return Err(SessionError::syntax(format!("invalid new name {name}")));
        }
        if stata_name != file_name {
            out.set_characteristic(name.clone(), "spss_variable_name", file_name.clone());
        }
        let label = file.page.decode(&var.label)?;
        let short: String = label.chars().take(80).collect();
        if short != label {
            out.set_characteristic(name.clone(), "spss_variable_label", label);
        }
        let (data, mut format) = column.finish(var.width)?;
        if var.width == 0 {
            format = display_format(var.format)?;
        }
        let label = (!short.is_empty()).then_some(short);
        let set = var.label_set.map(|set| format!("labels{set}"));
        out.add_variable(StataVariable::with_metadata(name, label, format, set, data))?;
    }
    for (i, (set, defined)) in file.label_sets.iter().enumerate() {
        if *defined || i + 1 == file.label_sets.len() {
            let text = |(&code, text): (&i32, &Vec<u8>)| Ok((code, file.page.decode(text)?));
            let texts = set.iter().map(text).collect::<Res<_>>()?;
            out.define_value_label(format!("labels{i}"), texts);
        }
    }
    let file_label = file.page.decode(file.file_label)?;
    out.set_dataset_label((!file_label.is_empty()).then_some(file_label));
    for (i, line) in file.documents.iter().enumerate() {
        out.set_characteristic("_dta", "note0", (i + 1).to_string());
        out.set_characteristic("_dta", format!("note{}", i + 1), file.page.decode(line)?);
    }
    Ok(out)
}

/// Stata names for the names of the file: `_v1`, `_v2`, ... stand for those that Stata cannot use.
fn stata_names(file_names: &[String]) -> Vec<String> {
    let mut taken = HashSet::new();
    let mut n = 0;
    let stata_name = |file_name: &String| {
        // Stata lets `_cons` and `str8` through here.
        let reserved = is_reserved_stata_name(file_name)
            && file_name != "_cons"
            && (file_name == "strL" || !file_name.starts_with("str"));
        let mut name = file_name.clone();
        // All characters outside ASCII are good for Stata.
        let ascii = name.replace(|c: char| !c.is_ascii(), "a");
        if reserved || !is_valid_stata_name_syntax(&ascii) {
            name.clear();
        }
        while name.is_empty() || !taken.insert(name.clone()) {
            n += 1;
            name = format!("_v{n}");
        }
        name
    };
    file_names.iter().map(stata_name).collect()
}
