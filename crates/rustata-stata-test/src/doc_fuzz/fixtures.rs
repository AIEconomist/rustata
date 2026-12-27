//! Reusable deterministic Stata data fixtures and inline file assets for batched Tier-2 fuzzing.
//!
//! Batches build each referenced fixture ONCE into a stage-local `.dta` file and reload it per case
//! via `quietly use`, while standalone minimal repros inline the exact builder script so every
//! failure reproduces with zero external files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Canonical shared fixtures used across the 7 Tier-2 suites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureId {
    /// 60-obs panel with `y`, `x1`, `x2`, `x_endog`, `z1`, `z2`, `firm`, `year`, `sector`,
    /// `grp` (1..5), `t`, `fw`, `aw`, `pw`, `iw`, `off_v`, `expo`, `y_bin`, `y_pois`, `y_cat`.
    PanelBase,
    /// 160-obs 2-way cluster panel (`10 firms x 8 years x 2 reps`) for strictly PD 2-way VCEs.
    PanelTwoWay,
    /// 48-obs panel engineered with high within-cell correlation so 2-way cluster VCE triggers
    /// negative eigenvalues (`psd0`/`psda`) cleanly.
    PanelPsdStress,
    /// 60-obs survival dataset with multi-record subjects, ties, strata, weights, offset, enter/exit.
    SurvivalBase,
    /// 40-obs smooth/density dataset with ties, missing values, weights, groups, and controls.
    SmoothBase,
    /// 36-obs data-wrangling dataset with numeric/string keys, extended missings, and Unicode strings.
    DataBase,
    /// 48-obs multivariate dataset (`v1`..`v5`, `grp`, `fw`, `aw`) for `alpha`, `factor`, `rotate`.
    MultivariateBase,
    /// 40-obs balanced panel (`id`, `t`, `y`, `x1`, `x2`) with `tsset`/`xtset` for `rolling`/`newey`.
    TimeSeriesBase,
    /// Empty / inline-constructed fixture (small N, reshape, custom standalone cases).
    Empty,
}

impl FixtureId {
    /// Stage-local filename when materialized inside a batch stage.
    #[must_use]
    pub const fn stage_dta_name(self) -> Option<&'static str> {
        match self {
            Self::PanelBase => Some("__fz_fix_panel_base.dta"),
            Self::PanelTwoWay => Some("__fz_fix_panel_twoway.dta"),
            Self::PanelPsdStress => Some("__fz_fix_panel_psd.dta"),
            Self::SurvivalBase => Some("__fz_fix_survival.dta"),
            Self::SmoothBase => Some("__fz_fix_smooth.dta"),
            Self::DataBase => Some("__fz_fix_data.dta"),
            Self::MultivariateBase => Some("__fz_fix_mv.dta"),
            Self::TimeSeriesBase => Some("__fz_fix_ts.dta"),
            Self::Empty => None,
        }
    }

    /// Pure Stata setup script building this fixture from `clear`.
    #[must_use]
    pub const fn builder_script(self) -> &'static str {
        match self {
            Self::PanelBase => PANEL_BASE_SCRIPT,
            Self::PanelTwoWay => PANEL_TWOWAY_SCRIPT,
            Self::PanelPsdStress => PANEL_PSD_SCRIPT,
            Self::SurvivalBase => SURVIVAL_BASE_SCRIPT,
            Self::SmoothBase => SMOOTH_BASE_SCRIPT,
            Self::DataBase => DATA_BASE_SCRIPT,
            Self::MultivariateBase => MULTIVARIATE_BASE_SCRIPT,
            Self::TimeSeriesBase => TIMESERIES_BASE_SCRIPT,
            Self::Empty => "clear\n",
        }
    }
}

