//! Phase-to-Phase Protocol Cross-Examiner: fingerprints CT.gov protocols and flags translation redlines.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::protocol_forensics::{ForensicsSeverity::*, ProtocolDriftFlagKind::*, *};
use crate::domain::research::{ClinicalTrial, EndpointHardness::*, TrialProtocolDetails};
use crate::engine::math::{clip_chars, has_pipe, pick, starts_pipe};
use crate::engine::trial_analysis::classify_endpoint_hardness;

const BIOMARKERS: &str = "pd-l1:PD-L1|pdl1:PD-L1|her2:HER2|erbb2:HER2|egfr:EGFR|kras:KRAS|g12c:KRAS G12C|g12d:KRAS G12D|alk:ALK|braf:BRAF|brca:BRCA|msi-h:MSI-H|dmmr:dMMR|tmb:TMB|ctdna:ctDNA|trop2:TROP2|trop-2:TROP2|cldn18:CLDN18.2|nectin-4:Nectin-4|bcma:BCMA|cd19:CD19|cd20:CD20|il-4:IL-4|il-13:IL-13|il-17:IL-17|il-23:IL-23|ige:IgE|eosinophil:Eosinophil|hba1c:HbA1c|bmi:BMI|apoe4:APOE4|amyloid:Amyloid|tau:Tau|achr:anti-AChR|musk:anti-MuSK|fcrn:FcRn|uacr:UACR|egfr :eGFR|fev1:FEV1|pasi:PASI|easi:EASI|cdai:CDAI|mayo score:Mayo Score|fibrosis stage:Fibrosis Stage|nas :NAS|f2:Fibrosis F2|f3:Fibrosis F3|fgfr:FGFR|met exon:MET|ret :RET|ros1:ROS1|pik3ca:PIK3CA|esr1:ESR1";
const LAB_MARKERS: &str = "alt|ast|bilirubin|uln|egfr|crcl|creatinine|anc|neutrophil|platelet|hemoglobin|qtcf|lvef|hba1c|bmi|inr|albumin";
const US_EU: &str = "united states|usa|u.s.|u.s.a.|austria|belgium|bulgaria|croatia|cyprus|czech republic|czechia|denmark|estonia|finland|france|germany|greece|hungary|ireland|italy|latvia|lithuania|luxembourg|malta|netherlands|poland|portugal|romania|slovakia|slovenia|spain|sweden|united kingdom|uk|switzerland|norway";

#[must_use]
pub fn is_us_eu_country(country: &str) -> bool {
    let lo = country.trim().to_ascii_lowercase();
    US_EU.split('|').any(|c| c == lo)
}

#[must_use]
pub fn parse_age_years(raw: Option<&str>) -> Option<Decimal> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("N/A") {
        return None;
    }
    let lo = s.to_ascii_lowercase();
    let val: Decimal = lo
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<String>()
        .parse()
        .ok()?;
    Some(if lo.contains("month") {
        (val / dec!(12)).round_dp(2)
    } else if lo.contains("week") {
        (val / dec!(52)).round_dp(2)
    } else if lo.contains("day") {
        (val / dec!(365)).round_dp(2)
    } else {
        val.round_dp(1)
    })
}

#[must_use]
pub fn parse_timeframe_weeks(raw: Option<&str>) -> Option<Decimal> {
    let toks: Vec<_> = raw?
        .trim()
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    let scale = |n: Decimal, u: &str| {
        if u.starts_with("week") || matches!(u, "wk" | "wks") {
            Some(n)
        } else if u.starts_with("month") || matches!(u, "mo" | "mos") {
            Some(n * dec!(4.345))
        } else if u.starts_with("year") || matches!(u, "yr" | "yrs") {
            Some(n * dec!(52))
        } else {
            u.starts_with("day").then_some(n / dec!(7))
        }
    };
    let mut best = None::<Decimal>;
    for (i, t) in toks.iter().enumerate() {
        if let Some(num) = t.parse::<Decimal>().ok().filter(|&n| n > Decimal::ZERO)
            && let Some(w) = toks
                .get(i + 1)
                .and_then(|u| scale(num, u))
                .or_else(|| i.checked_sub(1).and_then(|p| scale(num, &toks[p])))
        {
            best = Some(best.map_or(w, |b| b.max(w)));
        }
    }
    best.map(|w| w.round_dp(1))
}

