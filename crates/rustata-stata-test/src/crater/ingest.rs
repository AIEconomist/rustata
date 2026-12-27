//! Polite, rate-limited public REST API ingestion across Harvard Dataverse, Federated Dataverse
//! hosts, Zenodo, OSF (Open Science Framework), Dryad, and the World Bank Reproducible Research
//! Repository for Tier A (`.do`/`.ado`/`.mata`-only, skipping data blobs) and Tier B (bounded
//! full bundles).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use serde_json::Value;

use super::{ArchiveSource, DepositManifest, LicenseKind, doi_slug, normalize_doi};

const USER_AGENT: &str = "rustata-crater/0.3 (clean-room empirical replication census)";

/// Primary Harvard Dataverse host.
pub const HARVARD_DATAVERSE_HOST: &str = "https://dataverse.harvard.edu";

/// Official OSF v2 REST API base URL.
pub const OSF_API_BASE: &str = "https://api.osf.io/v2";

/// Official Dryad REST v2 API base URL.
pub const DRYAD_API_BASE: &str = "https://datadryad.org";

/// Official World Bank Reproducible Research Repository base URL (public NADA JSON API).
pub const WORLDBANK_REPRO_BASE: &str = "https://reproducibility.worldbank.org";

/// Environment variable providing an optional official Dryad API bearer token for file downloads
/// (never logged or persisted).
pub const ENV_DRYAD_TOKEN: &str = "RUSTATA_DRYAD_TOKEN";

static STAGING_SEQ: AtomicU64 = AtomicU64::new(1);

/// Verified open public Dataverse v5+ repositories carrying substantial empirical Stata
/// replication packages (used alongside Harvard Dataverse for high-yield resilience and
/// geographic/disciplinary diversity).
pub const FEDERATED_DATAVERSE_HOSTS: &[(&str, &str)] = &[
    ("https://dataverse.lib.virginia.edu", "UVA LibraData"),
    ("https://heidata.uni-heidelberg.de", "heiDATA (Heidelberg)"),
    ("https://data.qdr.syr.edu", "QDR"),
    ("https://dataverse.csuc.cat", "CSUC"),
    ("https://data.aussda.at", "AUSSDA"),
    ("https://dataverse.nl", "DataverseNL"),
    ("https://ssh.datastations.nl", "DANS SSH (Netherlands)"),
    ("https://borealisdata.ca", "Borealis (Canada)"),
    ("https://dataverse.ucla.edu", "UCLA Dataverse"),
    ("https://dataverse.unimi.it", "UniMi Dataverse"),
    ("https://researchdata.ntu.edu.sg", "NTU Singapore"),
    ("https://data.inrae.fr", "INRAE (France)"),
    ("https://dataverse.no", "DataverseNO (Norway)"),
    ("https://rdr.kuleuven.be", "KU Leuven RDR"),
    (
        "https://data.goettingen-research-online.de",
        "GRO.data (Goettingen)",
    ),
    ("https://dadosdepesquisa.fiocruz.br", "Fiocruz (Brazil)"),
];

/// High-yield Zenodo Lucene search queries targeting empirical Stata replication packages.
pub const HIGH_YIELD_ZENODO_QUERIES: &[&str] = &[
    "+stata +replication",
    "+stata +.do",
    "+stata +.dta",
    "+stata +panel",
    "+stata +regression",
    "+stata +did",
    "+econometrics +stata",
    "+stata +economics",
    "+stata +causal",
    "+stata +rct",
    "+stata +survey",
    "+stata +labor",
    "+stata +trade",
    "+stata +health",
    "+stata +education",
    "+stata +development",
    "+stata +finance",
    "+stata +policy",
    "+stata +demography",
    "+stata +sociology",
    "+stata +reghdfe",
    "+stata +ivreg2",
    "+stata +experiment",
    "+stata +\"political science\"",
    "stata replication",
    "stata .do",
    "stata .dta",
    "economics stata",
    "political science stata",
    "reghdfe stata",
    "replication package stata",
    "panel data stata",
    "econometrics stata",
    "difference-in-differences stata",
    "labor economics stata",
    "development economics stata",
    "public economics stata",
    "health economics stata",
    "environmental economics stata",
    "finance stata",
];

/// Verified high-yield Harvard Dataverse empirical economics, finance, development & political
/// science replication collections (all verified HTTP 200 to carry `.do` + `.dta` corpora), plus
/// broader `harvard` filtered via `.do` file search.
pub const HIGH_YIELD_DATAVERSE_COLLECTIONS: &[&str] = &[
    "restat",
    "jpe",
    "qje",
    "ajps",
    "jop",
    "the_review",
    "rfs",
    "jole",
    "jaere",
    "BJPolS",
    "psrm",
    "isq",
    "cps",
    "ipa",
    "jpal",
    "pan",
    "ifpri",
    "lsq",
    "poq",
    "3ie",
    "cgiar",
    "jhr",
    "hbs",
    "economics",
    "sppq",
    "ajs",
    "harvard",
];

/// High-yield OSF public v2 API `(resource_kind, filter_field, filter_value)` queries targeting
/// empirical economics, social science, and Stata replication projects (ordered highest precision
/// first so `.do` + `.dta` hits arrive immediately).
///
/// Only primary `nodes` are queried (never `registrations` or forks) so a frozen registration copy
/// with a distinct DOI can never straddle the Dev / Blind Sealed Hold-Out firewall alongside its
/// source project.
pub const HIGH_YIELD_OSF_QUERIES: &[(&str, &str, &str)] = &[
    ("nodes", "tags", "stata"),
    ("nodes", "description", "do-file"),
    ("nodes", "title", "stata"),
    ("nodes", "tags", "econometrics"),
    ("nodes", "description", "stata replication"),
    ("nodes", "description", "stata"),
    ("nodes", "description", "econometrics"),
    ("nodes", "description", "panel data"),
    ("nodes", "description", "difference-in-differences"),
    ("nodes", "title", "replication package"),
    ("nodes", "title", "economics"),
];

/// High-yield Dryad REST v2 search queries targeting empirical Stata deposits.
pub const HIGH_YIELD_DRYAD_QUERIES: &[&str] = &[
    "stata",
    "do-file",
    "dta",
    "econometrics",
    "economics replication",
    "panel data",
    "difference-in-differences",
    "political science",
    "replication package",
    "economics",
];

/// High-yield World Bank Reproducible Research Repository search terms.
pub const HIGH_YIELD_WORLDBANK_QUERIES: &[&str] = &["stata", ""];

/// Options controlling polite public-API ingestion.
#[derive(Debug, Clone)]
pub struct IngestConfig {
    pub max_deposits: usize,
    pub delay_ms: u64,
    pub max_deposit_mb: u64,
    pub query: String,
    pub subtree: Option<String>,
    /// Explicit Dataverse collection subtrees to crawl (overrides `subtree` when non-empty).
    pub collections: Vec<String>,
    /// Explicit Dataverse host base URLs (e.g. `https://borealisdata.ca`). When empty, defaults
    /// to Harvard Dataverse plus [`FEDERATED_DATAVERSE_HOSTS`] when `high_yield` is enabled.
    pub dataverse_hosts: Vec<String>,
    /// Optional Dataverse date sort order (`Some("asc")` or `Some("desc")`), emitting
    /// `&sort=date&order=<dir>` so large archives can be swept from either end.
    pub dataverse_order: Option<String>,
    /// Optional initial Dataverse pagination `start` offset (default `0`).
    pub dataverse_start: usize,
    /// Use verified high-yield econ/poli-sci Dataverse collections + federated Dataverse hosts +
    /// `.do` file-index search + Lucene Zenodo queries + OSF/Dryad/World Bank presets.
    pub high_yield: bool,
    /// Skip Tier B deposits whose remote manifest contains zero data files (and zero `.zip` archives).
    pub skip_zero_data_tier_b: bool,
    pub include_dataverse: bool,
    pub include_zenodo: bool,
    pub include_osf: bool,
    pub include_dryad: bool,
    pub include_worldbank: bool,
    /// Optional external file containing an official Dryad API bearer token (fallback:
    /// `RUSTATA_DRYAD_TOKEN` env var). Never committed or logged; Dryad downloads skip gracefully
    /// on HTTP 401 when unset.
    pub dryad_token_file: Option<PathBuf>,
    /// Optional base URL override for OSF v2 API (primarily for loopback unit tests).
    pub osf_base_url: Option<String>,
    /// Optional base URL override for Dryad v2 API (primarily for loopback unit tests).
    pub dryad_base_url: Option<String>,
    /// Optional base URL override for World Bank Reproducibility API (primarily for loopback unit tests).
    pub worldbank_base_url: Option<String>,
}

impl Default for IngestConfig {
    fn default() -> Self {
        Self {
            max_deposits: 50,
            delay_ms: 500,
            max_deposit_mb: 500,
            query: "stata".to_string(),
            subtree: None,
            collections: Vec::new(),
            dataverse_hosts: Vec::new(),
            dataverse_order: None,
            dataverse_start: 0,
            high_yield: false,
            skip_zero_data_tier_b: true,
            include_dataverse: true,
            include_zenodo: true,
            include_osf: true,
            include_dryad: true,
            include_worldbank: true,
            dryad_token_file: None,
            osf_base_url: None,
            dryad_base_url: None,
            worldbank_base_url: None,
        }
    }
}

/// Summary of an ingestion batch.
#[derive(Debug, Clone, Default)]
pub struct IngestSummary {
    pub deposits_fetched: usize,
    pub deposits_skipped_existing: usize,
    pub deposits_skipped_no_scripts: usize,
    pub deposits_skipped_no_data: usize,
    pub deposits_skipped_too_large: usize,
    pub deposits_skipped_incomplete: usize,
    pub scripts_downloaded: usize,
    pub total_bytes_downloaded: u64,
}

fn is_stata_script_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".do") || lower.ends_with(".ado") || lower.ends_with(".mata")
}

fn is_zip_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
}

/// Whether a filename represents a direct tabular/statistical data input (excluding container
/// archives such as `.zip`/`.tar`).
#[must_use]
pub fn is_direct_data_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.rsplit_once('.').map(|(_, ext)| ext),
        Some(
            "dta" | "csv" | "tsv" | "tab" | "xlsx" | "xls" | "txt" | "dat" | "raw" | "sav" | "por"
        )
    )
}

/// Whether a filename represents a tabular/statistical data input or archive likely to contain data
/// (used pre-download to avoid discarding `.zip`-bundled deposits before unpacking).
#[must_use]
pub fn is_data_file_name(name: &str) -> bool {
    if is_direct_data_file_name(name) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.rsplit_once('.').map(|(_, ext)| ext),
        Some("zip" | "gz" | "tgz" | "tar")
    )
}

fn is_doc_text_file(base_lower: &str) -> bool {
    base_lower.starts_with("readme")
        || base_lower.starts_with("license")
        || base_lower.starts_with("licence")
        || base_lower.starts_with("codebook")
        || base_lower.starts_with("changelog")
}

/// Whether a remote deposit listing contains at least one data input or archive payload (pre-download
/// filter).
#[must_use]
pub fn deposit_has_data_payload(file_names: &[String]) -> bool {
    file_names.iter().any(|name| {
        let low = name.to_ascii_lowercase();
        let base = low.rsplit(['/', '\\']).next().unwrap_or(&low);
        if is_doc_text_file(base) {
            return false;
        }
        is_data_file_name(base)
    })
}