const PANEL_BASE_SCRIPT: &str = r#"clear
set obs 60
gen int id = _n
gen byte firm = mod(_n - 1, 6) + 1
gen byte year = mod(floor((_n - 1) / 6), 5) + 1
gen byte sector = mod(firm - 1, 3) + 1
gen byte region = mod(firm + year, 4) + 1
gen byte grp = mod(_n - 1, 5) + 1
gen double t = year - 3.0
gen double x1 = mod(7 * _n, 11) * 0.4 + 0.3 * year + 0.05 * _n
gen double x2 = mod(5 * _n, 13) * 0.3 - 0.2 * firm + 0.1 * mod(_n * _n, 7)
gen double z1 = mod(3 * _n, 13) * 0.5 + 0.4 * firm + 0.1 * mod(_n * _n, 11)
gen double z2 = mod(11 * _n, 17) * 0.35 - 0.25 * year + 0.15 * mod(2 * _n, 9)
gen double x_endog = 0.7 * z1 + 0.45 * z2 + 0.25 * x1 - 0.15 * x2 + 0.2 * mod(_n, 4)
gen double y = 1.5 + 1.8 * x_endog - 0.75 * x1 + 0.4 * x2 + 0.5 * firm - 0.3 * year + 0.6 * (grp == 2) - 0.4 * (grp == 4) + 0.25 * mod(13 * _n, 9)
gen byte y_bin = (0.3 * x1 - 0.4 * x2 + 0.5 * (grp == 2) - 0.6 + 0.3 * mod(_n, 5) > 0.5)
gen int y_pois = floor(exp(0.3 + 0.2 * x1 - 0.15 * x2 + 0.1 * firm + 0.05 * mod(_n, 4)))
replace y_pois = 0 if mod(_n, 11) == 0
gen byte y_cat = cond(x1 + 0.5 * x2 < 2.0, 1, cond(x1 - 0.3 * x2 < 3.5, 2, 3))
gen int fw = mod(_n, 3) + 1
gen double aw = 1.0 + 0.25 * mod(_n, 4)
gen double pw = 1.2 + 0.3 * mod(_n, 5)
gen double iw = 0.8 + 0.2 * mod(_n, 3)
gen double off_v = 0.15 * mod(_n, 4) - 0.2
gen double expo = 1.0 + 0.5 * mod(_n, 4)
gen double firm_copy = firm
gen double year_copy = year
"#;

const PANEL_TWOWAY_SCRIPT: &str = r#"clear
set obs 160
gen int id = _n
gen byte firm = mod(_n - 1, 10) + 1
gen byte year = mod(floor((_n - 1) / 10), 8) + 1
gen byte rep = floor((_n - 1) / 80) + 1
gen byte sector = mod(firm - 1, 3) + 1
gen byte grp = mod(_n - 1, 5) + 1
gen double t = year - 4.5
gen double x1 = mod(7 * _n, 13) * 0.35 + 0.3 * rep + 0.15 * year + 0.07 * mod(_n * _n, 17)
gen double x2 = mod(11 * _n, 17) * 0.25 - 0.2 * rep + 0.12 * firm + 0.09 * mod(_n * _n + _n, 13)
gen double z1 = mod(3 * _n, 17) * 0.4 + 0.4 * rep - 0.2 * firm + 0.11 * mod(_n * _n + 3 * _n, 19)
gen double z2 = mod(5 * _n, 19) * 0.35 - 0.25 * rep + 0.1 * year + 0.13 * mod(2 * _n * _n + 5, 23)
gen double x_endog = 0.6 * z1 + 0.5 * z2 + 0.15 * x1 - 0.1 * x2 + 0.35 * mod(11 * _n, 7) + 0.2 * mod(_n * _n, 11)
gen double y = 1.2 + 1.9 * x_endog - 0.7 * x1 + 0.3 * x2 + 0.6 * firm - 0.4 * year + 0.5 * (grp == 3) + 0.3 * rep + 0.4 * mod(3 * _n * _n + _n, 29)
gen int y_pois = floor(exp(0.2 + 0.15 * x1 - 0.1 * x2 + 0.08 * firm + 0.06 * rep))
replace y_pois = 0 if mod(_n, 13) == 0
gen int fw = mod(_n, 3) + 1
gen double aw = 1.0 + 0.2 * mod(_n, 5)
gen double pw = 1.1 + 0.25 * mod(_n, 4)
gen double iw = 0.9 + 0.15 * mod(_n, 3)
gen double firm_copy = firm
gen double year_copy = year
"#;