#[must_use]
pub fn split_eligibility_sections(raw: &str) -> (Vec<String>, Vec<String>) {
    let (mut inc, mut exc, mut in_exc) = (Vec::new(), Vec::new(), false);
    for tr in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let lo = tr.to_ascii_lowercase();
        if tr.len() <= 60 && starts_pipe(&lo, "exclusion|key exclusion|main exclusion") {
            in_exc = true;
            continue;
        }
        if tr.len() <= 60 && starts_pipe(&lo, "inclusion|key inclusion|main inclusion") {
            in_exc = false;
            continue;
        }
        let cl = tr.trim_start_matches(['*', '-', '•', '·', '>', ' ']).trim();
        if cl.len() >= 4 {
            let tgt = if in_exc { &mut exc } else { &mut inc };
            if tgt.len() < 40 {
                tgt.push(clip_chars(cl, 220));
            }
        }
    }
    (inc, exc)
}

fn contains_token(hay: &str, ndl: &str) -> bool {
    let (b, mut s) = (hay.as_bytes(), 0);
    while let Some(rel) = hay[s..].find(ndl) {
        let (idx, end) = (s + rel, s + rel + ndl.len());
        if (idx == 0 || !b[idx - 1].is_ascii_alphanumeric())
            && (end >= b.len() || !b[end].is_ascii_alphanumeric() || ndl.ends_with(' '))
        {
            return true;
        }
        s = idx + 1;
    }
    false
}

fn small_ints(text: &str) -> Vec<u8> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse::<u8>().ok())
        .filter(|&n| n <= 10)
        .collect()
}

fn extract_ecog_max(text: &str) -> Option<u8> {
    text.to_ascii_lowercase()
        .lines()
        .filter_map(|l| l.find("ecog").map(|i| &l[i..l.len().min(i + 90)]))
        .flat_map(|tail| {
            let b = tail.as_bytes();
            (0..b.len())
                .filter(move |&i| {
                    b[i].is_ascii_digit()
                        && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
                        && (i + 1 >= b.len() || !b[i + 1].is_ascii_alphanumeric())
                })
                .filter_map(move |i| {
                    let d = b[i] - b'0';
                    (d <= 4).then_some(d)
                })
        })
        .max()
}

fn extract_prior_lines(inc: &[String], exc: &[String]) -> (Option<u8>, Option<u8>) {
    let (mut min_l, mut max_l) = (None::<u8>, None::<u8>);
    for lo in inc
        .iter()
        .map(|c| c.to_ascii_lowercase())
        .filter(|l| l.contains("prior") && has_pipe(l, "line|regimen|therap|treatment"))
    {
        if has_pipe(&lo, "no prior|treatment-naive|treatment naive") {
            max_l = Some(0);
            continue;
        }
        let nums = small_ints(&lo);
        if (lo.contains("to") || lo.contains('-')) && nums.len() >= 2 {
            let (l, h) = (nums[0].min(nums[1]), nums[0].max(nums[1]));
            (min_l, max_l) = (
                Some(min_l.map_or(l, |m| m.min(l))),
                Some(max_l.map_or(h, |m| m.max(h))),
            );
        } else if has_pipe(&lo, "at least|>=|≥|minimum")
            && let Some(&n) = nums.first()
        {
            min_l = Some(min_l.map_or(n, |m| m.min(n)));
        } else if has_pipe(&lo, "at most|<=|≤|no more than|up to")
            && let Some(&n) = nums.first()
        {
            max_l = Some(max_l.map_or(n, |m| m.max(n)));
        }
    }
    for lo in exc
        .iter()
        .map(|c| c.to_ascii_lowercase())
        .filter(|l| l.contains("prior") && has_pipe(l, "line|regimen"))
    {
        if lo.contains("any prior") {
            max_l = Some(0);
        } else if has_pipe(&lo, "more than|>|greater than")
            && let Some(&n) = small_ints(&lo).first()
        {
            max_l = Some(max_l.map_or(n, |m| m.min(n)));
        }
    }
    (min_l, max_l)
}