/// Whether a downloaded and unpacked deposit contains at least one actual data file (or compressed
/// `.dta.gz`/`.csv.gz`/`.tsv.gz`/`.txt.gz`/`.tar.gz`/`.tgz` data archive, rejecting top-level
/// code-only `.zip` archives that unpacked with only `.do`/`.ado`/README files).
#[must_use]
pub fn deposit_has_extracted_data_payload(file_names: &[String]) -> bool {
    file_names.iter().any(|name| {
        let low = name.to_ascii_lowercase();
        let base = low.rsplit(['/', '\\']).next().unwrap_or(&low);
        if is_doc_text_file(base) {
            return false;
        }
        if is_direct_data_file_name(base) {
            return true;
        }
        if base.ends_with(".tar.gz") || base.ends_with(".tgz") {
            return true;
        }
        // Nested `.zip` inside a subdirectory (unpacked symmetrically during staging) may carry
        // datasets even after top-level `.zip` extraction.
        if base.ends_with(".zip") && (low.contains('/') || low.contains('\\')) {
            return true;
        }
        if let Some(stem) = base.strip_suffix(".gz") {
            return !is_doc_text_file(stem) && is_direct_data_file_name(stem);
        }
        false
    })
}

fn get_with_backoff(client: &Client, url: &str) -> Option<reqwest::blocking::Response> {
    get_with_backoff_bearer(client, url, None)
}

fn get_with_backoff_bearer(
    client: &Client,
    url: &str,
    bearer: Option<&str>,
) -> Option<reqwest::blocking::Response> {
    for attempt in 0..3u64 {
        let mut req = client.get(url);
        if let Some(tok) = bearer {
            req = req.bearer_auth(tok);
        }
        match req.send() {
            Ok(resp) if resp.status().as_u16() == 429 || resp.status().is_server_error() => {
                let retry_after_ms = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .map(|secs| secs.clamp(1, 60) * 1000)
                    .unwrap_or(1500 * (attempt + 1));
                thread::sleep(Duration::from_millis(retry_after_ms));
            }
            Ok(resp) => return Some(resp),
            Err(_) => {
                thread::sleep(Duration::from_millis(400 * (attempt + 1)));
            }
        }
    }
    None
}

fn read_json_capped(resp: reqwest::blocking::Response, max_bytes: u64) -> Option<Value> {
    let bytes = read_response_capped(resp, max_bytes)?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

fn normalized_url_origin(url: &str) -> Option<(String, String, Option<u16>)> {
    let parsed = reqwest::Url::parse(url.trim()).ok()?;
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some((
        parsed.scheme().to_ascii_lowercase(),
        host,
        parsed.port_or_known_default(),
    ))
}

fn is_same_origin(url: &str, base: &str) -> bool {
    match (normalized_url_origin(url), normalized_url_origin(base)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn is_non_public_v4(v4: std::net::Ipv4Addr) -> bool {
    let o = v4.octets();
    let is_cgnat = o[0] == 100 && (o[1] & 0xc0) == 64; // 100.64.0.0/10 (RFC 6598 / Tailscale)
    let is_ietf_protocol = o[0] == 192 && o[1] == 0 && o[2] == 0; // 192.0.0.0/24
    let is_benchmark = o[0] == 198 && (o[1] == 18 || o[1] == 19); // 198.18.0.0/15
    let is_doc = (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113);
    let is_reserved = o[0] >= 240 || o[0] == 0;
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || is_cgnat
        || is_ietf_protocol
        || is_benchmark
        || is_doc
        || is_reserved
}

fn is_non_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_non_public_v4(v4),
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_non_public_v4(v4);
            }
            let segs = v6.segments();
            // Deprecated IPv4-compatible IPv6 (::w.x.y.z).
            if segs[0..6] == [0, 0, 0, 0, 0, 0] && (segs[6] != 0 || segs[7] > 1) {
                let v4 = std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    (segs[6] & 0xff) as u8,
                    (segs[7] >> 8) as u8,
                    (segs[7] & 0xff) as u8,
                );
                return is_non_public_v4(v4);
            }
            // 6to4 (2002::/16), NAT64 well-known (64:ff9b::/96) and local-use (64:ff9b:1::/48),
            // ULA (fc00::/7), link-local (fe80::/10), and deprecated site-local (fec0::/10).
            let is_6to4 = segs[0] == 0x2002;
            let is_nat64 = segs[0] == 0x0064
                && segs[1] == 0xff9b
                && (segs[2..6] == [0, 0, 0, 0] || segs[2] == 0x0001);
            let is_site_local = (segs[0] & 0xffc0) == 0xfec0;
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_6to4
                || is_nat64
                || is_site_local
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
        }
    }
}

fn parse_host_norm(url: &reqwest::Url) -> Option<String> {
    let raw = url.host_str()?;
    let trimmed = raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw)
        .trim_end_matches('.')
        .to_ascii_lowercase();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn is_loopback_http(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    let Some(host) = parse_host_norm(&parsed) else {
        return false;
    };
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Validate a remote download/redirect URL using `reqwest::Url`, rejecting non-HTTPS schemes
/// (unless loopback override is explicitly active), trailing-dot bypasses, IPv4-mapped IPv6
/// private/loopback addresses, RFC 6598 CGNAT/Tailscale ranges, and private/link-local IPs.
#[must_use]
pub fn is_allowed_download_url(url: &str, allow_loopback_http: bool) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parse_host_norm(&parsed) else {
        return false;
    };
    let is_non_public = host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(is_non_public_ip);
    if !allow_loopback_http && is_non_public {
        return false;
    }
    if parsed.scheme() == "https" {
        return true;
    }
    allow_loopback_http && is_loopback_http(url)
}

fn write_manifest_atomic(dep_dir: &Path, manifest: &DepositManifest) -> bool {
    let Ok(text) = serde_json::to_string_pretty(manifest) else {
        return false;
    };
    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dep_dir.join(format!(".manifest.{}.{seq}.tmp", std::process::id()));
    if std::fs::write(&tmp, text).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    if std::fs::rename(&tmp, dep_dir.join("manifest.json")).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

/// Create a per-deposit staging directory nested beneath `<out_root>/.staging/` so top-level
/// directory scans (e.g. `load_manifests`) can NEVER see an in-flight staging directory.
fn create_staging_dir(out_root: &Path, slug: &str) -> Option<PathBuf> {
    let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
    let stage = out_root
        .join(".staging")
        .join(format!("pid-{}-seq-{seq}-{slug}", std::process::id()));
    std::fs::create_dir_all(&stage).ok()?;
    Some(stage)
}

/// Atomically publish a validated staged deposit directory into `out_root/<slug>`.
/// Cleans aside any stale manifest-less directory at `dep_dir` (e.g. left behind by an earlier
/// interrupted crawler) before renaming so it cannot permanently block re-ingestion.
/// Returns `true` if newly committed, or `false` if another process already populated `dep_dir`
/// (or if commit failed, in which case `deposits_skipped_incomplete` is incremented).
fn commit_staged_deposit(
    stage_dir: &Path,
    dep_dir: &Path,
    manifest: &DepositManifest,
    summary: &mut IngestSummary,
) -> bool {
    if dep_dir.join("manifest.json").is_file() {
        let _ = std::fs::remove_dir_all(stage_dir);
        summary.deposits_skipped_existing += 1;
        return false;
    }
    if !write_manifest_atomic(stage_dir, manifest) {
        let _ = std::fs::remove_dir_all(stage_dir);
        summary.deposits_skipped_incomplete += 1;
        return false;
    }
    // Reclaim any leftover manifest-less directory (never touching a committed deposit that
    // contains `manifest.json`) by moving it aside inside `.staging/` before deleting it.
    if dep_dir.exists() && !dep_dir.join("manifest.json").is_file() {
        let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let stale_parent = stage_dir
            .parent()
            .unwrap_or_else(|| dep_dir.parent().unwrap_or(dep_dir));
        let stale = stale_parent.join(format!(
            "stale-{}-{seq}-{}",
            std::process::id(),
            dep_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("deposit")
        ));
        if std::fs::rename(dep_dir, &stale).is_ok() {
            if stale.join("manifest.json").is_file() {
                // Race: a concurrent crawler wrote manifest.json right before our rename — restore it!
                let _ = std::fs::rename(&stale, dep_dir);
                let _ = std::fs::remove_dir_all(stage_dir);
                summary.deposits_skipped_existing += 1;
                return false;
            }
            let _ = std::fs::remove_dir_all(&stale);
        }
    }
    if std::fs::rename(stage_dir, dep_dir).is_err() {
        let _ = std::fs::remove_dir_all(stage_dir);
        if dep_dir.join("manifest.json").is_file() {
            summary.deposits_skipped_existing += 1;
        } else {
            summary.deposits_skipped_incomplete += 1;
        }
        return false;
    }
    true
}

fn load_dryad_token(cfg: &IngestConfig) -> Result<Option<String>, String> {
    if let Some(path) = &cfg.dryad_token_file {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read --dryad-token-file {}: {e}", path.display()))?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(format!("--dryad-token-file {} is empty", path.display()));
        }
        return Ok(Some(trimmed.to_string()));
    }
    Ok(std::env::var(ENV_DRYAD_TOKEN)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZipExtractOutcome {
    Complete,
    BudgetExceeded,
    Error,
}

/// Safely unpack a downloaded `.zip` archive into `extract_root`, enforcing path confinement
/// (`enclosed_name()`), symlink rejection, entry-count caps, non-destructive multi-zip collision
/// isolation (unpacking into `__zip_<stem>/` whenever any entry would overwrite an existing file),
/// and total uncompressed byte caps.
/// Returns [`ZipExtractOutcome::Complete`] ONLY when every non-metadata file unpacked cleanly.
#[allow(clippy::too_many_arguments)]
fn extract_zip_safely(
    zip_bytes: &[u8],
    zip_stem: &str,
    dep_dir: &Path,
    extract_root: &Path,
    remaining_unpacked: &mut u64,
    saved_scripts: &mut Vec<String>,
    saved_all: &mut Vec<String>,
    summary: &mut IngestSummary,
) -> ZipExtractOutcome {
    use std::io::Read;

    const MAX_ZIP_ENTRIES: usize = 5_000;
    let cursor = std::io::Cursor::new(zip_bytes);
    let Ok(mut archive) = zip::ZipArchive::new(cursor) else {
        return ZipExtractOutcome::Error;
    };
    if archive.len() > MAX_ZIP_ENTRIES {
        return ZipExtractOutcome::BudgetExceeded;
    }

    // Pre-scan entry paths to reject intra-archive collisions and detect collisions against
    // already-extracted files in `extract_root` before writing any bytes.
    let mut seen_in_zip: BTreeSet<String> = BTreeSet::new();
    let mut collides_existing = false;
    for idx in 0..archive.len() {
        let Ok(entry) = archive.by_index(idx) else {
            return ZipExtractOutcome::Error;
        };
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let Some(rel) = entry.enclosed_name() else {
            return ZipExtractOutcome::Error;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        if rel.components().any(|c| {
            c.as_os_str() == "__MACOSX" || c.as_os_str().to_string_lossy().starts_with("._")
        }) {
            continue;
        }
        let norm_key = rel.to_string_lossy().to_ascii_lowercase();
        if !seen_in_zip.insert(norm_key) {
            return ZipExtractOutcome::Error;
        }
        if extract_root.join(&rel).exists() {
            collides_existing = true;
        }
    }

    let target_root = if collides_existing {
        let clean_stem: String = zip_stem
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let base_sub = if clean_stem.is_empty() {
            "__zip_archive".to_string()
        } else {
            format!("__zip_{clean_stem}")
        };
        let mut candidate = extract_root.join(&base_sub);
        let mut suffix = 2usize;
        while candidate.exists() {
            candidate = extract_root.join(format!("{base_sub}_{suffix}"));
            suffix += 1;
        }
        candidate
    } else {
        extract_root.to_path_buf()
    };

    for idx in 0..archive.len() {
        let Ok(entry) = archive.by_index(idx) else {
            return ZipExtractOutcome::Error;
        };
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let Some(rel) = entry.enclosed_name() else {
            return ZipExtractOutcome::Error;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        // Skip macOS metadata clutter.
        if rel.components().any(|c| {
            c.as_os_str() == "__MACOSX" || c.as_os_str().to_string_lossy().starts_with("._")
        }) {
            continue;
        }
        if *remaining_unpacked == 0 {
            return ZipExtractOutcome::BudgetExceeded;
        }
        let mut buf = Vec::new();
        let mut limited = entry.take(remaining_unpacked.saturating_add(1));
        if limited.read_to_end(&mut buf).is_err() {
            return ZipExtractOutcome::Error;
        }
        if buf.len() as u64 > *remaining_unpacked {
            *remaining_unpacked = 0;
            return ZipExtractOutcome::BudgetExceeded;
        }
        let dest = target_root.join(&rel);
        if let Some(parent) = dest.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            return ZipExtractOutcome::Error;
        }
        if std::fs::write(&dest, &buf).is_err() {
            return ZipExtractOutcome::Error;
        }
        *remaining_unpacked = remaining_unpacked.saturating_sub(buf.len() as u64);
        let rel_from_dep = dest.strip_prefix(dep_dir).unwrap_or(&rel);
        let rel_s = rel_from_dep.to_string_lossy().into_owned();
        if is_stata_script_name(&rel_s) {
            saved_scripts.push(rel_s.clone());
            summary.scripts_downloaded += 1;
        }
        saved_all.push(rel_s);
    }
    ZipExtractOutcome::Complete
}

fn read_response_capped(mut resp: reqwest::blocking::Response, max_bytes: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    let mut limited = (&mut resp).take(max_bytes.saturating_add(1));
    limited.read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    Some(buf)
}

fn sanitize_rel_path(dir_label: Option<&str>, file_name: &str) -> PathBuf {
    let mut rel = PathBuf::new();
    if let Some(d) = dir_label {
        for part in d.split(['/', '\\']) {
            let p = part.trim();
            if !p.is_empty() && p != "." && p != ".." {
                rel.push(p);
            }
        }
    }
    let clean_name = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("file.bin")
        .trim();
    if clean_name.is_empty() || clean_name == "." || clean_name == ".." {
        rel.push("unnamed.do");
    } else {
        rel.push(clean_name);
    }
    rel
}

fn build_client(allow_loopback: bool) -> Result<Client, String> {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        if !is_allowed_download_url(attempt.url().as_str(), allow_loopback) {
            return attempt.error("refusing redirect to disallowed host or scheme");
        }
        attempt.follow()
    });
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(30))
        .redirect(policy)
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))
}

