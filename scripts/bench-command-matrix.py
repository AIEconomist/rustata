#!/usr/bin/env python3
"""
Broad Black-Box Differential Command-Surface Benchmark Matrix.

Runs clean-room synthetic .do workloads across major Stata command families against
both `rustata-cli` (1t and Nt) and local `stata-se` (1t), measuring:
  - Internal command-only wall time via Stata `timer on 1` / `timer off 1`
  - Process peak RSS via Linux `wait4` (`ru_maxrss`)
  - Command return code (`_rc`) and basic observable count check

Automatically evaluates five anomaly predicates:
  1. SLOWER_THAN_STATA_1T : rustata_1t > stata_1t (when both succeed & >= min_ms)
  2. FLAT_MULTICORE       : rustata_1t / rustata_Nt < 1.3x on N >= 500K (and 1t >= 20ms)
  3. SIBLING_DISPARITY    : > 2.0x wall-time gap between paired sibling commands on same data
  4. HIGH_RSS             : rustata_peak_rss > 1.1x stata_peak_rss (when rustata > 64 MiB)
  5. SUPERLINEAR_SCALING  : t(10xN)/t(N) > 14.0x or t(40xG)/t(G) > 5.0x

Clean-room guarantees:
  - Generates 100% synthetic datasets in a temporary directory.
  - Never invokes `which`, `viewsource`, or `set trace`.
  - Never reads Stata `.log` files; each `.do` script writes only its own structured
    numeric `timing.txt` (rc, timer seconds, N).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable


# ---------------------------------------------------------------------------
# Workload definitions
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Workload:
    name: str
    family: str  # estimation | wrangle | stats | io | runtime
    fixture: str  # fixture key or "none"
    n_obs: int
    body: str  # Stata commands inside timer on 1 ... timer off 1
    setup: str = ""  # Stata commands AFTER `use fixture` and BEFORE timer on 1
    m3_tag: str = ""  # Non-empty when someone already works on it
    notes: str = ""
    check_mt: bool = True  # Evaluate flat multi-core predicate when n_obs >= 500_000
    groups: int = 0


# Sibling pairs: (label, cmd_a, cmd_b, description)
SIBLING_PAIRS: list[tuple[str, str, str, str]] = [
    ("areg vs xtreg, fe (1M, 20K G)", "areg_1m", "xtreg_fe_1m", "1-way FE absorption"),
    ("probit vs logit (500K)", "probit_500k", "logit_500k", "Binary GLM IRLS/ML"),
    ("cloglog vs logit (200K)", "cloglog_200k", "logit_200k", "Binary link IRLS/ML"),
    ("glm(poisson) vs poisson (500K)", "glm_poisson_500k", "poisson_500k", "Poisson log-link"),
    ("oprobit vs ologit (200K)", "oprobit_200k", "ologit_200k", "Ordered discrete choice"),
    ("ivreg2 vs ivregress 2sls (200K)", "ivreg2_200k", "ivregress_2sls_200k", "2SLS IV estimation"),
    ("gcollapse vs collapse (1M, 20K G)", "gcollapse_1m", "collapse_1m", "Grouped aggregation"),
    ("tabulate(500 G) vs contract (1M)", "tab_1way_500_1m", "contract_500_1m", "1-way frequency table"),
    ("xtile vs summarize,detail (1M)", "xtile_1m", "summarize_detail_1m", "Quantile computation"),
    ("gsort vs sort (1M)", "gsort_desc_1m", "sort_num_1m", "Single-key sort"),
    ("egen mean vs collapse (1M, 20K G)", "egen_mean_1m", "collapse_1m", "Grouped mean"),
    ("destring vs tostring (1M)", "destring_1m", "tostring_1m", "String<->numeric conversion"),
    ("encode vs decode (1M)", "encode_1m", "decode_1m", "Value-label encoding/decoding"),
]

# Scaling probes: (label, kind, small_name, large_name, threshold, expected_factor)
SCALING_PROBES: list[tuple[str, str, str, str, float, float]] = [
    # 10x N probes (threshold > 14.0x)
    ("regress 10xN (100K->1M)", "10xN", "regress_100k", "regress_1m", 14.0, 10.0),
    ("areg 10xN (100K->1M)", "10xN", "areg_100k", "areg_1m", 14.0, 10.0),
    ("xtreg,fe 10xN (100K->1M)", "10xN", "xtreg_fe_100k", "xtreg_fe_1m", 14.0, 10.0),
    ("reghdfe 2FE 10xN (100K->1M)", "10xN", "reghdfe_2fe_100k", "reghdfe_2fe_1m", 14.0, 10.0),
    ("logit 10xN (50K->500K)", "10xN", "logit_50k", "logit_500k", 14.0, 10.0),
    ("probit 10xN (50K->500K)", "10xN", "probit_50k", "probit_500k", 14.0, 10.0),
    ("poisson 10xN (50K->500K)", "10xN", "poisson_50k", "poisson_500k", 14.0, 10.0),
    ("stcox 10xN (10K->100K)", "10xN", "stcox_10k", "stcox_100k", 14.0, 10.0),
    ("sort 10xN (100K->1M)", "10xN", "sort_num_100k", "sort_num_1m", 14.0, 10.0),
    ("encode 10xN (100K->1M)", "10xN", "encode_100k", "encode_1m", 14.0, 10.0),
    ("destring 10xN (100K->1M)", "10xN", "destring_100k", "destring_1m", 14.0, 10.0),
    ("xtile 10xN (100K->1M)", "10xN", "xtile_100k", "xtile_1m", 14.0, 10.0),
    ("summarize,detail 10xN (100K->1M)", "10xN", "summarize_detail_100k", "summarize_detail_1m", 14.0, 10.0),
    ("ts L./D. 10xN (100K->1M)", "10xN", "ts_lag_diff_100k", "ts_lag_diff_1m", 14.0, 10.0),
    ("preserve/restore 10xN (100K->1M)", "10xN", "preserve_restore_100k", "preserve_restore_1m", 14.0, 10.0),
    ("reshape wide 10xN (50K->500K)", "10xN", "reshape_wide_50k", "reshape_wide_500k", 14.0, 10.0),
    # 40x G probes at fixed N = 200K (G=500 -> G=20K, threshold > 5.0x)
    ("areg 40xG (500->20K @200K)", "40xG", "areg_g500", "areg_g20k", 5.0, 40.0),
    ("xtreg,fe 40xG (500->20K @200K)", "40xG", "xtreg_fe_g500", "xtreg_fe_g20k", 5.0, 40.0),
    ("reghdfe 40xG (500->20K @200K)", "40xG", "reghdfe_g500", "reghdfe_g20k", 5.0, 40.0),
    ("collapse 40xG (500->20K @200K)", "40xG", "collapse_g500", "collapse_g20k", 5.0, 40.0),
    ("collapse(median) 40xG (500->20K @200K)", "40xG", "collapse_med_g500", "collapse_med_g20k", 5.0, 40.0),
    ("egen mean 40xG (500->20K @200K)", "40xG", "egen_mean_g500", "egen_mean_g20k", 5.0, 40.0),
    ("egen group 40xG (500->20K @200K)", "40xG", "egen_group_g500", "egen_group_g20k", 5.0, 40.0),
    ("encode 40xG (500->20K @200K)", "40xG", "encode_g500", "encode_g20k", 5.0, 40.0),
    ("xtset 40xG (500->20K @200K)", "40xG", "xtset_g500", "xtset_g20k", 5.0, 40.0),
    ("ts L./D. 40xG (500->20K @200K)", "40xG", "ts_lag_g500", "ts_lag_g20k", 5.0, 40.0),
]


def build_workloads() -> list[Workload]:
    return [
        # ---------------- ESTIMATION & POST-ESTIMATION ----------------
        Workload(
            name="regress_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly regress y_lin x1 x2 x3 x4 x5 x6",
        ),
        Workload(
            name="regress_100k",
            family="estimation",
            fixture="panel_100k",
            n_obs=100_000,
            body="quietly regress y_lin x1 x2 x3 x4 x5 x6",
            check_mt=False,
        ),
        Workload(
            name="regress_cluster_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly regress y_lin x1 x2 x3 x4, vce(cluster id)",
        ),
        Workload(
            name="regress_factor_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly regress y_lin x1 x2 i.cat100",
            notes="100-level factor expansion",
        ),
        Workload(
            name="areg_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly areg y_lin x1 x2 x3 x4, absorb(id)",
        ),
        Workload(
            name="areg_100k",
            family="estimation",
            fixture="panel_100k",
            n_obs=100_000,
            groups=2_000,
            body="quietly areg y_lin x1 x2 x3 x4, absorb(id)",
            check_mt=False,
        ),
        Workload(
            name="xtreg_fe_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            setup="quietly xtset id t",
            body="quietly xtreg y_lin x1 x2 x3 x4, fe",
        ),
        Workload(
            name="xtreg_fe_100k",
            family="estimation",
            fixture="panel_100k",
            n_obs=100_000,
            groups=2_000,
            setup="quietly xtset id t",
            body="quietly xtreg y_lin x1 x2 x3 x4, fe",
            check_mt=False,
        ),
        Workload(
            name="xtreg_re_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            groups=4_000,
            setup="quietly xtset id t",
            body="quietly xtreg y_lin x1 x2 x3 x4, re",
        ),
        Workload(
            name="xtreg_be_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            groups=4_000,
            setup="quietly xtset id t",
            body="quietly xtreg y_lin x1 x2 x3 x4, be",
        ),
        Workload(
            name="reghdfe_2fe_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly reghdfe y_lin x1 x2 x3 x4, absorb(id firm)",
        ),
        Workload(
            name="reghdfe_2fe_100k",
            family="estimation",
            fixture="panel_100k",
            n_obs=100_000,
            groups=2_000,
            body="quietly reghdfe y_lin x1 x2 x3 x4, absorb(id firm)",
            check_mt=False,
        ),
        Workload(
            name="ivreghdfe_2fe_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            groups=4_000,
            body="quietly ivreghdfe y_lin x1 x2 (x3 = z1 z2), absorb(id firm)",
        ),
        Workload(
            name="ivregress_2sls_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly ivregress 2sls y_lin x1 x2 (x3 = z1 z2)",
        ),
        Workload(
            name="ivregress_2sls_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly ivregress 2sls y_lin x1 x2 (x3 = z1 z2), vce(robust)",
        ),
        Workload(
            name="ivregress_gmm_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly ivregress gmm y_lin x1 x2 (x3 = z1 z2)",
        ),
        Workload(
            name="ivregress_liml_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly ivregress liml y_lin x1 x2 (x3 = z1 z2)",
        ),
        Workload(
            name="ivreg2_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly ivreg2 y_lin x1 x2 (x3 = z1 z2), robust",
        ),
        Workload(
            name="logit_500k",
            family="estimation",
            fixture="panel_500k",
            n_obs=500_000,
            body="quietly logit y_bin x1 x2 x3 x4",
        ),
        Workload(
            name="logit_50k",
            family="estimation",
            fixture="panel_50k",
            n_obs=50_000,
            body="quietly logit y_bin x1 x2 x3 x4",
            check_mt=False,
        ),
        Workload(
            name="logit_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly logit y_bin x1 x2 x3 x4",
        ),
        Workload(
            name="probit_500k",
            family="estimation",
            fixture="panel_500k",
            n_obs=500_000,
            body="quietly probit y_bin x1 x2 x3 x4",
        ),
        Workload(
            name="probit_50k",
            family="estimation",
            fixture="panel_50k",
            n_obs=50_000,
            body="quietly probit y_bin x1 x2 x3 x4",
            check_mt=False,
        ),
        Workload(
            name="cloglog_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly cloglog y_bin x1 x2 x3 x4",
        ),
        Workload(
            name="poisson_500k",
            family="estimation",
            fixture="panel_500k",
            n_obs=500_000,
            body="quietly poisson y_cnt x1 x2 x3 x4",
        ),
        Workload(
            name="poisson_50k",
            family="estimation",
            fixture="panel_50k",
            n_obs=50_000,
            body="quietly poisson y_cnt x1 x2 x3 x4",
            check_mt=False,
        ),
        Workload(
            name="glm_poisson_500k",
            family="estimation",
            fixture="panel_500k",
            n_obs=500_000,
            body="quietly glm y_cnt x1 x2 x3 x4, family(poisson) link(log)",
        ),
        Workload(
            name="nbreg_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly nbreg y_cnt x1 x2 x3 x4",
        ),
        Workload(
            name="ppmlhdfe_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            groups=4_000,
            body="quietly ppmlhdfe y_cnt x1 x2 x3, absorb(id)",
        ),
        Workload(
            name="ologit_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly ologit y_ord x1 x2 x3",
        ),
        Workload(
            name="oprobit_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly oprobit y_ord x1 x2 x3",
        ),
        Workload(
            name="mlogit_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly mlogit y_ord x1 x2 x3",
        ),
        Workload(
            name="newey_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            setup="quietly tsset t_seq",
            body="quietly newey y_lin x1 x2 x3, lag(4)",
        ),
        Workload(
            name="rreg_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly rreg y_lin x1 x2 x3",
        ),
        Workload(
            name="qreg_50k",
            family="estimation",
            fixture="panel_50k",
            n_obs=50_000,
            body="quietly qreg y_lin x1 x2 x3",
        ),
        Workload(
            name="stcox_100k",
            family="estimation",
            fixture="panel_100k",
            n_obs=100_000,
            setup="quietly stset surv_t, failure(surv_d)",
            body="quietly stcox x1 x2 x3",
        ),
        Workload(
            name="stcox_10k",
            family="estimation",
            fixture="panel_10k",
            n_obs=10_000,
            setup="quietly stset surv_t, failure(surv_d)",
            body="quietly stcox x1 x2 x3",
            check_mt=False,
        ),
        Workload(
            name="rdrobust_100k",
            family="estimation",
            fixture="panel_100k",
            n_obs=100_000,
            body="quietly rdrobust y_lin x1",
        ),
        Workload(
            name="predict_xb_res_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            setup="quietly regress y_lin x1 x2 x3 x4 x5 x6",
            body="quietly predict double yhat, xb\nquietly predict double uhat, residuals",
        ),
        Workload(
            name="predict_stdp_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            setup="quietly regress y_lin x1 x2 x3 x4 x5 x6",
            body="quietly predict double se_xb, stdp",
        ),
        Workload(
            name="estimates_store_1m",
            family="estimation",
            fixture="panel_1m",
            n_obs=1_000_000,
            setup="quietly regress y_lin x1 x2 x3 x4",
            body="estimates store m1\nestimates restore m1",
            check_mt=False,
        ),
        Workload(
            name="margins_dydx_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            setup="quietly regress y_lin c.x1##i.cat10 x2",
            body="quietly margins, dydx(x1 i.cat10)",
        ),
        Workload(
            name="bootstrap_50k_20r",
            family="estimation",
            fixture="panel_50k",
            n_obs=50_000,
            body="quietly bootstrap, reps(20) seed(42): regress y_lin x1 x2 x3",
        ),
        Workload(
            name="jackknife_2k",
            family="estimation",
            fixture="panel_2k",
            n_obs=2_000,
            body="quietly jackknife, cluster(id): regress y_lin x1 x2",
            check_mt=False,
        ),
        Workload(
            name="suest_200k",
            family="estimation",
            fixture="panel_200k",
            n_obs=200_000,
            setup="quietly regress y_lin x1 x2\nestimates store m1\nquietly regress y_lin x1 x3\nestimates store m2",
            body="quietly suest m1 m2",
        ),

        # ---------------- DATA I/O ----------------
        Workload(
            name="use_dta_1m",
            family="io",
            fixture="none",
            n_obs=1_000_000,
            body='quietly use "__FIXTURE_DIR__/panel_1m.dta", clear',
        ),
        Workload(
            name="save_dta_1m",
            family="io",
            fixture="panel_1m",
            n_obs=1_000_000,
            body='quietly save "tmp_out.dta", replace',
        ),
        Workload(
            name="import_delimited_200k",
            family="io",
            fixture="none",
            n_obs=200_000,
            body='quietly import delimited "__FIXTURE_DIR__/data_200k.csv", clear',
        ),
        Workload(
            name="export_delimited_200k",
            family="io",
            fixture="panel_200k",
            n_obs=200_000,
            setup="keep id t x1 x2 x3 x4 y_lin s_grp",
            body='quietly export delimited using "tmp_out.csv", replace',
        ),
        Workload(
            name="import_excel_50k",
            family="io",
            fixture="none",
            n_obs=50_000,
            body='quietly import excel "__FIXTURE_DIR__/data_50k.xlsx", firstrow clear',
        ),
        Workload(
            name="export_excel_50k",
            family="io",
            fixture="panel_50k",
            n_obs=50_000,
            setup="keep id t x1 x2 x3 s_grp",
            body='quietly export excel using "tmp_out.xlsx", firstrow(variables) replace',
        ),

        # ---------------- WRANGLING & TRANSFORMATION ----------------
        Workload(
            name="sort_num_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="sort x1",
        ),
        Workload(
            name="sort_num_100k",
            family="wrangle",
            fixture="panel_100k",
            n_obs=100_000,
            body="sort x1",
            check_mt=False,
        ),
        Workload(
            name="sort_multi_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="sort firm id t",
        ),
        Workload(
            name="gsort_desc_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="gsort -x1",
        ),
        Workload(
            name="merge_m1_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body='quietly merge m:1 id using "__FIXTURE_DIR__/lookup_20k.dta", nogen',
        ),
        Workload(
            name="merge_11_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body='quietly merge 1:1 id t using "__FIXTURE_DIR__/lookup_1m.dta", nogen',
        ),
        Workload(
            name="append_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body='quietly append using "__FIXTURE_DIR__/panel_1m.dta"',
        ),
        Workload(
            name="reshape_wide_500k",
            family="wrangle",
            fixture="reshape_long_500k",
            n_obs=500_000,
            groups=100_000,
            body="quietly reshape wide v1 v2, i(id) j(t)",
        ),
        Workload(
            name="reshape_wide_50k",
            family="wrangle",
            fixture="reshape_long_50k",
            n_obs=50_000,
            groups=10_000,
            body="quietly reshape wide v1 v2, i(id) j(t)",
            check_mt=False,
        ),
        Workload(
            name="reshape_long_100k",
            family="wrangle",
            fixture="reshape_wide_100k",
            n_obs=100_000,
            body="quietly reshape long v1_ v2_, i(id) j(t)",
        ),
        Workload(
            name="collapse_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly collapse (mean) x1 x2 (sum) x3 (sd) x4, by(id)",
        ),
        Workload(
            name="collapse_median_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly collapse (median) x1 (p75) x2, by(id)",
        ),
        Workload(
            name="gcollapse_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly gcollapse (mean) x1 x2 (sum) x3 (sd) x4, by(id)",
        ),
        Workload(
            name="egen_mean_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly egen double mx1 = mean(x1), by(id)",
        ),
        Workload(
            name="egen_group_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly egen long gid = group(id firm)",
        ),
        Workload(
            name="egen_rank_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly egen double rk = rank(x1)",
        ),
        Workload(
            name="egen_pctile_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly egen double p90 = pctile(x1), p(90) by(cat100)",
        ),
        Workload(
            name="duplicates_tag_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly duplicates tag id firm, gen(dup)",
        ),
        Workload(
            name="contract_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly contract id firm",
        ),
        Workload(
            name="contract_500_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=500,
            body="quietly contract firm",
        ),
        Workload(
            name="encode_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly encode s_grp, gen(s_enc)",
        ),
        Workload(
            name="encode_100k",
            family="wrangle",
            fixture="panel_100k",
            n_obs=100_000,
            groups=2_000,
            body="quietly encode s_grp, gen(s_enc)",
            check_mt=False,
        ),
        Workload(
            name="decode_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            setup="quietly encode s_grp, gen(s_enc)",
            body="quietly decode s_enc, gen(s_dec)",
        ),
        Workload(
            name="destring_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly destring s_num, gen(s_parsed)",
        ),
        Workload(
            name="destring_100k",
            family="wrangle",
            fixture="panel_100k",
            n_obs=100_000,
            body="quietly destring s_num, gen(s_parsed)",
            check_mt=False,
        ),
        Workload(
            name="tostring_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly tostring id, gen(id_str)",
        ),
        Workload(
            name="recode_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly recode cat100 (1/25 = 1) (26/50 = 2) (51/75 = 3) (76/100 = 4), gen(cat4)",
        ),
        Workload(
            name="gen_num_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly gen double z = sqrt(abs(x1)) + 2*x2 - x3",
        ),
        Workload(
            name="gen_str_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body='quietly gen str24 s_out = substr(s_grp, 1, 6) + "_" + s_num',
        ),
        Workload(
            name="keep_if_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly keep if x1 > 0",
        ),
        Workload(
            name="compress_1m",
            family="wrangle",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly compress",
        ),
        Workload(
            name="expand_200k",
            family="wrangle",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly expand 3",
        ),
        Workload(
            name="fillin_200k",
            family="wrangle",
            fixture="panel_200k",
            n_obs=200_000,
            setup="quietly drop if mod(_n, 17) == 0",
            body="quietly fillin id t",
        ),

        # ---------------- TABULATION & DESCRIPTIVE STATS ----------------
        Workload(
            name="xtile_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly xtile q10 = x1, nq(10)",
        ),
        Workload(
            name="xtile_100k",
            family="stats",
            fixture="panel_100k",
            n_obs=100_000,
            body="quietly xtile q10 = x1, nq(10)",
            check_mt=False,
        ),
        Workload(
            name="tab_1way_100_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=100,
            body="quietly tabulate cat100",
        ),
        Workload(
            name="tab_1way_500_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=500,
            body="quietly tabulate firm",
        ),
        Workload(
            name="tab_2way_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly tabulate cat100 cat10",
        ),
        Workload(
            name="summarize_detail_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly summarize x1 x2 x3, detail",
        ),
        Workload(
            name="summarize_detail_100k",
            family="stats",
            fixture="panel_100k",
            n_obs=100_000,
            body="quietly summarize x1 x2 x3, detail",
            check_mt=False,
        ),
        Workload(
            name="tabstat_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=100,
            body="quietly tabstat x1 x2 x3, by(cat100) s(n mean sd min max sum)",
        ),
        Workload(
            name="correlate_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly correlate x1 x2 x3 x4 x5 x6",
        ),
        Workload(
            name="ttest_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly ttest y_lin, by(y_bin)",
        ),
        Workload(
            name="anova_200k",
            family="stats",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly anova y_lin cat100",
        ),
        Workload(
            name="levelsof_1m",
            family="stats",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly levelsof firm, local(firms)",
        ),
        Workload(
            name="codebook_200k",
            family="stats",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly codebook id x1 x2 s_grp",
        ),
        Workload(
            name="kdensity_100k",
            family="stats",
            fixture="panel_100k",
            n_obs=100_000,
            body="quietly kdensity x1, nograph gen(kd_x kd_d)",
        ),

        # ---------------- RUNTIME / PANEL / TS / ADO ----------------
        Workload(
            name="xtset_1m",
            family="runtime",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            body="quietly xtset id t",
        ),
        Workload(
            name="ts_lag_diff_1m",
            family="runtime",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            setup="quietly xtset id t",
            body="quietly gen double lx = L.x1\nquietly gen double dx = D.x1",
        ),
        Workload(
            name="ts_lag_diff_100k",
            family="runtime",
            fixture="panel_100k",
            n_obs=100_000,
            groups=2_000,
            setup="quietly xtset id t",
            body="quietly gen double lx = L.x1\nquietly gen double dx = D.x1",
            check_mt=False,
        ),
        Workload(
            name="preserve_restore_1m",
            family="runtime",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="preserve\nrestore",
            check_mt=False,
        ),
        Workload(
            name="preserve_restore_100k",
            family="runtime",
            fixture="panel_100k",
            n_obs=100_000,
            body="preserve\nrestore",
            check_mt=False,
        ),
        Workload(
            name="forvalues_10k",
            family="runtime",
            fixture="none",
            n_obs=0,
            body="local acc = 0\nforvalues i = 1/10000 {\n    local acc = `acc' + mod(`i', 7)\n}",
            check_mt=False,
        ),
        Workload(
            name="foreach_macro_5k",
            family="runtime",
            fixture="none",
            n_obs=0,
            setup='local big ""\nforvalues i = 1/2000 {\n    local big "`big\' v`i\'"\n}',
            body="local cnt = 0\nforeach tok of local big {\n    local cnt = `cnt' + 1\n}",
            check_mt=False,
        ),
        Workload(
            name="rolling_2k",
            family="runtime",
            fixture="panel_2k",
            n_obs=2_000,
            setup="quietly tsset t_seq",
            body="quietly rolling _b, window(50) clear: regress y_lin x1 x2",
            check_mt=False,
        ),
        Workload(
            name="statsby_200k",
            family="runtime",
            fixture="panel_200k",
            n_obs=200_000,
            groups=200,
            body="quietly statsby _b, by(firm) clear: regress y_lin x1 x2",
            check_mt=False,
        ),
        Workload(
            name="by_regress_200k",
            family="runtime",
            fixture="panel_200k",
            n_obs=200_000,
            groups=200,
            setup="sort firm",
            body="quietly by firm: regress y_lin x1 x2",
            check_mt=False,
        ),
        Workload(
            name="marksample_1m",
            family="runtime",
            fixture="panel_1m",
            n_obs=1_000_000,
            setup=(
                "capture program drop _bench_ms\n"
                "program define _bench_ms\n"
                "    syntax varlist [if] [in]\n"
                "    marksample touse\n"
                "    quietly count if `touse'\n"
                "end"
            ),
            body="quietly _bench_ms y_lin x1 x2 x3 x4 if x1 > -2",
        ),

        # ---------------- 40xG HIGH-CARDINALITY GROUP SCALING PROBES (N=200K) ----------------
        Workload(
            name="areg_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly areg y_lin x1 x2 x3, absorb(id)",
            check_mt=False,
        ),
        Workload(
            name="areg_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly areg y_lin x1 x2 x3, absorb(id)",
            check_mt=False,
        ),
        Workload(
            name="xtreg_fe_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            setup="quietly xtset id t",
            body="quietly xtreg y_lin x1 x2 x3, fe",
            check_mt=False,
        ),
        Workload(
            name="xtreg_fe_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            setup="quietly xtset id t",
            body="quietly xtreg y_lin x1 x2 x3, fe",
            check_mt=False,
        ),
        Workload(
            name="reghdfe_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly reghdfe y_lin x1 x2 x3, absorb(id)",
            check_mt=False,
        ),
        Workload(
            name="reghdfe_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly reghdfe y_lin x1 x2 x3, absorb(id)",
            check_mt=False,
        ),
        Workload(
            name="collapse_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly collapse (mean) x1 x2 (sum) x3, by(id)",
            check_mt=False,
        ),
        Workload(
            name="collapse_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly collapse (mean) x1 x2 (sum) x3, by(id)",
            check_mt=False,
        ),
        Workload(
            name="collapse_med_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly collapse (median) x1 (p75) x2, by(id)",
            check_mt=False,
        ),
        Workload(
            name="collapse_med_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly collapse (median) x1 (p75) x2, by(id)",
            check_mt=False,
        ),
        Workload(
            name="egen_mean_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly egen double m = mean(x1), by(id)",
            check_mt=False,
        ),
        Workload(
            name="egen_mean_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly egen double m = mean(x1), by(id)",
            check_mt=False,
        ),
        Workload(
            name="egen_group_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly egen long gid = group(id)",
            check_mt=False,
        ),
        Workload(
            name="egen_group_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly egen long gid = group(id)",
            check_mt=False,
        ),
        Workload(
            name="encode_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly encode s_grp, gen(s_enc)",
            check_mt=False,
        ),
        Workload(
            name="encode_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly encode s_grp, gen(s_enc)",
            check_mt=False,
        ),
        Workload(
            name="xtset_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly xtset id t",
            check_mt=False,
        ),
        Workload(
            name="xtset_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            body="quietly xtset id t",
            check_mt=False,
        ),
        Workload(
            name="ts_lag_g500",
            family="scaling",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            setup="quietly xtset id t",
            body="quietly gen double lx = L.x1\nquietly gen double dx = D.x1",
            check_mt=False,
        ),
        Workload(
            name="ts_lag_g20k",
            family="scaling",
            fixture="panel_200k_g20k",
            n_obs=200_000,
            groups=20_000,
            setup="quietly xtset id t",
            body="quietly gen double lx = L.x1\nquietly gen double dx = D.x1",
            check_mt=False,
        ),

        # ---------------- AUDIT-DISCOVERED CLIFF PROBES (Shards 1-7) ----------------
        Workload(
            name="reghdfe_k12_1m",
            family="audit_cliffs",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            setup="gen double x7 = x1*x2\ngen double x8 = x2*x3\ngen double x9 = x3*x4\ngen double x10 = x4*x5",
            body="quietly reghdfe y_lin x1 x2 x3 x4 x5 x6 x7 x8 x9 x10 z1 z2, absorb(id firm)",
            notes="K>=10 serial 2nd CG solve for e(ic)",
        ),
        Workload(
            name="xtreg_fe_robust_1m",
            family="audit_cliffs",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=20_000,
            setup="quietly xtset id t",
            body="quietly xtreg y_lin x1 x2 x3 x4, fe vce(robust)",
            notes="format! cluster keys + n_cl Vecs",
        ),
        Workload(
            name="ivreghdfe_cl2_200k",
            family="audit_cliffs",
            fixture="panel_200k",
            n_obs=200_000,
            groups=4_000,
            body="quietly ivreghdfe y_lin x1 x2 (x3 = z1 z2), absorb(id firm) cluster(id firm)",
            notes="2-3x extra 1-thread FE re-solves",
        ),
        Workload(
            name="rdrobust_mass_200k",
            family="audit_cliffs",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly rdrobust y_lin cat100, c(50)",
            notes="mass-point O(N^2/M) nn_residuals",
        ),
        Workload(
            name="suest_cluster_200k",
            family="audit_cliffs",
            fixture="panel_200k",
            n_obs=200_000,
            groups=4_000,
            setup="quietly regress y_lin x1 x2\nestimates store m1\nquietly regress y_lin x1 x3\nestimates store m2",
            body="quietly suest m1 m2, vce(cluster id)",
            notes="O(N*G) linear cluster discovery",
        ),
        Workload(
            name="tabstat_by500_200k",
            family="audit_cliffs",
            fixture="panel_200k_g500",
            n_obs=200_000,
            groups=500,
            body="quietly tabstat x1 x2 x3, by(id) s(n mean sd min max sum)",
            notes="O(G*K*N) quadratic scan",
        ),
        Workload(
            name="egen_cut100_1m",
            family="audit_cliffs",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly egen q100 = cut(x1), group(100)",
            notes="percentile() allocates 16N per cut",
        ),
        Workload(
            name="tsfill_50k",
            family="audit_cliffs",
            fixture="panel_50k",
            n_obs=50_000,
            setup="quietly drop if mod(_n, 17) == 0\nquietly xtset id t",
            body="quietly tsfill",
            check_mt=False,
            notes="O(N^2) linear keys.iter().any()",
        ),
        Workload(
            name="xtile_nq100_1m",
            family="audit_cliffs",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly xtile q100 = x1, nq(100)",
            notes="O(Q*N) pctile_cuts + O(N*Q) bin scan",
        ),
        Workload(
            name="table_classic_200k",
            family="audit_cliffs",
            fixture="panel_200k",
            n_obs=200_000,
            groups=2_000,
            body="quietly version 16: table firm cat10, contents(mean y_lin sd y_lin) replace",
            notes="O(N*G) linear group find",
        ),
        Workload(
            name="centile_1m",
            family="audit_cliffs",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="quietly centile x1, centile(10 25 50 75 90)",
            notes="O(N) linear Binomial::cdf calls",
        ),
        Workload(
            name="sort_str_1m",
            family="audit_cliffs",
            fixture="panel_1m",
            n_obs=1_000_000,
            body="sort s_num",
            notes="indirect comparison sort on unsorted str10",
        ),
        Workload(
            name="collapse_str_1m",
            family="audit_cliffs",
            fixture="panel_1m",
            n_obs=1_000_000,
            groups=99_991,
            body="quietly collapse (mean) x1 x2, by(s_num)",
            notes="MT anti-scaling (O(N) FxHash 1t -> O(N log N) par_sort 8t on unsorted str)",
        ),
        Workload(
            name="lowess_10k",
            family="audit_cliffs",
            fixture="panel_10k",
            n_obs=10_000,
            body="quietly lowess y_lin x1, generate(sm) nograph",
            check_mt=False,
            notes="0.8*N^2 + per-row Vec alloc",
        ),
        Workload(
            name="graph_bar_over_200k",
            family="audit_cliffs",
            fixture="panel_200k",
            n_obs=200_000,
            body="quietly graph bar (mean) y_lin, over(cat10) over(cat100)",
            notes="O(N*C*L) linear level_of scan",
        ),
        Workload(
            name="ustrregexra_50k",
            family="audit_cliffs",
            fixture="panel_50k",
            n_obs=50_000,
            body='quietly gen str24 s_cln = ustrregexra(s_grp, "[^0-9]+", "_")',
            check_mt=False,
            notes="uncached RegexBuilder::build per row",
        ),
        Workload(
            name="regexm_500k",
            family="audit_cliffs",
            fixture="panel_500k",
            n_obs=500_000,
            body='quietly gen byte hit = regexm(s_grp, "^G([0-9]+)$")',
            notes="unconditional captures + ROW_CAPTURES leak",
        ),
        Workload(
            name="tokenize_shift_500",
            family="audit_cliffs",
            fixture="none",
            n_obs=0,
            setup='local big ""\nforvalues i = 1/500 {\n    local big "`big\' v`i\'"\n}',
            body='tokenize `big\'\nwhile "`1\'" != "" {\n    macro shift\n}',
            check_mt=False,
            notes="O(P^3) positional * rebuild cascade",
        ),
    ]


# ---------------------------------------------------------------------------
# Fixture generation (100% synthetic, deterministic)
# ---------------------------------------------------------------------------


def _panel_gen_do(path: Path, n_obs: int, n_groups: int, n_firms: int) -> str:
    t_per_id = max(1, n_obs // n_groups)
    return f"""clear all
