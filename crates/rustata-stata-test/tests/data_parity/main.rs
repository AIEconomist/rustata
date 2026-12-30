//! Domain-consolidated integration test suite: `data_parity`.

mod aie314_esttab;
mod aie314_files;
mod aie314_percentiles;
mod aie314_stats_dates;
mod aie314_tables;
mod aie314_tabstat;
#[path = "../common/mod.rs"]
mod common;
mod crater_m1_parity;
mod crater_m2_parity;
mod crater_m3a_parity;
mod crater_m3b_parity;
mod data_commands;
mod data_glue_fn_parity;
mod dataset_dta;
mod egen_cut;
mod excel_and_expr;
mod fuzz_s4_data_wrangle_parity;
mod gtools_parity;
mod number_functions;
mod order_of_ties;
mod repeated_variables;
mod row_order_invariant;
mod summary_lists;
mod tabulate_summarize;
mod vars_egen_ts;
mod wave2_mid_data_gfx_regressions;
mod wave2a_export_parity;
mod wave2b_syntax_graphics_cmds;
mod wave2j_m22_spss;
mod wave2j_m23_date_fns;
mod wave2j_m24_list_ranksum;
mod wave2j_m25_formats;
mod wave2j_m26_outreg2;
mod wrangle;