fn extract_year(raw: Option<&str>) -> Option<u16> {
    let s = raw?.trim();
    let prefix: String = s.chars().take(4).collect();
    if prefix.len() == 4 && prefix.chars().all(|c| c.is_ascii_digit()) {
        prefix.parse::<u16>().ok()
    } else {
        None
    }
}

/// Ingest Tier A (`.do`/`.ado`/`.mata`-only) or Tier B (full bundle <= `max_deposit_mb`) deposits
/// from enabled public archives (Dataverse, World Bank Reproducibility, OSF, Dryad, Zenodo) into
/// `out_root` with automatic spillover of unmet quota across enabled archives.
pub fn ingest_public_deposits(
    out_root: &Path,
    tier_b_full: bool,
    cfg: &IngestConfig,
) -> Result<IngestSummary, String> {
    std::fs::create_dir_all(out_root)
        .map_err(|e| format!("failed to create {}: {e}", out_root.display()))?;
    let allow_loopback = cfg.osf_base_url.is_some()
        || cfg.dryad_base_url.is_some()
        || cfg.worldbank_base_url.is_some()
        || cfg.dataverse_hosts.iter().any(|h| is_loopback_http(h));
    let client = build_client(allow_loopback)?;
    let mut summary = IngestSummary::default();
    let delay = Duration::from_millis(cfg.delay_ms);
    let max_bytes = cfg.max_deposit_mb.saturating_mul(1024 * 1024);

    #[derive(Clone, Copy)]
    enum SourceStep {
        Dataverse,
        WorldBank,
        Dryad,
        Osf,
        Zenodo,
    }
    let dv_weight =
        if cfg.high_yield || !cfg.collections.is_empty() || !cfg.dataverse_hosts.is_empty() {
            55usize
        } else {
            45usize
        };
    let mut steps: Vec<(SourceStep, usize, bool)> = [
        (cfg.include_dataverse, SourceStep::Dataverse, dv_weight),
        (cfg.include_worldbank, SourceStep::WorldBank, 15),
        (cfg.include_dryad, SourceStep::Dryad, 5),
        (cfg.include_osf, SourceStep::Osf, 15),
        (cfg.include_zenodo, SourceStep::Zenodo, 15),
    ]
    .into_iter()
    .filter(|(enabled, _, _)| *enabled)
    .map(|(_, step, w)| (step, w, false))
    .collect();

    // Multi-pass quota allocation: if a later archive exhausts early (e.g. Dryad 401 or small
    // OSF query), unmet quota spills back into any earlier non-exhausted archive until
    // `max_deposits` is reached or all enabled archives are exhausted.
    for _round in 0..steps.len().max(1) {
        if summary.deposits_fetched >= cfg.max_deposits {
            break;
        }
        let active_indices: Vec<usize> = steps
            .iter()
            .enumerate()
            .filter(|(_, (_, _, exhausted))| !*exhausted)
            .map(|(i, _)| i)
            .collect();
        if active_indices.is_empty() {
            break;
        }
        let round_start = summary.deposits_fetched;
        for (pos, &idx) in active_indices.iter().enumerate() {
            let remaining_quota = cfg.max_deposits.saturating_sub(summary.deposits_fetched);
            if remaining_quota == 0 {
                break;
            }
            let (step, weight, _) = steps[idx];
            let quota = if pos + 1 == active_indices.len() {
                remaining_quota
            } else {
                let rem_weight: usize = active_indices[pos..]
                    .iter()
                    .map(|&j| steps[j].1)
                    .sum::<usize>()
                    .max(1);
                remaining_quota
                    .saturating_mul(weight)
                    .div_ceil(rem_weight)
                    .min(remaining_quota)
            };
            if quota == 0 {
                continue;
            }
            let before = summary.deposits_fetched;
            match step {
                SourceStep::Dataverse => ingest_dataverse(
                    &client,
                    out_root,
                    tier_b_full,
                    cfg,
                    quota,
                    max_bytes,
                    delay,
                    &mut summary,
                )?,
                SourceStep::WorldBank => ingest_worldbank(
                    &client,
                    out_root,
                    tier_b_full,
                    cfg,
                    quota,
                    max_bytes,
                    delay,
                    &mut summary,
                )?,
                SourceStep::Dryad => ingest_dryad(
                    &client,
                    out_root,
                    tier_b_full,
                    cfg,
                    quota,
                    max_bytes,
                    delay,
                    &mut summary,
                )?,
                SourceStep::Osf => ingest_osf(
                    &client,
                    out_root,
                    tier_b_full,
                    cfg,
                    quota,
                    max_bytes,
                    delay,
                    &mut summary,
                )?,
                SourceStep::Zenodo => ingest_zenodo(
                    &client,
                    out_root,
                    tier_b_full,
                    cfg,
                    quota,
                    max_bytes,
                    delay,
                    &mut summary,
                )?,
            }
            let got = summary.deposits_fetched.saturating_sub(before);
            if got < quota {
                steps[idx].2 = true;
            }
        }
        if summary.deposits_fetched == round_start {
            break;
        }
    }
    Ok(summary)
}