const PANEL_PSD_SCRIPT: &str = r#"clear
set obs 48
gen int id = _n
gen byte firm = mod(_n - 1, 4) + 1
gen byte year = mod(floor((_n - 1) / 4), 4) + 1
gen byte rep = floor((_n - 1) / 16) + 1
gen byte grp = mod(_n - 1, 3) + 1
gen double x1 = 0.8 * firm - 0.7 * year + 0.05 * rep + 0.02 * mod(_n * 7, 11)
gen double x2 = -0.6 * firm + 0.9 * year + 0.04 * mod(_n * 5, 13)
gen double z1 = 0.5 * firm + 0.4 * year + 0.3 * rep + 0.15 * mod(_n * 3, 7)
gen double z2 = -0.4 * firm + 0.6 * year - 0.25 * rep + 0.2 * mod(_n * 11, 9)
gen double x_endog = 0.65 * z1 + 0.55 * z2 + 0.2 * x1 + 0.1 * mod(_n, 5)
gen double err_cell = 2.0 * (firm == year) - 1.0 * (firm != year) + 0.05 * rep
gen double y = 1.0 + 1.5 * x_endog - 0.5 * x1 + 0.3 * x2 + err_cell + 0.1 * mod(_n * 13, 7)
gen int fw = mod(_n, 3) + 1
gen double aw = 1.0 + 0.25 * mod(_n, 4)
gen double pw = 1.0 + 0.3 * mod(_n, 3)
gen double iw = 1.0 + 0.2 * mod(_n, 3)
"#;

const SURVIVAL_BASE_SCRIPT: &str = r#"clear
set obs 60
gen int nr = _n
gen int patient = ceil(_n / 2)
gen byte rec = mod(_n - 1, 2) + 1
gen double t0 = cond(rec == 1, 0, 2 + mod(patient, 3))
gen double t = t0 + 1.5 + mod(patient * 3 + rec, 5)
* Introduce deliberate tied failure times across subjects.
replace t = 4.0 if mod(patient, 5) == 0 & rec == 2
gen byte died = (mod(patient + rec, 3) != 0)
replace died = 0 if rec == 1 & mod(patient, 2) == 0
gen double x1 = mod(patient * 7, 11) * 0.25 - 1.0 + 0.1 * rec
gen double x2 = mod(patient * 5, 9) * 0.2 - 0.5
gen byte grp = mod(patient - 1, 3) + 1
gen byte s1 = mod(patient - 1, 2) + 1
gen byte s2 = mod(patient - 1, 3) + 1
gen byte cl = mod(patient - 1, 6) + 1
gen double off_v = 0.1 * mod(patient, 4) - 0.15
gen double t_ent = cond(mod(patient, 4) == 0, 0.5, 0)
gen double t_orig = cond(mod(patient, 5) == 0, 0.25, 0)
gen int fw = mod(patient, 3) + 1
gen double pw = 1.0 + 0.2 * mod(patient, 4)
gen double iw = 0.8 + 0.25 * mod(patient, 3)
"#;

const SMOOTH_BASE_SCRIPT: &str = r#"clear
set obs 40
gen int id = _n
gen double x = mod(_n * 7, 20) * 0.5 + 0.25 * (mod(_n, 4) == 0)
* Deliberate ties in x for nonparametric smoother stress.
replace x = 3.0 if inlist(_n, 5, 10, 15)
gen double c1 = mod(_n * 5, 11) * 0.3 - 1.2
gen double c2 = mod(_n * 3, 7) * 0.25
gen byte firm = mod(_n - 1, 5) + 1
gen byte grp = mod(_n - 1, 3) + 1
gen double y = 2.0 + 0.8 * x - 0.05 * x * x + sin(x / 2.0) + 0.4 * c1 + 0.3 * firm + 0.15 * mod(_n * 11, 7)
gen int fw = mod(_n, 3) + 1
gen double aw = 1.0 + 0.25 * mod(_n, 4)
gen double pw = 1.2 + 0.2 * mod(_n, 5)
gen double iw = 0.9 + 0.2 * mod(_n, 3)
"#;

