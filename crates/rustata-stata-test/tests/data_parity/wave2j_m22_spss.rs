//! `import spss` against StataNow 19.5. All input files are made up and built here.

use rustata_kernel::StataSession;
use rustata_stata_test::{
    DiffCase, GoldenStore, run_case_from_env, run_workflow_from_env, scalar_key,
};

/// A made-up SPSS file. A line of `vars` is `name|long name|type.width.decimals|string width|
/// count and missing values|code text;code text|label`; a line of `rows` has one cell for each
/// variable, separated by commas, and `.` for a missing number. `kind` is the compression (0 none,
/// 1 bytecode, 2 zlib blocks), whether the file is big-endian, and the character code.
fn sav(vars: &str, rows: &[u8], (compression, big, page): (i32, bool, i32)) -> Vec<u8> {
    let bytes = |raw: &[u8]| -> Vec<u8> {
        let mut raw = raw.to_vec();
        if big {
            raw.reverse();
        }
        raw
    };
    let ints = |all: &[i32]| -> Vec<u8> {
        let one = |v: &i32| bytes(&v.to_le_bytes());
        all.iter().flat_map(one).collect()
    };
    let number = |v: f64| bytes(&v.to_le_bytes());
    let parsed = |v: &str| number(v.parse().unwrap_or(-f64::MAX));
    let position = |v: usize| bytes(&(v as u64).to_le_bytes());
    let (mut dict, mut sets, mut widths) = (vec![], vec![], vec![]);
    let (mut long, mut very_long, mut elements) = (String::new(), String::new(), 0);
    for line in vars.lines() {
        let f: Vec<&str> = line.split('|').collect();
        let digits = f[2].split('.').map(|n| n.parse::<i32>().unwrap());
        let print = digits.fold(0, |all, n| all * 256 + n);
        let labels: Vec<_> = f[5].split(';').filter_map(|l| l.split_once(' ')).collect();
        if !labels.is_empty() {
            sets.extend(ints(&[3, labels.len() as i32]));
            for (code, label) in labels {
                sets.extend(parsed(code));
                sets.push(label.len() as u8);
                sets.extend(format!("{label:<w$}", w = label.len() | 7).bytes());
            }
            sets.extend(ints(&[4, 1, elements + 1]));
        }
        let width: usize = f[3].parse().unwrap();
        // All parts of a very long string but the last hold 255 bytes and count for 252.
        let last = usize::from(width > 255) * (width.max(1).div_ceil(252) - 1);
        for i in 0..=last {
            let part = if i < last { 255 } else { width - 252 * last };
            let (missing, label) = if i == 0 { (f[4], f[6]) } else { ("0", "") };
            let mut missing = missing.split(' ');
            let n_missing = missing.next().unwrap().parse().unwrap();
            dict.extend(ints(&[2, part as i32, 1, n_missing, print, print]));
            dict.extend(format!("{:<8}", f[0].to_string() + &"x".repeat(i)).bytes());
            dict.extend(ints(&[label.len() as i32]));
            dict.extend(format!("{label:<w$}", w = label.len().next_multiple_of(4)).bytes());
            dict.extend(missing.flat_map(parsed));
            for _ in 1..part.div_ceil(8) {
                dict.extend(ints(&[2, -1, 0, 0, 0, 0, 0x2020_2020, 0x2020_2020]));
            }
            elements += part.div_ceil(8).max(1) as i32;
        }
        if last > 0 {
            very_long += &format!("{}={width:05}\0\t", f[0]);
        }
        long += &format!("{}={}\t", f[0], if f[1].is_empty() { f[0] } else { f[1] });
        widths.push(width);
    }
    long.pop();
    dict.extend(sets);
    dict.extend(ints(&[6, 3]));
    dict.extend(format!("{:<160}{:<80}", "first line", "third").bytes());
    let order = 2 - i32::from(big);
    dict.extend(ints(&[7, 3, 4, 8, 20, 0, 0, 720, 1, 1, order, page]));
    let extra = [(13, &long), (14, &very_long)];
    for (record, body) in extra.into_iter().filter(|(_, body)| !body.is_empty()) {
        dict.extend(ints(&[7, record, 1, body.len() as i32]));
        dict.extend(body.bytes());
    }
    dict.extend(ints(&[999, 0]));

    let mut cells: Vec<Vec<u8>> = vec![];
    let lines = rows.split(|&b| b == b'\n');
    let lines: Vec<_> = lines.filter(|row| !row.is_empty()).collect();
    for row in &lines {
        for (cell, &width) in row.split(|&b| b == b',').zip(&widths) {
            if width == 0 {
                cells.push(parsed(std::str::from_utf8(cell).unwrap()));
                continue;
            }
            let mut text = cell.to_vec();
            text.resize(width, b' ');
            for part in text.chunks(255) {
                let mut part = part.to_vec();
                part.resize(part.len().next_multiple_of(8), b' ');
                cells.extend(part.chunks(8).map(<[u8]>::to_vec));
            }
        }
    }
    let small = |cell: &Vec<u8>| (1..=251).find(|&b| *cell == number(f64::from(b) - 100.0));
    let code = |cell: &Vec<u8>| match cell {
        c if *c == [b' '; 8] => 254,
        c if *c == number(-f64::MAX) => 255,
        c => small(c).unwrap_or(253),
    };
    let mut data = cells.concat();
    if compression > 0 {
        data.clear();
        for group in cells.chunks(8) {
            let mut codes: Vec<u8> = group.iter().map(code).collect();
            codes.resize(8, 0);
            data.extend(codes);
            data.extend(group.iter().filter(|c| code(c) == 253).flatten());
        }
    }
    let magic = if compression == 2 { "$FL3" } else { "$FL2" };
    let mut out = format!("{magic}{:<60}", "@(#) SPSS DATA FILE made-up").into_bytes();
    out.extend(ints(&[2, elements, compression, 0, lines.len() as i32]));
    out.extend(number(100.0));
    out.extend(format!("01 Jan 2012:34:56{:<64}\0\0\0", "Made-up survey").bytes());
    out.extend(dict);
    if compression < 2 {
        out.extend(data);
        return out;
    }
    // One zlib block that holds the data as they are, between its header and its directory.
    let (a, b) = data.iter().fold((1, 0), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65521;
        (a, (b + a) % 65521)
    });
    let n = (data.len() as u16).to_le_bytes();
    let mut block = vec![0x78, 1, 1, n[0], n[1], !n[0], !n[1]];
    block.extend(data);
    block.extend((b << 16 | a).to_be_bytes());
    let (start, size) = (out.len(), block.len());
    out.extend([start, start + 24 + size, 48].map(position).concat());
    out.extend(block);
    out.extend([usize::MAX - 99, 0].map(position).concat());
    out.extend(ints(&[0x3F_F000, 1]));
    out.extend([start, start + 24].map(position).concat());
    out.extend(ints(&[size as i32 - 11, size as i32]));
    out
}