fn infer_comparator_type(proto: Option<&TrialProtocolDetails>) -> String {
    let Some(p) = proto else {
        return "unknown".into();
    };
    let has = |pred: fn(&str, &str) -> bool| {
        p.arm_groups.iter().any(|a| {
            pred(
                &a.arm_type.as_deref().unwrap_or("").to_ascii_uppercase(),
                &a.label.to_ascii_lowercase(),
            )
        })
    };
    if has(|t, _| t == "ACTIVE_COMPARATOR") {
        "active_comparator"
    } else if has(|t, l| {
        t == "PLACEBO_COMPARATOR" || t == "SHAM_COMPARATOR" || l.contains("placebo")
    }) {
        "placebo"
    } else if has(|t, _| t == "NO_INTERVENTION") {
        "no_intervention"
    } else if p
        .intervention_model
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("SINGLE_GROUP"))
        || p.arm_groups.len() == 1
    {
        "single_arm"
    } else {
        pick(
            !p.arm_groups.is_empty(),
            "multi_arm_uncontrolled",
            "unknown",
        )
    }
    .into()
}

#[must_use]
pub fn extract_protocol_fingerprint(trial: &ClinicalTrial) -> ProtocolFingerprint {
    let proto = trial.protocol.as_ref();
    let elig = proto
        .and_then(|p| p.eligibility_criteria.as_deref())
        .unwrap_or("");
    let (inc, exc) = split_eligibility_sections(elig);
    let padded = format!(" {} ", elig.to_ascii_lowercase());
    let bms: Vec<_> = BIOMARKERS
        .split('|')
        .filter_map(|p| p.split_once(':'))
        .filter(|&(n, _)| contains_token(&padded, n))
        .map(|(_, c)| c.into())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let labs: Vec<_> = inc
        .iter()
        .chain(&exc)
        .filter(|c| {
            let lo = c.to_ascii_lowercase();
            LAB_MARKERS.split('|').any(|m| contains_token(&lo, m))
                && has_pipe(&lo, "<|>|≤|≥|uln|mg/dl|ml/min|g/dl|mm3|msec|ms")
        })
        .take(10)
        .map(|c| clip_chars(c, 140))
        .collect();

    let fpo = proto.and_then(|p| p.primary_outcomes.first());
    let tf_w = fpo.and_then(|o| {
        parse_timeframe_weeks(o.time_frame.as_deref())
            .or_else(|| parse_timeframe_weeks(Some(&o.measure)))
    });
    let (pmin, pmax) = extract_prior_lines(&inc, &exc);
    let eh = trial.endpoint_hardness_override.unwrap_or_else(|| {
        proto.map_or(Unknown, |p| {
            classify_endpoint_hardness(&p.primary_outcomes, &trial.phase)
        })
    });
    let cc = proto.map_or(0, |p| p.countries.len());
    let us_eu = proto.and_then(|p| {
        p.us_eu_site_share_pct.or_else(|| {
            (!p.countries.is_empty()).then(|| {
                (Decimal::from(p.countries.iter().filter(|c| is_us_eu_country(c)).count() as u64)
                    * dec!(100)
                    / Decimal::from(p.countries.len() as u64))
                .round_dp(1)
            })
        })
    });

    ProtocolFingerprint {
        trial_id: trial.id,
        nct_id: trial.nct_id.clone(),
        phase: trial.phase.clone(),
        enrollment: trial.enrollment,
        inclusion_clauses: inc,
        exclusion_clauses: exc,
        min_age_years: parse_age_years(proto.and_then(|p| p.eligibility_min_age.as_deref())),
        max_age_years: parse_age_years(proto.and_then(|p| p.eligibility_max_age.as_deref())),
        ecog_max: extract_ecog_max(elig),
        prior_lines_min: pmin,
        prior_lines_max: pmax,
        biomarker_tokens: bms,
        lab_thresholds: labs,
        primary_endpoint: fpo.map(|o| o.measure.clone()),
        primary_timeframe_weeks: tf_w,
        endpoint_hardness: eh,
        comparator_type: infer_comparator_type(proto),
        us_eu_site_share_pct: us_eu,
        recruiting_site_count: proto.and_then(|p| p.recruiting_site_count),
        country_count: cc,
        has_dmc: proto.and_then(|p| p.has_dmc),
    }
}