const DATA_BASE_SCRIPT: &str = r#"clear
set obs 36
gen int id = _n
gen byte grp = mod(_n - 1, 4) + 1
gen byte sub = mod(_n - 1, 3) + 1
gen double x1 = mod(_n * 7, 13) * 0.5 - 2.0
gen double x2 = mod(_n * 5, 11) * 0.4 + 1.0
gen double y = 1.5 + 2.0 * x1 - 0.5 * x2 + 0.3 * grp
gen int fw = mod(_n, 3) + 1
gen double aw = 1.0 + 0.25 * mod(_n, 4)
gen double pw = 1.1 + 0.2 * mod(_n, 5)
gen double iw = 0.8 + 0.3 * mod(_n, 3)
gen str16 label_u = cond(grp == 1, "café", cond(grp == 2, "naïve", cond(grp == 3, "東京", "Ωmega")))
* Extended missing tags (. .a .b .m .z) for exact tag preservation checks.
replace x1 = . in 3
replace x1 = .a in 7
replace x1 = .b in 11
replace x2 = .m in 5
replace x2 = .z in 13
replace y = .a in 9
"#;

const MULTIVARIATE_BASE_SCRIPT: &str = r#"clear
set obs 48
gen int id = _n
gen byte grp = mod(_n - 1, 3) + 1
gen double f1 = sin(_n * 0.4) + 0.3 * mod(_n, 5) - 0.6
gen double f2 = cos(_n * 0.35) - 0.25 * mod(_n, 7) + 0.8
gen double v1 = 1.2 * f1 + 0.2 * f2 + 0.3 * mod(_n * 3, 7) * 0.2
gen double v2 = 0.9 * f1 - 0.1 * f2 + 0.25 * mod(_n * 5, 11) * 0.15
gen double v3 = -0.8 * f1 + 0.3 * f2 + 0.2 * mod(_n * 7, 13) * 0.15
gen double v4 = 0.15 * f1 + 1.1 * f2 + 0.25 * mod(_n * 11, 9) * 0.2
gen double v5 = -0.1 * f1 + 0.95 * f2 + 0.3 * mod(_n * 13, 7) * 0.15
gen int fw = mod(_n, 3) + 1
gen double aw = 1.0 + 0.25 * mod(_n, 4)
"#;

const TIMESERIES_BASE_SCRIPT: &str = r#"clear
set obs 40
gen int t = _n
gen byte panel = cond(_n <= 20, 1, 2)
gen int pt = cond(_n <= 20, _n, _n - 20)
gen double x1 = sin(_n * 0.3) * 2.0 + 0.1 * _n + 0.2 * mod(_n * 5, 7)
gen double x2 = cos(_n * 0.25) * 1.5 - 0.05 * _n + 0.15 * mod(_n * 7, 11)
gen double y = 1.0 + 1.4 * x1 - 0.6 * x2 + 0.25 * mod(_n * 3, 9)
gen double aw = 1.0 + 0.2 * mod(_n, 4)
"#;

/// Static stage files needed by specific suites (merge partner `.dta` built by setup, CSVs,
/// minimal ESRI shapefile bytes for `spshape2dta`).
#[must_use]
pub fn stage_auxiliary_files_for_command(safe_name: &str) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    match safe_name {
        "import_delimited" => {
            files.insert(
                "__fz_in_comma.csv".to_string(),
                b"id,grp,val,txt\n1,1,1.5,\"caf\xc3\xa9, one\"\n2,1,,\"na\xc3\xafve\"\n3,2,3.25,\"\xe6\x9d\xb1\xe4\xba\xac\"\n4,2,-0.75,\"\xce\xa9mega\"\n5,3,10.0,\"plain\"\n6,3,.,\"dot\"\n".to_vec(),
            );
            files.insert(
                "__fz_in_semi.csv".to_string(),
                b"id;grp;val;txt\n1;1;2.5;alpha\n2;2;;beta\n3;2;4.5;gamma\n4;3;9.0;delta\n"
                    .to_vec(),
            );
            files.insert(
                "__fz_in_tab.tsv".to_string(),
                b"1\t10.5\ta\n2\t20.5\tb\n3\t\tc\n4\t40.25\td\n".to_vec(),
            );
        }
        "spshape2dta" => {
            let (shp, dbf) = minimal_esri_point_shapefile();
            files.insert("__fz_pts.shp".to_string(), shp);
            files.insert("__fz_pts.dbf".to_string(), dbf);
            let (pshp, pdbf) = minimal_esri_polygon_shapefile();
            files.insert("__fz_poly.shp".to_string(), pshp);
            files.insert("__fz_poly.dbf".to_string(), pdbf);
        }
        _ => {}
    }
    files
}

