//! Single isolated command dispatcher for the heavy estimators.
//!
//! Keeps edits to `runtime/mod.rs` strictly minimal and localized while routing all
//! M1 (count/censored/selection/multivariate/systems) and M2 (mixed-effects & heavy `xt*`)
//! estimators through one clean boundary.

use crate::estimation::ml_common::abbrev;
use crate::session::{SessionError, StataSession};

/// Whether `cmd_lower` is a heavy estimation command (including verified
/// black-box StataNow/SE 19.5 command abbreviations).
#[must_use]
pub fn is_heavy_command(cmd_lower: &str) -> bool {
    canonical_heavy_command(cmd_lower).is_some()
}

/// Whether `cmd_lower` is a `by:`-able heavy estimation command.
#[must_use]
pub fn is_byable_heavy(cmd_lower: &str) -> bool {
    matches!(
        canonical_heavy_command(cmd_lower),
        Some(
            "nbreg"
                | "gnbreg"
                | "ztp"
                | "tnbreg"
                | "zinb"
                | "zip"
                | "cloglog"
                | "tobit"
                | "intreg"
                | "truncreg"
                | "heckman"
                | "heckprobit"
                | "etregress"
                | "biprobit"
                | "mprobit"
                | "clogit"
                | "sureg"
                | "reg3"
                | "mixed"
                | "xtmixed"
                | "melogit"
                | "xtmelogit"
                | "meologit"
                | "meoprobit"
                | "metobit"
                | "mepoisson"
                | "menbreg"
                | "xtpcse"
                | "xtgee"
                | "xtlogit"
                | "xtprobit"
                | "xttobit"
                | "xtologit"
                | "arima"
                | "gmm"
                | "nl"
                | "xtnbreg"
                | "xtpoisson"
                | "xtabond"
                | "xtregar"
                | "xtivreg"
                | "xtgls"
                | "fracreg"
                | "anova"
                | "ivprobit"
                | "sem"
                | "bsqreg"
                | "irt"
        )
    ) || cmd_lower == "qreg"
}

/// Resolve verified Stata 19.5 command names and abbreviations to canonical command IDs.
fn canonical_heavy_command(cmd_lower: &str) -> Option<&'static str> {
    if cmd_lower == "nbreg" {
        return Some("nbreg");
    }
    if cmd_lower == "gnbreg" {
        return Some("gnbreg");
    }
    if cmd_lower == "ztp" {
        return Some("ztp");
    }
    if cmd_lower == "tnbreg" {
        return Some("tnbreg");
    }
    let names = [
        "zinb", "zip", "cloglog", "xttobit", "xtologit", "arima", "gmm", "nl",
    ];
    if let Some(name) = names.into_iter().find(|name| *name == cmd_lower) {
        return Some(name);
    }
    if abbrev(cmd_lower, "tobit", 3) {
        return Some("tobit");
    }
    if cmd_lower == "intreg" {
        return Some("intreg");
    }
    if cmd_lower == "truncreg" {
        return Some("truncreg");
    }
    if cmd_lower == "heckman" {
        return Some("heckman");
    }
    if abbrev(cmd_lower, "heckprobit", 8) {
        return Some("heckprobit");
    }
    if abbrev(cmd_lower, "etregress", 5) {
        return Some("etregress");
    }
    if cmd_lower == "biprobit" {
        return Some("biprobit");
    }
    if cmd_lower == "mprobit" {
        return Some("mprobit");
    }
    if abbrev(cmd_lower, "clogit", 4) {
        return Some("clogit");
    }
    if cmd_lower == "sureg" {
        return Some("sureg");
    }
    if cmd_lower == "reg3" {
        return Some("reg3");
    }
    // M2 Mixed-effects models
    if cmd_lower == "mixed" {
        return Some("mixed");
    }
    if cmd_lower == "xtmixed" {
        return Some("xtmixed");
    }
    if cmd_lower == "melogit" {
        return Some("melogit");
    }
    if cmd_lower == "xtmelogit" {
        return Some("xtmelogit");
    }
    if cmd_lower == "meologit" {
        return Some("meologit");
    }
    if cmd_lower == "meoprobit" {
        return Some("meoprobit");
    }
    if cmd_lower == "metobit" {
        return Some("metobit");
    }
    if cmd_lower == "mepoisson" {
        return Some("mepoisson");
    }
    if cmd_lower == "menbreg" {
        return Some("menbreg");
    }
    // M2 Heavy panel (`xt*`) models
    if cmd_lower == "xtpcse" {
        return Some("xtpcse");
    }
    if cmd_lower == "xtgee" {
        return Some("xtgee");
    }
    if cmd_lower == "xtlogit" {
        return Some("xtlogit");
    }
    if cmd_lower == "xtprobit" {
        return Some("xtprobit");
    }
    if cmd_lower == "xtnbreg" {
        return Some("xtnbreg");
    }
    if cmd_lower == "xtpoisson" {
        return Some("xtpoisson");
    }
    if cmd_lower == "xtabond" {
        return Some("xtabond");
    }
    if cmd_lower == "xtregar" {
        return Some("xtregar");
    }
    if cmd_lower == "xtivreg" {
        return Some("xtivreg");
    }
    if cmd_lower == "xtgls" {
        return Some("xtgls");
    }
    if cmd_lower == "ranktest" {
        return Some("ranktest");
    }
    if cmd_lower == "fracreg" {
        return Some("fracreg");
    }
    if cmd_lower == "anova" {
        return Some("anova");
    }
    if cmd_lower == "meta" {
        return Some("meta");
    }
    if cmd_lower == "ivprobit" {
        return Some("ivprobit");
    }
    if cmd_lower == "sem" {
        return Some("sem");
    }
    if cmd_lower == "bsqreg" {
        return Some("bsqreg");
    }
    if cmd_lower == "irt" {
        return Some("irt");
    }
    None
}