set seed 20260401
set obs {n_obs}
gen long t_seq = _n
gen long id = floor((_n - 1) / {t_per_id}) + 1
gen int t = mod(_n - 1, {t_per_id}) + 1
gen int firm = mod(id * 17 + t * 3, {n_firms}) + 1
gen byte cat10 = mod(_n - 1, 10) + 1
gen int cat100 = mod(_n - 1, 100) + 1
gen double z1 = rnormal()
gen double z2 = rnormal()
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double x3 = 0.6*z1 + 0.4*z2 + 0.5*rnormal()
gen double x4 = rnormal()
gen double x5 = rnormal()
gen double x6 = rnormal()
gen double u = rnormal()
gen double fe_id = 0.3 * sin(id)
gen double fe_firm = 0.2 * cos(firm)
gen double y_lin = 1.5 + 0.8*x1 - 0.5*x2 + 1.2*x3 + 0.4*x4 - 0.3*x5 + 0.2*x6 + fe_id + fe_firm + u
gen byte y_bin = (0.4*x1 - 0.3*x2 + 0.5*x3 - 0.2*x4 + rnormal() > 0)
gen int y_cnt = floor(exp(0.2 + 0.25*x1 - 0.15*x2 + 0.2*x3 - 0.1*x4 + 0.3*runiform()))
replace y_cnt = 0 if y_cnt < 0
replace y_cnt = 20 if y_cnt > 20
gen byte y_ord = 1 + (0.5*x1 - 0.4*x2 + 0.3*x3 + rnormal() > -0.6) + (0.5*x1 - 0.4*x2 + 0.3*x3 + rnormal() > 0.3) + (0.5*x1 - 0.4*x2 + 0.3*x3 + rnormal() > 1.1)
gen double surv_t = -ln(max(runiform(), 1e-6)) * exp(-0.3*x1 + 0.2*x2 - 0.1*x3)
gen byte surv_d = (runiform() < 0.7)
gen str12 s_grp = "G" + string(id, "%06.0f")
gen str10 s_num = string(mod(_n * 31, 99991) + 1, "%05.0f")
drop u fe_id fe_firm
save "{path}", replace
"""


def _run_generator_do(rustata_bin: Path, do_text: str, work_dir: Path, threads: int) -> None:
    do_file = work_dir / "_gen.do"
    do_file.write_text(do_text, encoding="utf-8")
    proc = subprocess.run(
        [str(rustata_bin), "run", "--threads", str(threads), str(do_file)],
        cwd=work_dir,
        capture_output=True,
        text=True,
        timeout=180,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"Fixture generation failed (rc={proc.returncode}):\n"
            f"STDOUT:\n{proc.stdout[-1500:]}\nSTDERR:\n{proc.stderr[-1500:]}"
        )


def ensure_fixtures(fixture_dir: Path, rustata_bin: Path, needed: set[str], threads: int) -> dict[str, Path]:
    fixture_dir.mkdir(parents=True, exist_ok=True)
    paths: dict[str, Path] = {}

    panel_specs: dict[str, tuple[int, int, int]] = {
        "panel_1m": (1_000_000, 20_000, 500),
        "panel_500k": (500_000, 10_000, 500),
        "panel_200k": (200_000, 4_000, 200),
        "panel_100k": (100_000, 2_000, 200),
        "panel_50k": (50_000, 1_000, 100),
        "panel_10k": (10_000, 200, 50),
        "panel_2k": (2_000, 40, 20),
        "panel_200k_g500": (200_000, 500, 100),
        "panel_200k_g20k": (200_000, 20_000, 100),
    }

    # Check auxiliary fixture dependencies
    if "use_dta_1m" in needed or "append_1m" in needed:
        needed.add("panel_1m")
    if "import_delimited_200k" in needed:
        needed.add("panel_200k")
        needed.add("data_200k_csv")
    if "import_excel_50k" in needed:
        needed.add("panel_50k")
        needed.add("data_50k_xlsx")
    if "merge_m1_1m" in needed:
        needed.add("lookup_20k")
    if "merge_11_1m" in needed:
        needed.add("lookup_1m")

    with tempfile.TemporaryDirectory(prefix="rustata_gen_") as tmp:
        tmp_path = Path(tmp)
        for key, (n, g, f) in panel_specs.items():
            p = fixture_dir / f"{key}.dta"
            paths[key] = p
            if key in needed and not p.exists():
                print(f"  [fixture] generating {key}.dta (N={n:,}, G={g:,})...", file=sys.stderr, flush=True)
                _run_generator_do(rustata_bin, _panel_gen_do(p, n, g, f), tmp_path, threads)

        # Lookup tables for merge
        p_l20k = fixture_dir / "lookup_20k.dta"
        paths["lookup_20k"] = p_l20k
        if "lookup_20k" in needed and not p_l20k.exists():
            print("  [fixture] generating lookup_20k.dta...", file=sys.stderr, flush=True)
            _run_generator_do(
                rustata_bin,
                f"""clear all
