//! CLI entrypoint for the two-tier Rustata Crater corpus harness.
//!
//! Subcommands:
//! - `fetch-tier-a`       — Polite `.do`/`.ado`/`.mata`-only Dataverse & Zenodo ingestion
//! - `census`             — Static Rustata parser + command/SSC + footgun census over Tier A
//! - `stage-ssc`          — Pre-populate offline pure-source SSC `PLUS` cache (`<root>/ssc-plus`)
//! - `stage-stata-native` — Populate isolated Stata-only `PLUS` cache (`<root>/stata-native-plus`)
//! - `fetch-tier-b`       — Bounded full-bundle Dataverse & Zenodo ingestion (`<= --max-deposit-mb`)
//! - `qualify`            — Parallel `stata-se` qualification, taxonomy, caching & locked 75/25 split
//! - `retime-dev-stata`   — Dev-only `stata-se` re-timing (paper-only clock) into a new ref-cache
//! - `run-dev`            — Dev-only Rustata (`threads=1`) parity diffing & root-cause clustering
//! - `eval-holdout`       — Blind Sealed Hold-Out checkpoint evaluation (strict firewall redaction)
//! - `report`             — Assemble unified `crater-report.{json,md}` ledger

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;

use rustata_stata_test::crater::{
    BlindHoldOutCheckpoint, CraterReport, HoldOutFirewall, LicenseKind, LockedPartition,
    census::{TierACensusReport, run_tier_a_census_with_salt},
    default_crater_root, default_ssc_plus_dir, default_stata_native_plus_dir,
    ingest::{IngestConfig, ingest_public_deposits, seed_local_deposit},
    is_valid_cohort_version, normalize_doi, resolve_default_ssc_plus_dir,
    resolve_default_stata_native_plus_dir, resolve_split_salt,
    runner::{
        CraterRunOptions, DevRunReport, QualificationReport, eval_blind_holdout_with_options,
        load_and_validate_partition_for_run, qualify_tier_b_with_options,
        ref_cache_root_for_cohort, retime_dev_stata, run_dev_split_with_options,
    },
    ssc_stage::{StageSscConfig, stage_ssc_packages, stage_stata_native_plus},
    write_crater_report,
};

