use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{
    ReadoutAnalysisPopulation as AP, ReadoutEndpointType as ET, ReadoutFlagSeverity::*,
    TherapeuticArea as TA, TranslationalPillarKey as TK, *,
};
use crate::domain::conviction::CausalFactorKey;
use crate::domain::research::{ProgramStage as PS, *};
use crate::domain::target_biology::{GeneticValidationTier as GT, *};
use crate::engine::conviction_tree::map_evidence_source_to_factor;
use crate::engine::math::{
    dec_from_f64_dp, has_pipe, has_word_pipe, is_control_arm_name, norm_cdf, norm_inv, pick,
    score_to_grade, student_t_two_sided_p,
};
use crate::engine::trial_analysis::score_trial_design;

fn contains_unnegated(hay: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = hay[start..].find(phrase) {
        let abs = start + pos;
        let pre = hay[..abs].trim_end();
        let neg = ["without", "non-", "not", "non", "no"]
            .into_iter()
            .find(|n| pre.ends_with(n))
            .map(str::len);
        if !neg.is_some_and(|n| {
            let i = pre.len().saturating_sub(n);
            i == 0 || !pre.as_bytes()[i - 1].is_ascii_alphanumeric()
        }) {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn t_crit(alpha: f64, df: f64) -> f64 {
    let tgt = alpha.clamp(1e-12, 0.999999);
    if !df.is_finite() || df >= 500.0 {
        return norm_inv(1.0 - tgt / 2.0);
    }
    let (mut lo, mut hi) = (0.0_f64, norm_inv(1.0 - tgt / 2.0).max(2.0));
    while student_t_two_sided_p(hi, df) > tgt && hi < 1e6 {
        hi *= 2.0;
    }
    for _ in 0..64 {
        let mid = 0.5 * (lo + hi);
        if student_t_two_sided_p(mid, df) > tgt {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn arm_n(a: &ReadoutArmResult) -> Option<i64> {
    a.analyzed_n
        .filter(|&n| n > 0)
        .or_else(|| a.enrolled_n.filter(|&n| n > 0))
}

fn arm_dropout(a: &ReadoutArmResult) -> Option<(Decimal, bool)> {
    let pct = |n: i64, d: i64| {
        (Decimal::from(n) * dec!(100) / Decimal::from(d))
            .clamp(Decimal::ZERO, dec!(100))
            .round_dp(1)
    };
    if let (Some(e), Some(d)) = (a.enrolled_n, a.discontinued_n)
        && e > 0
        && d >= 0
    {
        return Some((pct(d, e), true));
    }
    if let (Some(e), Some(an)) = (a.enrolled_n, a.analyzed_n)
        && e > 0
        && (0..=e).contains(&an)
    {
        return Some((pct(e - an, e), true));
    }
    a.ae_discontinuation_pct
        .filter(|&v| (Decimal::ZERO..=dec!(100)).contains(&v))
        .map(|v| (v.round_dp(1), false))
}

fn is_ctrl(a: &ReadoutArmResult) -> bool {
    a.is_control || is_control_arm_name(&a.arm_name.to_ascii_lowercase())
}

fn arm_prop(a: &ReadoutArmResult) -> Option<f64> {
    if let Some(r) = a
        .response_rate_pct
        .filter(|&r| (Decimal::ZERO..=dec!(100)).contains(&r))
    {
        return r.to_f64().map(|v| v / 100.0);
    }
    if let (Some(rp), Some(n)) = (a.responder_n, arm_n(a))
        && (0..=n).contains(&rp)
    {
        return Some(rp as f64 / n as f64);
    }
    None
}

struct PowRes {
    est: StatisticalPowerEstimate,
    reliable: bool,
    unfav: bool,
}

fn est_power(ro: &TrialReadout, alpha: f64) -> Option<PowRes> {
    let (za, zb) = (norm_inv(1.0 - alpha / 2.0), norm_inv(0.80));
    if ro.arms.len() < 2 {
        return None;
    }
    let ctrl = ro
        .arms
        .iter()
        .find(|a| a.is_control)
        .or_else(|| ro.arms.iter().find(|a| is_ctrl(a)))
        .or_else(|| ro.arms.last())?;
    let tx = ro
        .arms
        .iter()
        .filter(|a| !std::ptr::eq(*a, ctrl))
        .max_by_key(|a| arm_n(a).unwrap_or(0))?;
    let (n1, n2) = (arm_n(tx)?, arm_n(ctrl)?);
    if n1 <= 0 || n2 <= 0 {
        return None;
    }
    let (f1, f2) = (n1 as f64, n2 as f64);
    let mk = |m: &str,
              obs: Decimal,
              pw: Option<Decimal>,
              mde: Option<Decimal>,
              rp: Option<Decimal>,
              note: String| StatisticalPowerEstimate {
        method: m.into(),
        treatment_n: n1,
        control_n: n2,
        observed_effect: obs,
        estimated_power_pct: pw,
        mde_at_80_power: mde,
        recomputed_p_value: rp,
        note,
    };

    match ro.endpoint_type {
        ET::Binary => {
            let (p1, p2) = (arm_prop(tx)?, arm_prop(ctrl)?);
            let (diff, pp) = (p1 - p2, (p1 * f1 + p2 * f2) / (f1 + f2));
            let (se0, se1) = (
                (pp * (1.0 - pp) * (1.0 / f1 + 1.0 / f2)).sqrt(),
                (p1 * (1.0 - p1) / f1 + p2 * (1.0 - p2) / f2).sqrt(),
            );
            let rp = (se0 > 1e-9)
                .then(|| dec_from_f64_dp(2.0 * (1.0 - norm_cdf((diff / se0).abs())), 4))
                .flatten();
            let pw = if se1 > 1e-9 {
                let cr = za * se0;
                dec_from_f64_dp(
                    (norm_cdf((diff.abs() - cr) / se1) + norm_cdf((-diff.abs() - cr) / se1))
                        * 100.0,
                    1,
                )
            } else {
                (diff.abs() > 1e-9).then_some(dec!(100.0))
            };
            let pr = p2.clamp(0.05, 0.95);
            let mde_f = (za + zb) * (pr * (1.0 - pr) * (1.0 / f1 + 1.0 / f2)).sqrt() * 100.0;
            let mde = (mde_f <= 100.0)
                .then(|| dec_from_f64_dp(mde_f, 1))
                .flatten();
            let lib = has_pipe(
                &ro.primary_endpoint_name.to_ascii_lowercase(),
                "mortal|death|relaps|recurren|hospitaliz|exacerbat|adverse|event rate|bleed|fracture|infection|failure|progression|stroke|mace|incidence",
            );
            let note = format!(
                "Two-proportion Z check ({:.1}% vs {:.1}%, N={n1}/{n2}); MDE is absolute percentage-point delta at 80% power.",
                p1 * 100.0,
                p2 * 100.0
            );
            let obs = dec_from_f64_dp(diff * 100.0, 1).unwrap_or(Decimal::ZERO);
            Some(PowRes {
                est: mk("two_proportion_z", obs, pw, mde, rp, note),
                reliable: true,
                unfav: pick(lib, diff > 1e-6, diff < -1e-6),
            })
        }
        ET::Continuous => {
            if n1 < 2 || n2 < 2 {
                return None;
            }
            let (m1, m2, s1, s2) = (
                tx.mean_change?.to_f64()?,
                ctrl.mean_change?.to_f64()?,
                tx.sd?.to_f64()?,
                ctrl.sd?.to_f64()?,
            );
            if !s1.is_finite() || !s2.is_finite() || s1 <= 1e-9 || s2 <= 1e-9 {
                return None;
            }
            let (v1, v2) = (s1 * s1 / f1, s2 * s2 / f2);
            let se = (v1 + v2).sqrt();
            if se <= 1e-9 {
                return None;
            }
            let dd = (v1 * v1) / (f1 - 1.0) + (v2 * v2) / (f2 - 1.0);
            let df = if dd > 1e-18 {
                ((v1 + v2).powi(2) / dd).max(1.0)
            } else {
                (f1 + f2 - 2.0).max(1.0)
            };
            let (diff, tc) = (m1 - m2, t_crit(alpha, df));
            let to = (diff / se).abs();
            let pw = norm_cdf(to - tc) + norm_cdf(-to - tc);
            let note = format!(
                "Welch two-sample t-test (Δ={diff:.2}, SE={se:.2}, df={df:.1}, N={n1}/{n2}); MDE is detectable mean difference at 80% power."
            );
            let est = mk(
                "two_sample_welch",
                dec_from_f64_dp(diff, 2).unwrap_or(Decimal::ZERO),
                dec_from_f64_dp(pw * 100.0, 1),
                dec_from_f64_dp((tc + zb) * se, 2),
                dec_from_f64_dp(student_t_two_sided_p(to, df), 4),
                note,
            );
            Some(PowRes {
                est,
                reliable: true,
                unfav: false,
            })
        }
        ET::TimeToEvent => {
            let hr = ro
                .hazard_ratio?
                .to_f64()
                .filter(|&h| h > 0.0 && h.is_finite())?;
            let al = f1 / (f1 + f2);
            let exp_ev = tx.responder_n.zip(ctrl.responder_n).and_then(|(e1, e2)| {
                (e1 >= 0 && e2 >= 0 && e1 <= n1 && e2 <= n2)
                    .then_some(e1 as f64 + e2 as f64)
                    .filter(|&s| s >= 10.0)
            });
            let ci_inf = ro.ci_lower.zip(ro.ci_upper).and_then(|(l, h)| {
                let (lf, hf) = (l.to_f64()?, h.to_f64()?);
                (lf > 0.0 && hf > lf && lf.is_finite() && hf.is_finite())
                    .then(|| (hf.ln() - lf.ln()) / (2.0 * za))
                    .filter(|&se| se > 1e-6)
                    .map(|se| 1.0 / se)
            });
            let (info, rel, bn) = if let Some(ev) = exp_ev {
                (
                    (ev * al * (1.0 - al)).sqrt(),
                    true,
                    format!("{} reported events", ev.round() as i64),
                )
            } else if let Some(ic) = ci_inf {
                (
                    ic,
                    true,
                    format!(
                        "CI-derived SE (~{} implied events)",
                        (ic * ic / (al * (1.0 - al))).round() as i64
                    ),
                )
            } else {
                let est = ((f1 + f2) * 0.55).round();
                if est < 10.0 {
                    return None;
                }
                (
                    (est * al * (1.0 - al)).sqrt(),
                    false,
                    format!("~{} assumed events @55% maturity", est as i64),
                )
            };
            if info <= 1e-9 {
                return None;
            }
            let zo = hr.ln().abs() * info;
            let (pw, mde) = (
                dec_from_f64_dp((norm_cdf(zo - za) + norm_cdf(-zo - za)) * 100.0, 1),
                dec_from_f64_dp((-((za + zb) / info)).exp(), 2),
            );
            let note = format!(
                "Schoenfeld log-rank check (HR={hr:.2}, {bn}, N={n1}/{n2}); MDE is weakest protective HR ≤ value detectable at 80% power."
            );
            let est = mk(
                "schoenfeld_logrank",
                dec_from_f64_dp(hr, 2).unwrap_or(Decimal::ZERO),
                pw,
                mde,
                dec_from_f64_dp(2.0 * (1.0 - norm_cdf(zo)), 4),
                note,
            );
            Some(PowRes {
                est,
                reliable: rel,
                unfav: hr > 1.0,
            })
        }
        ET::Other => None,
    }
}

pub fn audit_trial_readout(ro: &TrialReadout) -> ReadoutAuditReport {
    let mut flags = Vec::new();
    let mut pf = |c: &str, s, t: String, d: &str| {
        flags.push(ReadoutAuditFlag {
            code: c.into(),
            severity: s,
            title: t,
            detail: d.into(),
        })
    };
    let ad = ro
        .alpha_threshold
        .filter(|&a| a > Decimal::ZERO && a < Decimal::ONE)
        .unwrap_or(dec!(0.05));
    let vp = match ro.p_value {
        Some(p) if (Decimal::ZERO..=Decimal::ONE).contains(&p) => Some(p),
        Some(p) => {
            pf(
                "INVALID_P_VALUE",
                Warning,
                format!("Out-of-range p-value ({p})"),
                "p-value must lie within [0, 1]; ignored for significance auditing.",
            );
            None
        }
        None => None,
    };
    let pc = est_power(ro, ad.to_f64().unwrap_or(0.05));
    let power_estimate = pc.as_ref().map(|c| c.est.clone());

    let (mut max_dp, mut tx_a, mut c_a, mut tx_ae, mut c_ae) = (
        None::<Decimal>,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    for a in &ro.arms {
        if let Some((dp, all)) = arm_dropout(a) {
            max_dp = Some(max_dp.map_or(dp, |c| c.max(dp)));
            match (all, is_ctrl(a)) {
                (true, true) => c_a.push(dp),
                (true, false) => tx_a.push(dp),
                (false, true) => c_ae.push(dp),
                (false, false) => tx_ae.push(dp),
            }
        }
    }
    let gap = |t: &[Decimal], c: &[Decimal]| {
        Some(
            (*t.iter().max()? - *c.iter().min()?)
                .abs()
                .max((*c.iter().max()? - *t.iter().min()?).abs())
                .round_dp(1),
        )
    };
    let imb = gap(&tx_a, &c_a).or_else(|| gap(&tx_ae, &c_ae));
    if let Some(i) = imb {
        if i >= dec!(15) {
            pf(
                "DROPOUT_IMBALANCE_SEVERE",
                Critical,
                format!("Severe dropout imbalance ({i}pp)"),
                "Treatment and control discontinuation rates diverge by ≥15pp, creating severe informative-censoring / attrition bias risk.",
            );
        } else if i >= dec!(8) {
            pf(
                "DROPOUT_IMBALANCE",
                Warning,
                format!("Differential arm dropout ({i}pp)"),
                "Discontinuation gap ≥8pp between active and control arms; verify sensitivity/tipping-point imputation analyses.",
            );
        }
    }
    if let Some(m) = max_dp.filter(|&d| d >= dec!(25)) {
        pf(
            "HIGH_ATTRITION",
            Warning,
            format!("High study attrition ({m}%)"),
            "At least one arm lost ≥25% of enrolled patients prior to analysis; efficacy estimate is sensitive to missing-data handling.",
        );
    }

    let tte_u = ro.endpoint_type == ET::TimeToEvent
        && ro.hazard_ratio.is_some_and(|h| h > Decimal::ONE)
        && ro.primary_endpoint_met != Some(true);
    let bin_u = ro.endpoint_type == ET::Binary
        && pc.as_ref().is_some_and(|c| c.unfav)
        && ro.primary_endpoint_met != Some(true);
    let unfav = tte_u || bin_u;
    if unfav {
        let hr = ro.hazard_ratio.unwrap_or(Decimal::ONE);
        let d = pick(tte_u, format!("Reported hazard ratio HR={hr} > 1.0 indicates worse outcome on treatment than control."), "Observed treatment response rate is lower than control on a higher-is-better endpoint.".into());
        pf(
            "UNFAVORABLE_EFFECT_DIRECTION",
            Critical,
            "Effect direction favors control arm".into(),
            &d,
        );
    }

    let p_missed = ro.primary_endpoint_met == Some(false) || vp.is_some_and(|p| p >= ad) || unfav;
    let hd = format!(
        "{} {}",
        ro.title.to_ascii_lowercase(),
        ro.effect_size_label.to_ascii_lowercase()
    );
    let nt = ro.raw_notes.to_ascii_lowercase();
    let has_ph = |txt: &str, list: &str| list.split('|').any(|p| contains_unnegated(txt, p));
    let clean_itt = ro.analysis_population == AP::Itt
        && ro.multiplicity_adjusted
        && !ro.p_value_is_nominal
        && !p_missed;

    let ph_list = "post-hoc|post hoc|exploratory subgroup|responder subgroup";
    let (ph_h, ph_n) = (has_ph(&hd, ph_list), has_ph(&nt, ph_list));
    if ro.analysis_population == AP::PostHocSubgroup || ph_h || (ph_n && !clean_itt) {
        pf(
            "POST_HOC_SUBGROUP",
            Critical,
            "Post-hoc subgroup emphasis".into(),
            "Efficacy is reported on or leans on a post-hoc / exploratory subgroup rather than the pre-specified ITT population — high false-positive / data-dredging risk.",
        );
    } else if ph_n {
        pf(
            "NOTES_SUBGROUP_MENTION",
            Warning,
            "Notes mention exploratory/post-hoc subgroup".into(),
            "Raw notes reference a post-hoc/exploratory subgroup; primary endpoint is logged as multiplicity-adjusted ITT, so verify subgroup claims separately.",
        );
    } else if ro.analysis_population == AP::PerProtocol {
        pf(
            "PER_PROTOCOL_ANALYSIS",
            Warning,
            "Per-protocol analysis population".into(),
            "Per-protocol exclusions can inflate apparent treatment effect compared to Intent-to-Treat (ITT).",
        );
    } else if ro.analysis_population == AP::Mitt {
        pf(
            "MITT_POPULATION",
            Info,
            "Modified ITT (mITT) population".into(),
            "Confirm mITT exclusion criteria were pre-specified and balanced across arms.",
        );
    }

    let nom_list = "nominal p|unadjusted p|nominally significant";
    let (nm_h, nm_n) = (has_ph(&hd, nom_list), has_ph(&nt, nom_list));
    if ro.p_value_is_nominal || nm_h || (nm_n && !clean_itt) {
        pf(
            "NOMINAL_P_VALUE",
            Critical,
            "Nominal / unadjusted p-value".into(),
            "Reported p-value is nominal without Type-I error / multiplicity control (e.g., after hierarchical gatekeeping failure or unadjusted multiple endpoints).",
        );
    } else if nm_n {
        pf(
            "NOTES_NOMINAL_MENTION",
            Warning,
            "Notes mention nominal/unadjusted p-value".into(),
            "Raw notes mention a nominal p-value (often on a secondary endpoint); confirm the primary endpoint met pre-specified alpha.",
        );
    }
    if ro.is_interim && !ro.multiplicity_adjusted {
        pf(
            "INTERIM_UNADJUSTED",
            Warning,
            "Unadjusted interim look".into(),
            "Interim readout without documented alpha-spending / group-sequential adjustment risks inflating false-positive rate.",
        );
    }
    if p_missed && !unfav {
        let d = vp.map_or_else(
            || "Primary endpoint was marked not met.".into(),
            |p| {
                format!(
                    "Reported p={p} fails to cross alpha={ad} (or primary endpoint marked missed)."
                )
            },
        );
        pf(
            "PRIMARY_ENDPOINT_MISSED",
            Critical,
            "Primary endpoint did not meet significance".into(),
            &d,
        );
    }
    if has_pipe(
        &format!("{hd} {nt}"),
        "numerical trend|favorable trend|directional benefit|trending toward",
    ) {
        pf(
            "PR_TREND_LANGUAGE",
            pick(p_missed, Critical, Warning),
            "PR spin language ('trend' / 'directional')".into(),
            "Notes reference non-significant trend language; treat claims skeptically unless confirmed by pre-specified statistical significance.",
        );
    }

    let pos_claim = vp.is_some_and(|p| p < ad) || ro.primary_endpoint_met == Some(true);
    if let (Some(lo), Some(hi)) = (ro.ci_lower, ro.ci_upper) {
        if lo > hi || (ro.endpoint_type == ET::TimeToEvent && lo <= Decimal::ZERO) {
            pf(
                "INVALID_CONFIDENCE_INTERVAL",
                Warning,
                format!("Invalid confidence interval [{lo}, {hi}]"),
                "Confidence interval bounds are inverted or non-positive for a hazard ratio.",
            );
        } else if ro.endpoint_type == ET::TimeToEvent {
            if lo <= Decimal::ONE && hi >= Decimal::ONE && pos_claim {
                let d = format!(
                    "Reported CI [{lo}, {hi}] includes HR=1.0 despite positive claim (alpha={ad}); verify one-sided vs two-sided alpha or stratification."
                );
                pf(
                    "CI_CROSSES_NULL",
                    Warning,
                    "95% CI crosses null (1.0)".into(),
                    &d,
                );
            }
            if lo.checked_mul(dec!(3.0)).is_none_or(|t| hi >= t) {
                let d = format!(
                    "CI [{lo}, {hi}] spans ≥3× width, indicating low event maturity and high uncertainty around true effect size."
                );
                pf(
                    "WIDE_CONFIDENCE_INTERVAL",
                    Warning,
                    "Very wide HR confidence interval".into(),
                    &d,
                );
            }
        } else if matches!(ro.endpoint_type, ET::Binary | ET::Continuous)
            && lo <= Decimal::ZERO
            && hi >= Decimal::ZERO
            && pos_claim
        {
            pf(
                "CI_CROSSES_NULL",
                Warning,
                "Confidence interval crosses zero".into(),
                &format!("Reported CI [{lo}, {hi}] crosses 0 despite positive claim (alpha={ad})."),
            );
        }
    }

    let sparse = if ro.arms.is_empty() && (vp.is_some() || ro.primary_endpoint_met.is_some()) {
        pf(
            "MISSING_ARM_DATA",
            Warning,
            "No arm-level data reported".into(),
            "Without per-arm sample sizes, outcomes, and discontinuations, power, attrition, and p-value consistency cannot be independently audited.",
        );
        true
    } else if ro.arms.len() == 1 {
        pf(
            "SINGLE_ARM_UNCONTROLLED",
            Warning,
            "Single-arm uncontrolled readout".into(),
            "Readout lacks a randomized comparator arm; efficacy relies on historical cross-trial comparisons.",
        );
        true
    } else {
        false
    };

    if let Some(ref c) = pc {
        let pe = &c.est;
        let (tn, cn) = (pe.treatment_n, pe.control_n);
        if tn < 20 || cn < 20 {
            pf(
                "SMALL_SAMPLE_SIZE",
                Warning,
                format!("Small per-arm sample size (N={tn}/{cn})"),
                "Very small arms (<20/arm) exhibit high variance and winner's-curse inflation in subsequent pivotal studies.",
            );
        }
        let up = match ro.endpoint_type {
            ET::Binary => pe.mde_at_80_power.is_none_or(|m| m > dec!(25.0)),
            ET::TimeToEvent => pe.mde_at_80_power.is_some_and(|m| m < dec!(0.55)),
            _ => false,
        };
        if up && !p_missed {
            let desc = match (ro.endpoint_type, pe.mde_at_80_power) {
                (ET::Binary, Some(m)) => format!("MDE @80% = {m}pp (>25pp)"),
                (ET::Binary, None) => "MDE @80% > 100pp".into(),
                (ET::TimeToEvent, Some(m)) => format!("MDE @80% = HR {m} (<0.55)"),
                _ => "wide MDE".into(),
            };
            pf(
                "UNDERPOWERED_DESIGN",
                Warning,
                format!("Underpowered trial design ({desc})"),
                "Sample size / event count only achieves 80% power for an unusually large effect size; positive findings carry elevated winner's-curse risk.",
            );
        }
        if c.reliable
            && let (Some(rp), Some(rcp)) = (vp, pe.recomputed_p_value)
            && rp < ad
            && rcp > dec!(0.10)
        {
            pf(
                "P_VALUE_DISCREPANCY",
                Warning,
                format!("Reported p={rp} vs unadjusted arm check p={rcp}"),
                "Simple two-arm recomputation diverges from reported p-value; confirm covariate adjustment, stratification, or one-sided testing.",
            );
        }
    }

    flags.sort_by_key(|f| {
        (
            match f.severity {
                Critical => 0u8,
                Warning => 1,
                Info => 2,
            },
            f.code.clone(),
        )
    });
    let mut score = dec!(100)
        - flags
            .iter()
            .map(|f| match f.severity {
                Critical => dec!(22),
                Warning => dec!(10),
                Info => dec!(3),
            })
            .sum::<Decimal>();
    if ro.arms.is_empty() && vp.is_none() && ro.primary_endpoint_met.is_none() {
        score = score.min(dec!(55));
    } else if sparse {
        score = score.min(dec!(70));
    }
    score = score.clamp(Decimal::ZERO, dec!(100));

    let nom_ph = flags
        .iter()
        .any(|f| f.code == "NOMINAL_P_VALUE" || f.code == "POST_HOC_SUBGROUP");
    let verdict = if p_missed {
        "Failed / Negative"
    } else if nom_ph {
        "Nominal / Unadjusted"
    } else if vp.is_none() && ro.primary_endpoint_met.is_none() && ro.arms.is_empty() {
        "Incomplete Data"
    } else if !sparse && score >= dec!(75) && pos_claim {
        "Statistically Robust"
    } else {
        pick(
            sparse && pos_claim,
            "Positive (Unverified / Single-Arm)",
            "Borderline / Cautious",
        )
    }
    .into();
    ReadoutAuditReport {
        credibility_score: score,
        grade: score_to_grade(score),
        statistical_verdict: verdict,
        max_dropout_pct: max_dp,
        dropout_imbalance_pp: imb,
        power_estimate,
        flags,
    }
}

fn gen_rank(t: GeneticValidationTier) -> u8 {
    match t {
        GT::Strong => 4,
        GT::Moderate => 3,
        GT::Weak => 2,
        GT::None => 1,
    }
}

pub fn score_translational_assessment(
    ass: Option<&TranslationalAssessment>,
    targets: &[TargetBiologySummary],
    labels: &[FdaDrugLabel],
) -> TranslationalScoreSummary {
    let gs =
        |f: fn(&TranslationalAssessment) -> Option<u8>| ass.and_then(|a| f(a).map(|s| s.min(5)));
    let ns =
        |f: fn(&TranslationalAssessment) -> &String| ass.map(|a| f(a).clone()).unwrap_or_default();
    let (sp, pk, bm, mgen, sf) = (
        gs(|a| a.species_homology_score),
        gs(|a| a.pk_pd_engagement_score),
        gs(|a| a.biomarker_bridge_score),
        gs(|a| a.human_genetics_score),
        gs(|a| a.safety_margin_score),
    );
    let ex_gn = ns(|a| &a.human_genetics_notes).trim().to_string();
    let (gen_s, gen_a, gen_n) = match mgen {
        Some(s) => (Some(s), false, ex_gn),
        None => match targets.iter().max_by_key(|s| {
            (
                gen_rank(s.genetic_validation_tier),
                s.genetic_validation_score,
            )
        }) {
            Some(best) => {
                let s = match best.genetic_validation_tier {
                    GT::Strong => 5,
                    GT::Moderate => 3,
                    GT::Weak => 2,
                    GT::None => 1,
                };
                let (gt, gs2) = (best.genetic_validation_tier, best.genetic_validation_score);
                let sc_s = gs2.map_or_else(String::new, |v| format!(", score {v}"));
                let hint =
                    format!("Auto-suggested from Open Targets ({gt:?} genetic validation{sc_s}).");
                (
                    Some(s),
                    true,
                    if ex_gn.is_empty() {
                        hint
                    } else {
                        format!("{ex_gn} ({hint})")
                    },
                )
            }
            None => (None, false, ex_gn),
        },
    };
    let pillars: Vec<_> = [
        (
            TK::SpeciesHomology,
            "Species Homology & Model Fidelity",
            20,
            sp,
            false,
            ns(|a| &a.species_homology_notes),
        ),
        (
            TK::PkPdEngagement,
            "PK/PD & Target Engagement",
            25,
            pk,
            false,
            ns(|a| &a.pk_pd_engagement_notes),
        ),
        (
            TK::BiomarkerBridge,
            "Translational Biomarker Bridge",
            20,
            bm,
            false,
            ns(|a| &a.biomarker_bridge_notes),
        ),
        (
            TK::HumanGenetics,
            "Human Genetic Concordance",
            20,
            gen_s,
            gen_a,
            gen_n,
        ),
        (
            TK::SafetyMargin,
            "Safety Margin & Therapeutic Index",
            15,
            sf,
            false,
            ns(|a| &a.safety_margin_notes),
        ),
    ]
    .into_iter()
    .map(|(key, lbl, w, sc, auto, notes)| TranslationalPillarDetail {
        key,
        label: lbl.into(),
        score: sc,
        max_score: 5,
        weight_pct: w,
        is_auto_suggested: auto,
        notes,
    })
    .collect();

    let (mut e, mut p_sum, mut ap, mut mp) = (Decimal::ZERO, Decimal::ZERO, 0usize, 0usize);
    for p in &pillars {
        if let Some(s) = p.score {
            ap += 1;
            mp += usize::from(!p.is_auto_suggested);
            let w = Decimal::from(p.weight_pct);
            e += Decimal::from(s) * w;
            p_sum += Decimal::from(p.max_score) * w;
        }
    }
    let (tot, gr) = if mp > 0 && p_sum > Decimal::ZERO {
        let pct = (e * dec!(100) / p_sum).round_dp(1);
        (Some(pct), (ap >= 2).then(|| score_to_grade(pct)))
    } else {
        (None, None)
    };

    let mut flags = Vec::new();
    if (1..3).contains(&ap) {
        flags.push(format!("Incomplete matrix: only {ap}/5 pillars assessed"));
    }
    if pk.is_some_and(|s| s <= 2) {
        flags.push("Weak PK/PD target engagement (≤2/5) — dose selection risk".into());
    }
    if sf.is_some_and(|s| s <= 2) {
        flags.push("Narrow preclinical safety margin (≤2/5) — tox attrition risk".into());
    }
    if gen_s.is_some_and(|s| s <= 1) {
        flags.push("No/minimal human genetic concordance (≤1/5)".into());
    }
    if labels.iter().any(|l| l.has_boxed_warning) {
        flags.push("FDA class boxed warning present on comparator label(s)".into());
    }
    TranslationalScoreSummary {
        total_score: tot,
        grade: gr,
        assessed_pillars: ap,
        pillars,
        flags,
    }
}

pub fn infer_therapeutic_area(indication: &str) -> TherapeuticArea {
    const RULES: &[(&str, &str, TherapeuticArea)] = &[
        (
            "cancer|tumor|tumour|oncolog|carcinoma|melanoma|sarcoma|glioblastoma|blastoma|glioma|mesothelioma|myeloma|leukemia|leukaemia|lymphoma|solid tumor|solid tumour",
            "nsclc|sclc",
            TA::Oncology,
        ),
        (
            "alzheimer|parkinson|neuro|epilep|depress|schizophren|bipolar|migraine|multiple sclerosis|ataxia",
            "cns|als",
            TA::NeurologyCns,
        ),
        (
            "autoimmune|lupus|psoriasis|arthritis|crohn|colitis|asthma|atopic|dermatitis|immun|inflam|myasthenia|hidradenitis",
            "sle|ibd",
            TA::Immunology,
        ),
        (
            "rare|orphan|duchenne|huntington|cystic fibrosis|fabry|gaucher|pompe|hemophilia|sickle|angelman|rett|amyloidosis",
            "dmd|sma",
            TA::RareDisease,
        ),
        (
            "cardio|heart|hypertension|obesity|diabetes|steatohepatitis|metabolic|lipid|cholesterol|dyslipidemia|atheroscler",
            "mash|nash",
            TA::Cardiometabolic,
        ),
        (
            "viral|virus|hepatitis|influenza|covid|antibiotic|bacterial|vaccine|infectious|malaria",
            "hiv|hbv|hcv|rsv",
            TA::InfectiousDisease,
        ),
        (
            "macular|retinal|glaucoma|uveitis|ophthalm|dry eye|diabetic retinopathy",
            "amd",
            TA::Ophthalmology,
        ),
        (
            "anemia|anaemia|thrombocyt|myelodysplastic|hematol|polycythemia|thalassemia",
            "mds",
            TA::Hematology,
        ),
    ];
    let s = indication.to_ascii_lowercase();
    RULES
        .iter()
        .find(|&&(sub, w, _)| has_pipe(&s, sub) || has_word_pipe(&s, w))
        .map_or(TA::Other, |x| x.2)
}

pub fn historical_pos_base_rate(ta: TherapeuticArea, stage: ProgramStage) -> Decimal {
    let idx = match stage {
        PS::Preclinical => 0,
        PS::Phase1 => 1,
        PS::Phase1_2 => 2,
        PS::Phase2 => 3,
        PS::Phase2_3 => 4,
        PS::Phase3 => 5,
        PS::Filed => 6,
        PS::Approved => return dec!(100),
        PS::Discontinued => return dec!(0),
    };
    let row: [i64; 7] = match ta {
        TA::Oncology => [35, 55, 85, 120, 220, 360, 820],
        TA::NeurologyCns => [40, 65, 100, 150, 280, 450, 830],
        TA::Immunology => [60, 110, 165, 240, 400, 580, 870],
        TA::RareDisease => [90, 170, 240, 320, 480, 650, 890],
        TA::Cardiometabolic => [55, 100, 150, 220, 370, 550, 860],
        TA::InfectiousDisease => [80, 150, 210, 290, 460, 640, 890],
        TA::Ophthalmology => [70, 120, 180, 260, 420, 580, 870],
        TA::Hematology => [70, 140, 200, 280, 440, 620, 880],
        TA::Other => [60, 100, 150, 210, 360, 540, 860],
    };
    Decimal::new(row[idx], 1)
}

fn prob_to_logit(p: f64) -> f64 {
    let c = p.clamp(0.01, 0.99);
    (c / (1.0 - c)).ln()
}
fn logit_to_prob_pct(l: f64) -> f64 {
    (100.0 / (1.0 + (-l).exp())).clamp(1.0, 99.0)
}

pub fn calibrate_program_pos(
    prog: &DrugProgram,
    trials: &[ClinicalTrial],
    ros: &[(&TrialReadout, &ReadoutAuditReport)],
    ts: &[TargetBiologySummary],
    lit: &[PreclinicalRigorSummary],
    tr: Option<&TranslationalScoreSummary>,
    labels: &[FdaDrugLabel],
) -> PosCalibration {
    calibrate_program_pos_with_factors(prog, trials, ros, ts, lit, tr, labels).0
}

pub fn calibrate_program_pos_with_factors(
    prog: &DrugProgram,
    trials: &[ClinicalTrial],
    ros: &[(&TrialReadout, &ReadoutAuditReport)],
    targets: &[TargetBiologySummary],
    lit: &[PreclinicalRigorSummary],
    tr: Option<&TranslationalScoreSummary>,
    labels: &[FdaDrugLabel],
) -> (PosCalibration, Vec<(CausalFactorKey, Decimal)>) {
    let (ta, inf) = prog.therapeutic_area.map_or_else(
        || (infer_therapeutic_area(&prog.indication), true),
        |e| (e, false),
    );
    let base = historical_pos_base_rate(ta, prog.stage);
    if matches!(prog.stage, PS::Approved | PS::Discontinued) {
        return (
            PosCalibration {
                therapeutic_area: ta,
                therapeutic_area_inferred: inf,
                stage: prog.stage,
                base_rate_pct: base,
                evidence_pos_pct: base,
                manual_pos_pct: prog.probability_of_success,
                delta_vs_manual_pp: prog.probability_of_success.map(|m| (base - m).round_dp(1)),
                confidence: "High".into(),
                evidence_streams_count: 0,
                adjustments: Vec::new(),
            },
            Vec::new(),
        );
    }

    let (mut steps, mut streams): (Vec<(&'static str, &'static str, f64, String)>, usize) =
        (Vec::new(), 0);
    let t_scores: Vec<_> = trials
        .iter()
        .filter(|t| !t.overall_status.eq_ignore_ascii_case("WITHDRAWN"))
        .filter_map(score_trial_design)
        .collect();
    let halted = trials.iter().any(|t| {
        matches!(
            t.overall_status.to_ascii_uppercase().as_str(),
            "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
        )
    });
    if !t_scores.is_empty() || halted {
        streams += 1;
        if let Some(b) = t_scores.iter().max_by_key(|s| s.total) {
            let (dl, d) = if b.total >= dec!(80) {
                (0.25, "supports clean readout")
            } else if b.total >= dec!(65) {
                (0.10, "is solid")
            } else if b.total < dec!(35) {
                (-0.40, "carries major design bias risk")
            } else if b.total < dec!(50) {
                (-0.20, "has notable design limitations")
            } else {
                (0.0, "")
            };
            let (bg, bt) = (&b.grade, b.total);
            if dl != 0.0 {
                steps.push((
                    "trial_rigor",
                    "Trial Design Rigor (7A)",
                    dl,
                    format!("Lead trial rigor Grade {bg} ({bt}/100) {d}."),
                ));
            }
        }
        if halted {
            steps.push((
                "trial_halt",
                "Halted / Terminated Trial (7A)",
                -0.50,
                "Program has a terminated, suspended, or withdrawn clinical trial.".into(),
            ));
        }
    }
    if !targets.is_empty() {
        streams += 1;
        match targets.iter().map(|s| s.genetic_validation_tier).max_by_key(|&t| gen_rank(t)).unwrap_or(GT::None) {
            GT::Strong => steps.push(("target_genetics", "Human Genetic Validation (7B)", 0.45, "Strong human genetic validation (Open Targets) historically ~1.6–2× lifts clinical PoS.".into())),
            GT::Moderate => steps.push(("target_genetics", "Human Genetic Validation (7B)", 0.20, "Moderate human genetic support (Open Targets) provides modest PoS tailwind.".into())),
            GT::None => steps.push(("target_genetics", "Human Genetic Validation (7B)", -0.12, "No human genetic disease link found on Open Targets for linked target(s).".into())),
            GT::Weak => {}
        }
        let mc = targets
            .iter()
            .map(|s| s.critical_organ_risks.len())
            .max()
            .unwrap_or(0);
        if mc >= 2 {
            steps.push((
                "target_safety",
                "Target Organ Safety Risks (7B)",
                -0.15,
                format!("Linked target carries {mc} critical organ safety/expression liabilities."),
            ));
        }
    }
    if !lit.is_empty() {
        streams += 1;
        let ln = lit.len();
        let avg =
            (lit.iter().map(|r| r.score).sum::<Decimal>() / Decimal::from(ln as i64)).round_dp(1);
        if avg >= dec!(75) {
            steps.push((
                "preclinical_rigor",
                "Preclinical Literature Rigor (7B)",
                0.15,
                format!("Average preclinical rigor score {avg}/100 across {ln} paper(s)."),
            ));
        } else if avg < dec!(45) {
            steps.push((
                "preclinical_rigor",
                "Preclinical Literature Rigor (7B)",
                -0.20,
                format!(
                    "Low average preclinical rigor score ({avg}/100) raises reproducibility risk."
                ),
            ));
        }
    }
    let scored_r: Vec<_> = ros
        .iter()
        .filter(|(_, a)| a.statistical_verdict != "Incomplete Data")
        .collect();
    if let Some((lr, la)) = scored_r
        .iter()
        .copied()
        .max_by_key(|(r, _)| (r.readout_date, r.created_at))
    {
        streams += 1;
        let (tt, gr, cs) = (&lr.title, &la.grade, la.credibility_score);
        let (dl, n) = match la.statistical_verdict.as_str() {
            "Statistically Robust" => (
                0.55,
                format!("Readout '{tt}' passed statistical audit (Grade {gr}, {cs}/100)."),
            ),
            "Positive (Unverified / Single-Arm)" => (
                0.15,
                format!(
                    "Readout '{tt}' reported positive outcome but lacks randomized/complete arm data (Grade {gr}, {cs}/100)."
                ),
            ),
            "Failed / Negative" => (
                -0.90,
                format!("Readout '{tt}' missed primary endpoint or showed unfavorable direction."),
            ),
            "Nominal / Unadjusted" => (
                -0.45,
                format!(
                    "Readout '{tt}' relies on nominal p-value or post-hoc subgroup (Grade {gr})."
                ),
            ),
            "Borderline / Cautious" => (
                -0.12,
                format!("Readout '{tt}' flagged statistical caveats (Grade {gr}, {cs}/100)."),
            ),
            _ => (0.0, String::new()),
        };
        if dl != 0.0 {
            steps.push(("readout_audit", "Statistical Readout Audit (7C)", dl, n));
        }
        if la.statistical_verdict != "Failed / Negative"
            && scored_r
                .iter()
                .any(|(r, a)| r.id != lr.id && a.statistical_verdict == "Failed / Negative")
        {
            steps.push((
                "readout_prior_failure",
                "Prior Failed Readout (7C)",
                -0.25,
                "Program has an earlier failed/negative clinical readout on record.".into(),
            ));
        }
    }
    if let Some(t) = tr {
        let ex_auto = !targets.is_empty();
        let (mut ea, mut pos, mut mn, mut en) = (Decimal::ZERO, Decimal::ZERO, 0usize, 0usize);
        for p in &t.pillars {
            if let Some(s) = p.score {
                mn += usize::from(!p.is_auto_suggested);
                if ex_auto && p.is_auto_suggested {
                    continue;
                }
                en += 1;
                let w = Decimal::from(p.weight_pct);
                ea += Decimal::from(s) * w;
                pos += Decimal::from(p.max_score) * w;
            }
        }
        if mn >= 2 && pos > Decimal::ZERO {
            streams += 1;
            let sc = (ea * dec!(100) / pos).round_dp(1);
            let gr = score_to_grade(sc);
            let st = if sc >= dec!(80) {
                Some((
                    0.35,
                    format!(
                        "Strong animal-to-human translational fidelity (Grade {gr}, {sc}/100 across {en} non-overlapping pillars)."
                    ),
                ))
            } else if sc >= dec!(65) {
                Some((
                    0.15,
                    format!(
                        "Solid translational fidelity (Grade {gr}, {sc}/100 across {en} non-overlapping pillars)."
                    ),
                ))
            } else if sc < dec!(35) {
                Some((
                    -0.40,
                    format!(
                        "Weak translational fidelity (Grade {gr}, {sc}/100) indicates high clinical translation risk."
                    ),
                ))
            } else if sc < dec!(50) {
                Some((
                    -0.20,
                    format!("Below-average translational fidelity (Grade {gr}, {sc}/100)."),
                ))
            } else {
                None
            };
            if let Some((dl, n)) = st {
                steps.push((
                    "translational_matrix",
                    "Translational Fidelity Matrix (7C)",
                    dl,
                    n,
                ));
            }
        }
    }
    if !labels.is_empty() {
        streams += 1;
        let bx = labels.iter().filter(|l| l.has_boxed_warning).count();
        if bx > 0 {
            steps.push(("fda_class_safety", "FDA Class Boxed Warning (7C)", -0.18, format!("{bx} pinned FDA class/SoC label(s) carry a Boxed Warning, elevating regulatory/REMS hurdle.")));
        } else if labels
            .iter()
            .any(|l| l.is_soc_benchmark && !l.has_boxed_warning)
        {
            steps.push(("fda_class_safety", "FDA Approved Class Precedent (7C)", 0.10, "Pinned approved FDA SoC label in class with no Boxed Warning supports regulatory precedent.".into()));
        }
    }

    let bl = prob_to_logit(base.to_f64().unwrap_or(15.0) / 100.0);
    let (mut unc, mut run, mut adj, mut fdl) = (
        0.0_f64,
        base,
        Vec::with_capacity(steps.len()),
        Vec::with_capacity(steps.len()),
    );
    for (src, lbl, dl, rat) in steps {
        if let Some(d) = dec_from_f64_dp(dl, 2) {
            fdl.push((map_evidence_source_to_factor(src), d));
        }
        unc += dl;
        let nxt = dec_from_f64_dp(logit_to_prob_pct(bl + unc.clamp(-1.6, 1.6)), 1).unwrap_or(run);
        let dp = (nxt - run).round_dp(1);
        run = nxt;
        let r = pick(
            dp == Decimal::ZERO,
            format!("{rat} (absorbed by ±1.6 log-odds cap)"),
            rat,
        );
        adj.push(PosAdjustment {
            source: src.into(),
            label: lbl.into(),
            delta_pp: dp,
            rationale: r,
        });
    }
    let conf = if streams >= 4 {
        "High"
    } else {
        pick(streams >= 2, "Medium", "Low")
    }
    .into();
    (
        PosCalibration {
            therapeutic_area: ta,
            therapeutic_area_inferred: inf,
            stage: prog.stage,
            base_rate_pct: base,
            evidence_pos_pct: run,
            manual_pos_pct: prog.probability_of_success,
            delta_vs_manual_pp: prog.probability_of_success.map(|m| (run - m).round_dp(1)),
            confidence: conf,
            evidence_streams_count: streams,
            adjustments: adj,
        },
        fdl,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_fixtures::{arm, fda_label, outcome, program, proto_randomized, trial};
    use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, TrialReadoutId};
    use chrono::Utc;

    fn t_sum(sc: Decimal, dis: &str, cnt: usize) -> TargetBiologySummary {
        TargetBiologySummary {
            genetic_validation_score: Some(sc),
            genetic_validation_tier: GT::Strong,
            matched_disease: Some(dis.into()),
            associated_disease_count: cnt,
            tractability_summary: Vec::new(),
            safety_liability_count: 0,
            critical_organ_risks: Vec::new(),
            flags: Vec::new(),
        }
    }
    fn base_tr(pid: DrugProgramId, aid: AssetId) -> TranslationalAssessment {
        TranslationalAssessment {
            program_id: pid,
            asset_id: aid,
            species_homology_score: None,
            species_homology_notes: String::new(),
            pk_pd_engagement_score: None,
            pk_pd_engagement_notes: String::new(),
            biomarker_bridge_score: None,
            biomarker_bridge_notes: String::new(),
            human_genetics_score: None,
            human_genetics_notes: String::new(),
            safety_margin_score: None,
            safety_margin_notes: String::new(),
            updated_at: Utc::now(),
        }
    }
    fn s_arm(
        nm: &str,
        ctrl: bool,
        enr: i64,
        ana: i64,
        disc: i64,
        resp: i64,
        rt: Decimal,
    ) -> ReadoutArmResult {
        ReadoutArmResult {
            arm_name: nm.into(),
            is_control: ctrl,
            enrolled_n: Some(enr),
            analyzed_n: Some(ana),
            discontinued_n: Some(disc),
            responder_n: Some(resp),
            response_rate_pct: Some(rt),
            ..Default::default()
        }
    }
    fn sample_ro() -> TrialReadout {
        let now = Utc::now();
        TrialReadout {
            id: TrialReadoutId::new(),
            trial_id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: Some(DrugProgramId::new()),
            title: "Phase 3 Primary Readout".into(),
            readout_date: None,
            source: ReadoutSource::PressRelease,
            source_url: None,
            is_interim: false,
            primary_endpoint_name: "ACR50 at Week 24".into(),
            endpoint_type: ET::Binary,
            analysis_population: AP::Itt,
            effect_size_label: "+24% vs placebo".into(),
            hazard_ratio: None,
            ci_lower: Some(dec!(12.0)),
            ci_upper: Some(dec!(36.0)),
            p_value: Some(dec!(0.0004)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms: vec![
                s_arm("Drug 100mg", false, 150, 145, 5, 72, dec!(49.7)),
                s_arm("Placebo", true, 150, 144, 6, 36, dec!(25.0)),
            ],
            raw_notes: "Pre-specified ITT hierarchical endpoint met.".into(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn clean_well_powered_binary_readout_audits_as_grade_a_robust() {
        let r = audit_trial_readout(&sample_ro());
        assert!(
            r.grade == "A" && r.statistical_verdict == "Statistically Robust" && r.flags.is_empty()
        );
        let pe = r.power_estimate.unwrap();
        assert!(
            pe.method == "two_proportion_z"
                && pe.estimated_power_pct.unwrap() >= dec!(95)
                && pe.recomputed_p_value.unwrap() < dec!(0.001)
        );
    }

    #[test]
    fn readout_auditor_flags_post_hoc_nominal_p_and_dropout_imbalance() {
        let mut r = sample_ro();
        r.analysis_population = AP::PostHocSubgroup;
        (r.p_value_is_nominal, r.p_value, r.arms[0].discontinued_n) =
            (true, Some(dec!(0.041)), Some(45));
        r.raw_notes =
            "Post-hoc responder subgroup showed a favorable trend with nominal p=0.041.".into();
        let rep = audit_trial_readout(&r);
        for c in "POST_HOC_SUBGROUP|NOMINAL_P_VALUE|DROPOUT_IMBALANCE_SEVERE|HIGH_ATTRITION|PR_TREND_LANGUAGE".split('|') {
            assert!(rep.flags.iter().any(|f| f.code == c));
        }
        assert!(
            rep.statistical_verdict == "Nominal / Unadjusted"
                && rep.credibility_score < dec!(35)
                && rep.grade == "F"
        );
    }

    #[test]
    fn schoenfeld_tte_power_and_ci_check() {
        let mut r = sample_ro();
        r.endpoint_type = ET::TimeToEvent;
        (r.hazard_ratio, r.ci_lower, r.ci_upper, r.p_value) = (
            Some(dec!(0.65)),
            Some(dec!(0.48)),
            Some(dec!(0.88)),
            Some(dec!(0.005)),
        );
        for (i, ev) in [(0, 90), (1, 120)] {
            (
                r.arms[i].enrolled_n,
                r.arms[i].analyzed_n,
                r.arms[i].responder_n,
            ) = (Some(200), Some(200), Some(ev));
        }
        let pe = audit_trial_readout(&r).power_estimate.unwrap();
        assert!(
            pe.method == "schoenfeld_logrank"
                && pe.estimated_power_pct.unwrap() >= dec!(80)
                && pe.mde_at_80_power.unwrap() < dec!(0.75)
        );
    }

    #[test]
    fn translational_matrix_auto_suggests_genetics_and_flags_weak_pillars() {
        let ass = TranslationalAssessment {
            species_homology_score: Some(4),
            species_homology_notes: "NHP cross-reactive".into(),
            pk_pd_engagement_score: Some(2),
            pk_pd_engagement_notes: "Target engagement unclear".into(),
            biomarker_bridge_score: Some(4),
            biomarker_bridge_notes: "Validated PD marker".into(),
            safety_margin_score: Some(2),
            safety_margin_notes: "3x NOAEL".into(),
            ..base_tr(DrugProgramId::new(), AssetId::new())
        };
        let sm = score_translational_assessment(Some(&ass), &[t_sum(dec!(0.78), "NSCLC", 12)], &[]);
        let gp = sm
            .pillars
            .iter()
            .find(|p| p.key == TK::HumanGenetics)
            .unwrap();
        assert!(
            sm.assessed_pillars == 5
                && gp.score == Some(5)
                && gp.is_auto_suggested
                && sm.total_score.unwrap() > dec!(60)
        );
        assert!(
            sm.flags.iter().any(|f| f.contains("PK/PD"))
                && sm.flags.iter().any(|f| f.contains("safety margin"))
        );
    }

    #[test]
    fn pos_calibration_combines_base_rate_with_7a_7b_7c_signals_additively() {
        let p = DrugProgram {
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "TYK2 inhibitor".into(),
            indication: "Plaque Psoriasis (Autoimmune)".into(),
            peak_sales_usd: Some(dec!(2_000_000_000)),
            probability_of_success: Some(dec!(30)),
            peak_sales_multiple: Some(dec!(3.5)),
            ..program(AssetId::new(), "TOM-101", PS::Phase2)
        };
        let (ro, ts) = (sample_ro(), t_sum(dec!(0.85), "Psoriasis", 5));
        let au = audit_trial_readout(&ro);
        let lbl = FdaDrugLabel {
            application_number: Some("NDA123456".into()),
            pharm_class: vec!["JAK Inhibitor [EPC]".into()],
            route: vec!["ORAL".into()],
            boxed_warning: Some("SERIOUS INFECTIONS AND MACE".into()),
            has_boxed_warning: true,
            effective_time: Some("20250101".into()),
            is_soc_benchmark: true,
            ..fda_label(p.asset_id, p.id, "ClassDrug")
        };
        let c = calibrate_program_pos(&p, &[], &[(&ro, &au)], &[ts], &[], None, &[lbl]);
        assert!(
            c.therapeutic_area == TA::Immunology
                && c.therapeutic_area_inferred
                && c.base_rate_pct == dec!(24.0)
                && c.evidence_pos_pct > c.base_rate_pct
        );
        assert!(
            c.base_rate_pct + c.adjustments.iter().map(|a| a.delta_pp).sum::<Decimal>()
                == c.evidence_pos_pct
                && c.delta_vs_manual_pp == Some(c.evidence_pos_pct - dec!(30))
        );
    }

    #[test]
    fn unfavorable_tte_and_binary_harm_audit_as_failed_negative() {
        let mut tte = sample_ro();
        tte.endpoint_type = ET::TimeToEvent;
        (
            tte.hazard_ratio,
            tte.ci_lower,
            tte.ci_upper,
            tte.p_value,
            tte.primary_endpoint_met,
        ) = (
            Some(dec!(1.60)),
            Some(dec!(1.20)),
            Some(dec!(2.13)),
            Some(dec!(0.001)),
            None,
        );
        (tte.arms[0].responder_n, tte.arms[1].responder_n) = (Some(100), Some(70));
        let tr = audit_trial_readout(&tte);
        assert!(
            tr.statistical_verdict == "Failed / Negative"
                && tr
                    .flags
                    .iter()
                    .any(|f| f.code == "UNFAVORABLE_EFFECT_DIRECTION")
        );
        let mut bin = sample_ro();
        bin.primary_endpoint_met = None;
        (bin.arms[0].response_rate_pct, bin.arms[1].response_rate_pct) =
            (Some(dec!(15.0)), Some(dec!(45.0)));
        let br = audit_trial_readout(&bin);
        assert!(
            br.statistical_verdict == "Failed / Negative"
                && br
                    .flags
                    .iter()
                    .any(|f| f.code == "UNFAVORABLE_EFFECT_DIRECTION")
        );
    }

    #[test]
    fn sparse_and_single_arm_readouts_are_capped_and_not_robust() {
        let mut sp = sample_ro();
        sp.arms.clear();
        (sp.ci_lower, sp.ci_upper, sp.p_value) = (None, None, Some(dec!(0.04)));
        let sr = audit_trial_readout(&sp);
        assert!(
            sr.credibility_score <= dec!(70)
                && sr.statistical_verdict != "Statistically Robust"
                && sr.flags.iter().any(|f| f.code == "MISSING_ARM_DATA")
        );
        let mut s1 = sample_ro();
        s1.arms.truncate(1);
        (s1.p_value, s1.primary_endpoint_met) = (None, Some(true));
        let r1 = audit_trial_readout(&s1);
        assert!(
            r1.credibility_score <= dec!(70)
                && r1.statistical_verdict != "Statistically Robust"
                && r1.flags.iter().any(|f| f.code == "SINGLE_ARM_UNCONTROLLED")
        );
    }

    #[test]
    fn welch_student_t_matches_tabulated_small_sample_p_and_phase3_not_flagged_underpowered() {
        let mut ct = sample_ro();
        (ct.endpoint_type, ct.p_value) = (ET::Continuous, Some(dec!(0.05)));
        for (i, m) in [(0, dec!(0.9396)), (1, dec!(0.0))] {
            (
                ct.arms[i].enrolled_n,
                ct.arms[i].analyzed_n,
                ct.arms[i].discontinued_n,
            ) = (Some(10), Some(10), Some(0));
            (ct.arms[i].mean_change, ct.arms[i].sd) = (Some(m), Some(dec!(1.0)));
        }
        let rp = audit_trial_readout(&ct)
            .power_estimate
            .unwrap()
            .recomputed_p_value
            .unwrap();
        assert!((rp - dec!(0.0500)).abs() <= dec!(0.0010));
        let mut bg = sample_ro();
        bg.p_value = Some(dec!(0.025));
        for (i, rt) in [(0, dec!(35.0)), (1, dec!(30.3))] {
            (
                bg.arms[i].enrolled_n,
                bg.arms[i].analyzed_n,
                bg.arms[i].discontinued_n,
                bg.arms[i].response_rate_pct,
            ) = (Some(1000), Some(1000), Some(20), Some(rt));
        }
        assert!(
            !audit_trial_readout(&bg)
                .flags
                .iter()
                .any(|f| f.code == "UNDERPOWERED_DESIGN")
        );
    }

    #[test]
    fn notes_only_secondary_nominal_mention_and_negations_do_not_flip_clean_itt() {
        let mut r = sample_ro();
        r.raw_notes = "No post-hoc exclusions. Secondary endpoint achieved nominal p=0.03.".into();
        let rep = audit_trial_readout(&r);
        assert!(
            rep.statistical_verdict == "Statistically Robust"
                && !rep
                    .flags
                    .iter()
                    .any(|f| f.code == "POST_HOC_SUBGROUP" || f.code == "NOMINAL_P_VALUE")
        );
        assert!(rep.flags.iter().any(|f| f.code == "NOTES_NOMINAL_MENTION"));
    }

    #[test]
    fn pos_calibration_unclamped_sum_is_order_independent_and_avoids_genetics_double_count() {
        let p = DrugProgram {
            mechanism_of_action: "MoA".into(),
            indication: "Plaque Psoriasis".into(),
            therapeutic_area: Some(TA::Immunology),
            ownership_pct: None,
            ..program(AssetId::new(), "ORD-1", PS::Phase2)
        };
        let ts = t_sum(dec!(0.90), "Psoriasis", 5);
        let one = TranslationalAssessment {
            species_homology_score: Some(5),
            ..base_tr(p.id, p.asset_id)
        };
        let tr1 = score_translational_assessment(Some(&one), std::slice::from_ref(&ts), &[]);
        assert!(
            !calibrate_program_pos(
                &p,
                &[],
                &[],
                std::slice::from_ref(&ts),
                &[],
                Some(&tr1),
                &[]
            )
            .adjustments
            .iter()
            .any(|a| a.source == "translational_matrix")
        );

        let exp = dec_from_f64_dp(logit_to_prob_pct(prob_to_logit(0.24) + 1.57), 1).unwrap();
        let full = TranslationalAssessment {
            pk_pd_engagement_score: Some(5),
            biomarker_bridge_score: Some(5),
            safety_margin_score: Some(5),
            ..one
        };
        let trf = score_translational_assessment(Some(&full), std::slice::from_ref(&ts), &[]);
        let (ro, fda) = (
            sample_ro(),
            FdaDrugLabel {
                boxed_warning: Some("BOX".into()),
                has_boxed_warning: true,
                is_soc_benchmark: true,
                ..fda_label(p.asset_id, p.id, "Drug")
            },
        );
        let au = audit_trial_readout(&ro);
        let lit = PreclinicalRigorSummary {
            score: dec!(85),
            grade: PreclinicalRigorGrade::A,
            evaluated_count: 7,
            passed_count: 6,
            total_criteria: 7,
            red_flags: Vec::new(),
        };
        let tt = ClinicalTrial {
            program_id: Some(p.id),
            brief_title: "Phase 3 Randomized Double-Blind".into(),
            conditions: vec!["Psoriasis".into()],
            interventions: vec!["Drug".into()],
            enrollment: Some(400),
            protocol: Some(TrialProtocolDetails {
                study_type: Some("INTERVENTIONAL".into()),
                masked_roles: vec!["PARTICIPANT".into(), "INVESTIGATOR".into()],
                primary_purpose: Some("TREATMENT".into()),
                enrollment_type: Some("ACTUAL".into()),
                site_count: Some(50),
                countries: vec!["United States".into()],
                primary_outcomes: vec![outcome("Overall Survival", "24 months")],
                ..proto_randomized(
                    "Overall Survival",
                    vec![
                        arm("Active", "EXPERIMENTAL"),
                        arm("Placebo", "PLACEBO_COMPARATOR"),
                    ],
                )
            }),
            ..trial(p.asset_id, "NCT99999999", "PHASE3", "ACTIVE_NOT_RECRUITING")
        };
        let c2 = calibrate_program_pos(&p, &[tt], &[(&ro, &au)], &[ts], &[lit], Some(&trf), &[fda]);
        assert_eq!(c2.evidence_pos_pct, exp);
        assert_eq!(
            c2.base_rate_pct + c2.adjustments.iter().map(|a| a.delta_pp).sum::<Decimal>(),
            c2.evidence_pos_pct
        );
    }

    #[test]
    fn infer_therapeutic_area_avoids_acronym_false_positives() {
        for (txt, un) in [
            ("Measles", TA::Immunology),
            ("Chronic Urticaria (Hives)", TA::InfectiousDisease),
            ("Small Vessel Disease", TA::RareDisease),
            ("Solid Organ Transplant Rejection", TA::Oncology),
        ] {
            assert_ne!(infer_therapeutic_area(txt), un);
        }
        assert!(
            infer_therapeutic_area("Non-alcoholic steatohepatitis") == TA::Cardiometabolic
                && infer_therapeutic_area("Pediatric Neuroblastoma") == TA::Oncology
                && infer_therapeutic_area("Systemic Lupus (SLE)") == TA::Immunology
        );
    }
}