set seed 20260402
set obs 20000
gen long id = _n
gen double u1 = rnormal()
gen double u2 = runiform()
gen str12 u_lbl = "U" + string(id, "%06.0f")
save "{p_l20k}", replace
""",
                tmp_path,
                threads,
            )

        p_l1m = fixture_dir / "lookup_1m.dta"
        paths["lookup_1m"] = p_l1m
        if "lookup_1m" in needed and not p_l1m.exists():
            print("  [fixture] generating lookup_1m.dta...", file=sys.stderr, flush=True)
            _run_generator_do(
                rustata_bin,
                f"""clear all
set seed 20260403
set obs 1000000
gen long id = floor((_n - 1) / 50) + 1
gen int t = mod(_n - 1, 50) + 1
gen double m1 = rnormal()
gen double m2 = runiform()
save "{p_l1m}", replace
""",
                tmp_path,
                threads,
            )

        # Reshape fixtures
        for key, n_ids, n_t in [("reshape_long_500k", 100_000, 5), ("reshape_long_50k", 10_000, 5)]:
            p = fixture_dir / f"{key}.dta"
            paths[key] = p
            if key in needed and not p.exists():
                print(f"  [fixture] generating {key}.dta...", file=sys.stderr, flush=True)
                _run_generator_do(
                    rustata_bin,
                    f"""clear all