/// Extract `(persistent_id, title, journal, published_at)` candidate rows from either a
/// Dataverse `type=file` search (deduplicated by `dataset_persistent_id`) or `type=dataset` search.
fn extract_dataverse_candidates(
    items: &[Value],
    file_mode: bool,
    fallback_journal: &str,
) -> Vec<(String, String, String, Option<String>)> {
    let mut out = Vec::new();
    for item in items {
        if file_mode {
            let Some(pid) = item["dataset_persistent_id"].as_str() else {
                continue;
            };
            let title = item["dataset_name"].as_str().unwrap_or("").to_string();
            let journal = item["name_of_dataverse"]
                .as_str()
                .unwrap_or(fallback_journal)
                .to_string();
            let pub_at = item["published_at"].as_str().map(str::to_string);
            out.push((pid.to_string(), title, journal, pub_at));
        } else {
            let Some(pid) = item["global_id"].as_str() else {
                continue;
            };
            let title = item["name"].as_str().unwrap_or("").to_string();
            let journal = item["name_of_dataverse"]
                .as_str()
                .unwrap_or(fallback_journal)
                .to_string();
            let pub_at = item["published_at"].as_str().map(str::to_string);
            out.push((pid.to_string(), title, journal, pub_at));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn ingest_dataverse(
    client: &Client,
    out_root: &Path,
    tier_b_full: bool,
    cfg: &IngestConfig,
    quota: usize,
    max_bytes: u64,
    delay: Duration,
    summary: &mut IngestSummary,
) -> Result<(), String> {
    // Build the ordered list of `(base_url, label, subtree_opt)` targets.
    let mut targets: Vec<(String, String, Option<String>)> = Vec::new();
    if !cfg.dataverse_hosts.is_empty() {
        for host in &cfg.dataverse_hosts {
            let base = host.trim_end_matches('/').to_string();
            let label = FEDERATED_DATAVERSE_HOSTS
                .iter()
                .find(|(h, _)| *h == base)
                .map_or_else(|| base.clone(), |(_, l)| (*l).to_string());
            if !cfg.collections.is_empty() {
                for sub in &cfg.collections {
                    targets.push((base.clone(), sub.clone(), Some(sub.clone())));
                }
            } else {
                targets.push((base, label, cfg.subtree.clone()));
            }
        }
    } else if !cfg.collections.is_empty() {
        for sub in &cfg.collections {
            targets.push((
                HARVARD_DATAVERSE_HOST.to_string(),
                sub.clone(),
                Some(sub.clone()),
            ));
        }
    } else if cfg.high_yield {
        for &sub in HIGH_YIELD_DATAVERSE_COLLECTIONS {
            targets.push((
                HARVARD_DATAVERSE_HOST.to_string(),
                sub.to_string(),
                Some(sub.to_string()),
            ));
        }
        for &(host, label) in FEDERATED_DATAVERSE_HOSTS {
            targets.push((host.to_string(), label.to_string(), None));
        }
    } else {
        targets.push((
            HARVARD_DATAVERSE_HOST.to_string(),
            "Harvard Dataverse".to_string(),
            cfg.subtree.clone(),
        ));
    }

    // File-index `.do` search guarantees nearly 100% of candidate DOIs actually carry Stata `.do`
    // files when using the default `stata` query; honor explicit non-default `--query` values via
    // dataset search so caller selectors are never silently ignored.
    let use_file_search = cfg.query.eq_ignore_ascii_case("stata");

    let dv_order_param: Option<&str> = match cfg.dataverse_order.as_deref() {
        None => None,
        Some(v) if v.eq_ignore_ascii_case("asc") => Some("asc"),
        Some(v) if v.eq_ignore_ascii_case("desc") => Some("desc"),
        Some(other) => {
            return Err(format!(
                "invalid dataverse_order `{other}` (expected `asc` or `desc`)"
            ));
        }
    };

    let hard_cap = if use_file_search { 100_000 } else { 25_000 };
    if cfg.dataverse_start >= hard_cap {
        return Err(format!(
            "invalid dataverse_start {}: must be less than pagination cap {hard_cap} for {} search",
            cfg.dataverse_start,
            if use_file_search { "file" } else { "dataset" }
        ));
    }

    let mut fetched_here = 0usize;
    let mut seen_pids: BTreeSet<String> = BTreeSet::new();
    let mut blocked_hosts: BTreeSet<String> = BTreeSet::new();
    let mut last_request_by_host: BTreeMap<String, Instant> = BTreeMap::new();

    for (t_idx, (base_host, fallback_journal, subtree_opt)) in targets.iter().enumerate() {
        if fetched_here >= quota {
            break;
        }
        if blocked_hosts.contains(base_host) {
            continue;
        }
        let is_harvard = base_host == HARVARD_DATAVERSE_HOST;
        let source_kind = if is_harvard {
            ArchiveSource::HarvardDataverse
        } else {
            ArchiveSource::DataverseFederation
        };
        // Keep Harvard Dataverse well below AWS WAF burst limits.
        let host_delay = if is_harvard {
            delay.max(Duration::from_millis(500))
        } else {
            delay
        };
        let remaining_targets = targets[t_idx..]
            .iter()
            .filter(|(h, _, _)| !blocked_hosts.contains(h))
            .count()
            .max(1);
        let remaining_quota = quota.saturating_sub(fetched_here);
        let target_limit = remaining_quota
            .div_ceil(remaining_targets)
            .max(60)
            .min(remaining_quota);
        let mut fetched_in_target = 0usize;
        let mut consecutive_403 = 0usize;
        let mut start = cfg.dataverse_start;
        let per_page = if use_file_search { 100usize } else { 25usize };
        let window = if use_file_search {
            target_limit.saturating_mul(100).clamp(5_000, 100_000)
        } else {
            target_limit.saturating_mul(20).clamp(1_000, 15_000)
        };
        let max_start = start.saturating_add(window).min(hard_cap);

        while fetched_in_target < target_limit && fetched_here < quota && start < max_start {
            if !host_delay.is_zero()
                && let Some(prev) = last_request_by_host.get(base_host)
            {
                let elapsed = prev.elapsed();
                if elapsed < host_delay {
                    thread::sleep(host_delay - elapsed);
                }
            }
            last_request_by_host.insert(base_host.clone(), Instant::now());
            let mut url = if use_file_search {
                format!("{base_host}/api/search?q=*.do&type=file&per_page={per_page}&start={start}")
            } else {
                format!(
                    "{base_host}/api/search?q={}&type=dataset&per_page={per_page}&start={start}",
                    urlencoding_simple(&cfg.query)
                )
            };
            if let Some(sub) = subtree_opt {
                url.push_str("&subtree=");
                url.push_str(&urlencoding_simple(sub));
            }
            if let Some(dir) = dv_order_param {
                url.push_str("&sort=date&order=");
                url.push_str(dir);
            }
            let Some(resp) = get_with_backoff(client, &url) else {
                break;
            };
            if resp.status().as_u16() == 403 {
                eprintln!(
                    "[crater ingest dv] host={base_host} returned HTTP 403; moving to next host"
                );
                blocked_hosts.insert(base_host.clone());
                break;
            }
            if !resp.status().is_success() {
                break;
            }
            let Ok(json) = resp.json::<Value>() else {
                break;
            };
            let items = json["data"]["items"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if items.is_empty() {
                break;
            }
            start += items.len();

            let candidates =
                extract_dataverse_candidates(&items, use_file_search, fallback_journal);
            for (pid, title, journal, pub_at) in candidates {
                if fetched_in_target >= target_limit || fetched_here >= quota {
                    break;
                }
                let doi = normalize_doi(&pid);
                if !seen_pids.insert(doi.clone()) {
                    continue;
                }
                let slug = doi_slug(&doi);
                let dep_dir = out_root.join(&slug);
                if dep_dir.join("manifest.json").is_file() {
                    summary.deposits_skipped_existing += 1;
                    continue;
                }

                thread::sleep(host_delay);
                let meta_url = format!(
                    "{base_host}/api/datasets/:persistentId/?persistentId={}",
                    urlencoding_simple(&pid)
                );
                let Some(mresp) = get_with_backoff(client, &meta_url) else {
                    continue;
                };
                if mresp.status().as_u16() == 403 {
                    consecutive_403 += 1;
                    if consecutive_403 >= 3 {
                        eprintln!(
                            "[crater ingest dv] host={base_host} hit repeated HTTP 403; advancing"
                        );
                        blocked_hosts.insert(base_host.clone());
                        break;
                    }
                    continue;
                }
                if !mresp.status().is_success() {
                    continue;
                }
                consecutive_403 = 0;
                let Ok(meta) = mresp.json::<Value>() else {
                    continue;
                };
                let latest = &meta["data"]["latestVersion"];
                let files = latest["files"].as_array().cloned().unwrap_or_default();
                if files.is_empty() {
                    continue;
                }

                let mut total_remote = 0u64;
                let mut script_entries = Vec::new();
                let mut all_entries = Vec::new();
                let mut all_rel_names = Vec::new();
                for f in &files {
                    let df = &f["dataFile"];
                    let Some(fid) = df["id"].as_u64() else {
                        continue;
                    };
                    // Dataverse converts uploaded `.dta` files into tabular `.tab` derivatives;
                    // recover the original filename and request `?format=original` so Stata
                    // scripts see the genuine `.dta` binary instead of a converted `.tab` file.
                    let is_tabular_ingested = df["originalFileFormat"].is_string();
                    let fname = df["originalFileName"]
                        .as_str()
                        .or_else(|| df["filename"].as_str())
                        .unwrap_or("unnamed");
                    let fsize = df["originalFileSize"]
                        .as_u64()
                        .or_else(|| df["filesize"].as_u64())
                        .unwrap_or(0);
                    let restricted = f["restricted"].as_bool().unwrap_or(false);
                    if restricted {
                        continue;
                    }
                    total_remote = total_remote.saturating_add(fsize);
                    let dir_label = f["directoryLabel"].as_str();
                    let rel = sanitize_rel_path(dir_label, fname);
                    all_rel_names.push(rel.to_string_lossy().into_owned());
                    all_entries.push((fid, rel.clone(), fsize, is_tabular_ingested));
                    if is_stata_script_name(fname) {
                        script_entries.push((fid, rel, fsize, is_tabular_ingested));
                    }
                }

                let has_zip = all_entries
                    .iter()
                    .any(|(_, rel, _, _)| is_zip_name(&rel.to_string_lossy()));
                if script_entries.is_empty() && !(tier_b_full && has_zip) {
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_data_payload(&all_rel_names)
                {
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }
                if tier_b_full && (total_remote > max_bytes || all_entries.len() > 200) {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }

                let to_download = if tier_b_full {
                    &all_entries
                } else {
                    &script_entries
                };
                let Some(stage_dir) = create_staging_dir(out_root, &slug) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };

                let mut remaining_unpacked = max_bytes.saturating_mul(6).min(1024 * 1024 * 1024);
                let download_cap = if tier_b_full {
                    max_bytes
                } else {
                    32 * 1024 * 1024
                };
                let mut downloaded_bytes = 0u64;
                let mut saved_scripts = Vec::new();
                let mut saved_all = Vec::new();
                let mut scratch_summary = IngestSummary::default();
                let mut hit_size_cap = false;
                let mut had_failure = false;

                for (fid, rel, _sz, is_tabular_ingested) in to_download {
                    let remaining_dl = download_cap.saturating_sub(downloaded_bytes);
                    if remaining_dl == 0 {
                        hit_size_cap = true;
                        break;
                    }
                    thread::sleep(if is_harvard {
                        host_delay
                    } else {
                        host_delay / 2
                    });
                    let dl_url = if *is_tabular_ingested {
                        format!("{base_host}/api/access/datafile/{fid}?format=original")
                    } else {
                        format!("{base_host}/api/access/datafile/{fid}")
                    };
                    let Some(dresp) = get_with_backoff(client, &dl_url) else {
                        had_failure = true;
                        break;
                    };
                    if !dresp.status().is_success() {
                        had_failure = true;
                        break;
                    }
                    let Some(bytes) = read_response_capped(dresp, remaining_dl) else {
                        hit_size_cap = true;
                        break;
                    };
                    let dest = stage_dir.join(rel);
                    if let Some(parent) = dest.parent()
                        && std::fs::create_dir_all(parent).is_err()
                    {
                        had_failure = true;
                        break;
                    }
                    if std::fs::write(&dest, &bytes).is_err() {
                        had_failure = true;
                        break;
                    }
                    let len = bytes.len() as u64;
                    downloaded_bytes += len;
                    scratch_summary.total_bytes_downloaded += len;
                    let rel_s = rel.to_string_lossy().into_owned();
                    if is_stata_script_name(&rel_s) {
                        saved_scripts.push(rel_s.clone());
                        scratch_summary.scripts_downloaded += 1;
                    }
                    saved_all.push(rel_s.clone());
                    if tier_b_full && is_zip_name(&rel_s) {
                        let zip_stem = dest
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("archive");
                        match extract_zip_safely(
                            &bytes,
                            zip_stem,
                            &stage_dir,
                            dest.parent().unwrap_or(&stage_dir),
                            &mut remaining_unpacked,
                            &mut saved_scripts,
                            &mut saved_all,
                            &mut scratch_summary,
                        ) {
                            ZipExtractOutcome::Complete => {}
                            ZipExtractOutcome::BudgetExceeded => {
                                hit_size_cap = true;
                                break;
                            }
                            ZipExtractOutcome::Error => {
                                had_failure = true;
                                break;
                            }
                        }
                    }
                }
                if hit_size_cap {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }
                if had_failure {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }

                saved_scripts.sort();
                saved_scripts.dedup();
                saved_all.sort();
                saved_all.dedup();
                if saved_scripts.is_empty() {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_extracted_data_payload(&saved_all)
                {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }

                let raw_license = latest["license"]["name"]
                    .as_str()
                    .or_else(|| latest["termsOfUse"].as_str())
                    .map(str::to_string);
                let year =
                    extract_year(pub_at.as_deref().or_else(|| latest["releaseTime"].as_str()));

                let manifest = DepositManifest {
                    doi,
                    slug,
                    source: source_kind,
                    title,
                    journal,
                    year,
                    license: LicenseKind::normalize(raw_license.as_deref()),
                    raw_license,
                    total_bytes_remote: total_remote,
                    downloaded_bytes,
                    script_files: saved_scripts,
                    all_files: saved_all,
                };
                if commit_staged_deposit(&stage_dir, &dep_dir, &manifest, summary) {
                    summary.deposits_fetched += 1;
                    summary.scripts_downloaded += scratch_summary.scripts_downloaded;
                    summary.total_bytes_downloaded += scratch_summary.total_bytes_downloaded;
                    fetched_here += 1;
                    fetched_in_target += 1;
                    if summary.deposits_fetched.is_multiple_of(25) {
                        eprintln!(
                            "[crater ingest dv] host={base_host} fetched={} existing={} scripts={} no_data={} too_large={} incomplete={}",
                            summary.deposits_fetched,
                            summary.deposits_skipped_existing,
                            summary.scripts_downloaded,
                            summary.deposits_skipped_no_data,
                            summary.deposits_skipped_too_large,
                            summary.deposits_skipped_incomplete,
                        );
                    }
                }
            }
            if blocked_hosts.contains(base_host) {
                break;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn ingest_zenodo(
    client: &Client,
    out_root: &Path,
    tier_b_full: bool,
    cfg: &IngestConfig,
    quota: usize,
    max_bytes: u64,
    delay: Duration,
    summary: &mut IngestSummary,
) -> Result<(), String> {
    let queries: Vec<String> = if cfg.high_yield && cfg.query.eq_ignore_ascii_case("stata") {
        HIGH_YIELD_ZENODO_QUERIES
            .iter()
            .map(|q| (*q).to_string())
            .collect()
    } else {
        vec![format!("{} .do", cfg.query)]
    };

    let mut fetched_here = 0usize;
    let mut seen_dois: BTreeSet<String> = BTreeSet::new();

    for query in &queries {
        if fetched_here >= quota {
            break;
        }
        let mut page = 1usize;
        while fetched_here < quota && page <= 100 {
            if page > 1 && !delay.is_zero() {
                thread::sleep(delay);
            }
            let url = format!(
                "https://zenodo.org/api/records?q={}&size=25&page={page}",
                urlencoding_simple(query)
            );
            let Some(resp) = get_with_backoff(client, &url) else {
                break;
            };
            if !resp.status().is_success() {
                break;
            }
            let Ok(json) = resp.json::<Value>() else {
                break;
            };
            let hits = json["hits"]["hits"].as_array().cloned().unwrap_or_default();
            if hits.is_empty() {
                break;
            }
            page += 1;

            for hit in hits {
                if fetched_here >= quota {
                    break;
                }
                let Some(doi_raw) = hit["doi"].as_str() else {
                    continue;
                };
                let doi = normalize_doi(doi_raw);
                if !seen_dois.insert(doi.clone()) {
                    continue;
                }
                let slug = doi_slug(&doi);
                let dep_dir = out_root.join(&slug);
                if dep_dir.join("manifest.json").is_file() {
                    summary.deposits_skipped_existing += 1;
                    continue;
                }
                let files = hit["files"].as_array().cloned().unwrap_or_default();
                if files.is_empty() {
                    continue;
                }

                let mut total_remote = 0u64;
                let mut script_entries = Vec::new();
                let mut all_entries = Vec::new();
                let mut all_rel_names = Vec::new();
                for f in &files {
                    let fname = f["key"].as_str().unwrap_or("unnamed");
                    let fsize = f["size"].as_u64().unwrap_or(0);
                    let Some(dl) = f["links"]["self"].as_str() else {
                        continue;
                    };
                    total_remote = total_remote.saturating_add(fsize);
                    let rel = sanitize_rel_path(None, fname);
                    all_rel_names.push(rel.to_string_lossy().into_owned());
                    all_entries.push((dl.to_string(), rel.clone(), fsize));
                    if is_stata_script_name(fname) {
                        script_entries.push((dl.to_string(), rel, fsize));
                    }
                }

                let has_zip = all_entries
                    .iter()
                    .any(|(_, rel, _)| is_zip_name(&rel.to_string_lossy()));
                if script_entries.is_empty() && !(tier_b_full && has_zip) {
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_data_payload(&all_rel_names)
                {
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }
                if tier_b_full && (total_remote > max_bytes || all_entries.len() > 200) {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }

                let to_download = if tier_b_full {
                    &all_entries
                } else {
                    &script_entries
                };
                let Some(stage_dir) = create_staging_dir(out_root, &slug) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };

                let mut remaining_unpacked = max_bytes.saturating_mul(6).min(1024 * 1024 * 1024);
                let download_cap = if tier_b_full {
                    max_bytes
                } else {
                    32 * 1024 * 1024
                };
                let mut downloaded_bytes = 0u64;
                let mut saved_scripts = Vec::new();
                let mut saved_all = Vec::new();
                let mut scratch_summary = IngestSummary::default();
                let mut hit_size_cap = false;
                let mut had_failure = false;

                for (dl, rel, _sz) in to_download {
                    let remaining_dl = download_cap.saturating_sub(downloaded_bytes);
                    if remaining_dl == 0 {
                        hit_size_cap = true;
                        break;
                    }
                    thread::sleep(delay / 2);
                    let Some(dresp) = get_with_backoff(client, dl) else {
                        had_failure = true;
                        break;
                    };
                    if !dresp.status().is_success() {
                        had_failure = true;
                        break;
                    }
                    let Some(bytes) = read_response_capped(dresp, remaining_dl) else {
                        hit_size_cap = true;
                        break;
                    };
                    let dest = stage_dir.join(rel);
                    if let Some(parent) = dest.parent()
                        && std::fs::create_dir_all(parent).is_err()
                    {
                        had_failure = true;
                        break;
                    }
                    if std::fs::write(&dest, &bytes).is_err() {
                        had_failure = true;
                        break;
                    }
                    let len = bytes.len() as u64;
                    downloaded_bytes += len;
                    scratch_summary.total_bytes_downloaded += len;
                    let rel_s = rel.to_string_lossy().into_owned();
                    if is_stata_script_name(&rel_s) {
                        saved_scripts.push(rel_s.clone());
                        scratch_summary.scripts_downloaded += 1;
                    }
                    saved_all.push(rel_s.clone());
                    if tier_b_full && is_zip_name(&rel_s) {
                        let zip_stem = dest
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("archive");
                        match extract_zip_safely(
                            &bytes,
                            zip_stem,
                            &stage_dir,
                            dest.parent().unwrap_or(&stage_dir),
                            &mut remaining_unpacked,
                            &mut saved_scripts,
                            &mut saved_all,
                            &mut scratch_summary,
                        ) {
                            ZipExtractOutcome::Complete => {}
                            ZipExtractOutcome::BudgetExceeded => {
                                hit_size_cap = true;
                                break;
                            }
                            ZipExtractOutcome::Error => {
                                had_failure = true;
                                break;
                            }
                        }
                    }
                }
                if hit_size_cap {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }
                if had_failure {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }

                saved_scripts.sort();
                saved_scripts.dedup();
                saved_all.sort();
                saved_all.dedup();
                if saved_scripts.is_empty() {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_extracted_data_payload(&saved_all)
                {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }

                let md = &hit["metadata"];
                let raw_license = md["license"]["id"].as_str().map(str::to_string);
                let title = md["title"].as_str().unwrap_or("").to_string();
                let journal = md["journal"]["title"]
                    .as_str()
                    .unwrap_or("Zenodo")
                    .to_string();
                let year = extract_year(md["publication_date"].as_str());

                let manifest = DepositManifest {
                    doi,
                    slug,
                    source: ArchiveSource::Zenodo,
                    title,
                    journal,
                    year,
                    license: LicenseKind::normalize(raw_license.as_deref()),
                    raw_license,
                    total_bytes_remote: total_remote,
                    downloaded_bytes,
                    script_files: saved_scripts,
                    all_files: saved_all,
                };
                if commit_staged_deposit(&stage_dir, &dep_dir, &manifest, summary) {
                    summary.deposits_fetched += 1;
                    summary.scripts_downloaded += scratch_summary.scripts_downloaded;
                    summary.total_bytes_downloaded += scratch_summary.total_bytes_downloaded;
                    fetched_here += 1;
                    if summary.deposits_fetched.is_multiple_of(25) {
                        eprintln!(
                            "[crater ingest zenodo] query={query:?} fetched={} existing={} scripts={} no_data={} too_large={} incomplete={}",
                            summary.deposits_fetched,
                            summary.deposits_skipped_existing,
                            summary.scripts_downloaded,
                            summary.deposits_skipped_no_data,
                            summary.deposits_skipped_too_large,
                            summary.deposits_skipped_incomplete,
                        );
                    }
                }
                thread::sleep(delay);
            }
        }
    }
    Ok(())
}

fn head_content_length(client: &Client, url: &str) -> Option<u64> {
    let resp = client.head(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn resolve_relative_api_url(base: &str, href: &str) -> Option<String> {
    let trimmed = href.trim();
    if !trimmed.starts_with('/') || trimmed.starts_with("//") {
        return None;
    }
    Some(format!("{base}{trimmed}"))
}

fn extract_osf_doi(node: &Value, node_id: &str) -> String {
    if let Some(ids) = node["embeds"]["identifiers"]["data"].as_array() {
        for item in ids {
            let cat = item["attributes"]["category"].as_str().unwrap_or("");
            let val = item["attributes"]["value"].as_str().unwrap_or("").trim();
            if !val.is_empty() && (cat.eq_ignore_ascii_case("doi") || val.starts_with("10.")) {
                return normalize_doi(val);
            }
        }
    }
    normalize_doi(&format!("10.17605/osf.io/{node_id}"))
}

#[allow(clippy::too_many_arguments)]
fn collect_osf_files(
    client: &Client,
    base: &str,
    start_url: &str,
    subdir: &str,
    depth: usize,
    allow_loopback: bool,
    delay: Duration,
    folders_visited: &mut usize,
    entries: &mut Vec<(String, PathBuf, u64)>,
    truncated: &mut bool,
    listing_failed: &mut bool,
) {
    const MAX_DEPTH: usize = 3;
    const MAX_FOLDERS: usize = 8;
    const MAX_FILES: usize = 200;
    const MAX_PAGES: usize = 3;

    if depth > MAX_DEPTH || *folders_visited >= MAX_FOLDERS || entries.len() >= MAX_FILES {
        *truncated = true;
        return;
    }
    *folders_visited += 1;

    let mut next_url = Some(start_url.to_string());
    let mut pages = 0usize;
    while let Some(url) = next_url.take() {
        if pages >= MAX_PAGES || entries.len() >= MAX_FILES {
            *truncated = true;
            break;
        }
        if !is_same_origin(&url, base) {
            *listing_failed = true;
            break;
        }
        pages += 1;
        if !delay.is_zero() {
            thread::sleep(delay / 2);
        }
        let Some(resp) = get_with_backoff(client, &url) else {
            *listing_failed = true;
            break;
        };
        if !resp.status().is_success() {
            *listing_failed = true;
            break;
        }
        let Some(json) = read_json_capped(resp, 8 * 1024 * 1024) else {
            *listing_failed = true;
            break;
        };
        let items = json["data"].as_array().cloned().unwrap_or_default();
        for item in items {
            let kind = item["attributes"]["kind"].as_str().unwrap_or("");
            let name = item["attributes"]["name"].as_str().unwrap_or("").trim();
            if name.is_empty() || name == "." || name == ".." {
                continue;
            }
            if kind == "folder" {
                if depth >= MAX_DEPTH || *folders_visited >= MAX_FOLDERS {
                    *truncated = true;
                    continue;
                }
                let Some(child_href) =
                    item["relationships"]["files"]["links"]["related"]["href"].as_str()
                else {
                    *listing_failed = true;
                    continue;
                };
                if !is_same_origin(child_href, base) {
                    *listing_failed = true;
                    continue;
                }
                let child_subdir = if subdir.is_empty() {
                    name.to_string()
                } else {
                    format!("{subdir}/{name}")
                };
                collect_osf_files(
                    client,
                    base,
                    child_href,
                    &child_subdir,
                    depth + 1,
                    allow_loopback,
                    delay,
                    folders_visited,
                    entries,
                    truncated,
                    listing_failed,
                );
            } else if kind == "file" {
                if entries.len() >= MAX_FILES {
                    *truncated = true;
                    break;
                }
                let Some(dl) = item["links"]["download"].as_str() else {
                    *listing_failed = true;
                    continue;
                };
                if !is_allowed_download_url(dl, allow_loopback) {
                    *listing_failed = true;
                    continue;
                }
                let size = item["attributes"]["size"].as_u64().unwrap_or(0);
                let dir_opt = (!subdir.is_empty()).then_some(subdir);
                let rel = sanitize_rel_path(dir_opt, name);
                entries.push((dl.to_string(), rel, size));
            }
        }
        if let Some(n) = json["links"]["next"].as_str() {
            if is_same_origin(n, base) {
                next_url = Some(n.to_string());
            } else {
                *listing_failed = true;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn ingest_osf(
    client: &Client,
    out_root: &Path,
    tier_b_full: bool,
    cfg: &IngestConfig,
    quota: usize,
    max_bytes: u64,
    delay: Duration,
    summary: &mut IngestSummary,
) -> Result<(), String> {
    let base = cfg
        .osf_base_url
        .as_deref()
        .unwrap_or(OSF_API_BASE)
        .trim_end_matches('/');
    let allow_loopback = cfg.osf_base_url.is_some();

    let queries: Vec<(String, String, String)> =
        if cfg.high_yield && cfg.query.eq_ignore_ascii_case("stata") {
            HIGH_YIELD_OSF_QUERIES
                .iter()
                .map(|(k, f, v)| ((*k).to_string(), (*f).to_string(), (*v).to_string()))
                .collect()
        } else {
            vec![
                ("nodes".into(), "description".into(), cfg.query.clone()),
                ("nodes".into(), "title".into(), cfg.query.clone()),
            ]
        };

    let mut fetched_here = 0usize;
    let mut seen_dois: BTreeSet<String> = BTreeSet::new();

    for (kind, field, val) in &queries {
        if fetched_here >= quota {
            break;
        }
        let mut next_url = Some(format!(
            "{base}/{kind}/?filter[{field}]={}&filter[public]=true&embed=license&embed=identifiers&page[size]=25",
            urlencoding_simple(val)
        ));
        let mut page = 0usize;
        while let Some(url) = next_url.take() {
            if fetched_here >= quota || page >= 40 || !is_same_origin(&url, base) {
                break;
            }
            if page > 0 && !delay.is_zero() {
                thread::sleep(delay);
            }
            page += 1;
            let Some(resp) = get_with_backoff(client, &url) else {
                break;
            };
            if !resp.status().is_success() {
                break;
            }
            let Some(json) = read_json_capped(resp, 16 * 1024 * 1024) else {
                break;
            };
            let nodes = json["data"].as_array().cloned().unwrap_or_default();
            if nodes.is_empty() {
                break;
            }
            if let Some(n) = json["links"]["next"].as_str()
                && is_same_origin(n, base)
            {
                next_url = Some(n.to_string());
            }

            for node in nodes {
                if fetched_here >= quota {
                    break;
                }
                let Some(node_id) = node["id"].as_str().map(str::trim) else {
                    continue;
                };
                if node_id.is_empty()
                    || !node_id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    continue;
                }
                // Firewall hygiene: skip registrations, forks, AND sub-components because they
                // share an upstream OSF root project under distinct DOIs that could straddle the
                // Dev / Hold-Out split. Keep only top-level root OSF projects (1 deposit per root).
                let has_parent = node["relationships"]["parent"]["data"]["id"].is_string();
                let root_differs = node["relationships"]["root"]["data"]["id"]
                    .as_str()
                    .is_some_and(|r| !r.is_empty() && r != node_id);
                if node["type"].as_str() == Some("registrations")
                    || node["attributes"]["registration"].as_bool() == Some(true)
                    || node["attributes"]["fork"].as_bool() == Some(true)
                    || node["relationships"]["registered_from"]["data"]["id"].is_string()
                    || has_parent
                    || root_differs
                {
                    continue;
                }
                let doi = extract_osf_doi(&node, node_id);
                if !seen_dois.insert(doi.clone()) {
                    continue;
                }
                let slug = doi_slug(&doi);
                let dep_dir = out_root.join(&slug);
                if dep_dir.join("manifest.json").is_file() {
                    summary.deposits_skipped_existing += 1;
                    continue;
                }

                let files_url = format!("{base}/{kind}/{node_id}/files/osfstorage/?page[size]=50");
                let mut all_entries = Vec::new();
                let mut folders_visited = 0usize;
                let mut truncated = false;
                let mut listing_failed = false;
                collect_osf_files(
                    client,
                    base,
                    &files_url,
                    "",
                    0,
                    allow_loopback,
                    delay,
                    &mut folders_visited,
                    &mut all_entries,
                    &mut truncated,
                    &mut listing_failed,
                );
                if listing_failed {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }
                if truncated && tier_b_full {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }
                if all_entries.is_empty() {
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }

                let mut total_remote = 0u64;
                let mut script_entries = Vec::new();
                let mut all_rel_names = Vec::new();
                for (dl, rel, sz) in &all_entries {
                    total_remote = total_remote.saturating_add(*sz);
                    let rel_s = rel.to_string_lossy().into_owned();
                    if is_stata_script_name(&rel_s) {
                        script_entries.push((dl.clone(), rel.clone(), *sz));
                    }
                    all_rel_names.push(rel_s);
                }
                let has_zip = all_rel_names.iter().any(|n| is_zip_name(n));
                if script_entries.is_empty() && !(tier_b_full && has_zip) {
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_data_payload(&all_rel_names)
                {
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }
                if tier_b_full && (total_remote > max_bytes || all_entries.len() > 200) {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }

                let to_download = if tier_b_full {
                    &all_entries
                } else {
                    &script_entries
                };
                let Some(stage_dir) = create_staging_dir(out_root, &slug) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };

                let mut remaining_unpacked = max_bytes.saturating_mul(6).min(1024 * 1024 * 1024);
                let download_cap = if tier_b_full {
                    max_bytes
                } else {
                    32 * 1024 * 1024
                };
                let mut downloaded_bytes = 0u64;
                let mut saved_scripts = Vec::new();
                let mut saved_all = Vec::new();
                let mut scratch_summary = IngestSummary::default();
                let mut hit_size_cap = false;
                let mut had_failure = false;

                for (dl, rel, _sz) in to_download {
                    let remaining_dl = download_cap.saturating_sub(downloaded_bytes);
                    if remaining_dl == 0 {
                        hit_size_cap = true;
                        break;
                    }
                    if !delay.is_zero() {
                        thread::sleep(delay / 2);
                    }
                    let Some(dresp) = get_with_backoff(client, dl) else {
                        had_failure = true;
                        break;
                    };
                    if !dresp.status().is_success() {
                        had_failure = true;
                        break;
                    }
                    let Some(bytes) = read_response_capped(dresp, remaining_dl) else {
                        hit_size_cap = true;
                        break;
                    };
                    let dest = stage_dir.join(rel);
                    if let Some(parent) = dest.parent()
                        && std::fs::create_dir_all(parent).is_err()
                    {
                        had_failure = true;
                        break;
                    }
                    if std::fs::write(&dest, &bytes).is_err() {
                        had_failure = true;
                        break;
                    }
                    let len = bytes.len() as u64;
                    downloaded_bytes += len;
                    scratch_summary.total_bytes_downloaded += len;
                    let rel_s = rel.to_string_lossy().into_owned();
                    if is_stata_script_name(&rel_s) {
                        saved_scripts.push(rel_s.clone());
                        scratch_summary.scripts_downloaded += 1;
                    }
                    saved_all.push(rel_s.clone());
                    if tier_b_full && is_zip_name(&rel_s) {
                        let zip_stem = dest
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("archive");
                        match extract_zip_safely(
                            &bytes,
                            zip_stem,
                            &stage_dir,
                            dest.parent().unwrap_or(&stage_dir),
                            &mut remaining_unpacked,
                            &mut saved_scripts,
                            &mut saved_all,
                            &mut scratch_summary,
                        ) {
                            ZipExtractOutcome::Complete => {}
                            ZipExtractOutcome::BudgetExceeded => {
                                hit_size_cap = true;
                                break;
                            }
                            ZipExtractOutcome::Error => {
                                had_failure = true;
                                break;
                            }
                        }
                    }
                }
                if hit_size_cap {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }
                if had_failure {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }

                saved_scripts.sort();
                saved_scripts.dedup();
                saved_all.sort();
                saved_all.dedup();
                if saved_scripts.is_empty() {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_extracted_data_payload(&saved_all)
                {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }

                let title = node["attributes"]["title"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let raw_license = node["embeds"]["license"]["data"]["attributes"]["name"]
                    .as_str()
                    .map(str::to_string);
                let year = extract_year(node["attributes"]["date_created"].as_str());
                let journal = if kind == "registrations" {
                    "OSF Registries".to_string()
                } else {
                    "OSF".to_string()
                };
                let manifest = DepositManifest {
                    doi,
                    slug,
                    source: ArchiveSource::Osf,
                    title,
                    journal,
                    year,
                    license: LicenseKind::normalize(raw_license.as_deref()),
                    raw_license,
                    total_bytes_remote: total_remote.max(downloaded_bytes),
                    downloaded_bytes,
                    script_files: saved_scripts,
                    all_files: saved_all,
                };
                if commit_staged_deposit(&stage_dir, &dep_dir, &manifest, summary) {
                    summary.deposits_fetched += 1;
                    summary.scripts_downloaded += scratch_summary.scripts_downloaded;
                    summary.total_bytes_downloaded += scratch_summary.total_bytes_downloaded;
                    fetched_here += 1;
                    if summary.deposits_fetched.is_multiple_of(25) {
                        eprintln!(
                            "[crater ingest osf] query={kind}/{field}={val:?} fetched={} existing={} scripts={} no_data={} too_large={}",
                            summary.deposits_fetched,
                            summary.deposits_skipped_existing,
                            summary.scripts_downloaded,
                            summary.deposits_skipped_no_data,
                            summary.deposits_skipped_too_large,
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn ingest_dryad(
    client: &Client,
    out_root: &Path,
    tier_b_full: bool,
    cfg: &IngestConfig,
    quota: usize,
    max_bytes: u64,
    delay: Duration,
    summary: &mut IngestSummary,
) -> Result<(), String> {
    let base = cfg
        .dryad_base_url
        .as_deref()
        .unwrap_or(DRYAD_API_BASE)
        .trim_end_matches('/');
    let token = load_dryad_token(cfg)?;

    let queries: Vec<String> = if cfg.high_yield && cfg.query.eq_ignore_ascii_case("stata") {
        HIGH_YIELD_DRYAD_QUERIES
            .iter()
            .map(|q| (*q).to_string())
            .collect()
    } else {
        vec![cfg.query.clone()]
    };

    let mut fetched_here = 0usize;
    let mut seen_dois: BTreeSet<String> = BTreeSet::new();
    let mut auth_blocked = false;

    for query in &queries {
        if fetched_here >= quota || auth_blocked {
            break;
        }
        let mut page = 1usize;
        while fetched_here < quota && page <= 40 && !auth_blocked {
            if page > 1 && !delay.is_zero() {
                thread::sleep(delay);
            }
            let search_url = format!(
                "{base}/api/v2/search?q={}&per_page=25&page={page}",
                urlencoding_simple(query)
            );
            let Some(resp) = get_with_backoff_bearer(client, &search_url, token.as_deref()) else {
                break;
            };
            if matches!(resp.status().as_u16(), 401 | 403) {
                eprintln!(
                    "[crater ingest dryad] HTTP {} on search API (bearer token missing or expired; set {ENV_DRYAD_TOKEN} or --dryad-token-file); skipping remaining Dryad queries",
                    resp.status().as_u16()
                );
                auth_blocked = true;
                break;
            }
            if !resp.status().is_success() {
                break;
            }
            let Some(json) = read_json_capped(resp, 16 * 1024 * 1024) else {
                break;
            };
            let datasets = json["_embedded"]["stash:datasets"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if datasets.is_empty() {
                break;
            }
            let has_next = json["_links"]["next"]["href"].is_string();
            page += 1;

            for ds in datasets {
                if fetched_here >= quota || auth_blocked {
                    break;
                }
                let Some(raw_id) = ds["identifier"].as_str() else {
                    continue;
                };
                let doi = normalize_doi(raw_id);
                if doi.is_empty() || !seen_dois.insert(doi.clone()) {
                    continue;
                }
                let slug = doi_slug(&doi);
                let dep_dir = out_root.join(&slug);
                if dep_dir.join("manifest.json").is_file() {
                    summary.deposits_skipped_existing += 1;
                    continue;
                }

                let Some(ver_href) = ds["_links"]["stash:version"]["href"].as_str() else {
                    continue;
                };
                let Some(ver_url) = resolve_relative_api_url(base, ver_href) else {
                    continue;
                };
                if !delay.is_zero() {
                    thread::sleep(delay / 2);
                }
                let Some(vresp) = get_with_backoff_bearer(client, &ver_url, token.as_deref())
                else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };
                if matches!(vresp.status().as_u16(), 401 | 403) {
                    eprintln!(
                        "[crater ingest dryad] HTTP {} on version API (bearer token missing or expired); skipping remaining Dryad queries",
                        vresp.status().as_u16()
                    );
                    auth_blocked = true;
                    break;
                }
                if !vresp.status().is_success() {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }
                let Some(vjson) = read_json_capped(vresp, 8 * 1024 * 1024) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };
                let Some(files_href) = vjson["_links"]["stash:files"]["href"].as_str() else {
                    continue;
                };
                let Some(mut next_files_url) = resolve_relative_api_url(base, files_href) else {
                    continue;
                };

                let mut all_entries = Vec::new();
                let mut total_remote = 0u64;
                let mut truncated = false;
                let mut listing_failed = false;
                let mut fpage = 0usize;
                loop {
                    if fpage >= 10 || all_entries.len() > 200 {
                        truncated = true;
                        break;
                    }
                    fpage += 1;
                    if !delay.is_zero() {
                        thread::sleep(delay / 2);
                    }
                    let Some(fresp) =
                        get_with_backoff_bearer(client, &next_files_url, token.as_deref())
                    else {
                        listing_failed = true;
                        break;
                    };
                    if matches!(fresp.status().as_u16(), 401 | 403) {
                        eprintln!(
                            "[crater ingest dryad] HTTP {} on files API (bearer token missing or expired); skipping remaining Dryad queries",
                            fresp.status().as_u16()
                        );
                        auth_blocked = true;
                        break;
                    }
                    if !fresp.status().is_success() {
                        listing_failed = true;
                        break;
                    }
                    let Some(fjson) = read_json_capped(fresp, 8 * 1024 * 1024) else {
                        listing_failed = true;
                        break;
                    };
                    let files = fjson["_embedded"]["stash:files"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    for f in files {
                        let fname = f["path"].as_str().unwrap_or("unnamed");
                        let fsize = f["size"].as_u64().unwrap_or(0);
                        let Some(dl_href) = f["_links"]["stash:download"]["href"].as_str() else {
                            listing_failed = true;
                            continue;
                        };
                        let Some(dl_url) = resolve_relative_api_url(base, dl_href) else {
                            listing_failed = true;
                            continue;
                        };
                        total_remote = total_remote.saturating_add(fsize);
                        let (dir_opt, base_name) = match fname.rsplit_once(['/', '\\']) {
                            Some((d, b)) => (Some(d), b),
                            None => (None, fname),
                        };
                        let rel = sanitize_rel_path(dir_opt, base_name);
                        all_entries.push((dl_url, rel, fsize));
                    }
                    if let Some(nh) = fjson["_links"]["next"]["href"].as_str() {
                        if let Some(nu) = resolve_relative_api_url(base, nh) {
                            next_files_url = nu;
                        } else {
                            listing_failed = true;
                            break;
                        }
                    } else {
                        break;
                    }
                }

                if auth_blocked {
                    break;
                }
                if listing_failed {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }
                if truncated && tier_b_full {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }
                if all_entries.is_empty() {
                    continue;
                }
                let mut script_entries = Vec::new();
                let mut all_rel_names = Vec::new();
                for (dl, rel, sz) in &all_entries {
                    let rel_s = rel.to_string_lossy().into_owned();
                    if is_stata_script_name(&rel_s) {
                        script_entries.push((dl.clone(), rel.clone(), *sz));
                    }
                    all_rel_names.push(rel_s);
                }
                let has_zip = all_rel_names.iter().any(|n| is_zip_name(n));
                if script_entries.is_empty() && !(tier_b_full && has_zip) {
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_data_payload(&all_rel_names)
                {
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }
                if tier_b_full && (total_remote > max_bytes || all_entries.len() > 200) {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }

                let to_download = if tier_b_full {
                    &all_entries
                } else {
                    &script_entries
                };
                let Some(stage_dir) = create_staging_dir(out_root, &slug) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };

                let mut remaining_unpacked = max_bytes.saturating_mul(6).min(1024 * 1024 * 1024);
                let download_cap = if tier_b_full {
                    max_bytes
                } else {
                    32 * 1024 * 1024
                };
                let mut downloaded_bytes = 0u64;
                let mut saved_scripts = Vec::new();
                let mut saved_all = Vec::new();
                let mut scratch_summary = IngestSummary::default();
                let mut hit_size_cap = false;
                let mut had_failure = false;

                for (dl, rel, _sz) in to_download {
                    let remaining_dl = download_cap.saturating_sub(downloaded_bytes);
                    if remaining_dl == 0 {
                        hit_size_cap = true;
                        break;
                    }
                    if !delay.is_zero() {
                        thread::sleep(delay / 2);
                    }
                    let bearer = if is_same_origin(dl, base) {
                        token.as_deref()
                    } else {
                        None
                    };
                    let Some(dresp) = get_with_backoff_bearer(client, dl, bearer) else {
                        had_failure = true;
                        break;
                    };
                    if matches!(dresp.status().as_u16(), 401 | 403) {
                        eprintln!(
                            "[crater ingest dryad] HTTP {} on file download (set {ENV_DRYAD_TOKEN} or --dryad-token-file for official Dryad API downloads); skipping remaining Dryad downloads",
                            dresp.status().as_u16()
                        );
                        auth_blocked = true;
                        break;
                    }
                    if !dresp.status().is_success() {
                        had_failure = true;
                        break;
                    }
                    let Some(bytes) = read_response_capped(dresp, remaining_dl) else {
                        hit_size_cap = true;
                        break;
                    };
                    let dest = stage_dir.join(rel);
                    if let Some(parent) = dest.parent()
                        && std::fs::create_dir_all(parent).is_err()
                    {
                        had_failure = true;
                        break;
                    }
                    if std::fs::write(&dest, &bytes).is_err() {
                        had_failure = true;
                        break;
                    }
                    let len = bytes.len() as u64;
                    downloaded_bytes += len;
                    scratch_summary.total_bytes_downloaded += len;
                    let rel_s = rel.to_string_lossy().into_owned();
                    if is_stata_script_name(&rel_s) {
                        saved_scripts.push(rel_s.clone());
                        scratch_summary.scripts_downloaded += 1;
                    }
                    saved_all.push(rel_s.clone());
                    if tier_b_full && is_zip_name(&rel_s) {
                        let zip_stem = dest
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("archive");
                        match extract_zip_safely(
                            &bytes,
                            zip_stem,
                            &stage_dir,
                            dest.parent().unwrap_or(&stage_dir),
                            &mut remaining_unpacked,
                            &mut saved_scripts,
                            &mut saved_all,
                            &mut scratch_summary,
                        ) {
                            ZipExtractOutcome::Complete => {}
                            ZipExtractOutcome::BudgetExceeded => {
                                hit_size_cap = true;
                                break;
                            }
                            ZipExtractOutcome::Error => {
                                had_failure = true;
                                break;
                            }
                        }
                    }
                }
                if auth_blocked {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    break;
                }
                if hit_size_cap {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }
                if had_failure {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }

                saved_scripts.sort();
                saved_scripts.dedup();
                saved_all.sort();
                saved_all.dedup();
                if saved_scripts.is_empty() {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_extracted_data_payload(&saved_all)
                {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }

                let title = ds["title"].as_str().unwrap_or("").to_string();
                let raw_license = ds["license"].as_str().map(str::to_string);
                let year = extract_year(ds["publicationDate"].as_str());
                let manifest = DepositManifest {
                    doi,
                    slug,
                    source: ArchiveSource::Dryad,
                    title,
                    journal: "Dryad".to_string(),
                    year,
                    license: LicenseKind::normalize(raw_license.as_deref()),
                    raw_license,
                    total_bytes_remote: total_remote.max(downloaded_bytes),
                    downloaded_bytes,
                    script_files: saved_scripts,
                    all_files: saved_all,
                };
                if commit_staged_deposit(&stage_dir, &dep_dir, &manifest, summary) {
                    summary.deposits_fetched += 1;
                    summary.scripts_downloaded += scratch_summary.scripts_downloaded;
                    summary.total_bytes_downloaded += scratch_summary.total_bytes_downloaded;
                    fetched_here += 1;
                    if summary.deposits_fetched.is_multiple_of(25) {
                        eprintln!(
                            "[crater ingest dryad] query={query:?} fetched={} existing={} scripts={} no_data={} too_large={}",
                            summary.deposits_fetched,
                            summary.deposits_skipped_existing,
                            summary.scripts_downloaded,
                            summary.deposits_skipped_no_data,
                            summary.deposits_skipped_too_large,
                        );
                    }
                }
            }
            if !has_next {
                break;
            }
        }
    }
    Ok(())
}

fn extract_worldbank_license(detail: &Value) -> Option<String> {
    let lic = &detail["dataset"]["metadata"]["project_desc"]["license"];
    if let Some(s) = lic.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(s.to_string());
    }
    if let Some(arr) = lic.as_array() {
        for item in arr {
            if let Some(s) = item["name"]
                .as_str()
                .or_else(|| item["uri"].as_str())
                .or_else(|| item.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn is_worldbank_downloadable_name(fname: &str) -> bool {
    let low = fname.to_ascii_lowercase();
    let base = low.rsplit(['/', '\\']).next().unwrap_or(&low);
    if is_doc_text_file(base)
        || base.ends_with(".pdf")
        || base.ends_with(".docx")
        || base.ends_with(".doc")
        || base.ends_with(".html")
        || base.ends_with(".htm")
    {
        return false;
    }
    is_stata_script_name(base) || is_data_file_name(base)
}

#[allow(clippy::too_many_arguments)]
fn ingest_worldbank(
    client: &Client,
    out_root: &Path,
    tier_b_full: bool,
    cfg: &IngestConfig,
    quota: usize,
    max_bytes: u64,
    delay: Duration,
    summary: &mut IngestSummary,
) -> Result<(), String> {
    let base = cfg
        .worldbank_base_url
        .as_deref()
        .unwrap_or(WORLDBANK_REPRO_BASE)
        .trim_end_matches('/');
    let allow_loopback = cfg.worldbank_base_url.is_some();

    let queries: Vec<String> = if cfg.high_yield && cfg.query.eq_ignore_ascii_case("stata") {
        HIGH_YIELD_WORLDBANK_QUERIES
            .iter()
            .map(|q| (*q).to_string())
            .collect()
    } else {
        vec![cfg.query.clone()]
    };

    let mut fetched_here = 0usize;
    let mut seen_dois: BTreeSet<String> = BTreeSet::new();
    let mut seen_idnos: BTreeSet<String> = BTreeSet::new();

    for query in &queries {
        if fetched_here >= quota {
            break;
        }
        let mut offset = 0usize;
        let page_size = 50usize;
        while fetched_here < quota && offset < 5_000 {
            if offset > 0 && !delay.is_zero() {
                thread::sleep(delay);
            }
            let search_url = if query.is_empty() {
                format!("{base}/index.php/api/catalog/search?ps={page_size}&offset={offset}")
            } else {
                format!(
                    "{base}/index.php/api/catalog/search?ps={page_size}&offset={offset}&sk={}",
                    urlencoding_simple(query)
                )
            };
            let Some(resp) = get_with_backoff(client, &search_url) else {
                break;
            };
            if !resp.status().is_success() {
                break;
            }
            let Some(json) = read_json_capped(resp, 16 * 1024 * 1024) else {
                break;
            };
            let rows = json["result"]["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if rows.is_empty() {
                break;
            }
            let found = json["result"]["found"]
                .as_u64()
                .or_else(|| {
                    json["result"]["found"]
                        .as_str()
                        .and_then(|s| s.parse::<u64>().ok())
                })
                .unwrap_or(0) as usize;
            offset += rows.len();

            for row in rows {
                if fetched_here >= quota {
                    break;
                }
                let Some(idno) = row["idno"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if !seen_idnos.insert(idno.to_string()) {
                    continue;
                }
                let raw_doi = row["doi"].as_str().map(str::trim).filter(|s| !s.is_empty());
                let doi = match raw_doi {
                    Some(d) => normalize_doi(d),
                    None => normalize_doi(&format!("10.60572/wb-{idno}")),
                };
                if !seen_dois.insert(doi.clone()) {
                    continue;
                }
                let slug = doi_slug(&doi);
                let dep_dir = out_root.join(&slug);
                if dep_dir.join("manifest.json").is_file() {
                    summary.deposits_skipped_existing += 1;
                    continue;
                }

                if !delay.is_zero() {
                    thread::sleep(delay / 2);
                }
                let res_url = format!(
                    "{base}/index.php/api/catalog/resources/{}",
                    urlencoding_simple(idno)
                );
                let Some(rresp) = get_with_backoff(client, &res_url) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };
                if !rresp.status().is_success() {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }
                let Some(rjson) = read_json_capped(rresp, 8 * 1024 * 1024) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };
                let resources = rjson["resources"].as_array().cloned().unwrap_or_default();
                let mut all_entries = Vec::new();
                let mut script_entries = Vec::new();
                let mut all_rel_names = Vec::new();
                let mut listing_failed = false;
                for res in resources {
                    let is_ext_url = res["is_url"].as_str().is_some_and(|v| v == "1")
                        || res["is_url"].as_u64() == Some(1);
                    if is_ext_url {
                        continue;
                    }
                    let raw_dl_opt = res["url"].as_str().map(str::trim).filter(|s| !s.is_empty());
                    let fname = res["filename"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            raw_dl_opt.and_then(|u| {
                                u.split(['?', '#'])
                                    .next()
                                    .and_then(|p| p.rsplit('/').next())
                            })
                        })
                        .unwrap_or("package.zip");
                    if !is_worldbank_downloadable_name(fname) {
                        continue;
                    }
                    let Some(raw_dl) = raw_dl_opt else {
                        listing_failed = true;
                        continue;
                    };
                    let dl_url = if raw_dl.starts_with('/') {
                        let Some(resolved) = resolve_relative_api_url(base, raw_dl) else {
                            listing_failed = true;
                            continue;
                        };
                        resolved
                    } else {
                        raw_dl.to_string()
                    };
                    if !is_same_origin(&dl_url, base)
                        || !is_allowed_download_url(&dl_url, allow_loopback)
                    {
                        listing_failed = true;
                        continue;
                    }
                    let rel = sanitize_rel_path(None, fname);
                    let rel_s = rel.to_string_lossy().into_owned();
                    all_rel_names.push(rel_s.clone());
                    if is_stata_script_name(&rel_s) {
                        script_entries.push((dl_url.clone(), rel.clone()));
                    }
                    all_entries.push((dl_url, rel));
                }
                if listing_failed {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }

                let has_zip = all_rel_names.iter().any(|n| is_zip_name(n));
                if script_entries.is_empty() && !(tier_b_full && has_zip) {
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_data_payload(&all_rel_names)
                {
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }
                if tier_b_full && all_entries.len() > 200 {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }

                let to_download = if tier_b_full {
                    &all_entries
                } else {
                    &script_entries
                };
                // Pre-download HEAD size check so multi-GB reproducibility bundles are skipped cleanly.
                let mut total_remote = 0u64;
                let mut too_large = false;
                if tier_b_full {
                    for (dl, _) in to_download {
                        if let Some(len) = head_content_length(client, dl) {
                            total_remote = total_remote.saturating_add(len);
                            if total_remote > max_bytes {
                                too_large = true;
                                break;
                            }
                        }
                    }
                }
                if too_large {
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }

                let Some(stage_dir) = create_staging_dir(out_root, &slug) else {
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                };
                let mut remaining_unpacked = max_bytes.saturating_mul(6).min(1024 * 1024 * 1024);
                let download_cap = if tier_b_full {
                    max_bytes
                } else {
                    32 * 1024 * 1024
                };
                let mut downloaded_bytes = 0u64;
                let mut saved_scripts = Vec::new();
                let mut saved_all = Vec::new();
                let mut scratch_summary = IngestSummary::default();
                let mut hit_size_cap = false;
                let mut had_failure = false;

                for (dl, rel) in to_download {
                    let remaining_dl = download_cap.saturating_sub(downloaded_bytes);
                    if remaining_dl == 0 {
                        hit_size_cap = true;
                        break;
                    }
                    if !delay.is_zero() {
                        thread::sleep(delay / 2);
                    }
                    let Some(dresp) = get_with_backoff(client, dl) else {
                        had_failure = true;
                        break;
                    };
                    if !dresp.status().is_success() {
                        had_failure = true;
                        break;
                    }
                    let Some(bytes) = read_response_capped(dresp, remaining_dl) else {
                        hit_size_cap = true;
                        break;
                    };
                    let dest = stage_dir.join(rel);
                    if let Some(parent) = dest.parent()
                        && std::fs::create_dir_all(parent).is_err()
                    {
                        had_failure = true;
                        break;
                    }
                    if std::fs::write(&dest, &bytes).is_err() {
                        had_failure = true;
                        break;
                    }
                    let len = bytes.len() as u64;
                    downloaded_bytes += len;
                    scratch_summary.total_bytes_downloaded += len;
                    let rel_s = rel.to_string_lossy().into_owned();
                    if is_stata_script_name(&rel_s) {
                        saved_scripts.push(rel_s.clone());
                        scratch_summary.scripts_downloaded += 1;
                    }
                    saved_all.push(rel_s.clone());
                    if tier_b_full && is_zip_name(&rel_s) {
                        let zip_stem = dest
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("archive");
                        match extract_zip_safely(
                            &bytes,
                            zip_stem,
                            &stage_dir,
                            dest.parent().unwrap_or(&stage_dir),
                            &mut remaining_unpacked,
                            &mut saved_scripts,
                            &mut saved_all,
                            &mut scratch_summary,
                        ) {
                            ZipExtractOutcome::Complete => {}
                            ZipExtractOutcome::BudgetExceeded => {
                                hit_size_cap = true;
                                break;
                            }
                            ZipExtractOutcome::Error => {
                                had_failure = true;
                                break;
                            }
                        }
                    }
                }
                if hit_size_cap {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_too_large += 1;
                    continue;
                }
                if had_failure {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_incomplete += 1;
                    continue;
                }

                saved_scripts.sort();
                saved_scripts.dedup();
                saved_all.sort();
                saved_all.dedup();
                if saved_scripts.is_empty() {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_scripts += 1;
                    continue;
                }
                if tier_b_full
                    && cfg.skip_zero_data_tier_b
                    && !deposit_has_extracted_data_payload(&saved_all)
                {
                    let _ = std::fs::remove_dir_all(&stage_dir);
                    summary.deposits_skipped_no_data += 1;
                    continue;
                }

                let detail_url =
                    format!("{base}/index.php/api/catalog/{}", urlencoding_simple(idno));
                let raw_license = get_with_backoff(client, &detail_url)
                    .filter(|r| r.status().is_success())
                    .and_then(|r| read_json_capped(r, 4 * 1024 * 1024))
                    .and_then(|d| extract_worldbank_license(&d));
                let title = row["title"].as_str().unwrap_or("").to_string();
                let year = row["year_start"]
                    .as_u64()
                    .and_then(|y| u16::try_from(y).ok())
                    .or_else(|| extract_year(row["year_start"].as_str()));

                let manifest = DepositManifest {
                    doi,
                    slug,
                    source: ArchiveSource::WorldBank,
                    title,
                    journal: "World Bank Reproducible Research".to_string(),
                    year,
                    license: LicenseKind::normalize(raw_license.as_deref()),
                    raw_license,
                    total_bytes_remote: total_remote.max(downloaded_bytes),
                    downloaded_bytes,
                    script_files: saved_scripts,
                    all_files: saved_all,
                };
                if commit_staged_deposit(&stage_dir, &dep_dir, &manifest, summary) {
                    summary.deposits_fetched += 1;
                    summary.scripts_downloaded += scratch_summary.scripts_downloaded;
                    summary.total_bytes_downloaded += scratch_summary.total_bytes_downloaded;
                    fetched_here += 1;
                    if summary.deposits_fetched.is_multiple_of(25) {
                        eprintln!(
                            "[crater ingest worldbank] query={query:?} fetched={} existing={} scripts={} no_data={} too_large={}",
                            summary.deposits_fetched,
                            summary.deposits_skipped_existing,
                            summary.scripts_downloaded,
                            summary.deposits_skipped_no_data,
                            summary.deposits_skipped_too_large,
                        );
                    }
                }
            }
            if found > 0 && offset >= found {
                break;
            }
        }
    }
    Ok(())
}

/// Seed a local directory (e.g. a synthetic test deposit or local public repo) into a Tier A or
/// Tier B root with a structured `manifest.json`.
pub fn seed_local_deposit(
    src_dir: &Path,
    out_root: &Path,
    doi: &str,
    journal: &str,
    year: Option<u16>,
    license: LicenseKind,
    scripts_only: bool,
) -> std::io::Result<DepositManifest> {
    let norm_doi = normalize_doi(doi);
    let slug = doi_slug(&norm_doi);
    let dst_dir = out_root.join(&slug);
    std::fs::create_dir_all(&dst_dir)?;

    let mut script_files = Vec::new();
    let mut all_files = Vec::new();
    let mut downloaded_bytes = 0u64;
    copy_seed_recursive(
        src_dir,
        src_dir,
        &dst_dir,
        scripts_only,
        &mut script_files,
        &mut all_files,
        &mut downloaded_bytes,
    )?;

    let manifest = DepositManifest {
        doi: norm_doi,
        slug,
        source: ArchiveSource::LocalSeed,
        title: format!("Local seed ({doi})"),
        journal: journal.to_string(),
        year,
        license,
        raw_license: None,
        total_bytes_remote: downloaded_bytes,
        downloaded_bytes,
        script_files,
        all_files,
    };
    std::fs::write(
        dst_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )?;
    Ok(manifest)
}

fn copy_seed_recursive(
    root: &Path,
    cur: &Path,
    dst_root: &Path,
    scripts_only: bool,
    scripts: &mut Vec<String>,
    all: &mut Vec<String>,
    bytes: &mut u64,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(cur)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let sp = entry.path();
        if ft.is_dir() {
            copy_seed_recursive(root, &sp, dst_root, scripts_only, scripts, all, bytes)?;
        } else if ft.is_file() {
            let rel = sp.strip_prefix(root).unwrap_or(&sp);
            let rel_s = rel.to_string_lossy().into_owned();
            let is_script = is_stata_script_name(&rel_s);
            if scripts_only && !is_script {
                continue;
            }
            let dp = dst_root.join(rel);
            if let Some(parent) = dp.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let sz = std::fs::copy(&sp, &dp)?;
            *bytes += sz;
            if is_script {
                scripts.push(rel_s.clone());
            }
            all.push(rel_s);
        }
    }
    Ok(())
}

fn urlencoding_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}