/// Execute one heavy estimation command.
pub fn exec_heavy(
    session: &mut StataSession,
    cmd_lower: &str,
    rest: &str,
) -> Result<(), SessionError> {
    use crate::estimation::mixed_effects::MeFamily;
    match canonical_heavy_command(cmd_lower) {
        Some("nbreg") => crate::estimation::count_censored::exec_nbreg(session, rest),
        Some("gnbreg") => crate::estimation::count_censored::exec_gnbreg(session, rest),
        Some("ztp") => crate::estimation::count_censored::exec_ztp(session, rest),
        Some("tnbreg") => crate::estimation::count_censored::exec_tnbreg(session, rest),
        Some(name @ ("zinb" | "zip")) => {
            crate::estimation::zero_inflated::exec_zero_inflated(session, name, rest)
        }
        Some("cloglog") => crate::estimation::cloglog::exec_cloglog(session, rest),
        Some("tobit") => crate::estimation::count_censored::exec_tobit(session, rest),
        Some("intreg") => crate::estimation::count_censored::exec_intreg(session, rest),
        Some("truncreg") => crate::estimation::count_censored::exec_truncreg(session, rest),
        Some("heckman") => crate::estimation::selection_multi::exec_heckman(session, rest),
        Some("heckprobit") => crate::estimation::selection_multi::exec_heckprobit(session, rest),
        Some("etregress") => crate::estimation::selection_multi::exec_etregress(session, rest),
        Some("biprobit") => crate::estimation::selection_multi::exec_biprobit(session, rest),
        Some("mprobit") => crate::estimation::selection_multi::exec_mprobit(session, rest),
        Some("clogit") => crate::estimation::selection_multi::exec_clogit(session, rest),
        Some("sureg") => crate::estimation::selection_multi::exec_sureg(session, rest),
        Some("reg3") => crate::estimation::selection_multi::exec_reg3(session, rest),
        Some("mixed") => crate::estimation::mixed_effects::exec_mixed(session, "mixed", rest),
        Some("xtmixed") => crate::estimation::mixed_effects::exec_mixed(session, "xtmixed", rest),
        Some("melogit") => {
            crate::estimation::mixed_effects::exec_meglm(session, MeFamily::Logit, "melogit", rest)
        }
        Some("xtmelogit") => crate::estimation::mixed_effects::exec_meglm(
            session,
            MeFamily::Logit,
            "xtmelogit",
            rest,
        ),
        Some("meologit") => crate::estimation::mixed_effects::exec_meglm(
            session,
            MeFamily::OLogit,
            "meologit",
            rest,
        ),
        Some("meoprobit") => crate::estimation::mixed_effects::exec_meglm(
            session,
            MeFamily::OProbit,
            "meoprobit",
            rest,
        ),
        Some("metobit") => {
            crate::estimation::mixed_effects::exec_meglm(session, MeFamily::Tobit, "metobit", rest)
        }
        Some("mepoisson") => crate::estimation::mixed_effects::exec_meglm(
            session,
            MeFamily::Poisson,
            "mepoisson",
            rest,
        ),
        Some("menbreg") => {
            crate::estimation::mixed_effects::exec_meglm(session, MeFamily::NbMean, "menbreg", rest)
        }
        Some("xtpcse") => crate::estimation::xt_heavy::exec_xtpcse(session, rest),
        Some("xtgee") => crate::estimation::xt_heavy::exec_xtgee(session, rest),
        Some("xtlogit") => crate::estimation::xt_heavy::exec_xtlogit(session, rest),
        Some("xtprobit") => crate::estimation::xt_heavy::exec_xtprobit(session, rest),
        Some(name @ ("xttobit" | "xtologit")) => {
            crate::estimation::xt_re_panel::exec_xt_re_panel(session, name, rest)
        }
        Some("arima") => crate::estimation::arima::exec_arima(session, rest),
        Some("gmm") => crate::estimation::gmm::exec_gmm(session, rest),
        Some("nl") => crate::estimation::nl::exec_nl(session, rest),
        Some("xtnbreg") => crate::estimation::xt_heavy::exec_xtnbreg(session, rest),
        Some("xtpoisson") => crate::estimation::xt_heavy::exec_xtpoisson(session, rest),
        Some("xtabond") => crate::estimation::xt_heavy::exec_xtabond(session, rest),
        Some("xtregar") => crate::estimation::xt_heavy::exec_xtregar(session, rest),
        Some("xtivreg") => crate::estimation::xt_heavy::exec_xtivreg(session, rest),
        Some("xtgls") => crate::estimation::xtgls::exec_xtgls(session, rest),
        Some("ranktest") => crate::estimation::iv::exec_ranktest(session, rest),
        Some("fracreg") => crate::estimation::fracreg::exec_fracreg(session, rest),
        Some("anova") => crate::estimation::anova::exec_anova(session, rest),
        Some("meta") => crate::estimation::meta::exec_meta(session, rest),
        Some("ivprobit") => crate::estimation::ivprobit::exec_ivprobit(session, rest),
        Some("sem") => crate::estimation::sem::exec_sem(session, rest),
        Some("bsqreg") => crate::estimation::qreg::exec_bsqreg(session, rest),
        Some("irt") => crate::estimation::irt::exec_irt(session, rest),
        _ => Err(SessionError::not_implemented(cmd_lower)),
    }
}
