//! Intra-trial safety forensics, exposure-normalized tolerability, maturity windows, and curated control stress testing.

use std::collections::BTreeSet;

use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{ReadoutArmResult, ReadoutEndpointType, TrialReadout};
use crate::domain::protocol_forensics::{ForensicsSeverity::*, RiskTier};
use crate::domain::safety_forensics::{
    AeOriginTag::*, ControlStressTestMethod as CSTM, ControlStressVerdict::*,
    SafetyForensicsFlagKind::*, *,
};
use crate::domain::target_biology::TargetSafetyLiability;
use crate::engine::math::{has_pipe, norm_cdf, pick, student_t_two_sided_p};

const ORGAN_LEXICON: &[(&str, &str)] = &[
    (
        "Cardiac / Vascular",
        "cardiac|heart|myocard|arrhythm|qt prolong|qtcf|tachycard|bradycard|atrial fibrill|thrombo|embol|stroke|infarct|hypertens",
    ),
    (
        "Hepatic",
        "liver|hepat|transaminas|alanine aminotransferase|aspartate aminotransferase|bilirubin|jaundice|cholesta|dili",
    ),
    (
        "Renal",
        "kidney|renal|nephro|creatinine|proteinuria|glomerul|acute kidney",
    ),
    (
        "Neurologic / CNS",
        "brain|neuro|seizure|encephalopath|icns|icans|cerebral|suicid|depress|psychos|neuropath",
    ),
    (
        "Hematologic",
        "bone marrow|hematopoiet|neutropen|thrombocytopen|anemia|anaemia|pancytopen|cytopen|febrile neutropen|hemorrhag|haemorrhag|bleed",
    ),
    (
        "Pulmonary",
        "lung|pulmon|pneumonit|interstitial lung|ild|respirat|dyspnoea|dyspnea",
    ),
    (
        "Gastrointestinal",
        "colitis|gastrointest|pancreatit|diarrh|nausea|vomit|perforat",
    ),
    (
        "Infection / Immune",
        "sepsis|pneumonia|infect|cytokine release|crs|anaphylax|hypersensitiv|opportunistic",
    ),
    ("Ocular", "ocular|eye|retin|keratit|uveit|corneal|vision"),
    (
        "Dermatologic",
        "rash|stevens-johnson|dermatit|alopecia|pruritus|skin",
    ),
];

#[must_use]
pub fn extract_dose_from_label(
    arm_name: &str,
) -> (Option<String>, Option<Decimal>, Option<String>) {
    let lo = arm_name.to_ascii_lowercase();
    if is_control_arm(&lo) {
        return (None, None, None);
    }
    let (b, mut i) = (lo.as_bytes(), 0usize);
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let (st, mut dot) = (i, false);
        while i < b.len() && (b[i].is_ascii_digit() || (b[i] == b'.' && !dot)) {
            if b[i] == b'.' {
                dot = true;
            }
            i += 1;
        }
        let num_s = &lo[st..i];
        let mut j = i;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let tail = &lo[j..];
        let unit = [
            "mg/kg", "mcg/kg", "ug/kg", "mg/m2", "mg/m²", "mg", "mcg", "ug", "g", "iu",
        ]
        .into_iter()
        .find(|u| {
            tail.starts_with(u)
                && tail
                    .as_bytes()
                    .get(u.len())
                    .is_none_or(|c| !c.is_ascii_alphabetic())
        });
        if let Some(u) = unit
            && let Ok(num) = num_s.parse::<Decimal>()
            && num > Decimal::ZERO
        {
            return (Some(format!("{num} {u}")), Some(num), Some(u.into()));
        }
    }
    (None, None, None)
}

fn is_control_arm(lo: &str) -> bool {
    has_pipe(
        lo,
        "placebo|vehicle|control|standard of care|best supportive care|saline",
    )
}

#[must_use]
pub fn build_safety_slices_from_readout(readout: &TrialReadout) -> Vec<ArmSafetySlice> {
    readout
        .arms
        .iter()
        .map(|arm| slice_from_readout_arm(arm, readout.endpoint_type))
        .collect()
}