/// Build a tiny, valid 2-point ESRI Shapefile (`.shp` + `.dbf`) completely clean-room from
/// the public ESRI Shapefile & dBASE III binary layout specifications.
#[must_use]
fn minimal_esri_point_shapefile() -> (Vec<u8>, Vec<u8>) {
    // .shp: 100-byte header + 2 point records (each 8-byte header + 20-byte point = 28 bytes).
    // Total length = 100 + 56 = 156 bytes = 78 16-bit words.
    let mut shp = vec![0u8; 156];
    // File code 9994 (big-endian)
    shp[0..4].copy_from_slice(&9994i32.to_be_bytes());
    // File length in 16-bit words = 78 (big-endian)
    shp[24..28].copy_from_slice(&78i32.to_be_bytes());
    // Version = 1000 (little-endian)
    shp[28..32].copy_from_slice(&1000i32.to_le_bytes());
    // Shape Type = 1 (Point, little-endian)
    shp[32..36].copy_from_slice(&1i32.to_le_bytes());
    // Bounding box: xmin=0.0, ymin=0.0, xmax=1.0, ymax=2.0
    shp[36..44].copy_from_slice(&0.0f64.to_le_bytes());
    shp[44..52].copy_from_slice(&0.0f64.to_le_bytes());
    shp[52..60].copy_from_slice(&1.0f64.to_le_bytes());
    shp[60..68].copy_from_slice(&2.0f64.to_le_bytes());

    // Record 1 at offset 100: rec_num=1, content_len=10 words, type=1, x=0.0, y=0.0
    shp[100..104].copy_from_slice(&1i32.to_be_bytes());
    shp[104..108].copy_from_slice(&10i32.to_be_bytes());
    shp[108..112].copy_from_slice(&1i32.to_le_bytes());
    shp[112..120].copy_from_slice(&0.0f64.to_le_bytes());
    shp[120..128].copy_from_slice(&0.0f64.to_le_bytes());

    // Record 2 at offset 128: rec_num=2, content_len=10 words, type=1, x=1.0, y=2.0
    shp[128..132].copy_from_slice(&2i32.to_be_bytes());
    shp[132..136].copy_from_slice(&10i32.to_be_bytes());
    shp[136..140].copy_from_slice(&1i32.to_le_bytes());
    shp[140..148].copy_from_slice(&1.0f64.to_le_bytes());
    shp[148..156].copy_from_slice(&2.0f64.to_le_bytes());

    // .dbf: dBASE III header (32 bytes) + 1 numeric field descriptor (32 bytes) + 0x0D terminator
    // + 2 records of 9 bytes each (1 deletion flag + 8-char field) + 0x1A EOF.
    let mut dbf = vec![0u8; 32 + 32 + 1 + 18 + 1];
    dbf[0] = 0x03; // dBASE III
    dbf[1] = 126; // year offset
    dbf[2] = 12; // month
    dbf[3] = 11; // day
    dbf[4..8].copy_from_slice(&2u32.to_le_bytes()); // num records = 2
    dbf[8..10].copy_from_slice(&65u16.to_le_bytes()); // header bytes = 65
    dbf[10..12].copy_from_slice(&9u16.to_le_bytes()); // record bytes = 9
    // Field 1: "CODE", type 'N', length 8, decimals 0
    dbf[32..36].copy_from_slice(b"CODE");
    dbf[43] = b'N';
    dbf[48] = 8;
    dbf[64] = 0x0D; // header terminator
    // Record 1: "        1" -> ' ' + "       1"
    dbf[65..74].copy_from_slice(b"        1");
    // Record 2: ' ' + "       2"
    dbf[74..83].copy_from_slice(b"        2");
    dbf[83] = 0x1A; // EOF

    (shp, dbf)
}