fn usage() {
    eprintln!(
        "Usage: rustata-crater <subcommand> [options]

Subcommands:
  fetch-tier-a       [--root|--cache-root DIR] [--max-deposits N] [--delay-ms MS] [--query Q] [--subtree S] [--collections A,B] [--dataverse-hosts URL1,URL2] [--dataverse-order asc|desc] [--dataverse-start N] [--high-yield] [--dataverse-only|--zenodo-only|--osf-only|--dryad-only|--worldbank-only] [--no-dataverse] [--no-zenodo] [--no-osf] [--no-dryad] [--no-worldbank] [--dryad-token-file PATH]
  census             [--root|--cache-root DIR] [--out DIR] [--salt SALT]
  stage-ssc          [--root|--cache-root DIR] [--ssc-plus DIR] [--top N] [--packages A,B] [--from-qual PATH] [--no-mata-fallback] [--no-extra-sources] [--replace] [--base-url URL]
  stage-stata-native [--root|--cache-root DIR] [--stata-native-plus DIR] [--ssc-plus DIR|--no-ssc-plus] [--packages A,B] [--replace]
  fetch-tier-b       [--root|--cache-root DIR] [--max-deposits N] [--max-deposit-mb MB] [--delay-ms MS] [--query Q] [--subtree S] [--collections A,B] [--dataverse-hosts URL1,URL2] [--dataverse-order asc|desc] [--dataverse-start N] [--high-yield] [--allow-zero-data] [--dataverse-only|--zenodo-only|--osf-only|--dryad-only|--worldbank-only] [--no-dataverse] [--no-zenodo] [--no-osf] [--no-dryad] [--no-worldbank] [--dryad-token-file PATH]
  seed-local         --src DIR --doi DOI [--root|--cache-root DIR] [--journal J] [--year Y] [--license L] [--scripts-only]
  qualify            [--root|--cache-root DIR] [--ref-cache DIR] [--jobs N] [--timeout-secs S] [--ssc-plus DIR|--no-ssc-plus] [--stata-native-plus DIR|--no-stata-native-plus] [--cohort LABEL] [--v1-partition|--baseline-partition PATH] [--v2-partition PATH] [--allow-baseline-drops] [--salt SALT]
  retime-dev-stata   --out-ref-cache DIR [--root|--cache-root DIR] [--ref-cache DIR] [--jobs N] [--timeout-secs S] [--ssc-plus DIR|--no-ssc-plus] [--stata-native-plus DIR|--no-stata-native-plus] [--salt SALT]
  run-dev            [--root|--cache-root DIR] [--ref-cache DIR] [--cli PATH] [--jobs N] [--threads 1] [--timeout-secs S] [--ssc-plus DIR|--no-ssc-plus] [--stata-native-plus DIR|--no-stata-native-plus] [--salt SALT]
  eval-holdout       [--root|--cache-root DIR] [--ref-cache DIR] [--cli PATH] [--checkpoint LABEL] [--jobs N] [--threads 1] [--timeout-secs S] [--ssc-plus DIR|--no-ssc-plus] [--stata-native-plus DIR|--no-stata-native-plus] [--salt SALT]
  report             [--root|--cache-root DIR] [--out DIR] [--salt SALT]

Split salt (census, qualify, retime-dev-stata, run-dev, eval-holdout, and report over a qualified Tier B):
  The Dev / Hold-Out split salt is secret and has no built-in default. It is read from --salt,
  else RUSTATA_CRATER_SPLIT_SALT, else $XDG_CONFIG_HOME/rustata/crater-split-salt (or
  $HOME/.config/rustata/crater-split-salt when XDG_CONFIG_HOME is unset). Prefer the file:
  --salt is visible in process listings and shell history."
    );
}