/// Numbers of every storage type, dates, missing values, strings and labels.
fn survey(compression: i32, big_endian: bool) -> Vec<u8> {
    let vars = "\
ID|RespondentID|5.4.0|0|0||Number of the person
Q1||5.8.2|0|2 98 99|1 yes ;2 ;98 refused;1.5 half|
INCOME||5.8.2|0|-2 1000 2000||
BIG|Long|3.12.0|0|-3 -1e300 0 7|2147483620 top;3e9 over|
CITY||1.12.0|12|0||
BORN||20.11.0|0|1 11903760000||
ALLMISS||5.8.2|0|0|0.5 no code|";
    let rows = b"1,1,999.75,2147483620,Oslo,13166064000.5,.
2,99,1000,-5,,11903760000,.
-300,.,2000,7,New York  ab,.,.
4,100,1e9,1,  x,0,.";
    sav(vars, rows, (compression, big_endian, 65001))
}

/// Compare the data after `import spss` with each line of `imports` in both engines.
fn check(id: &str, imports: &str, files: &[(&str, Vec<u8>)]) {
    let step = |line| format!("import spss {line}\n* @OBSERVE\n");
    let script: String = imports.lines().map(step).collect();
    let mut case = DiffCase::new(format!("wave2j_m22_spss_{id}"), script)
        .multi_checkpoint(true)
        .compare_dataset(true)
        .require_scalars([scalar_key::r("N"), scalar_key::r("k")]);
    for (name, bytes) in files {
        case = case.with_input_file(*name, bytes.clone());
    }
    run_workflow_from_env(&case, &GoldenStore::workspace_default()).unwrap();
}