set seed 20260404
set obs {n_ids * n_t}
gen long id = floor((_n - 1) / {n_t}) + 1
gen int t = mod(_n - 1, {n_t}) + 1
gen double v1 = rnormal()
gen double v2 = runiform()
save "{p}", replace
""",
                    tmp_path,
                    threads,
                )

        p_rw = fixture_dir / "reshape_wide_100k.dta"
        paths["reshape_wide_100k"] = p_rw
        if "reshape_wide_100k" in needed and not p_rw.exists():
            print("  [fixture] generating reshape_wide_100k.dta...", file=sys.stderr, flush=True)
            _run_generator_do(
                rustata_bin,
                f"""clear all
set seed 20260405
set obs 100000
gen long id = _n
forvalues j = 1/5 {{
    gen double v1_`j' = rnormal()
    gen double v2_`j' = runiform()
}}
save "{p_rw}", replace
""",
                tmp_path,
                threads,
            )

        # CSV fixture
        p_csv = fixture_dir / "data_200k.csv"
        paths["data_200k_csv"] = p_csv
        if "data_200k_csv" in needed and not p_csv.exists():
            print("  [fixture] generating data_200k.csv...", file=sys.stderr, flush=True)
            _run_generator_do(
                rustata_bin,
                f"""clear all
use "{paths['panel_200k']}", clear
keep id t x1 x2 x3 x4 y_lin s_grp
export delimited using "{p_csv}", replace
""",
                tmp_path,
                threads,
            )

        # XLSX fixture
        p_xlsx = fixture_dir / "data_50k.xlsx"
        paths["data_50k_xlsx"] = p_xlsx
        if "data_50k_xlsx" in needed and not p_xlsx.exists():
            print("  [fixture] generating data_50k.xlsx...", file=sys.stderr, flush=True)
            _run_generator_do(
                rustata_bin,
                f"""clear all