/// Build a tiny, valid 2-record ESRI Polygon Shapefile (`.shp` + `.dbf`) cleanly from the public
/// ESRI Shapefile & dBASE III layout specifications: record 1 is a 2-ring polygon (outer CW square
/// with inner CCW hole), record 2 is a simple CW rectangle.
#[must_use]
fn minimal_esri_polygon_shapefile() -> (Vec<u8>, Vec<u8>) {
    let mut recs: Vec<u8> = Vec::new();
    let push_poly = |buf: &mut Vec<u8>, rec_num: i32, rings: &[&[(f64, f64)]]| {
        let n_parts = rings.len() as i32;
        let all_pts: Vec<(f64, f64)> = rings.iter().flat_map(|r| r.iter().copied()).collect();
        let n_pts = all_pts.len() as i32;
        let xmin = all_pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let ymin = all_pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let xmax = all_pts
            .iter()
            .map(|p| p.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let ymax = all_pts
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max);
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(&5i32.to_le_bytes());
        body.extend_from_slice(&xmin.to_le_bytes());
        body.extend_from_slice(&ymin.to_le_bytes());
        body.extend_from_slice(&xmax.to_le_bytes());
        body.extend_from_slice(&ymax.to_le_bytes());
        body.extend_from_slice(&n_parts.to_le_bytes());
        body.extend_from_slice(&n_pts.to_le_bytes());
        let mut off = 0i32;
        for r in rings {
            body.extend_from_slice(&off.to_le_bytes());
            off += r.len() as i32;
        }
        for (x, y) in all_pts {
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
        }
        buf.extend_from_slice(&rec_num.to_be_bytes());
        buf.extend_from_slice(&((body.len() / 2) as i32).to_be_bytes());
        buf.extend_from_slice(&body);
    };
    let r1_outer = [(0.0, 0.0), (0.0, 4.0), (4.0, 4.0), (4.0, 0.0), (0.0, 0.0)];
    let r1_hole = [(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0), (1.0, 1.0)];
    let r2_box = [(5.0, 0.0), (5.0, 2.0), (8.0, 2.0), (8.0, 0.0), (5.0, 0.0)];
    push_poly(&mut recs, 1, &[&r1_outer, &r1_hole]);
    push_poly(&mut recs, 2, &[&r2_box]);

    let total_bytes = 100 + recs.len();
    let mut shp = vec![0u8; 100];
    shp[0..4].copy_from_slice(&9994i32.to_be_bytes());
    shp[24..28].copy_from_slice(&((total_bytes / 2) as i32).to_be_bytes());
    shp[28..32].copy_from_slice(&1000i32.to_le_bytes());
    shp[32..36].copy_from_slice(&5i32.to_le_bytes());
    shp[36..44].copy_from_slice(&0.0f64.to_le_bytes());
    shp[44..52].copy_from_slice(&0.0f64.to_le_bytes());
    shp[52..60].copy_from_slice(&8.0f64.to_le_bytes());
    shp[60..68].copy_from_slice(&4.0f64.to_le_bytes());
    shp.extend_from_slice(&recs);

    // .dbf with 2 fields: NAME (C, 8), VAL (N, 8, 2)
    let hdr_len = 32 + 2 * 32 + 1;
    let rec_len = 1 + 8 + 8;
    let mut dbf = vec![0u8; hdr_len + 2 * rec_len + 1];
    dbf[0] = 0x03;
    dbf[1] = 126;
    dbf[2] = 12;
    dbf[3] = 11;
    dbf[4..8].copy_from_slice(&2u32.to_le_bytes());
    dbf[8..10].copy_from_slice(&(hdr_len as u16).to_le_bytes());
    dbf[10..12].copy_from_slice(&(rec_len as u16).to_le_bytes());
    dbf[32..36].copy_from_slice(b"NAME");
    dbf[43] = b'C';
    dbf[48] = 8;
    dbf[64..67].copy_from_slice(b"VAL");
    dbf[75] = b'N';
    dbf[80] = 8;
    dbf[81] = 2;
    dbf[hdr_len - 1] = 0x0D;
    // 1 (flag) + 8 (NAME) + 8 (VAL) = 17 bytes per record
    dbf[hdr_len..hdr_len + rec_len].copy_from_slice(b" North      12.50");
    dbf[hdr_len + rec_len..hdr_len + 2 * rec_len].copy_from_slice(b" South      25.75");
    dbf[hdr_len + 2 * rec_len] = 0x1A;

    (shp, dbf)
}