#[test]
fn all_kinds_of_files() {
    let files = [
        ("plain.sav", survey(0, false)),
        ("packed.sav", survey(1, false)),
        ("blocks.zsav", survey(2, false)),
        ("big.sav", survey(1, true)),
    ];
    let imports = "using plain.sav\npacked, clear\nusing blocks, clear zsav\nusing big.sav, clear";
    check("file_kinds", imports, &files);
}

#[test]
fn display_formats() {
    let formats = "5 8.0 1.0 40.16 2.2;3 9.0 12.2 2.2;4 7.2 8.0 2.0 25.3 3.0 33.1 9.0 5.0;16 4.0 4.1;\
        17 8.2 8.0;20 9.0 11.0 10.0;21 5.0 8.0 8.2 11.2 11.0;22 16.0 17.0 19.0 20.0 22.2 23.2 23.0;\
        23 8.0 10.0 12.0;24 5.0 7.0 6.0;25 9.0 12.0 15.2 15.0;26 3.0 9.0 5.0;27 3.0 9.0 5.0;\
        28 6.0 8.0 7.0;29 6.0 8.0 7.0;30 8.0 10.0 9.0;31 8.2 8.0;32 8.2 8.0;33 8.2 9.2;36 8.2 8.0;\
        38 8.0 10.0 12.0;39 8.0 10.0 12.0";
    let (mut vars, mut row) = (String::new(), String::new());
    for (i, line) in formats.split(';').enumerate() {
        let (kind, shapes) = line.split_once(' ').unwrap();
        for (j, shape) in shapes.split(' ').enumerate() {
            vars += &format!("V{i}_{j}||{kind}.{shape}|0|0||\n");
            row += "13166064061.25,";
        }
    }
    let file = sav(&vars, row.as_bytes(), (0, false, 65001));
    check("formats", "using fmt.sav", &[("fmt.sav", file)]);
}

#[test]
fn names_namelist_case_and_qualifiers() {
    let vars = "\
V1|Age_Years|5.8.0|0|0||A label of more than eighty characters, whose full text Stata keeps in a characteristic
V2|in|5.8.0|0|0||
V3|a.b|5.8.0|0|0||
V4|_cons|5.8.0|0|0||
V5|ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567|5.8.0|0|0||
V6|Region|1.20.0|20|0||";
    let rows = b"1,2,3,4,5,North Carolina\n11,12,13,14,15,North Dakota\n\
        21,22,23,24,25,North Carolina\n31,32,33,34,35,c";
    let imports = r#"using names7.sav
Region Age_Years if Region != "North Carolina" in 1/3 using "names7.sav", case(lower) clear
Age_Years-a.b in 4 using names7, clear case(u)
Region if Region == "North Ca" using names7, clear case(preserve)"#;
    let file = sav(vars, rows, (1, false, 65001));
    check("names", imports, &[("names7.sav", file)]);
}