fn slice_from_readout_arm(arm: &ReadoutArmResult, et: ReadoutEndpointType) -> ArmSafetySlice {
    let (dl, dn, du) = extract_dose_from_label(&arm.arm_name);
    let sn = arm.enrolled_n.or(arm.analyzed_n);
    let cn = sn
        .zip(arm.discontinued_n)
        .and_then(|(s, d)| (s >= d && d >= 0).then_some(s - d));
    let pct = |n: Option<i64>| {
        n.zip(sn).and_then(|(v, s)| {
            (s > 0).then(|| (Decimal::from(v * 100) / Decimal::from(s)).round_dp(1))
        })
    };
    let (ae_p, loe_p) = (
        arm.ae_discontinuation_pct.or_else(|| pct(arm.ae_dropout_n)),
        pct(arm.lack_of_efficacy_dropout_n),
    );
    let (ev, eu) = match et {
        ReadoutEndpointType::Binary => (arm.response_rate_pct, Some("%".into())),
        ReadoutEndpointType::TimeToEvent => (arm.median_tte_months, Some("months".into())),
        ReadoutEndpointType::Continuous | ReadoutEndpointType::Other => (arm.mean_change, None),
    };
    ArmSafetySlice {
        arm_name: arm.arm_name.clone(),
        dose_label: dl,
        dose_numeric: dn,
        dose_unit: du,
        started_n: sn,
        completed_n: cn,
        ae_dropout_n: arm.ae_dropout_n,
        lack_of_efficacy_dropout_n: arm.lack_of_efficacy_dropout_n,
        ae_dropout_pct: ae_p,
        loe_dropout_pct: loe_p,
        sae_rate_pct: arm.sae_rate_pct,
        efficacy_value: ev,
        efficacy_unit: eu,
        baseline_age_mean: arm.baseline_age_mean,
        baseline_female_pct: arm.baseline_female_pct,
        ..Default::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyAuditOutput {
    pub flags: Vec<SafetyForensicsFlag>,
    pub overlapping_organs: Vec<String>,
    pub overall_risk_tier: RiskTier,
    pub summary: String,
}

fn push_flag(
    fl: &mut Vec<SafetyForensicsFlag>,
    k: SafetyForensicsFlagKind,
    sv: crate::domain::protocol_forensics::ForensicsSeverity,
    t: String,
    d: &str,
) {
    fl.push(SafetyForensicsFlag {
        kind: k,
        severity: sv,
        title: t,
        detail: d.into(),
    });
}

#[must_use]
pub fn audit_intra_trial_safety(
    arms: &[ArmSafetySlice],
    sae_terms: &[String],
    liabs: &[TargetSafetyLiability],
    faers: &[FaersReactionCount],
) -> SafetyAuditOutput {
    let mut flags = Vec::new();
    let (ctrl, act): (Vec<_>, Vec<_>) = arms
        .iter()
        .partition(|a| is_control_arm(&a.arm_name.to_ascii_lowercase()));
    let mut dosed: Vec<_> = act
        .iter()
        .copied()
        .filter(|a| a.dose_numeric.is_some())
        .collect();
    dosed.sort_by_key(|a| a.dose_numeric);
    let (mut cliff, mut non_mono) = (false, false);
    for pair in dosed.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        if lo.dose_unit != hi.dose_unit || lo.dose_numeric == hi.dose_numeric {
            continue;
        }
        let (ll, hl) = (
            lo.dose_label.as_deref().unwrap_or(&lo.arm_name),
            hi.dose_label.as_deref().unwrap_or(&hi.arm_name),
        );
        if !cliff && let (Some(sl), Some(sh)) = (lo.sae_rate_pct, hi.sae_rate_pct) {
            let sd = sh - sl;
            let rj = (sl <= dec!(0.5) && sh >= dec!(12)) || (sl > dec!(0.5) && sh >= sl * dec!(2));
            if (sd >= dec!(10) && rj) || sd >= dec!(15) {
                let ec = lo.efficacy_value.zip(hi.efficacy_value).map_or_else(
                    String::new,
                    |(el, eh)| {
                        let d = (eh - el).abs().round_dp(1);
                        format!(" (efficacy delta {d:.1})")
                    },
                );
                let sv = pick(sh >= dec!(25) || sd >= dec!(18), Critical, Warning);
                let sr = sd.round_dp(1);
                push_flag(
                    &mut flags,
                    ToxicityCliff,
                    sv,
                    format!("Toxicity cliff: SAE jumps {sl}% -> {sh}% ({ll} -> {hl})"),
                    &format!(
                        "Super-linear serious adverse event escalation (+{sr} pp){ec} indicates narrowing therapeutic index at the higher dose."
                    ),
                );
                cliff = true;
            }
        }
        if !non_mono && let (Some(el), Some(eh)) = (lo.efficacy_value, hi.efficacy_value) {
            let worse = (el > Decimal::ZERO
                && eh >= Decimal::ZERO
                && (el - eh) >= dec!(4)
                && (el - eh) * dec!(10) >= el)
                || (el < Decimal::ZERO
                    && eh <= Decimal::ZERO
                    && (eh - el) >= dec!(1)
                    && (eh - el) * dec!(10) >= el.abs());
            if worse {
                let (hr, lr) = (eh.round_dp(1), el.round_dp(1));
                push_flag(
                    &mut flags,
                    NonMonotonicDoseResponse,
                    Warning,
                    format!("Non-monotonic dose response: {hl} ({hr}) < {ll} ({lr})"),
                    "Higher dose delivered lower efficacy than lower dose — check tolerability-driven dose reductions, bell-shaped PD, or AE discontinuations.",
                );
                non_mono = true;
            }
        }
    }

    let c_ae = ctrl.iter().filter_map(|a| a.ae_dropout_pct).max();
    if let Some((w, w_ae)) = act
        .iter()
        .filter_map(|a| a.ae_dropout_pct.map(|p| (a, p)))
        .max_by_key(|x| x.1)
    {
        let diff = c_ae.map(|c| w_ae - c);
        if diff.is_some_and(|d| d >= dec!(8)) || w_ae >= dec!(15) {
            let sv = pick(
                w_ae >= dec!(20) || diff.is_some_and(|d| d >= dec!(12)),
                Critical,
                Warning,
            );
            let cmp = c_ae.map_or_else(String::new, |c| {
                let d = (w_ae - c).round_dp(1);
                format!(" vs {c}% in control (+{d} pp)")
            });
            let an = &w.arm_name;
            push_flag(
                &mut flags,
                AeDropoutAsymmetry,
                sv,
                format!("AE discontinuation asymmetry: {an} ({w_ae}%{cmp})"),
                "Elevated adverse-event-driven discontinuation threatens real-world persistence, FDA tolerability review, and ITT imputation.",
            );
        }
    }
    if let Some((w, w_loe)) = act
        .iter()
        .filter_map(|a| a.loe_dropout_pct.map(|p| (a, p)))
        .max_by_key(|x| x.1)
        && w_loe >= dec!(15)
    {
        let an = &w.arm_name;
        push_flag(
            &mut flags,
            LoeDropoutSurge,
            pick(w_loe >= dec!(25), Critical, Warning),
            format!("Lack-of-efficacy dropout surge: {an} ({w_loe}%)"),
            "High LoE withdrawal in an active arm signals suboptimal target coverage, escape mutations, or early non-response.",
        );
    }

    let spread = |vals: Vec<Decimal>| {
        vals.iter()
            .min()
            .zip(vals.iter().max())
            .map(|(lo, hi)| *hi - *lo)
    };
    let (age_s, fem_s) = (
        spread(arms.iter().filter_map(|a| a.baseline_age_mean).collect()),
        spread(arms.iter().filter_map(|a| a.baseline_female_pct).collect()),
    );
    if age_s.is_some_and(|s| s >= dec!(4)) || fem_s.is_some_and(|s| s >= dec!(12)) {
        let pts: Vec<_> = age_s
            .filter(|&s| s >= dec!(4))
            .map(|s| format!("mean age spread {:.1} yrs", s.round_dp(1)))
            .into_iter()
            .chain(
                fem_s
                    .filter(|&s| s >= dec!(12))
                    .map(|s| format!("female share spread {:.1} pp", s.round_dp(1))),
            )
            .collect();
        let ps = pts.join(", ");
        push_flag(
            &mut flags,
            BaselineArmImbalance,
            Warning,
            format!("Baseline arm imbalance ({ps})"),
            "Imbalanced baseline demographics across arms can confound observed treatment deltas in small or stratified studies.",
        );
    }

    let ot: BTreeSet<_> = liabs
        .iter()
        .flat_map(|l| std::iter::once(l.event.as_str()).chain(l.tissues.iter().map(String::as_str)))
        .flat_map(match_organs)
        .collect();
    let sae: BTreeSet<_> = sae_terms.iter().flat_map(|t| match_organs(t)).collect();
    let fr: BTreeSet<_> = faers.iter().flat_map(|r| match_organs(&r.term)).collect();
    let overlapping_organs: Vec<String> = ot
        .intersection(&sae)
        .chain(ot.intersection(&fr))
        .chain(sae.intersection(&fr))
        .map(|s| (*s).to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    if !overlapping_organs.is_empty() {
        let vital = overlapping_organs
            .iter()
            .any(|o| has_pipe(o, "Cardiac|Hepatic|Neurologic|Pulmonary"));
        let ov = overlapping_organs.join(", ");
        push_flag(
            &mut flags,
            TargetOrganOverlap,
            pick(vital, Critical, Warning),
            format!("On-target / class organ overlap: {ov}"),
            "Convergent safety signals across target biology (Open Targets), trial SAEs, and/or FAERS class reactions indicate mechanism-linked rather than idiosyncratic toxicity.",
        );
    }

    let (cr, wr, al) = (
        flags.iter().filter(|f| f.severity == Critical).count(),
        flags.iter().filter(|f| f.severity == Warning).count(),
        arms.len(),
    );
    let overall_risk_tier = if cr >= 1 || wr >= 3 {
        RiskTier::High
    } else {
        pick(wr >= 1, RiskTier::Moderate, RiskTier::Low)
    };
    let summary = if arms.is_empty() && flags.is_empty() {
        "No structured arm-level safety or disposition data posted yet.".into()
    } else if flags.is_empty() {
        format!(
            "{al} arm(s) audited with no toxicity cliff, dropout asymmetry, or target-organ overlap flags."
        )
    } else {
        format!(
            "{al} arm(s) audited: {cr} critical, {wr} warning safety flag(s) ({overall_risk_tier})."
        )
    };
    SafetyAuditOutput {
        flags,
        overlapping_organs,
        overall_risk_tier,
        summary,
    }
}

fn match_organs(text: &str) -> Vec<&'static str> {
    let lo = text.to_ascii_lowercase();
    ORGAN_LEXICON
        .iter()
        .filter(|&&(_, ns)| has_pipe(&lo, ns))
        .map(|&(o, _)| o)
        .collect()
}

#[must_use]
pub fn normalize_tissue_to_organ(tissue_name: &str) -> String {
    if let Some(o) = match_organs(tissue_name).into_iter().next() {
        return o.into();
    }
    let lo = tissue_name.to_ascii_lowercase();
    for (kw, org) in [
        ("blood|spleen|lymph", "Hematologic"),
        (
            "colon|stomach|esophagus|intestin|pancreas",
            "Gastrointestinal",
        ),
        ("artery|aorta|coronary", "Cardiac / Vascular"),
        ("nerve|spinal|cerebell", "Neurologic / CNS"),
    ] {
        if has_pipe(&lo, kw) {
            return (*org).into();
        }
    }
    tissue_name.trim().into()
}

#[must_use]
pub fn curated_class_onset_benchmarks() -> Vec<DrugClassOnsetBenchmark> {
    [
        (
            "ADC",
            "Interstitial Lung Disease (ILD) / Pneumonitis",
            dec!(4.5),
            dec!(9.0),
        ),
        ("TKI", "Hepatotoxicity / DILI", dec!(3.0), dec!(6.0)),
        (
            "Bispecific",
            "Late-Onset Infection / Hypogammaglobulinemia",
            dec!(5.0),
            dec!(9.0),
        ),
        (
            "Checkpoint Inhibitor",
            "Immune-Mediated Colitis / Pneumonitis",
            dec!(3.5),
            dec!(6.0),
        ),
        (
            "CAR-T",
            "Prolonged Cytopenia / Delayed Neurotoxicity",
            dec!(6.0),
            dec!(12.0),
        ),
        (
            "BTK Inhibitor",
            "Atrial Fibrillation / Hemorrhage",
            dec!(6.0),
            dec!(12.0),
        ),
        (
            "Degrader / PROTAC",
            "Cumulative Cytopenia / Peripheral Neuropathy",
            dec!(4.0),
            dec!(8.0),
        ),
    ]
    .into_iter()
    .map(|(c, t, m, r)| DrugClassOnsetBenchmark {
        drug_class: c.into(),
        sentinel_toxicity: t.into(),
        median_time_to_onset_months: m,
        recommended_maturity_months: r,
    })
    .collect()
}

#[must_use]
pub fn compute_exposure_normalized_tolerability(
    arms: &[ArmSafetySlice],
    fallback_fu: Option<Decimal>,
) -> Vec<ExposureNormalizedTolerability> {
    arms.iter().filter_map(|arm| {
        let n = arm.started_n.filter(|&n| n > 0)?;
        let fu = arm.median_follow_up_months.or(fallback_fu).filter(|&m| m > Decimal::ZERO)?;
        let py = ((Decimal::from(n) * fu) / dec!(12)).round_dp(2);
        if py <= Decimal::ZERO { return None; }
        let (dr, di, nw) = (arm.dose_reductions_n.unwrap_or(0).max(0), arm.dose_interruptions_n.unwrap_or(0).max(0), arm.non_pd_consent_withdrawals_n.unwrap_or(0).max(0));
        let ae_d = arm.ae_dropout_n.unwrap_or_else(|| arm.ae_dropout_pct.and_then(|p| ((p * Decimal::from(n)) / dec!(100)).round_dp(0).to_i64()).unwrap_or(0)).max(0);
        let tot = dr + di + ae_d + nw;
        let (eppy, dwpy, raw_p) = ((Decimal::from(tot) / py).round_dp(2), (Decimal::from(ae_d + nw) / py).round_dp(2), ((Decimal::from(tot) * dec!(100)) / Decimal::from(n)).round_dp(1));
        let rt = if eppy >= dec!(1.50) || dwpy >= dec!(0.40) { RiskTier::High } else { pick(eppy >= dec!(0.75) || dwpy >= dec!(0.20), RiskTier::Moderate, RiskTier::Low) };
        let an = &arm.arm_name;
        Some(ExposureNormalizedTolerability {
            arm_name: an.clone(), started_n: n, median_follow_up_months: fu, patient_years_exposure: py,
            dose_reductions_n: dr, dose_interruptions_n: di, ae_discontinuations_n: ae_d, non_pd_consent_withdrawals_n: nw,
            total_tolerability_events: tot, events_per_patient_year: eppy, discontinuation_plus_withdrawal_per_py: dwpy, raw_composite_rate_pct: raw_p, risk_tier: rt,
            summary: format!("{an}: {tot} events over {py} patient-years ({eppy}/PY; disc+non-PD withdrawal {dwpy}/PY, raw composite {raw_p}%) -> {rt}"),
        })
    }).collect()
}

#[must_use]
pub fn evaluate_follow_up_maturity(
    med_fu: Decimal,
    drug_class: &str,
    custom: Option<DrugClassOnsetBenchmark>,
) -> Vec<FollowUpMaturityAssessment> {
    let benches = custom.map_or_else(|| match_class_benchmarks(drug_class), |c| vec![c]);
    benches.into_iter().map(|b| {
        let ratio = if b.median_time_to_onset_months > Decimal::ZERO { (med_fu / b.median_time_to_onset_months).round_dp(2) } else { Decimal::ONE };
        let imm = med_fu < b.median_time_to_onset_months;
        let (mf, mo, mr) = (med_fu.round_dp(1), b.median_time_to_onset_months.round_dp(1), b.recommended_maturity_months.round_dp(1));
        let (dc, st) = (&b.drug_class, &b.sentinel_toxicity);
        let flag = imm.then(|| SafetyForensicsFlag {
            kind: ImmatureSafetyWindow, severity: pick(ratio < dec!(0.75), Critical, Warning),
            title: format!("Immature safety window ({dc}): {mf} mo follow-up < {mo} mo {st} onset"),
            detail: format!("Observed median follow-up ({mf} mo) is below the curated {dc} median time-to-onset ({mo} mo; recommended maturity {mr} mo). Low reported toxicity rates may reflect right-censoring rather than true tolerability differentiation."),
        });
        let summary = if imm { format!("Immature ({mf} mo vs {mo} mo {st} onset benchmark; ratio {ratio}x).") }
            else if med_fu < b.recommended_maturity_months { format!("Past median onset ({mf} mo >= {mo} mo {st}) but below full maturity window ({mr} mo).") }
            else { format!("Mature safety window ({mf} mo >= {mr} mo recommended for {st}).") };
        FollowUpMaturityAssessment {
            drug_class: b.drug_class, sentinel_toxicity: b.sentinel_toxicity, observed_median_follow_up_months: med_fu,
            benchmark_onset_months: b.median_time_to_onset_months, recommended_maturity_months: b.recommended_maturity_months, maturity_ratio: ratio, is_immature: imm, flag, summary,
        }
    }).collect()
}

fn match_class_benchmarks(drug_class: &str) -> Vec<DrugClassOnsetBenchmark> {
    let lo = drug_class.trim().to_ascii_lowercase();
    if lo.is_empty() {
        return Vec::new();
    }
    curated_class_onset_benchmarks()
        .into_iter()
        .filter(|b| match b.drug_class.to_ascii_lowercase().as_str() {
            "adc" => has_pipe(&lo, "adc|antibody-drug|antibody drug|conjugate"),
            "tki" => {
                has_pipe(&lo, "tki|tyrosine kinase")
                    || (lo.contains("kinase") && !lo.contains("btk"))
            }
            "bispecific" => has_pipe(&lo, "bispecific|t-cell engager|tce|cd3"),
            "checkpoint inhibitor" => has_pipe(&lo, "checkpoint|pd-1|pd-l1|ctla-4|io"),
            "car-t" => has_pipe(&lo, "car-t|cart|cell therapy"),
            "btk inhibitor" => lo.contains("btk"),
            "degrader / protac" => has_pipe(&lo, "degrader|protac|celmod"),
            k => lo.contains(k),
        })
        .collect()
}

#[must_use]
pub fn deconvolve_ae_organ_origin(
    ae_terms: &[String],
    norm_expr: &[NormalTissueExpression],
    ko_liabs: &[TargetSafetyLiability],
) -> Vec<AeOrganDeconvolution> {
    ae_terms.iter().map(|term| {
        let orgs: Vec<_> = match_organs(term).into_iter().map(str::to_string).collect();
        if orgs.is_empty() {
            return AeOrganDeconvolution { ae_term: term.clone(), mapped_organs: orgs, matched_tissues: Vec::new(), matched_knockout_phenotypes: Vec::new(), origin_tag: Indeterminate, rationale: "AE term did not map to a canonical organ system in Tome's lexicon.".into() };
        }
        let (mut mt, mut cov) = (Vec::new(), false);
        for ex in norm_expr {
            let (eo, to) = (normalize_tissue_to_organ(&ex.organ), normalize_tissue_to_organ(&ex.tissue_name));
            if !orgs.iter().any(|o| o.eq_ignore_ascii_case(&eo) || o.eq_ignore_ascii_case(&to)) { continue; }
            cov = true;
            if ex.rna_tpm.is_some_and(|t| t >= dec!(10)) || ex.protein_level.is_some_and(|l| l.is_elevated()) { mt.push(ex.clone()); }
        }
        let mko: Vec<_> = ko_liabs.iter().filter(|l| {
            let lo: BTreeSet<_> = std::iter::once(l.event.as_str()).chain(l.tissues.iter().map(String::as_str)).flat_map(match_organs).collect();
            orgs.iter().any(|o| lo.iter().any(|x| x.eq_ignore_ascii_case(o)))
        }).map(|l| l.event.clone()).collect();
        let oj = orgs.join("/");
        let (tag, rat) = if !mt.is_empty() || !mko.is_empty() {
            let mut ev = Vec::new();
            if !mt.is_empty() {
                let ts: Vec<_> = mt.iter().take(3).map(|t| {
                    let tn = &t.tissue_name;
                    t.rna_tpm.map_or_else(|| t.protein_level.map_or_else(|| tn.clone(), |l| format!("{tn} ({l:?})")), |r| { let rd = r.round_dp(1); format!("{tn} ({rd} TPM)") })
                }).collect();
                ev.push(format!("elevated normal-tissue expression in {}", ts.join(", ")));
            }
            if !mko.is_empty() { ev.push(format!("Open Targets knockout/safety liability ({})", mko.join(", "))); }
            let evs = ev.join(" + ");
            (OnTargetClassCeiling, format!("{term} maps to {oj} with {evs}; likely on-target class ceiling."))
        } else if cov || !norm_expr.is_empty() {
            (OffTargetChemicalLiability, format!("{term} maps to {oj}, where target shows low/absent normal-tissue expression (<10 TPM / low IHC) and no knockout safety liability; likely off-target chemical/payload liability."))
        } else {
            (Indeterminate, format!("{term} maps to {oj}, but no normal-tissue expression profile was supplied to separate on-target vs off-target origin."))
        };
        AeOrganDeconvolution { ae_term: term.clone(), mapped_organs: orgs, matched_tissues: mt, matched_knockout_phenotypes: mko, origin_tag: tag, rationale: rat }
    }).collect()
}

#[must_use]
pub fn stress_test_against_curated_control(
    ro: &TrialReadout,
    b: &CuratedControlBenchmark,
) -> ControlStressTestResult {
    let tc = ro.arms.iter().find(|a| a.is_control);
    let vf: fn(&ReadoutArmResult) -> Option<Decimal> =
        pick(b.is_binary_rate, |a| a.response_rate_pct, |a| a.mean_change);
    let active = ro
        .arms
        .iter()
        .filter(|a| !a.is_control && vf(a).is_some())
        .max_by(|x, y| {
            let (vx, vy) = (
                vf(x).unwrap_or(Decimal::ZERO),
                vf(y).unwrap_or(Decimal::ZERO),
            );
            if b.higher_is_better {
                vx.cmp(&vy)
            } else {
                vy.cmp(&vx)
            }
        });
    let mk_in = |nm: String, av, an, tv, dl, msg: &str| ControlStressTestResult {
        benchmark_id: b.id,
        benchmark_label: b.label.clone(),
        readout_id: ro.id,
        endpoint_name: ro.primary_endpoint_name.clone(),
        active_arm_name: nm,
        active_value: av,
        active_n: an,
        trial_control_value: tv,
        curated_control_value: b.control_rate_or_mean,
        delta_vs_curated: dl,
        recomputed_p_value: None,
        test_method: CSTM::InsufficientData,
        flips_significance: false,
        verdict: ControlStressVerdict::InsufficientData,
        summary: msg.into(),
    };
    let Some(act) = active else {
        return mk_in(
            "—".into(),
            Decimal::ZERO,
            0,
            None,
            Decimal::ZERO,
            pick(
                b.is_binary_rate,
                "No active binary response rate in readout.",
                "No active continuous mean in readout.",
            ),
        );
    };
    let (av, an, tv) = (
        vf(act).unwrap_or(Decimal::ZERO),
        act.analyzed_n.or(act.enrolled_n).unwrap_or(0),
        tc.and_then(vf),
    );
    let (dl, fav) = (
        (av - b.control_rate_or_mean).round_dp(2),
        if b.higher_is_better {
            av > b.control_rate_or_mean
        } else {
            av < b.control_rate_or_mean
        },
    );

    let (pf, method) = if b.is_binary_rate {
        if an <= 0 || b.control_n <= 0 {
            return mk_in(
                act.arm_name.clone(),
                av,
                an,
                tv,
                dl,
                "Insufficient sample size (N) to run two-proportion Z-test.",
            );
        }
        let (p1, p2, n1, n2) = (
            (av.to_f64().unwrap_or(0.0) / 100.0).clamp(0.0, 1.0),
            (b.control_rate_or_mean.to_f64().unwrap_or(0.0) / 100.0).clamp(0.0, 1.0),
            an as f64,
            b.control_n as f64,
        );
        let pp = (p1 * n1 + p2 * n2) / (n1 + n2);
        let se = (pp * (1.0 - pp) * (1.0 / n1 + 1.0 / n2)).sqrt();
        (
            if se <= 1e-12 {
                1.0
            } else {
                two_sided_normal_p(((p1 - p2) / se).abs())
            },
            CSTM::TwoProportionZ,
        )
    } else {
        let (Some(sd1), Some(sd2)) = (act.sd, b.control_sd) else {
            return mk_in(
                act.arm_name.clone(),
                av,
                an,
                tv,
                dl,
                "Both active arm SD and curated benchmark SD are required for Welch's t-test.",
            );
        };
        if an < 2 || b.control_n < 2 {
            return mk_in(
                "—".into(),
                Decimal::ZERO,
                0,
                None,
                Decimal::ZERO,
                "Welch's t-test requires N >= 2 per arm.",
            );
        }
        let (m1, m2, s1, s2) = (
            av.to_f64().unwrap_or(0.0),
            b.control_rate_or_mean.to_f64().unwrap_or(0.0),
            sd1.to_f64().unwrap_or(0.0).abs(),
            sd2.to_f64().unwrap_or(0.0).abs(),
        );
        let (n1, n2) = (an as f64, b.control_n as f64);
        let (v1, v2) = ((s1 * s1) / n1, (s2 * s2) / n2);
        let denom = (v1 + v2).sqrt();
        let pf = if denom <= 1e-12 {
            1.0
        } else {
            let df_d = (v1 * v1) / (n1 - 1.0) + (v2 * v2) / (n2 - 1.0);
            let df = if df_d > 1e-12 {
                ((v1 + v2).powi(2) / df_d).max(1.0)
            } else {
                (n1 + n2 - 2.0).max(1.0)
            };
            let t = ((m1 - m2) / denom).abs();
            if df > 200.0 {
                two_sided_normal_p(t)
            } else {
                student_t_two_sided_p(t, df)
            }
        };
        (pf, CSTM::WelchT)
    };

    let c = pf.clamp(0.0, 1.0);
    let pv = if c < 0.0001 {
        dec!(0.0001)
    } else {
        Decimal::from_f64(c).map_or(Decimal::ONE, |d| d.round_dp(4))
    };
    let orig_sig =
        ro.primary_endpoint_met == Some(true) || ro.p_value.is_some_and(|p| p < dec!(0.05));
    let flips = orig_sig && !(fav && pv < dec!(0.05));
    let vd = if !fav || flips {
        FlipsNegative
    } else if pv < dec!(0.01) {
        Holds
    } else {
        pick(
            pv < dec!(0.05) && ro.p_value.is_none_or(|o| pv <= o * dec!(2)),
            Holds,
            Weakens,
        )
    };
    let (arm_n, bl, cv, cn, sg) = (
        &act.arm_name,
        &b.label,
        b.control_rate_or_mean,
        b.control_n,
        pick(dl > Decimal::ZERO, "+", ""),
    );
    ControlStressTestResult {
        benchmark_id: b.id,
        benchmark_label: bl.clone(),
        readout_id: ro.id,
        endpoint_name: ro.primary_endpoint_name.clone(),
        active_arm_name: arm_n.clone(),
        active_value: av,
        active_n: an,
        trial_control_value: tv,
        curated_control_value: cv,
        delta_vs_curated: dl,
        recomputed_p_value: Some(pv),
        test_method: method,
        flips_significance: flips,
        verdict: vd,
        summary: format!(
            "{arm_n} ({av}, N={an}) vs {bl} ({cv}, N={cn}): delta {sg}{dl}, p={pv} -> {vd:?}"
        ),
    }
}

fn two_sided_normal_p(abs_z: f64) -> f64 {
    (2.0 * (1.0 - norm_cdf(abs_z))).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::clinical_evidence::{ReadoutAnalysisPopulation, ReadoutSource};
    use crate::domain::safety_forensics::{ExpressionLevel, TrialSafetyProfile};
    use crate::ids::{AssetId, ClinicalTrialId, ControlBenchmarkId, DrugProgramId, TrialReadoutId};

    #[test]
    fn detects_toxicity_cliff_ae_asymmetry_baseline_imbalance_and_organ_overlap() {
        let sl = |nm: &str,
                  dose: Option<(&str, Decimal)>,
                  comp,
                  ae_n,
                  (ae_p, loe_p, sae_p),
                  eff,
                  (age, fem)| ArmSafetySlice {
            arm_name: nm.into(),
            dose_label: dose.map(|x| x.0.into()),
            dose_numeric: dose.map(|x| x.1),
            dose_unit: dose.map(|_| "mg".into()),
            started_n: Some(60),
            completed_n: Some(comp),
            ae_dropout_n: ae_n,
            ae_dropout_pct: Some(ae_p),
            loe_dropout_pct: Some(loe_p),
            sae_rate_pct: Some(sae_p),
            efficacy_value: Some(eff),
            baseline_age_mean: Some(age),
            baseline_female_pct: Some(fem),
            ..Default::default()
        };
        let arms = vec![
            sl(
                "Placebo",
                None,
                54,
                Some(2),
                (dec!(3.3), dec!(5.0), dec!(3.3)),
                dec!(12.0),
                (dec!(58.0), dec!(50.0)),
            ),
            sl(
                "Drug X 50 mg",
                Some(("50 mg", dec!(50))),
                52,
                None,
                (dec!(6.7), dec!(6.7), dec!(6.7)),
                dec!(48.0),
                (dec!(59.0), dec!(52.0)),
            ),
            sl(
                "Drug X 150 mg",
                Some(("150 mg", dec!(150))),
                40,
                None,
                (dec!(21.7), dec!(16.7), dec!(26.7)),
                dec!(38.0),
                (dec!(64.5), dec!(65.0)),
            ),
        ];
        let liab = TargetSafetyLiability {
            event: "Hepatotoxicity / ALT elevation".into(),
            event_id: None,
            datasource: Some("Force".into()),
            literature: None,
            url: None,
            effects: vec![],
            tissues: vec!["liver".into()],
        };
        let au = audit_intra_trial_safety(
            &arms,
            &["Alanine aminotransferase increased".into()],
            &[liab],
            &[FaersReactionCount {
                term: "HEPATOTOXICITY".into(),
                count: 420,
            }],
        );
        assert_eq!(au.overall_risk_tier, RiskTier::High);
        let ks: Vec<_> = au.flags.iter().map(|f| f.kind).collect();
        for k in [
            ToxicityCliff,
            NonMonotonicDoseResponse,
            AeDropoutAsymmetry,
            LoeDropoutSurge,
            BaselineArmImbalance,
            TargetOrganOverlap,
        ] {
            assert!(ks.contains(&k));
        }
        assert!(au.overlapping_organs.contains(&"Hepatic".into()));
    }

    fn base_ro(
        tl: &str,
        src: ReadoutSource,
        ep: &str,
        et: ReadoutEndpointType,
        p: Decimal,
        arms: Vec<ReadoutArmResult>,
    ) -> TrialReadout {
        let now = Utc::now();
        TrialReadout {
            id: TrialReadoutId::new(),
            trial_id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: Some(DrugProgramId::new()),
            title: tl.into(),
            readout_date: None,
            source: src,
            source_url: None,
            is_interim: false,
            primary_endpoint_name: ep.into(),
            endpoint_type: et,
            analysis_population: ReadoutAnalysisPopulation::Itt,
            effect_size_label: String::new(),
            hazard_ratio: None,
            ci_lower: None,
            ci_upper: None,
            p_value: Some(p),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms,
            raw_notes: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bench(
        pid: DrugProgramId,
        lbl: &str,
        cite: &str,
        ep: &str,
        tw: Decimal,
        line: &str,
        (val, sd, n): (Decimal, Option<Decimal>, i64),
        (bin, hib): (bool, bool),
    ) -> CuratedControlBenchmark {
        CuratedControlBenchmark {
            id: ControlBenchmarkId::new(),
            program_id: pid,
            label: lbl.into(),
            source_citation: cite.into(),
            endpoint_name: ep.into(),
            timepoint_weeks: Some(tw),
            line_of_therapy: line.into(),
            control_rate_or_mean: val,
            control_sd: sd,
            control_n: n,
            is_binary_rate: bin,
            higher_is_better: hib,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn binary_curated_control_stress_test_flips_weak_control_win() {
        let r = base_ro(
            "Phase 2 Readout",
            ReadoutSource::CtgovResults,
            "ACR20 at Week 12",
            ReadoutEndpointType::Binary,
            dec!(0.012),
            vec![
                ReadoutArmResult {
                    arm_name: "Drug X 100 mg".into(),
                    is_control: false,
                    enrolled_n: Some(60),
                    analyzed_n: Some(60),
                    response_rate_pct: Some(dec!(45.0)),
                    ..Default::default()
                },
                ReadoutArmResult {
                    arm_name: "Placebo".into(),
                    is_control: true,
                    enrolled_n: Some(60),
                    analyzed_n: Some(60),
                    response_rate_pct: Some(dec!(20.0)),
                    ..Default::default()
                },
            ],
        );
        let b = bench(
            r.program_id.unwrap(),
            "Historical Phase 3 Placebo Pool",
            "FDA Label Pool",
            "ACR20 at Week 12",
            dec!(12),
            "2L",
            (dec!(36.0), None, 120),
            (true, true),
        );
        let res = stress_test_against_curated_control(&r, &b);
        assert!(
            res.test_method == CSTM::TwoProportionZ
                && res.flips_significance
                && res.verdict == FlipsNegative
                && res.recomputed_p_value.unwrap() > dec!(0.10)
        );
    }

    #[test]
    fn continuous_curated_control_welch_t_test_holds_for_strong_signal() {
        let r = base_ro(
            "Obesity Phase 2",
            ReadoutSource::PressRelease,
            "Body Weight Change % at Week 13",
            ReadoutEndpointType::Continuous,
            dec!(0.0001),
            vec![ReadoutArmResult {
                arm_name: "VK2735 15 mg".into(),
                is_control: false,
                enrolled_n: Some(35),
                analyzed_n: Some(35),
                mean_change: Some(dec!(-14.7)),
                sd: Some(dec!(4.2)),
                ..Default::default()
            }],
        );
        let b = bench(
            r.program_id.unwrap(),
            "Tirzepatide Historical Placebo",
            "SURMOUNT-1",
            "Body Weight Change %",
            dec!(13),
            "1L",
            (dec!(-2.5), Some(dec!(3.8)), 80),
            (false, false),
        );
        let res = stress_test_against_curated_control(&r, &b);
        assert!(
            res.test_method == CSTM::WelchT
                && !res.flips_significance
                && res.verdict == Holds
                && res.recomputed_p_value.unwrap() <= dec!(0.001)
        );
    }

    #[test]
    fn exposure_normalized_tolerability_exposes_short_followup_hidden_intolerance() {
        let mk = |nm: &str, ae, fu, dr, di, nw| ArmSafetySlice {
            arm_name: nm.into(),
            started_n: Some(60),
            ae_dropout_n: Some(ae),
            median_follow_up_months: Some(fu),
            dose_reductions_n: Some(dr),
            dose_interruptions_n: Some(di),
            non_pd_consent_withdrawals_n: Some(nw),
            ..Default::default()
        };
        let res = compute_exposure_normalized_tolerability(
            &[
                mk("ADC-X 5.4 mg/kg", 5, dec!(4.0), 14, 18, 6),
                mk("Placebo", 2, dec!(12.0), 2, 3, 1),
            ],
            None,
        );
        assert!(
            res.len() == 2
                && res[0].patient_years_exposure == dec!(20.00)
                && res[0].total_tolerability_events == 43
                && res[0].events_per_patient_year == dec!(2.15)
                && res[0].discontinuation_plus_withdrawal_per_py == dec!(0.55)
                && res[0].risk_tier == RiskTier::High
        );
        assert!(
            res[1].patient_years_exposure == dec!(60.00)
                && res[1].events_per_patient_year == dec!(0.13)
                && res[1].risk_tier == RiskTier::Low
        );
    }

    #[test]
    fn four_month_adc_followup_triggers_ild_immature_safety_window_trap() {
        let imm = evaluate_follow_up_maturity(dec!(4.0), "HER2-directed ADC", None);
        let fl = imm[0].flag.as_ref().expect("flag");
        assert!(
            imm.len() == 1
                && imm[0].is_immature
                && imm[0].benchmark_onset_months == dec!(4.5)
                && fl.kind == ImmatureSafetyWindow
                && fl.severity == Warning
        );
        assert_eq!(
            evaluate_follow_up_maturity(dec!(2.5), "ADC", None)[0]
                .flag
                .as_ref()
                .unwrap()
                .severity,
            Critical
        );
        let mat = evaluate_follow_up_maturity(dec!(10.0), "ADC", None);
        assert!(!mat[0].is_immature && mat[0].flag.is_none());
        for (m, cls) in [
            (dec!(2.5), "Oral TKI"),
            (dec!(4.0), "CD3 Bispecific"),
            (dec!(3.0), "PD-1 Checkpoint"),
        ] {
            assert!(evaluate_follow_up_maturity(m, cls, None)[0].is_immature);
        }
    }

    #[test]
    fn deconvolves_on_target_class_ceiling_vs_off_target_chemical_liability() {
        let nt = |o: &str, t: &str, rna, p| NormalTissueExpression {
            gene_symbol: "ERBB2".into(),
            organ: o.into(),
            tissue_name: t.into(),
            rna_tpm: Some(rna),
            protein_level: Some(p),
            source: "gtex_v2+hpa".into(),
        };
        let expr = vec![
            nt("Pulmonary", "Lung", dec!(46.8), ExpressionLevel::High),
            nt("Hepatic", "Liver", dec!(1.8), ExpressionLevel::None),
        ];
        let ko = TargetSafetyLiability {
            event: "Interstitial lung disease".into(),
            event_id: None,
            datasource: Some("Force".into()),
            literature: None,
            url: None,
            effects: vec![],
            tissues: vec!["lung".into()],
        };
        let out = deconvolve_ae_organ_origin(
            &[
                "Interstitial lung disease".into(),
                "Hepatotoxicity".into(),
                "Fatigue".into(),
            ],
            &expr,
            &[ko],
        );
        assert!(
            out.len() == 3
                && out[0].origin_tag == OnTargetClassCeiling
                && out[1].origin_tag == OffTargetChemicalLiability
                && out[2].origin_tag == Indeterminate
        );
        assert!(
            !out[0].matched_tissues.is_empty()
                && !out[0].matched_knockout_phenotypes.is_empty()
                && out[1].matched_tissues.is_empty()
        );
    }

    #[test]
    fn legacy_trial_safety_profile_json_deserializes_backward_compatibly() {
        let val = serde_json::json!({ "trial_id": ClinicalTrialId::new().to_string(), "nct_id": "NCT09999999", "arms": [{"arm_name": "Drug A 100 mg", "started_n": 50, "sae_rate_pct": "12.0"}], "sae_terms": ["Pneumonitis"], "source": "ctgov_results", "fetched_at": Utc::now().to_rfc3339() });
        let p: TrialSafetyProfile = serde_json::from_value(val).unwrap();
        assert!(
            p.arms.len() == 1
                && p.arms[0].median_follow_up_months.is_none()
                && p.arms[0].dose_reductions_n.is_none()
                && p.effective_median_follow_up_months().is_none()
        );
    }
}