#[must_use]
pub fn cross_examine_protocols(
    early_tr: &ClinicalTrial,
    piv_tr: &ClinicalTrial,
    now: DateTime<Utc>,
) -> ProtocolCrossExamResult {
    let (early, piv) = (
        extract_protocol_fingerprint(early_tr),
        extract_protocol_fingerprint(piv_tr),
    );
    let (mut diffs, mut flags) = (Vec::new(), Vec::new());
    let mut pd = |d: &str, e, p, s: String, sv| {
        diffs.push(ProtocolPredicateDiff {
            dimension: d.into(),
            early_value: e,
            pivotal_value: p,
            shift_label: s,
            severity: sv,
        })
    };
    let mut pf = |k, sv, t: String, d: String| {
        flags.push(ProtocolDriftFlag {
            kind: k,
            severity: sv,
            title: t,
            detail: d,
        })
    };

    let ep_r = |h| match h {
        HardClinical => 4u8,
        ValidatedSurrogate => 3,
        ExploratoryBiomarker => 2,
        SafetyPk => 1,
        Unknown => 0,
    };
    let (er, pr) = (ep_r(early.endpoint_hardness), ep_r(piv.endpoint_hardness));
    let (el, pl) = (
        early.endpoint_hardness.label(),
        piv.endpoint_hardness.label(),
    );
    let (ep0, pp0) = (
        early.primary_endpoint.as_deref().unwrap_or("unspecified"),
        piv.primary_endpoint.as_deref().unwrap_or("unspecified"),
    );
    let ep_sv = if pr > er && er > 0 {
        let sv = pick(
            pr - er >= 2 || piv.endpoint_hardness == HardClinical,
            Critical,
            Warning,
        );
        pf(
            EndpointHardnessJump,
            sv,
            format!("Endpoint hardness jump: {el} -> {pl}"),
            format!(
                "Early trial measured {ep0} ({el}) whereas pivotal requires {pp0} ({pl}). Surrogate-to-clinical translation carries historical attrition."
            ),
        );
        sv
    } else {
        Info
    };
    let ep_ev = format!(
        "{} [{el}]",
        early.primary_endpoint.as_deref().unwrap_or("—")
    );
    let ep_pv = format!("{} [{pl}]", piv.primary_endpoint.as_deref().unwrap_or("—"));
    let ep_sh = if pr > er && er > 0 {
        "Harder endpoint"
    } else {
        pick(pr < er && pr > 0, "Softer endpoint", "Aligned")
    };
    pd("Primary Endpoint", ep_ev, ep_pv, ep_sh.into(), ep_sv);

    let tf_sv = match (early.primary_timeframe_weeks, piv.primary_timeframe_weeks) {
        (Some(ew), Some(pw))
            if ew > Decimal::ZERO && pw / ew >= dec!(1.5) && pw - ew >= dec!(8) =>
        {
            let sv = pick(
                pw / ew >= dec!(2.0) || pw - ew >= dec!(24),
                Critical,
                Warning,
            );
            let (rt, df) = ((pw / ew).round_dp(1), (pw - ew).round_dp(1));
            pf(
                TimeframeExtension,
                sv,
                format!("Primary timeframe extended: {ew}w -> {pw}w"),
                format!(
                    "Pivotal endpoint durability window is {rt:.1}× longer (+{df} weeks) than early readout — verify durability & late-onset toxicity."
                ),
            );
            sv
        }
        _ => Info,
    };
    let fmt_w = |o: Option<Decimal>| o.map_or_else(|| "—".into(), |w| format!("{w} wks"));
    let tf_sh = match (early.primary_timeframe_weeks, piv.primary_timeframe_weeks) {
        (Some(e), Some(p)) if p > e => {
            let d = (p - e).round_dp(1);
            format!("+{d} wks")
        }
        (Some(e), Some(p)) if p < e => {
            let d = (e - p).round_dp(1);
            format!("-{d} wks")
        }
        (Some(_), Some(_)) => "Unchanged".into(),
        _ => "N/A".into(),
    };
    pd(
        "Primary Timeframe",
        fmt_w(early.primary_timeframe_weeks),
        fmt_w(piv.primary_timeframe_weeks),
        tf_sh,
        tf_sv,
    );

    let cr = |c: &str| match c {
        "active_comparator" => 4u8,
        "placebo" => 3,
        "no_intervention" => 2,
        "multi_arm_uncontrolled" => 1,
        _ => 0,
    };
    let (ec, pc) = (cr(&early.comparator_type), cr(&piv.comparator_type));
    let (ect, pct) = (&early.comparator_type, &piv.comparator_type);
    let cp_sv = if pc > ec && ect != "unknown" {
        let sv = pick(
            ect == "single_arm" && matches!(pct.as_str(), "placebo" | "active_comparator"),
            Critical,
            Warning,
        );
        pf(ComparatorUpgrade, sv, format!("Comparator upgrade: {ect} -> {pct}"), "Moving from uncontrolled/softer control to randomized placebo or active comparator increases placebo-response and SoC hurdle risk.".into());
        sv
    } else {
        Info
    };
    let cp_sh = if pc > ec && ect != "unknown" {
        "Stricter control"
    } else {
        pick(ect == pct, "Matched", "Changed")
    };
    pd("Comparator", ect.clone(), pct.clone(), cp_sh.into(), cp_sv);

    let (mut broad, mut narrow) = (Vec::new(), Vec::new());
    if let (Some(e), Some(p)) = (early.ecog_max, piv.ecog_max) {
        if p > e {
            broad.push(format!("ECOG max broadened {e} -> {p}"));
        } else if p < e {
            narrow.push(format!("ECOG max tightened {e} -> {p}"));
        }
    }
    let fmt_ec = |o: Option<u8>| o.map_or_else(|| "—".into(), |e| format!("0–{e}"));
    let ec_sh = match (early.ecog_max, piv.ecog_max) {
        (Some(e), Some(p)) if p > e => "Broadened (sicker patients)",
        (Some(e), Some(p)) if p < e => "Narrowed (fitter patients)",
        (Some(_), Some(_)) => "Matched",
        _ => "N/A",
    };
    pd(
        "ECOG Cap",
        fmt_ec(early.ecog_max),
        fmt_ec(piv.ecog_max),
        ec_sh.into(),
        pick(
            matches!((early.ecog_max, piv.ecog_max), (Some(e), Some(p)) if p > e),
            Warning,
            Info,
        ),
    );

    let mut pl_sv = Info;
    if let (Some(em), Some(pm)) = (early.prior_lines_max, piv.prior_lines_max) {
        if pm > em {
            broad.push(format!("max prior lines {em} -> {pm}"));
            pl_sv = Warning;
        } else if pm < em {
            narrow.push(format!("max prior lines {em} -> {pm}"));
        }
    }
    if let (Some(em), Some(pm)) = (early.prior_lines_min, piv.prior_lines_min) {
        if pm < em {
            broad.push(format!("earlier line entry (min {em} -> {pm})"));
        } else if pm > em {
            narrow.push(format!("later line restriction (min {em} -> {pm})"));
        }
    }
    pd(
        "Prior Lines",
        fmt_lines(early.prior_lines_min, early.prior_lines_max),
        fmt_lines(piv.prior_lines_min, piv.prior_lines_max),
        pick(pl_sv != Info, "Line shift", "Aligned / N/A").into(),
        pl_sv,
    );

    if let (Some(em), Some(pm)) = (early.max_age_years, piv.max_age_years) {
        if pm - em >= dec!(10) {
            broad.push(format!("upper age {em}y -> {pm}y"));
        } else if em - pm >= dec!(10) {
            narrow.push(format!("upper age {em}y -> {pm}y"));
        }
    }
    let age_eq =
        early.min_age_years == piv.min_age_years && early.max_age_years == piv.max_age_years;
    pd(
        "Age Range",
        fmt_age(early.min_age_years, early.max_age_years),
        fmt_age(piv.min_age_years, piv.max_age_years),
        pick(age_eq, "Matched", "Adjusted").into(),
        Info,
    );

    let (ebm, pbm): (BTreeSet<_>, BTreeSet<_>) = (
        early.biomarker_tokens.iter().map(String::as_str).collect(),
        piv.biomarker_tokens.iter().map(String::as_str).collect(),
    );
    let (add_b, drp_b): (Vec<_>, Vec<_>) = (
        pbm.difference(&ebm).copied().collect(),
        ebm.difference(&pbm).copied().collect(),
    );
    let bm_sv = if !drp_b.is_empty() || !add_b.is_empty() {
        let j = |v: &[&str]| pick(v.is_empty(), "none".into(), v.join(", "));
        if !drp_b.is_empty() {
            broad.push(format!("dropped early biomarker gate(s): {}", j(&drp_b)));
        }
        if !add_b.is_empty() {
            narrow.push(format!("added pivotal biomarker enrichment: {}", j(&add_b)));
        }
        let sev = pick(drp_b.is_empty(), Warning, Critical);
        pf(
            BiomarkerEnrichmentShift,
            sev,
            "Biomarker enrichment criteria shifted".into(),
            format!(
                "Added in pivotal: [{}]; Dropped from early: [{}].",
                j(&add_b),
                j(&drp_b)
            ),
        );
        sev
    } else {
        Info
    };
    let fbm = |v: &[String]| pick(v.is_empty(), "All-comers / none".into(), v.join(", "));
    let bm_sh = if !drp_b.is_empty() {
        "Gate relaxed (all-comers)"
    } else {
        pick(!add_b.is_empty(), "Biomarker enriched", "Matched")
    };
    pd(
        "Biomarker Gating",
        fbm(&early.biomarker_tokens),
        fbm(&piv.biomarker_tokens),
        bm_sh.into(),
        bm_sv,
    );

    if !broad.is_empty() {
        let bs = broad.join("; ");
        pf(
            EligibilityBroadening,
            pick(broad.len() >= 2, Critical, Warning),
            "Eligibility broadened in pivotal study".into(),
            format!(
                "Broader pivotal population ({bs}) can dilute effect size observed in a cleaner early cohort."
            ),
        );
    }
    if !narrow.is_empty() {
        let ns = narrow.join("; ");
        pf(
            EligibilityNarrowing,
            Info,
            "Eligibility narrowed / enriched in pivotal study".into(),
            format!(
                "Tighter pivotal selection ({ns}) — confirm subgroup effect wasn't post-hoc overfitted."
            ),
        );
    }

    let geo_sv = match (early.us_eu_site_share_pct, piv.us_eu_site_share_pct) {
        (Some(es), Some(ps)) if es - ps >= dec!(15) => {
            let (sv, df) = (
                pick(es - ps >= dec!(30) || ps < dec!(40), Critical, Warning),
                (es - ps).round_dp(1),
            );
            pf(GeoMixDilution, sv, format!("US/EU site share diluted: {es}% -> {ps}% (-{df} pp)"), "Heavy expansion outside US/EU sites increases standard-of-care heterogeneity, placebo drift, and FDA multi-regional inspection risk.".into());
            sv
        }
        (_, Some(ps)) if piv.country_count >= 10 && ps < dec!(45) => {
            let pc = piv.country_count;
            pf(GeoMixDilution, Warning, format!("Low US/EU site share ({ps}%) across {pc} countries"), "Multi-regional footprint is heavily ex-US/EU; check FDA applicability and background therapy variance.".into());
            Warning
        }
        _ => Info,
    };
    let geo_sh = match (early.us_eu_site_share_pct, piv.us_eu_site_share_pct) {
        (Some(es), Some(ps)) if es - ps >= dec!(15) => {
            let d = (es - ps).round_dp(1);
            format!("-{d} pp US/EU")
        }
        (Some(es), Some(ps)) if ps - es >= dec!(15) => {
            let d = (ps - es).round_dp(1);
            format!("+{d} pp US/EU")
        }
        _ => "Stable".into(),
    };
    pd(
        "US/EU Site Mix",
        fmt_geo(early.us_eu_site_share_pct, early.country_count),
        fmt_geo(piv.us_eu_site_share_pct, piv.country_count),
        geo_sh,
        geo_sv,
    );

    let enr_sv = if let (Some(en), Some(pn)) = (early.enrollment, piv.enrollment)
        && en > 0
        && en < 60
        && pn >= en * 2
    {
        let sv = pick(en < 35 || !add_b.is_empty(), Critical, Warning);
        pf(SmallNOverfittingRisk, sv, format!("Small-N early readout (N={en}) scaling to N={pn}"), "Early signal from <60 patients carries wide confidence intervals and winner's curse when scaling to a large pivotal study.".into());
        sv
    } else {
        Info
    };
    let fmt_n = |o: Option<i64>| o.map_or_else(|| "—".into(), |n| n.to_string());
    let enr_sh = early
        .enrollment
        .filter(|&e| e > 0)
        .zip(piv.enrollment)
        .map_or_else(
            || "N/A".into(),
            |(e, p)| {
                let r = (Decimal::from(p) / Decimal::from(e)).round_dp(1);
                format!("{r:.1}× scale")
            },
        );
    pd(
        "Enrollment (N)",
        fmt_n(early.enrollment),
        fmt_n(piv.enrollment),
        enr_sh,
        enr_sv,
    );

    let fdmc = |v: Option<bool>| {
        match v {
            Some(true) => "Yes",
            Some(false) => "No",
            None => "—",
        }
        .into()
    };
    pd(
        "DMC Oversight",
        fdmc(early.has_dmc),
        fdmc(piv.has_dmc),
        match piv.has_dmc {
            Some(true) => "DMC active",
            Some(false) => "No DMC",
            None => "Unspecified",
        }
        .into(),
        Info,
    );

    let sc = flags
        .iter()
        .map(|f| match f.severity {
            Critical => dec!(25),
            Warning => dec!(12),
            Info => dec!(4),
        })
        .sum::<Decimal>()
        .clamp(Decimal::ZERO, dec!(100))
        .round_dp(1);
    let rt = if sc >= dec!(50) {
        RiskTier::High
    } else {
        pick(sc >= dec!(22), RiskTier::Moderate, RiskTier::Low)
    };
    let (cr, wr) = (
        flags.iter().filter(|f| f.severity == Critical).count(),
        flags.iter().filter(|f| f.severity == Warning).count(),
    );
    let (en_id, pn_id) = (&early.nct_id, &piv.nct_id);
    let summary = if flags.is_empty() {
        format!(
            "{en_id} -> {pn_id}: protocol design closely aligned (translation risk {sc}/100, {rt})."
        )
    } else {
        format!(
            "{en_id} -> {pn_id}: {cr} critical, {wr} warning drift flag(s) (translation risk {sc}/100, {rt})."
        )
    };

    ProtocolCrossExamResult {
        id: None,
        early_trial_id: early_tr.id,
        pivotal_trial_id: piv_tr.id,
        early,
        pivotal: piv,
        translation_risk_score: sc,
        risk_tier: rt,
        predicate_diffs: diffs,
        flags,
        summary,
        created_at: now,
    }
}