#[test]
fn long_strings_and_encodings() {
    let vars = "SHORT||1.8.0|8|0||\nLONG||1.255.0|600|0||\nLAST||1.255.0|255|0||";
    let long: Vec<u8> = (0..600).map(|i| b'a' + (i % 23) as u8).collect();
    let rows = [b"caf\xe9 \x80,", &long[..], b",\xb3\xf3d\x9f\nx\0y,,"].concat();
    let files = [
        ("w1252.sav", sav(vars, &rows, (1, false, 2))),
        ("w1250.sav", sav(vars, &rows, (1, false, 1250))),
        ("utf8.sav", sav(vars, &rows, (1, false, 65001))),
        ("norows.sav", sav(vars, b"", (1, false, 65001))),
    ];
    let imports = r#"using w1252.sav
using w1250.sav, clear
using utf8.sav, clear
using utf8.sav, clear encoding("ISO-8859-1")
using norows.sav, clear"#;
    check("text", imports, &files);
}

/// Return code, observations and variables after each command with data in memory.
#[test]
fn return_codes_and_data_in_memory() {
    let commands = "using q7.sav;using nofile.sav, clear;using bad.sav, clear foo;\
        in 1/9 using q7.sav, clear;using short.sav, clear;using bad.sav, clear;\
        using head.zsav, clear;\
        nosuch using q7.sav, clear;if nosuch > 1 using q7.sav, clear;\
        RespondentID if Q1 > 1 using q7.sav, clear;in 0/2 using q7.sav, clear;\
        using q7.sav, clear describe;using q7.sav, clear allstring;using q7.sav, clear clear;\
        using q7.sav, clear case(foo);using q7.sav, clear case(l);\
        using q7.sav, clear encoding(nosuch);using q7.sav, clear encoding();using;\"\";\
        using q7.sav if Q1 > 1, clear;using q7 sav, clear";
    let step = |command| {
        format!(
            "clear\nquietly set obs 2\ngenerate z = 1\ncapture import spss {command}\n\
             matrix codes = nullmat(codes) \\ (_rc, _N, c(k))\n"
        )
    };
    let script = "clear all\n".to_string() + &commands.split(';').map(step).collect::<String>();
    let good = survey(1, false);
    // The first byte of the zlib block.
    let mut head = survey(2, false);
    let at = head.windows(3).rposition(|w| w == [0x78, 1, 1]);
    head[at.unwrap()] = 0;
    let case = DiffCase::new("wave2j_m22_spss_codes", script)
        .require_matrices(["codes"])
        .with_input_file("short.sav", good[..good.len() - 8].to_vec())
        .with_input_file("q7.sav", good)
        .with_input_file("head.zsav", head)
        .with_input_file("bad.sav", vec![b'x'; 400]);
    run_case_from_env(&case, &GoldenStore::workspace_default()).unwrap();
}

/// What Rustata does not cover stops with `r(199)` and leaves no data. A block that is listed
/// again (Stata reads garbage) is `r(692)`: many of them would fill the memory.
#[test]
fn uncovered_files_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut no_count = survey(0, false);
    no_count[80..84].fill(0xff);
    let mut twice = survey(2, false);
    let n = twice.len();
    twice[n - 28] = 2;
    twice.extend_from_within(n - 24..);
    for (rc, qualifier, file) in [
        (692, "", twice),
        (199, "", sav("S||1.8.0|8|0||", b"\xb0\xa1", (0, false, 949))),
        (199, "", sav("X||12.8.0|0|0||", b"1", (0, false, 65001))),
        (199, "", no_count),
        (199, "if _N > 1", survey(0, false)),
    ] {
        std::fs::write(dir.path().join("w.sav"), file).unwrap();
        let mut session = StataSession::new(dir.path());
        let command = format!("import spss {qualifier} using w.sav");
        let error = session.run_script(&command).unwrap_err();
        let outcome = (error.rc(), session.dataset().n_vars());
        assert_eq!(outcome, (rc, 0), "{error}");
    }
}