fn next_arg(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 || matches!(args[1].as_str(), "-h" | "--help" | "help") {
        usage();
        return Ok(());
    }
    let sub = args[1].as_str();
    let mut root = default_crater_root();
    let mut ref_cache: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut out_ref_cache: Option<PathBuf> = None;
    let mut cli_path = PathBuf::from("target/release/rustata-cli");
    let mut ssc_plus: Option<PathBuf> = None;
    let mut no_ssc_plus = false;
    let mut stata_native_plus: Option<PathBuf> = None;
    let mut no_stata_native_plus = false;
    let mut cohort_version = "v1".to_string();
    let mut v1_partition_path: Option<PathBuf> = None;
    let mut v2_partition_path: Option<PathBuf> = None;
    let mut allow_baseline_drops = false;
    let mut jobs = 4usize;
    let mut threads = 1usize;
    let mut timeout_secs = 180u64;
    let mut timeout_secs_explicit = false;
    let mut salt_flag: Option<String> = None;
    let mut checkpoint = "checkpoint-1".to_string();
    let mut ingest = IngestConfig::default();
    let mut stage_cfg = StageSscConfig::default();
    let mut seed_src: Option<PathBuf> = None;
    let mut seed_doi: Option<String> = None;
    let mut seed_journal = "Local".to_string();
    let mut seed_year: Option<u16> = None;
    let mut seed_license = "CC0".to_string();
    let mut seed_scripts_only = false;

    let mut i = 2usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--root" | "--cache-root" => root = PathBuf::from(next_arg(&args, &mut i, a)?),
            "--ref-cache" => ref_cache = Some(PathBuf::from(next_arg(&args, &mut i, a)?)),
            "--out-ref-cache" => {
                if sub != "retime-dev-stata" {
                    return Err(format!("{a} is only supported by `retime-dev-stata`"));
                }
                out_ref_cache = Some(PathBuf::from(next_arg(&args, &mut i, a)?));
            }
            "--out" => out_dir = Some(PathBuf::from(next_arg(&args, &mut i, a)?)),
            "--cli" => cli_path = PathBuf::from(next_arg(&args, &mut i, a)?),
            "--ssc-plus" => ssc_plus = Some(PathBuf::from(next_arg(&args, &mut i, a)?)),
            "--no-ssc-plus" => no_ssc_plus = true,
            "--stata-native-plus" => {
                stata_native_plus = Some(PathBuf::from(next_arg(&args, &mut i, a)?));
            }
            "--no-stata-native-plus" => no_stata_native_plus = true,
            "--cohort" => {
                cohort_version = next_arg(&args, &mut i, a)?.trim().to_string();
                if !is_valid_cohort_version(&cohort_version) {
                    return Err(format!(
                        "invalid --cohort `{cohort_version}` (expected `v1`, `v2`, ...)"
                    ));
                }
            }
            "--v1-partition" | "--baseline-partition" => {
                v1_partition_path = Some(PathBuf::from(next_arg(&args, &mut i, a)?));
            }
            "--v2-partition" => {
                v2_partition_path = Some(PathBuf::from(next_arg(&args, &mut i, a)?));
            }
            "--allow-baseline-drops" => allow_baseline_drops = true,
            "--from-qual" => {
                stage_cfg.qualification_report = Some(PathBuf::from(next_arg(&args, &mut i, a)?));
            }
            "--no-mata-fallback" => stage_cfg.allow_mata_source_fallback = false,
            "--no-extra-sources" => stage_cfg.allow_extra_sources = false,
            "--top" => {
                stage_cfg.top_n = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --top")?;
            }
            "--packages" => {
                let raw = next_arg(&args, &mut i, a)?;
                stage_cfg.explicit_packages = raw
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--replace" => stage_cfg.replace = true,
            "--base-url" => stage_cfg.base_url_override = Some(next_arg(&args, &mut i, a)?),
            "--collections" => {
                let raw = next_arg(&args, &mut i, a)?;
                ingest.collections = raw
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--dataverse-hosts" => {
                let raw = next_arg(&args, &mut i, a)?;
                ingest.dataverse_hosts = raw
                    .split(',')
                    .map(|s| s.trim().trim_end_matches('/').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--high-yield" => ingest.high_yield = true,
            "--allow-zero-data" => ingest.skip_zero_data_tier_b = false,
            "--jobs" => {
                jobs = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --jobs")?;
            }
            "--threads" => {
                threads = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --threads")?;
                if threads != 1 {
                    return Err(format!(
                        "crater parity evaluation requires --threads 1 (got {threads})"
                    ));
                }
            }
            "--timeout-secs" => {
                timeout_secs = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --timeout-secs")?;
                timeout_secs_explicit = true;
            }
            "--max-deposits" => {
                ingest.max_deposits = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --max-deposits")?;
            }
            "--max-deposit-mb" => {
                ingest.max_deposit_mb = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --max-deposit-mb")?;
            }
            "--delay-ms" => {
                ingest.delay_ms = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --delay-ms")?;
            }
            "--query" => ingest.query = next_arg(&args, &mut i, a)?,
            "--subtree" => ingest.subtree = Some(next_arg(&args, &mut i, a)?),
            "--dataverse-order" => {
                let raw = next_arg(&args, &mut i, a)?;
                let low = raw.trim().to_ascii_lowercase();
                if !matches!(low.as_str(), "asc" | "desc") {
                    return Err(format!(
                        "invalid --dataverse-order `{raw}` (expected `asc` or `desc`)"
                    ));
                }
                ingest.dataverse_order = Some(low);
            }
            "--dataverse-start" => {
                ingest.dataverse_start = next_arg(&args, &mut i, a)?
                    .parse()
                    .map_err(|_| "invalid --dataverse-start")?;
            }
            "--dataverse-only" => {
                ingest.include_dataverse = true;
                ingest.include_zenodo = false;
                ingest.include_osf = false;
                ingest.include_dryad = false;
                ingest.include_worldbank = false;
            }
            "--zenodo-only" => {
                ingest.include_dataverse = false;
                ingest.include_zenodo = true;
                ingest.include_osf = false;
                ingest.include_dryad = false;
                ingest.include_worldbank = false;
            }
            "--osf-only" => {
                ingest.include_dataverse = false;
                ingest.include_zenodo = false;
                ingest.include_osf = true;
                ingest.include_dryad = false;
                ingest.include_worldbank = false;
            }
            "--dryad-only" => {
                ingest.include_dataverse = false;
                ingest.include_zenodo = false;
                ingest.include_osf = false;
                ingest.include_dryad = true;
                ingest.include_worldbank = false;
            }
            "--worldbank-only" => {
                ingest.include_dataverse = false;
                ingest.include_zenodo = false;
                ingest.include_osf = false;
                ingest.include_dryad = false;
                ingest.include_worldbank = true;
            }
            "--no-dataverse" => ingest.include_dataverse = false,
            "--no-zenodo" => ingest.include_zenodo = false,
            "--no-osf" => ingest.include_osf = false,
            "--no-dryad" => ingest.include_dryad = false,
            "--no-worldbank" => ingest.include_worldbank = false,
            "--dryad-token-file" => {
                ingest.dryad_token_file = Some(PathBuf::from(next_arg(&args, &mut i, a)?));
            }
            "--salt" => salt_flag = Some(next_arg(&args, &mut i, a)?),
            "--checkpoint" => checkpoint = next_arg(&args, &mut i, a)?,
            "--src" => seed_src = Some(PathBuf::from(next_arg(&args, &mut i, a)?)),
            "--doi" => seed_doi = Some(next_arg(&args, &mut i, a)?),
            "--journal" => seed_journal = next_arg(&args, &mut i, a)?,
            "--year" => {
                seed_year = Some(
                    next_arg(&args, &mut i, a)?
                        .parse()
                        .map_err(|_| "invalid --year")?,
                );
            }
            "--license" => seed_license = next_arg(&args, &mut i, a)?,
            "--scripts-only" => seed_scripts_only = true,
            // The value of a `--flag=value` argument may be the salt, so it is never echoed.
            other => {
                return Err(match other.split_once('=') {
                    Some((flag, _)) => {
                        format!(
                            "unknown argument `{flag}=...` (values are passed as `--flag VALUE`)"
                        )
                    }
                    None => format!("unknown argument `{other}`"),
                });
            }
        }
        i += 1;
    }

    let tier_a_dir = root.join("tier-a");
    let tier_b_dir = root.join("tier-b");
    let report_dir = out_dir.unwrap_or_else(|| root.join("reports"));
    // Resolved only by the subcommands that hash or validate a partition, so ingestion and
    // staging keep working on a host with no salt configured.
    let split_salt = || resolve_split_salt(salt_flag.as_deref());
    // The cohort of the locked partition, and the per-paper timeout it implies.
    let locked_cohort_and_timeout = || {
        let cohort = std::fs::read_to_string(tier_b_dir.join("partition.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<LockedPartition>(&raw).ok())
            .map(|p| p.cohort_version)
            .filter(|c| is_valid_cohort_version(c))
            .unwrap_or_else(|| cohort_version.clone());
        let timeout = if !timeout_secs_explicit && cohort == "v3" {
            300
        } else {
            timeout_secs
        };
        (cohort, timeout)
    };

    match sub {
        "fetch-tier-a" => {
            let s = ingest_public_deposits(&tier_a_dir, false, &ingest)?;
            println!(
                "Tier A ingestion complete: fetched={} existing={} no_scripts={} incomplete={} scripts={} bytes={}",
                s.deposits_fetched,
                s.deposits_skipped_existing,
                s.deposits_skipped_no_scripts,
                s.deposits_skipped_incomplete,
                s.scripts_downloaded,
                s.total_bytes_downloaded
            );
        }
        "census" => {
            let c = run_tier_a_census_with_salt(&tier_a_dir, &split_salt()?)
                .map_err(|e| format!("census failed: {e}"))?;
            std::fs::create_dir_all(&report_dir).map_err(|e| e.to_string())?;
            std::fs::write(
                report_dir.join("tier-a-census.json"),
                serde_json::to_string_pretty(&c).unwrap(),
            )
            .map_err(|e| e.to_string())?;
            println!(
                "Tier A census (Dev bucket): deposits={} holdout_skipped={} scripts={} clean_parse={:.2}% commands={} footguns_total={}",
                c.deposits_scanned,
                c.holdout_deposits_skipped,
                c.scripts_parsed,
                c.clean_parse_rate * 100.0,
                c.total_commands,
                c.footguns.hardcoded_abs_path
                    + c.footguns.if_gt_missing_trap
                    + c.footguns.unstable_sort_before_order_dep
                    + c.footguns.default_float_id
                    + c.footguns.unseeded_random_or_sort
                    + c.footguns.silent_capture,
            );
        }
        "stage-ssc" => {
            let target_plus = ssc_plus.unwrap_or_else(|| default_ssc_plus_dir(&root));
            let census_json = report_dir.join("tier-a-census.json");
            if census_json.is_file() {
                stage_cfg.census_report = Some(census_json);
            }
            if stage_cfg.qualification_report.is_none() {
                let qual_json = tier_b_dir.join("qualification.json");
                if qual_json.is_file() {
                    stage_cfg.qualification_report = Some(qual_json);
                }
            }
            let s = stage_ssc_packages(&target_plus, &stage_cfg)?;
            println!(
                "SSC staging into {}: attempted={} installed={} (mata_fallback={}, extra_source={}) already_staged={} skipped_binary={} not_found={} failed={}",
                target_plus.display(),
                s.attempted,
                s.installed.len(),
                s.installed_mata_source_fallback.len(),
                s.installed_extra_source.len(),
                s.already_staged.len(),
                s.skipped_opaque_binary.len(),
                s.not_found.len(),
                s.failed.len()
            );
        }
        "stage-stata-native" => {
            let target_native =
                stata_native_plus.unwrap_or_else(|| default_stata_native_plus_dir(&root));
            let ssc_abs = resolve_default_ssc_plus_dir(&root, ssc_plus.as_deref(), no_ssc_plus);
            let s = stage_stata_native_plus(
                &target_native,
                ssc_abs.as_deref(),
                &stage_cfg.explicit_packages,
                stage_cfg.replace,
            )?;
            println!(
                "Stata-only native-companion staging into {}: attempted={} installed={} already_staged={} failed={}",
                target_native.display(),
                s.attempted,
                s.installed.len(),
                s.already_staged.len(),
                s.failed.len()
            );
        }
        "fetch-tier-b" => {
            let s = ingest_public_deposits(&tier_b_dir, true, &ingest)?;
            println!(
                "Tier B ingestion complete: fetched={} existing={} too_large={} no_scripts={} no_data={} incomplete={} bytes={}",
                s.deposits_fetched,
                s.deposits_skipped_existing,
                s.deposits_skipped_too_large,
                s.deposits_skipped_no_scripts,
                s.deposits_skipped_no_data,
                s.deposits_skipped_incomplete,
                s.total_bytes_downloaded
            );
        }
        "seed-local" => {
            let src = seed_src.ok_or("seed-local requires --src DIR")?;
            let doi = seed_doi.ok_or("seed-local requires --doi DOI")?;
            let target_dir = if seed_scripts_only {
                &tier_a_dir
            } else {
                &tier_b_dir
            };
            let m = seed_local_deposit(
                &src,
                target_dir,
                &doi,
                &seed_journal,
                seed_year,
                LicenseKind::normalize(Some(&seed_license)),
                seed_scripts_only,
            )
            .map_err(|e| format!("seed-local failed: {e}"))?;
            println!(
                "Seeded local deposit doi={} slug={} scripts={} bytes={}",
                m.doi,
                m.slug,
                m.script_files.len(),
                m.downloaded_bytes
            );
        }
        "qualify" => {
            if !matches!(cohort_version.as_str(), "v1" | "v2" | "v3") {
                return Err(format!(
                    "unsupported --cohort `{cohort_version}` (supported: `v1`, `v2`, `v3`)"
                ));
            }
            if allow_baseline_drops && cohort_version != "v3" {
                return Err(format!(
                    "--allow-baseline-drops is only supported for `--cohort v3` (got `{cohort_version}`)"
                ));
            }
            let salt = split_salt()?;
            let effective_timeout_secs = if !timeout_secs_explicit && cohort_version == "v3" {
                300
            } else {
                timeout_secs
            };
            let ssc_abs = resolve_default_ssc_plus_dir(&root, ssc_plus.as_deref(), no_ssc_plus);
            let native_abs = resolve_default_stata_native_plus_dir(
                &root,
                stata_native_plus.as_deref(),
                no_stata_native_plus,
            );
            let cache_dir = ref_cache_root_for_cohort(ref_cache.as_deref(), &cohort_version);
            let opts = CraterRunOptions {
                cache_dir: &cache_dir,
                ssc_plus_dir: ssc_abs.as_deref(),
                stata_native_plus_dir: native_abs.as_deref(),
                jobs,
                threads,
                timeout_secs: effective_timeout_secs,
                salt: &salt,
                cohort_version: &cohort_version,
                v1_partition_path: v1_partition_path.as_deref(),
                v2_partition_path: v2_partition_path.as_deref(),
                allow_baseline_drops,
            };
            let q = qualify_tier_b_with_options(&tier_b_dir, &opts)?;
            let missing_note = if q.partition.baseline_missing_dev_count > 0
                || q.partition.baseline_missing_holdout_count > 0
            {
                format!(
                    " baseline_missing=(dev={}, ho={})",
                    q.partition.baseline_missing_dev_count,
                    q.partition.baseline_missing_holdout_count
                )
            } else {
                String::new()
            };
            println!(
                "Tier B qualification [{}]: sampled={} qualified={} dev={} (v1={}, v2_fresh={}, v3_fresh={}) holdout={} (v1={}, v2_fresh={}, v3_fresh={}){missing_note} timeout={}s ssc_plus={} stata_native_plus={}",
                q.partition.cohort_version,
                q.total_sampled,
                q.qualified_count,
                q.partition.dev_dois.len(),
                q.partition.v1_dev_count,
                q.partition.v2_fresh_dev_count,
                q.partition.v3_fresh_dev_count,
                q.partition.holdout_dois.len(),
                q.partition.v1_holdout_count,
                q.partition.v2_fresh_holdout_count,
                q.partition.v3_fresh_holdout_count,
                effective_timeout_secs,
                ssc_abs
                    .as_ref()
                    .map_or_else(|| "(none)".to_string(), |p| p.display().to_string()),
                native_abs
                    .as_ref()
                    .map_or_else(|| "(none)".to_string(), |p| p.display().to_string()),
            );
        }
        "retime-dev-stata" => {
            let salt = split_salt()?;
            let out_cache = out_ref_cache.ok_or("retime-dev-stata requires --out-ref-cache DIR")?;
            let ssc_abs = resolve_default_ssc_plus_dir(&root, ssc_plus.as_deref(), no_ssc_plus);
            let native_abs = resolve_default_stata_native_plus_dir(
                &root,
                stata_native_plus.as_deref(),
                no_stata_native_plus,
            );
            let (effective_cohort, effective_timeout_secs) = locked_cohort_and_timeout();
            let cache_dir = ref_cache_root_for_cohort(ref_cache.as_deref(), &effective_cohort);
            let opts = CraterRunOptions {
                cache_dir: &cache_dir,
                ssc_plus_dir: ssc_abs.as_deref(),
                stata_native_plus_dir: native_abs.as_deref(),
                jobs,
                threads,
                timeout_secs: effective_timeout_secs,
                salt: &salt,
                cohort_version: &effective_cohort,
                v1_partition_path: None,
                v2_partition_path: None,
                allow_baseline_drops: false,
            };
            let r = retime_dev_stata(&tier_b_dir, &out_cache, &opts)?;
            println!(
                "Tier B Dev Stata re-timing [{effective_cohort}]: total_dev={} reused_cached={} retimed_ok={} missing_paper_time={} rc_mismatch_or_failed={} timeout={effective_timeout_secs}s out_ref_cache={}",
                r.total_dev,
                r.reused_cached,
                r.retimed_ok,
                r.missing_paper_time,
                r.rc_mismatch_or_failed,
                out_cache.display()
            );
            r.require_complete()?;
        }
        "run-dev" => {
            let salt = split_salt()?;
            let cli_abs = std::fs::canonicalize(&cli_path).unwrap_or(cli_path);
            let ssc_abs = resolve_default_ssc_plus_dir(&root, ssc_plus.as_deref(), no_ssc_plus);
            let native_abs = resolve_default_stata_native_plus_dir(
                &root,
                stata_native_plus.as_deref(),
                no_stata_native_plus,
            );
            let (effective_cohort, effective_timeout_secs) = locked_cohort_and_timeout();
            let cache_dir = ref_cache_root_for_cohort(ref_cache.as_deref(), &effective_cohort);
            let opts = CraterRunOptions {
                cache_dir: &cache_dir,
                ssc_plus_dir: ssc_abs.as_deref(),
                stata_native_plus_dir: native_abs.as_deref(),
                jobs,
                threads,
                timeout_secs: effective_timeout_secs,
                salt: &salt,
                cohort_version: &effective_cohort,
                v1_partition_path: None,
                v2_partition_path: None,
                allow_baseline_drops: false,
            };
            let d = run_dev_split_with_options(&tier_b_dir, &cli_abs, &opts)?;
            println!(
                "Tier B Dev split: pass={}/{} ({:.1}%) median_speedup={:.2}x total_speedup={:.2}x timing_basis=\"{}\" clusters={}",
                d.passed,
                d.total_dev,
                d.pass_rate * 100.0,
                d.speedup.median,
                d.speedup.aggregate,
                d.speedup.basis_label(),
                d.failure_clusters.len()
            );
        }
        "eval-holdout" => {
            let salt = split_salt()?;
            let cli_abs = std::fs::canonicalize(&cli_path).unwrap_or(cli_path);
            let ssc_abs = resolve_default_ssc_plus_dir(&root, ssc_plus.as_deref(), no_ssc_plus);
            let native_abs = resolve_default_stata_native_plus_dir(
                &root,
                stata_native_plus.as_deref(),
                no_stata_native_plus,
            );
            let (effective_cohort, effective_timeout_secs) = locked_cohort_and_timeout();
            let cache_dir = ref_cache_root_for_cohort(ref_cache.as_deref(), &effective_cohort);
            let opts = CraterRunOptions {
                cache_dir: &cache_dir,
                ssc_plus_dir: ssc_abs.as_deref(),
                stata_native_plus_dir: native_abs.as_deref(),
                jobs,
                threads,
                timeout_secs: effective_timeout_secs,
                salt: &salt,
                cohort_version: &effective_cohort,
                v1_partition_path: None,
                v2_partition_path: None,
                allow_baseline_drops: false,
            };
            let h = eval_blind_holdout_with_options(&tier_b_dir, &cli_abs, &checkpoint, &opts)?;
            println!(
                "Tier B Blind Sealed Hold-Out [{}]: pass={}/{} ({:.1}%) median_speedup={:.2}x timing_basis=\"{}\" (firewall_redacted={})",
                h.checkpoint,
                h.passed,
                h.n_holdout,
                h.pass_rate * 100.0,
                h.speedup.median,
                h.speedup.basis_label(),
                h.firewall_redacted
            );
        }
        "report" => {
            let tier_a_path = report_dir.join("tier-a-census.json");
            let tier_a: Option<TierACensusReport> = if tier_a_path.exists() {
                let s = std::fs::read_to_string(&tier_a_path)
                    .map_err(|e| format!("failed to read {}: {e}", tier_a_path.display()))?;
                Some(
                    serde_json::from_str(&s)
                        .map_err(|e| format!("corrupt {}: {e}", tier_a_path.display()))?,
                )
            } else {
                None
            };
            let qual_path = tier_b_dir.join("qualification.json");
            let qualification: Option<QualificationReport> = if qual_path.exists() {
                let salt = split_salt()?;
                let s = std::fs::read_to_string(&qual_path)
                    .map_err(|e| format!("failed to read {}: {e}", qual_path.display()))?;
                let q: QualificationReport = serde_json::from_str(&s)
                    .map_err(|e| format!("corrupt {}: {e}", qual_path.display()))?;
                load_and_validate_partition_for_run(&tier_b_dir, &q, &salt)?;
                Some(q)
            } else {
                None
            };
            let dev_path = tier_b_dir.join("dev-report.json");
            let dev: Option<DevRunReport> = if dev_path.exists() {
                let Some(q) = &qualification else {
                    return Err(format!(
                        "inconsistent report state: {} exists without {}",
                        dev_path.display(),
                        qual_path.display()
                    ));
                };
                let s = std::fs::read_to_string(&dev_path)
                    .map_err(|e| format!("failed to read {}: {e}", dev_path.display()))?;
                let d: DevRunReport = serde_json::from_str(&s)
                    .map_err(|e| format!("corrupt {}: {e}", dev_path.display()))?;
                let mut seen_dev = BTreeSet::new();
                for o in &d.outcomes {
                    HoldOutFirewall::assert_dev_allowed(&q.partition, &o.doi)?;
                    let norm = normalize_doi(&o.doi);
                    if !seen_dev.insert(norm) {
                        return Err(format!(
                            "inconsistent {}: duplicate Dev outcome entry",
                            dev_path.display()
                        ));
                    }
                }
                let expected_dev: BTreeSet<String> = q.partition.dev_dois.iter().cloned().collect();
                let actual_passed = d.outcomes.iter().filter(|o| o.pass).count();
                if d.total_dev != d.outcomes.len()
                    || d.passed != actual_passed
                    || seen_dev != expected_dev
                {
                    return Err(format!(
                        "stale or inconsistent {}: outcomes ({}, passed={}) do not match locked Dev denominator ({}); re-run `run-dev`",
                        dev_path.display(),
                        d.outcomes.len(),
                        d.passed,
                        expected_dev.len()
                    ));
                }
                for c in &d.failure_clusters {
                    for doi in &c.sample_dois {
                        HoldOutFirewall::assert_dev_allowed(&q.partition, doi)?;
                    }
                }
                Some(d)
            } else {
                None
            };
            let cp_path = tier_b_dir.join("holdout-checkpoint.json");
            let blind_holdout: Option<BlindHoldOutCheckpoint> = if cp_path.exists() {
                let Some(q) = &qualification else {
                    return Err(format!(
                        "inconsistent report state: {} exists without {}",
                        cp_path.display(),
                        qual_path.display()
                    ));
                };
                let s = std::fs::read_to_string(&cp_path)
                    .map_err(|e| format!("failed to read {}: {e}", cp_path.display()))?;
                let h: BlindHoldOutCheckpoint = serde_json::from_str(&s)
                    .map_err(|e| format!("corrupt {}: {e}", cp_path.display()))?;
                let expected_holdout = q.partition.effective_holdout_count();
                if !h.firewall_redacted
                    || h.n_holdout != expected_holdout
                    || h.passed > h.n_holdout
                    || h.evaluation_count == 0
                {
                    return Err(format!(
                        "stale or inconsistent {}: n_holdout={} (expected {}), passed={}, eval_count={}, redacted={}",
                        cp_path.display(),
                        h.n_holdout,
                        expected_holdout,
                        h.passed,
                        h.evaluation_count,
                        h.firewall_redacted
                    ));
                }
                Some(h)
            } else {
                None
            };
            let ledger = CraterReport {
                schema_version: 1,
                threads: 1,
                tier_a,
                qualification,
                dev,
                blind_holdout,
            };
            write_crater_report(&ledger, &report_dir).map_err(|e| e.to_string())?;
            println!(
                "Wrote crater report to {} and {}",
                report_dir.join("crater-report.json").display(),
                report_dir.join("crater-report.md").display()
            );
        }
        other => return Err(format!("unknown subcommand `{other}`")),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("rustata-crater error: {msg}");
            ExitCode::FAILURE
        }
    }
}