fn fmt_lines(min: Option<u8>, max: Option<u8>) -> String {
    match (min, max) {
        (Some(l), Some(h)) if l == h => format!("{l} line(s)"),
        (Some(l), Some(h)) => format!("{l}–{h} lines"),
        (Some(l), None) => format!(">={l} lines"),
        (None, Some(0)) => "0 (naive)".into(),
        (None, Some(h)) => format!("<={h} lines"),
        _ => "—".into(),
    }
}

fn fmt_age(min: Option<Decimal>, max: Option<Decimal>) -> String {
    match (min, max) {
        (Some(l), Some(h)) => format!("{l}–{h}y"),
        (Some(l), None) => format!(">={l}y"),
        (None, Some(h)) => format!("<={h}y"),
        _ => "—".into(),
    }
}

fn fmt_geo(share: Option<Decimal>, countries: usize) -> String {
    match (share, countries) {
        (Some(s), c) if c > 0 => format!("{s}% ({c} ctry)"),
        (Some(s), _) => format!("{s}%"),
        (None, c) if c > 0 => format!("{c} ctry"),
        _ => "—".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_fixtures::{arm, outcome, trial};
    use crate::ids::AssetId;

    fn mk(nct: &str, ph: &str, enr: i64, proto: TrialProtocolDetails) -> ClinicalTrial {
        ClinicalTrial {
            brief_title: format!("Study {nct}"),
            conditions: vec!["NSCLC".into()],
            interventions: vec!["Drug X".into()],
            enrollment: Some(enr),
            protocol: Some(proto),
            ..trial(AssetId::new(), nct, ph, "RECRUITING")
        }
    }

    #[test]
    fn fingerprint_extracts_sections_ecog_biomarkers_and_timeframe() {
        let t = mk("NCT01111111", "Phase 2", 45, TrialProtocolDetails {
            eligibility_min_age: Some("18 Years".into()), eligibility_max_age: Some("75 Years".into()),
            eligibility_criteria: Some("Inclusion Criteria:\n- Histologically confirmed NSCLC with PD-L1 >= 50% and KRAS G12C mutation\n- ECOG performance status 0-1\n- 1 to 2 prior lines of systemic therapy\n- ALT and AST <= 2.5 x ULN\nExclusion Criteria:\n- Brain metastases\n- QTcF > 470 ms".into()),
            primary_outcomes: vec![outcome("Objective Response Rate (ORR) per RECIST 1.1", "Up to 24 weeks")],
            arm_groups: vec![arm("Drug X", "EXPERIMENTAL")], countries: vec!["United States".into(), "Germany".into()],
            us_eu_site_share_pct: Some(dec!(100.0)), has_dmc: Some(false), ..Default::default()
        });
        let fp = extract_protocol_fingerprint(&t);
        assert!(
            fp.min_age_years == Some(dec!(18.0))
                && fp.max_age_years == Some(dec!(75.0))
                && fp.ecog_max == Some(1)
                && fp.prior_lines_min == Some(1)
                && fp.prior_lines_max == Some(2)
                && fp.primary_timeframe_weeks == Some(dec!(24.0))
                && fp.comparator_type == "single_arm"
        );
        assert!(
            fp.biomarker_tokens.contains(&"PD-L1".into())
                && fp.biomarker_tokens.contains(&"KRAS".into())
                && !fp.lab_thresholds.is_empty()
        );
        assert!(fp.inclusion_clauses.len() == 4 && fp.exclusion_clauses.len() == 2);
    }

    #[test]
    fn cross_exam_detects_full_suite_of_phase2_to_phase3_redlines() {
        let early = mk("NCT02000001", "Phase 2", 40, TrialProtocolDetails {
            eligibility_criteria: Some("Inclusion Criteria:\n- PD-L1 >= 50%\n- ECOG 0-1\n- 1 to 2 prior lines\nExclusion Criteria:\n- Active CNS disease".into()),
            primary_outcomes: vec![outcome("Objective Response Rate (ORR)", "24 weeks")], arm_groups: vec![arm("Drug X", "EXPERIMENTAL")],
            countries: vec!["United States".into(), "France".into()], us_eu_site_share_pct: Some(dec!(90.0)), has_dmc: Some(false), ..Default::default()
        });
        let pivotal = mk("NCT03000002", "Phase 3", 450, TrialProtocolDetails {
            eligibility_criteria: Some("Inclusion Criteria:\n- All-comers NSCLC\n- ECOG 0-2\n- 1 to 4 prior lines\nExclusion Criteria:\n- Active CNS disease".into()),
            primary_outcomes: vec![outcome("Overall Survival (OS)", "24 months")],
            arm_groups: vec![arm("Drug X", "EXPERIMENTAL"), arm("Docetaxel", "ACTIVE_COMPARATOR")],
            countries: vec!["United States".into(), "China".into(), "India".into(), "Brazil".into(), "Poland".into()],
            us_eu_site_share_pct: Some(dec!(35.0)), has_dmc: Some(true), ..Default::default()
        });
        let res = cross_examine_protocols(&early, &pivotal, Utc::now());
        assert!(res.risk_tier == RiskTier::High && res.translation_risk_score >= dec!(75));
        let ks: Vec<_> = res.flags.iter().map(|f| f.kind).collect();
        for k in [
            EndpointHardnessJump,
            TimeframeExtension,
            ComparatorUpgrade,
            BiomarkerEnrichmentShift,
            EligibilityBroadening,
            GeoMixDilution,
            SmallNOverfittingRisk,
        ] {
            assert!(ks.contains(&k));
        }
    }
}