use "{paths['panel_50k']}", clear
keep id t x1 x2 x3 s_grp
export excel using "{p_xlsx}", firstrow(variables) replace
""",
                tmp_path,
                threads,
            )

    return paths


# ---------------------------------------------------------------------------
# Engine execution & measurement (strict clean-room: never reads .log)
# ---------------------------------------------------------------------------


def _build_do_script(w: Workload, fixture_dir: Path) -> str:
    lines = ["clear all", "set more off"]
    if w.fixture != "none":
        fpath = fixture_dir / f"{w.fixture}.dta"
        lines.append(f'quietly use "{fpath}", clear')
    if w.setup:
        lines.append(w.setup.replace("__FIXTURE_DIR__", str(fixture_dir)))
    body = w.body.replace("__FIXTURE_DIR__", str(fixture_dir))
    lines.extend(
        [
            "timer clear 1",
            "timer on 1",
            "capture {",
            body,
            "}",
            "local _bench_rc = _rc",
            "timer off 1",
            "quietly timer list 1",
            "local _bench_sec = r(t1)",
            'file open _bfh using "timing.txt", write replace',
            'file write _bfh "rc=" (`_bench_rc\') _n',
            'file write _bfh "sec=" %18.6f (`_bench_sec\') _n',
            'file write _bfh "n_after=" (_N) _n',
            "file close _bfh",
        ]
    )
    return "\n".join(lines) + "\n"


def _exec_with_wait4(cmd: list[str], cwd: Path, timeout_s: float) -> tuple[int, float, float, bool]:
    """Run subprocess, returning (exit_code, wall_s, peak_rss_mb, timed_out)."""
    t0 = time.perf_counter()
    proc = subprocess.Popen(
        cmd,
        cwd=cwd,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    timed_out = False
    peak_rss_mb = 0.0
    exit_code = -1
    deadline = t0 + timeout_s
    # Non-blocking wait4 polling with short backoff so we enforce timeout AND get exact ru_maxrss
    sleep_s = 0.002
    while True:
        pid, status, ru = os.wait4(proc.pid, os.WNOHANG)
        if pid != 0:
            peak_rss_mb = ru.ru_maxrss / 1024.0
            exit_code = os.waitstatus_to_exitcode(status)
            break
        if time.perf_counter() >= deadline:
            timed_out = True
            proc.kill()
            _, status, ru = os.wait4(proc.pid, 0)
            peak_rss_mb = ru.ru_maxrss / 1024.0
            exit_code = -9
            break
        time.sleep(sleep_s)
        if sleep_s < 0.025:
            sleep_s = min(0.025, sleep_s * 1.5)
    wall_s = time.perf_counter() - t0
    return exit_code, wall_s, peak_rss_mb, timed_out


def _parse_timing_file(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {"ok": False, "error": "timing.txt missing"}
    out: dict[str, Any] = {"ok": True}
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if "=" not in line:
            continue
        k, v = line.split("=", 1)
        k = k.strip()
        v = v.strip()
        if k in ("rc", "n_after"):
            try:
                out[k] = int(float(v))
            except ValueError:
                out[k] = None
        elif k == "sec":
            try:
                out[k] = float(v)
            except ValueError:
                out[k] = None
    return out


def run_single_engine(
    engine: str,
    cmd_builder: Callable[[Path], list[str]],
    do_text: str,
    reps: int,
    warmup: bool,
    timeout_s: float,
) -> dict[str, Any]:
    cmd_ms_samples: list[float] = []
    wall_ms_samples: list[float] = []
    rss_mb_samples: list[float] = []
    last_rc: int | None = None
    n_after: int | None = None
    timed_out = False
    error: str | None = None

    total_runs = reps + (1 if warmup else 0)
    for idx in range(total_runs):
        with tempfile.TemporaryDirectory(prefix=f"bench_{engine}_") as run_dir_str:
            run_dir = Path(run_dir_str)
            do_path = run_dir / "bench.do"
            do_path.write_text(do_text, encoding="utf-8")
            exit_code, wall_s, peak_rss_mb, did_timeout = _exec_with_wait4(
                cmd_builder(do_path), run_dir, timeout_s
            )
            # Clean-room: never read any .log file; remove immediately if created.
            for log_f in run_dir.glob("*.log"):
                try:
                    log_f.unlink()
                except OSError:
                    pass
            if did_timeout:
                timed_out = True
                error = f"timeout>{timeout_s}s"
                rss_mb_samples.append(peak_rss_mb)
                break
            parsed = _parse_timing_file(run_dir / "timing.txt")
            if not parsed.get("ok") or parsed.get("sec") is None:
                error = f"exit={exit_code} ({parsed.get('error', 'no timing')})"
                break
            last_rc = parsed.get("rc")
            n_after = parsed.get("n_after")
            if last_rc != 0:
                error = f"stata_rc={last_rc}"
                break
            # Skip recording warmup run
            if warmup and idx == 0:
                # If a single run already took > 4s, cap remaining reps to 1 to keep sweep snappy
                if wall_s > 4.0 and reps > 1:
                    cmd_ms_samples.append(parsed["sec"] * 1000.0)
                    wall_ms_samples.append(wall_s * 1000.0)
                    rss_mb_samples.append(peak_rss_mb)
                    break
                continue
            cmd_ms_samples.append(parsed["sec"] * 1000.0)
            wall_ms_samples.append(wall_s * 1000.0)
            rss_mb_samples.append(peak_rss_mb)
            if wall_s > 8.0:
                break

    if not cmd_ms_samples:
        return {
            "status": "timeout" if timed_out else "error",
            "error": error or "unknown",
            "cmd_ms": None,
            "wall_ms": None,
            "peak_rss_mb": round(max(rss_mb_samples), 1) if rss_mb_samples else None,
            "rc": last_rc,
            "n_after": n_after,
            "samples_ms": [],
        }

    return {
        "status": "ok",
        "error": None,
        "cmd_ms": round(statistics.median(cmd_ms_samples), 2),
        "wall_ms": round(statistics.median(wall_ms_samples), 2),
        "peak_rss_mb": round(max(rss_mb_samples), 1),
        "rc": last_rc,
        "n_after": n_after,
        "samples_ms": [round(x, 2) for x in cmd_ms_samples],
    }


def probe_stata_version(stata_bin: str) -> str | None:
    if not shutil.which(stata_bin):
        return None
    with tempfile.TemporaryDirectory(prefix="stata_ver_") as d:
        dp = Path(d)
        do = dp / "v.do"
        do.write_text(
            'file open fh using "ver.txt", write replace\n'
            'file write fh (c(stata_version)) _n\n'
            "file close fh\n",
            encoding="utf-8",
        )
        subprocess.run([stata_bin, "-q", "-b", "do", str(do)], cwd=dp, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20)
        vf = dp / "ver.txt"
        return vf.read_text().strip() if vf.exists() else None


def file_sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------------------
# Anomaly detection (5 predicates)
# ---------------------------------------------------------------------------


def evaluate_anomalies(
    workloads: list[Workload],
    results: dict[str, dict[str, Any]],
    threads: int,
) -> dict[str, Any]:
    by_name = {w.name: w for w in workloads}
    per_workload_flags: dict[str, list[str]] = {}
    anomalies: list[dict[str, Any]] = []

    for w in workloads:
        rec = results.get(w.name)
        if not rec:
            continue
        flags: list[str] = []
        r1 = rec.get("rustata_1t", {})
        r8 = rec.get(f"rustata_{threads}t", {})
        st = rec.get("stata_1t", {})

        if r1.get("status") == "timeout":
            flags.append("TIMEOUT_1T")
            anomalies.append(
                {
                    "predicate": "TIMEOUT",
                    "severity": "critical",
                    "workload": w.name,
                    "family": w.family,
                    "m3_tag": w.m3_tag,
                    "detail": f"rustata 1t timed out ({r1.get('error')}); stata_1t={st.get('cmd_ms')} ms",
                }
            )
        elif r1.get("status") == "error":
            flags.append(f"ERR({r1.get('error')})")

        r1_ms = r1.get("cmd_ms")
        r8_ms = r8.get("cmd_ms")
        st_ms = st.get("cmd_ms")
        r1_rss = r1.get("peak_rss_mb")
        st_rss = st.get("peak_rss_mb")

        # Predicate 1: rustata_1t > stata_1t (ignore sub-5ms timer jitter where stata=1-2ms)
        if r1_ms is not None and st_ms is not None and max(r1_ms, st_ms) >= 10.0:
            ratio = r1_ms / max(st_ms, 0.1)
            if r1_ms > st_ms:
                flags.append(f"SLOWER_1T({ratio:.2f}x)")
                anomalies.append(
                    {
                        "predicate": "SLOWER_THAN_STATA_1T",
                        "severity": "critical" if ratio >= 2.0 else "high",
                        "workload": w.name,
                        "family": w.family,
                        "m3_tag": w.m3_tag,
                        "ratio": round(ratio, 2),
                        "detail": f"rustata_1t={r1_ms:.1f}ms vs stata_1t={st_ms:.1f}ms ({ratio:.2f}x slower)",
                    }
                )

        # Predicate 2: flat multi-core scaling (1t / Nt < 1.3x on N >= 500K and >= 20ms)
        if (
            w.check_mt
            and w.n_obs >= 500_000
            and r1_ms is not None
            and r8_ms is not None
            and r1_ms >= 20.0
        ):
            speedup = r1_ms / max(r8_ms, 0.1)
            if speedup < 1.3:
                flags.append(f"FLAT_MT({speedup:.2f}x)")
                anomalies.append(
                    {
                        "predicate": "FLAT_MULTICORE",
                        "severity": "high" if r1_ms >= 100.0 else "medium",
                        "workload": w.name,
                        "family": w.family,
                        "m3_tag": w.m3_tag,
                        "speedup": round(speedup, 2),
                        "detail": f"1t={r1_ms:.1f}ms -> {threads}t={r8_ms:.1f}ms ({speedup:.2f}x < 1.30x)",
                    }
                )

        # Predicate 4: Peak RSS > 1.1x Stata (only meaningful when rustata uses > 64 MiB)
        if r1_rss is not None and st_rss is not None and r1_rss > 64.0 and st_rss > 0:
            rss_ratio = r1_rss / st_rss
            if rss_ratio > 1.1:
                flags.append(f"HIGH_RSS({rss_ratio:.2f}x)")
                anomalies.append(
                    {
                        "predicate": "HIGH_RSS",
                        "severity": "high" if rss_ratio >= 1.5 else "medium",
                        "workload": w.name,
                        "family": w.family,
                        "m3_tag": w.m3_tag,
                        "rss_ratio": round(rss_ratio, 2),
                        "detail": f"rustata_rss={r1_rss:.0f}MiB vs stata_rss={st_rss:.0f}MiB ({rss_ratio:.2f}x)",
                    }
                )

        per_workload_flags[w.name] = flags

    # Predicate 3: Sibling-command disparity (> 2.0x on identical data)
    sibling_reports: list[dict[str, Any]] = []
    for label, a_name, b_name, desc in SIBLING_PAIRS:
        ra = results.get(a_name, {}).get("rustata_1t", {})
        rb = results.get(b_name, {}).get("rustata_1t", {})
        sa = results.get(a_name, {}).get("stata_1t", {})
        sb = results.get(b_name, {}).get("stata_1t", {})
        a_ms = ra.get("cmd_ms")
        b_ms = rb.get("cmd_ms")
        if a_ms is not None and b_ms is not None and max(a_ms, b_ms) >= 15.0:
            hi, lo = max(a_ms, b_ms), max(min(a_ms, b_ms), 0.1)
            ratio = hi / lo
            slower = a_name if a_ms >= b_ms else b_name
            faster = b_name if a_ms >= b_ms else a_name
            flagged = ratio > 2.0
            entry = {
                "label": label,
                "description": desc,
                "cmd_a": a_name,
                "cmd_b": b_name,
                "rustata_a_ms": a_ms,
                "rustata_b_ms": b_ms,
                "stata_a_ms": sa.get("cmd_ms"),
                "stata_b_ms": sb.get("cmd_ms"),
                "ratio": round(ratio, 2),
                "slower": slower,
                "faster": faster,
                "flagged": flagged,
            }
            sibling_reports.append(entry)
            if flagged:
                anomalies.append(
                    {
                        "predicate": "SIBLING_DISPARITY",
                        "severity": "critical" if ratio >= 4.0 else "high",
                        "workload": f"{slower} vs {faster}",
                        "family": by_name[slower].family if slower in by_name else "sibling",
                        "m3_tag": "",
                        "ratio": round(ratio, 2),
                        "detail": f"{slower}={hi:.1f}ms vs {faster}={lo:.1f}ms ({ratio:.2f}x gap; stata={sa.get('cmd_ms')} vs {sb.get('cmd_ms')}ms)",
                    }
                )

    # Predicate 5: Superlinear scaling
    scaling_reports: list[dict[str, Any]] = []
    for label, kind, small_name, large_name, threshold, expected in SCALING_PROBES:
        rs = results.get(small_name, {}).get("rustata_1t", {})
        rl = results.get(large_name, {}).get("rustata_1t", {})
        ss = results.get(small_name, {}).get("stata_1t", {})
        sl = results.get(large_name, {}).get("stata_1t", {})
        s_ms = rs.get("cmd_ms")
        l_ms = rl.get("cmd_ms")
        if s_ms is not None and l_ms is not None and l_ms >= 15.0:
            ratio = l_ms / max(s_ms, 0.2)
            flagged = ratio > threshold
            st_ratio = (
                round(sl["cmd_ms"] / max(ss["cmd_ms"], 0.2), 2)
                if ss.get("cmd_ms") is not None and sl.get("cmd_ms") is not None
                else None
            )
            entry = {
                "label": label,
                "kind": kind,
                "small": small_name,
                "large": large_name,
                "small_ms": s_ms,
                "large_ms": l_ms,
                "ratio": round(ratio, 2),
                "threshold": threshold,
                "stata_ratio": st_ratio,
                "flagged": flagged,
            }
            scaling_reports.append(entry)
            if flagged:
                anomalies.append(
                    {
                        "predicate": f"SUPERLINEAR_{kind}",
                        "severity": "critical" if ratio >= threshold * 2 else "high",
                        "workload": large_name,
                        "family": "scaling",
                        "m3_tag": "",
                        "ratio": round(ratio, 2),
                        "detail": f"{label}: {s_ms:.1f}ms -> {l_ms:.1f}ms ({ratio:.2f}x > {threshold:.1f}x; stata_ratio={st_ratio})",
                    }
                )
        elif rl.get("status") == "timeout":
            scaling_reports.append(
                {
                    "label": label,
                    "kind": kind,
                    "small": small_name,
                    "large": large_name,
                    "small_ms": s_ms,
                    "large_ms": None,
                    "ratio": None,
                    "threshold": threshold,
                    "stata_ratio": None,
                    "flagged": True,
                }
            )

    return {
        "per_workload_flags": per_workload_flags,
        "sibling_pairs": sibling_reports,
        "scaling_probes": scaling_reports,
        "anomalies": anomalies,
    }


# ---------------------------------------------------------------------------
# Markdown report formatting
# ---------------------------------------------------------------------------


def _fmt_ms(v: float | None, status: str = "ok", err: str | None = None) -> str:
    if v is not None:
        return f"{v:,.1f}"
    if status == "timeout":
        return "TIMEOUT"
    if err:
        return f"ERR:{err}"
    return "—"


def render_markdown(payload: dict[str, Any]) -> str:
    meta = payload["meta"]
    threads = meta["threads"]
    results = payload["results"]
    eval_data = payload["evaluation"]
    flags_map = eval_data["per_workload_flags"]

    lines = [
        "# Rustata Broad Black-Box Command-Surface Benchmark Matrix",
        "",
        f"- **Timestamp (UTC):** {meta['timestamp_utc']}",
        f"- **Rustata binary:** `{meta['rustata_bin']}` (`sha256:{meta['rustata_sha256'][:12]}`)",
        f"- **Git SHA label:** `{meta.get('git_sha', 'unknown')}`",
        f"- **Stata version:** `{meta.get('stata_version', 'skipped')}`",
        f"- **Threads tested:** `1t` vs `{threads}t` | **Reps:** `{meta['reps']}` | **Timeout:** `{meta['timeout_s']}s`",
        f"- **Host CPUs:** `{meta['host_cpus']}` | **Load avg (start -> end):** `{meta['loadavg_start']}` -> `{meta['loadavg_end']}`",
        "",
        "## Anomaly Summary",
        "",
        f"Total flagged anomalies: **{len(eval_data['anomalies'])}**",
        "",
        "| Severity | Predicate | Workload | M3 Tag | Detail |",
        "| --- | --- | --- | --- | --- |",
    ]
    sev_rank = {"critical": 0, "high": 1, "medium": 2}
    for a in sorted(eval_data["anomalies"], key=lambda x: (sev_rank.get(x["severity"], 9), x["predicate"], x["workload"])):
        lines.append(
            f"| {a['severity'].upper()} | `{a['predicate']}` | `{a['workload']}` | {a.get('m3_tag') or '—'} | {a['detail']} |"
        )

    lines.extend(
        [
            "",
            "## Full Command-Surface Matrix",
            "",
            f"| Workload | Family | N | Rustata 1t (ms) | Rustata {threads}t (ms) | 1t/{threads}t | Stata 1t (ms) | vs Stata (1t) | R-RSS (MiB) | S-RSS (MiB) | M3 | Flags |",
            "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |",
        ]
    )

    for w in payload["workloads"]:
        name = w["name"]
        rec = results.get(name, {})
        r1 = rec.get("rustata_1t", {})
        r8 = rec.get(f"rustata_{threads}t", {})
        st = rec.get("stata_1t", {})
        r1_ms = r1.get("cmd_ms")
        r8_ms = r8.get("cmd_ms")
        st_ms = st.get("cmd_ms")
        mt_str = f"{r1_ms / max(r8_ms, 0.1):.2f}x" if (r1_ms is not None and r8_ms is not None and r1_ms >= 5.0) else "—"
        if r1_ms is not None and st_ms is not None and max(r1_ms, st_ms) >= 5.0:
            if st_ms >= r1_ms:
                vs_str = f"**{st_ms / max(r1_ms, 0.1):.2f}x faster**"
            else:
                vs_str = f"**{r1_ms / max(st_ms, 0.1):.2f}x SLOWER**"
        else:
            vs_str = "—"
        r_rss = f"{r1['peak_rss_mb']:.0f}" if r1.get("peak_rss_mb") is not None else "—"
        s_rss = f"{st['peak_rss_mb']:.0f}" if st.get("peak_rss_mb") is not None else "—"
        fl = ", ".join(flags_map.get(name, [])) or "—"
        lines.append(
            f"| `{name}` | {w['family']} | {w['n_obs']:,} | "
            f"{_fmt_ms(r1_ms, r1.get('status', ''), r1.get('error'))} | "
            f"{_fmt_ms(r8_ms, r8.get('status', ''), r8.get('error'))} | "
            f"{mt_str} | "
            f"{_fmt_ms(st_ms, st.get('status', ''), st.get('error'))} | "
            f"{vs_str} | {r_rss} | {s_rss} | {w.get('m3_tag') or '—'} | {fl} |"
        )

    lines.extend(
        [
            "",
            "## Sibling-Command Disparity Checks (> 2.0x Flagged)",
            "",
            "| Pair | Cmd A (ms) | Cmd B (ms) | Gap | Stata A vs B (ms) | Flagged |",
            "| --- | ---: | ---: | ---: | --- | --- |",
        ]
    )
    for s in eval_data["sibling_pairs"]:
        lines.append(
            f"| {s['label']} | {s['rustata_a_ms']:,.1f} (`{s['cmd_a']}`) | {s['rustata_b_ms']:,.1f} (`{s['cmd_b']}`) | "
            f"{s['ratio']:.2f}x | {s['stata_a_ms']} vs {s['stata_b_ms']} | {'**YES**' if s['flagged'] else 'no'} |"
        )

    lines.extend(
        [
            "",
            "## Superlinear Scaling Probes (10xN > 14x, 40xG > 5x)",
            "",
            "| Probe | Kind | Small (ms) | Large (ms) | Ratio | Threshold | Stata Ratio | Flagged |",
            "| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |",
        ]
    )
    for sc in eval_data["scaling_probes"]:
        s_str = f"{sc['small_ms']:,.1f}" if sc["small_ms"] is not None else "—"
        l_str = f"{sc['large_ms']:,.1f}" if sc["large_ms"] is not None else "TIMEOUT"
        r_str = f"{sc['ratio']:.2f}x" if sc["ratio"] is not None else "TIMEOUT"
        sr_str = f"{sc['stata_ratio']:.2f}x" if sc["stata_ratio"] is not None else "—"
        lines.append(
            f"| {sc['label']} | {sc['kind']} | {s_str} | {l_str} | {r_str} | {sc['threshold']:.1f}x | {sr_str} | {'**YES**' if sc['flagged'] else 'no'} |"
        )

    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# Main CLI
# ---------------------------------------------------------------------------


def main() -> int:
    ap = argparse.ArgumentParser(description="Broad black-box Stata vs Rustata command-surface benchmark matrix.")
    ap.add_argument("--rustata-bin", required=True, type=Path, help="Path to release rustata-cli binary")
    ap.add_argument("--git-sha", default="unknown", help="Git SHA label for metadata")
    ap.add_argument("--stata-bin", default="stata-se", help="Path or command for stata-se")
    ap.add_argument("--skip-stata", action="store_true", help="Run Rustata only (no stata-se comparison)")
    ap.add_argument("--threads", type=int, default=8, help="Worker thread count for parallel comparison")
    ap.add_argument("--reps", type=int, default=2, help="Timed repetitions per engine/config (median)")
    ap.add_argument("--no-warmup", action="store_true", help="Skip 1 warmup run per workload")
    ap.add_argument("--timeout", type=float, default=45.0, help="Per-invocation timeout in seconds")
    ap.add_argument("--filter", default="", help="Regex filter on workload names")
    ap.add_argument("--family", default="", help="Comma-separated families (estimation,io,wrangle,stats,runtime,scaling)")
    ap.add_argument("--fixtures-dir", type=Path, default=None, help="Directory to store/reuse synthetic fixtures")
    ap.add_argument("--generate-fixtures-only", action="store_true", help="Generate synthetic fixtures and exit")
    ap.add_argument("--out-json", type=Path, required=True, help="Output JSON report path")
    ap.add_argument("--out-md", type=Path, required=True, help="Output Markdown report path")
    args = ap.parse_args()

    rustata_bin = args.rustata_bin.resolve()
    if not rustata_bin.exists():
        print(f"ERROR: rustata binary not found: {rustata_bin}", file=sys.stderr)
        return 2

    all_workloads = build_workloads()
    selected = all_workloads
    if args.family:
        fams = {x.strip() for x in args.family.split(",") if x.strip()}
        selected = [w for w in selected if w.family in fams]
    if args.filter:
        rx = re.compile(args.filter)
        selected = [w for w in selected if rx.search(w.name)]

    if not selected:
        print("ERROR: no workloads matched filter", file=sys.stderr)
        return 2

    stata_ver = None if args.skip_stata else probe_stata_version(args.stata_bin)
    if not args.skip_stata and stata_ver is None:
        print(f"WARNING: {args.stata_bin} not available; running Rustata-only", file=sys.stderr)
        args.skip_stata = True

    load_start = [round(x, 2) for x in os.getloadavg()]
    tmp_fixture_ctx = None
    if args.fixtures_dir is not None:
        fixture_dir = args.fixtures_dir.resolve()
    else:
        tmp_fixture_ctx = tempfile.TemporaryDirectory(prefix="rustata_bench_fixtures_")
        fixture_dir = Path(tmp_fixture_ctx.name)

    try:
        needed_fixtures = {w.fixture for w in selected if w.fixture != "none"} | {w.name for w in selected}
        ensure_fixtures(fixture_dir, rustata_bin, needed_fixtures, threads=min(args.threads, 8))
        if args.generate_fixtures_only:
            print(f"Fixtures ready in {fixture_dir}", file=sys.stderr)
            return 0

        results: dict[str, dict[str, Any]] = {}
        total = len(selected)
        for i, w in enumerate(selected, 1):
            do_text = _build_do_script(w, fixture_dir)
            load_now = [round(x, 2) for x in os.getloadavg()]
            print(
                f"[{i:02d}/{total:02d}] {w.name} ({w.family}, N={w.n_obs:,}, load={load_now[0]:.1f})...",
                file=sys.stderr,
                flush=True,
            )
            rec: dict[str, Any] = {"loadavg_1m": load_now[0]}

            # Rustata 1t
            rec["rustata_1t"] = run_single_engine(
                "r1t",
                lambda p: [str(rustata_bin), "run", "--threads", "1", str(p)],
                do_text,
                reps=args.reps,
                warmup=not args.no_warmup,
                timeout_s=args.timeout,
            )

            # Rustata Nt (skip when check_mt is False and N < 100K, still run for >=100K unless N==0)
            if w.n_obs >= 100_000 and w.check_mt:
                rec[f"rustata_{args.threads}t"] = run_single_engine(
                    f"r{args.threads}t",
                    lambda p: [str(rustata_bin), "run", "--threads", str(args.threads), str(p)],
                    do_text,
                    reps=args.reps,
                    warmup=not args.no_warmup,
                    timeout_s=args.timeout,
                )
            else:
                rec[f"rustata_{args.threads}t"] = {"status": "skipped", "cmd_ms": None, "peak_rss_mb": None}

            # Stata 1t
            if not args.skip_stata:
                rec["stata_1t"] = run_single_engine(
                    "stata",
                    lambda p: [args.stata_bin, "-q", "-b", "do", str(p)],
                    do_text,
                    reps=args.reps,
                    warmup=not args.no_warmup,
                    timeout_s=args.timeout,
                )
            else:
                rec["stata_1t"] = {"status": "skipped", "cmd_ms": None, "peak_rss_mb": None}

            r1_ms = rec["rustata_1t"].get("cmd_ms")
            r8_ms = rec[f"rustata_{args.threads}t"].get("cmd_ms")
            st_ms = rec["stata_1t"].get("cmd_ms")
            print(
                f"         r1t={_fmt_ms(r1_ms, rec['rustata_1t'].get('status',''), rec['rustata_1t'].get('error'))}ms | "
                f"r{args.threads}t={_fmt_ms(r8_ms, rec[f'rustata_{args.threads}t'].get('status',''), rec[f'rustata_{args.threads}t'].get('error'))}ms | "
                f"stata={_fmt_ms(st_ms, rec['stata_1t'].get('status',''), rec['stata_1t'].get('error'))}ms",
                file=sys.stderr,
                flush=True,
            )
            results[w.name] = rec

        load_end = [round(x, 2) for x in os.getloadavg()]
        eval_data = evaluate_anomalies(selected, results, args.threads)

        payload = {
            "meta": {
                "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "rustata_bin": str(rustata_bin),
                "rustata_sha256": file_sha256(rustata_bin),
                "git_sha": args.git_sha,
                "stata_version": stata_ver,
                "threads": args.threads,
                "reps": args.reps,
                "warmup": not args.no_warmup,
                "timeout_s": args.timeout,
                "host_cpus": os.cpu_count(),
                "loadavg_start": load_start,
                "loadavg_end": load_end,
            },
            "workloads": [
                {
                    "name": w.name,
                    "family": w.family,
                    "fixture": w.fixture,
                    "n_obs": w.n_obs,
                    "groups": w.groups,
                    "m3_tag": w.m3_tag,
                    "notes": w.notes,
                }
                for w in selected
            ],
            "results": results,
            "evaluation": eval_data,
        }

        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_md.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
        args.out_md.write_text(render_markdown(payload), encoding="utf-8")
        print(
            f"\nDone! {len(selected)} workloads, {len(eval_data['anomalies'])} anomalies flagged.\n"
            f"  JSON: {args.out_json}\n  MD:   {args.out_md}",
            file=sys.stderr,
        )
        return 0
    finally:
        if tmp_fixture_ctx is not None:
            tmp_fixture_ctx.cleanup()


if __name__ == "__main__":
    raise SystemExit(main())
