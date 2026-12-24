use rust_decimal::{Decimal, dec};

use crate::domain::competitive_matrix::{
    AssessmentMethod as AM, CompetitiveMatrixReport, CompetitiveMatrixRow, CompetitiveProgramEntry,
    ConfounderLedgerItem, ConfounderTilt::*, DebiasedComparisonResult, GeographyMix as GM,
    StudyDesignType as SD, TherapeuticAreaWeighting as TAW, TranslationHaircut,
};
use crate::engine::math::{has_pipe, pick};

const Z: Decimal = Decimal::ZERO;

fn weights_for_ta(ta: TAW) -> [Decimal; 10] {
    match ta {
        TAW::Oncology => [
            dec!(20),
            dec!(15),
            dec!(18),
            dec!(12),
            Z,
            dec!(5),
            dec!(12),
            dec!(10),
            dec!(3),
            dec!(5),
        ],
        TAW::Immunology => [
            dec!(10),
            Z,
            Z,
            Z,
            dec!(40),
            dec!(20),
            dec!(5),
            dec!(15),
            dec!(5),
            dec!(5),
        ],
        TAW::CnsGeneral => [
            dec!(10),
            dec!(15),
            Z,
            Z,
            Z,
            dec!(30),
            dec!(10),
            dec!(20),
            dec!(10),
            dec!(5),
        ],
    }
}

/// Builds a multi-program competitive matrix and runs pairwise cross-trial de-biasing.
#[must_use]
pub fn compare_head_to_head(
    entries: &[CompetitiveProgramEntry],
    ta: TAW,
) -> CompetitiveMatrixReport {
    if entries.is_empty() {
        return CompetitiveMatrixReport {
            therapeutic_area: ta,
            candidate_name: String::new(),
            matrix_rows: Vec::new(),
            pairwise_comparisons: Vec::new(),
            summary: "No competitive programs supplied.".into(),
        };
    }
    let ci = entries.iter().position(|e| e.is_candidate).unwrap_or(0);
    let cand = &entries[ci];
    let matrix_rows = entries
        .iter()
        .enumerate()
        .map(|(i, e)| CompetitiveMatrixRow {
            program_name: e.program_name.clone(),
            sponsor: e.sponsor.clone(),
            trial_name: e.trial_name.clone(),
            phase: e.phase.clone(),
            is_candidate: i == ci,
            endpoint_name: e.endpoint_name.clone(),
            efficacy_value: e.efficacy_value,
            efficacy_unit: e.efficacy_unit.clone(),
            sample_size_n: e.sample_size_n,
            grade3_plus_ae_pct: e.grade3_plus_ae_pct,
            ae_discontinuation_pct: e.ae_discontinuation_pct,
            dosing_schedule: e.dosing_schedule.clone(),
            dosing_convenience_score: e
                .dosing_convenience_score
                .unwrap_or_else(|| infer_dosing_convenience_score(&e.dosing_schedule)),
            estimated_launch_year: e.estimated_launch_year,
            study_design: e.baseline.study_design,
            assessment_method: e.baseline.assessment_method,
        })
        .collect();
    let pairs: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != ci)
        .map(|(_, c)| compare_pair_debiased(cand, c, ta))
        .collect();
    let (surv, max_cpi, pn) = (
        pairs
            .iter()
            .filter(|c| c.advantage_survives_debiasing)
            .count(),
        pairs
            .iter()
            .map(|c| c.cherry_pick_index)
            .max()
            .unwrap_or(Z)
            .round_dp(1),
        pairs.len(),
    );
    let summary = if pairs.is_empty() {
        format!(
            "{} listed without comparators; add >=1 SoC or rival program to compute de-biased deltas.",
            cand.program_name
        )
    } else {
        format!(
            "{} vs {pn} comparator(s): de-biased lead holds in {surv}/{pn} pair(s) (max Cherry-Pick Index {max_cpi}).",
            cand.program_name
        )
    };
    CompetitiveMatrixReport {
        therapeutic_area: ta,
        candidate_name: cand.program_name.clone(),
        matrix_rows,
        pairwise_comparisons: pairs,
        summary,
    }
}

/// Pairwise cross-trial de-biaser comparing `candidate` against `comparator`.
#[must_use]
pub fn compare_pair_debiased(
    cand: &CompetitiveProgramEntry,
    comp: &CompetitiveProgramEntry,
    ta: TAW,
) -> DebiasedComparisonResult {
    let (w, sc) = (
        weights_for_ta(ta),
        pick(cand.efficacy_unit.trim() == "%", Decimal::ONE, dec!(0.15)),
    );
    let hd = (pick(
        cand.higher_is_better,
        cand.efficacy_value - comp.efficacy_value,
        comp.efficacy_value - cand.efficacy_value,
    ))
    .round_dp(2);
    let (mut ledger, mut haircuts, cb, rb) =
        (Vec::new(), Vec::new(), &cand.baseline, &comp.baseline);

    let mut rec = |dim: &str,
                   cv: String,
                   rv: String,
                   wt: Decimal,
                   tilt,
                   bias: Decimal,
                   rat: String,
                   cut: Option<(&str, Decimal, Decimal)>| {
        ledger.push(ConfounderLedgerItem {
            dimension: dim.into(),
            candidate_value: cv,
            comparator_value: rv,
            weight: wt,
            tilt,
            estimated_bias_pts: bias,
            rationale: rat.clone(),
        });
        if let Some((lbl, lo, hi)) = cut
            && bias != Z
        {
            haircuts.push(TranslationHaircut {
                label: lbl.into(),
                low_pts: lo,
                mid_pts: bias,
                high_pts: hi,
                rationale: rat,
            });
        }
    };

    if w[6] > Z && (cb.assessment_method != AM::Unknown || rb.assessment_method != AM::Unknown) {
        let s = |d: Decimal| (d * sc).round_dp(2);
        let (tilt, lo, mid, hi, rat) = match (cb.assessment_method, rb.assessment_method) {
            (AM::Inv, AM::Bicr) => (
                FavorsCandidate,
                s(dec!(5.0)),
                s(dec!(8.5)),
                s(dec!(12.0)),
                "Investigator-assessed ORR historically inflates response rates by 5–12 pts vs BICR.",
            ),
            (AM::Bicr, AM::Inv) => (
                FavorsComparator,
                s(dec!(-12.0)),
                s(dec!(-8.5)),
                s(dec!(-5.0)),
                "Candidate uses stricter BICR against comparator's INV read (credits candidate).",
            ),
            _ => (
                Neutral,
                Z,
                Z,
                Z,
                "Assessment methodology is matched or not directly discordant.",
            ),
        };
        rec(
            "Assessment Method (INV vs BICR)",
            cb.assessment_method.as_str().into(),
            rb.assessment_method.as_str().into(),
            w[6],
            tilt,
            mid,
            rat.into(),
            Some(("INV -> BICR Central Review Haircut", lo, hi)),
        );
    }

    if w[7] > Z && (cb.study_design != SD::Unknown || rb.study_design != SD::Unknown) {
        let s = |d: Decimal| (d * sc).round_dp(2);
        let (tilt, lo, mid, hi, rat) = if cb.study_design == SD::SingleArm
            && rb.study_design.is_randomized()
        {
            (
                FavorsCandidate,
                s(dec!(4.0)),
                s(dec!(7.0)),
                s(dec!(10.0)),
                "Single-arm Phase 1b/2a trials suffer selection/regression-to-mean compression of 4–10 pts in Phase 3 RCTs.",
            )
        } else if cb.study_design.is_randomized() && rb.study_design == SD::SingleArm {
            (
                FavorsComparator,
                s(dec!(-10.0)),
                s(dec!(-7.0)),
                s(dec!(-4.0)),
                "Candidate already cleared randomized controlled rigor vs single-arm comparator.",
            )
        } else {
            (
                Neutral,
                Z,
                Z,
                Z,
                "Study randomization design is comparable.",
            )
        };
        rec(
            "Study Design (Single-Arm vs RCT)",
            cb.study_design.as_str().into(),
            rb.study_design.as_str().into(),
            w[7],
            tilt,
            mid,
            rat.into(),
            Some(("Single-Arm -> RCT Compression Haircut", lo, hi)),
        );
    }

    let mut nc = |wt: Decimal,
                  vals: (Option<Decimal>, Option<Decimal>, bool, Decimal),
                  rates: (Decimal, Decimal, Decimal),
                  lbls: (&str, &str, &str),
                  msgs: (String, String, String)| {
        if wt <= Z {
            return;
        }
        let (Some(cv), Some(rv)) = (vals.0, vals.1) else {
            return;
        };
        let diff = pick(vals.2, cv - rv, rv - cv);
        let r = |d: Decimal, k: Decimal| (d * k * sc).round_dp(2);
        let (tilt, lo, mid, hi, rat) = if diff >= vals.3 {
            (
                FavorsCandidate,
                r(diff, rates.0),
                r(diff, rates.1),
                r(diff, rates.2),
                msgs.0,
            )
        } else if diff <= -vals.3 {
            let ad = diff.abs();
            (
                FavorsComparator,
                -r(ad, rates.2),
                -r(ad, rates.1),
                -r(ad, rates.0),
                msgs.1,
            )
        } else {
            (Neutral, Z, Z, Z, msgs.2)
        };
        rec(
            lbls.0,
            format!("{cv}{}", lbls.2),
            format!("{rv}{}", lbls.2),
            wt,
            tilt,
            mid,
            rat,
            Some((lbls.1, lo, hi)),
        );
    };

    if let (Some(cbn), Some(rbn)) = (cb.biologic_naive_pct, rb.biologic_naive_pct) {
        let diff = cbn - rbn;
        let (l, h, dp1) = (
            (diff * dec!(0.25) * sc).round_dp(2),
            (diff * dec!(0.45) * sc).round_dp(2),
            diff.round_dp(1),
        );
        nc(
            w[4],
            (Some(cbn), Some(rbn), true, dec!(10)),
            (dec!(0.25), dec!(0.35), dec!(0.45)),
            (
                "Biologic-Naive Share",
                "Biologic-Naive Enrichment Adjustment",
                "%",
            ),
            (
                format!(
                    "Candidate enrolled +{dp1} pp more biologic-naive patients ({cbn}% vs {rbn}%), inflating I&I response rates by ~{l}–{h} pts."
                ),
                format!(
                    "Candidate enrolled a more biologic-experienced cohort ({cbn}% vs {rbn}% biologic-naive), disadvantaging candidate headline efficacy."
                ),
                format!("Biologic-naive shares are balanced ({cbn}% vs {rbn}%)."),
            ),
        );
    }
    if let (Some(cpl), Some(rpl)) = (cb.median_prior_lines, rb.median_prior_lines) {
        nc(
            w[0],
            (Some(cpl), Some(rpl), false, dec!(0.8)),
            (dec!(3.0), dec!(5.0), dec!(7.0)),
            ("Median Prior Lines", "Prior-Line Imbalance Adjustment", ""),
            (
                format!(
                    "Candidate treated an earlier-line population ({cpl} vs {rpl} median prior lines)."
                ),
                format!(
                    "Candidate treated a more heavily pre-treated cohort ({cpl} vs {rpl} median prior lines)."
                ),
                format!("Median prior lines are comparable ({cpl} vs {rpl})."),
            ),
        );
    }
    if let (Some(clm), Some(rlm)) = (cb.liver_mets_pct, rb.liver_mets_pct) {
        let d1 = (rlm - clm).round_dp(1);
        nc(
            w[2],
            (Some(clm), Some(rlm), false, dec!(10)),
            (dec!(0.15), dec!(0.22), dec!(0.30)),
            (
                "Liver Metastases %",
                "Liver Metastases Prognostic Adjustment",
                "%",
            ),
            (
                format!(
                    "Candidate had {d1} pp fewer liver-metastasis patients ({clm}% vs {rlm}%), a strong positive prognostic skew."
                ),
                format!("Candidate enrolled higher liver-metastasis burden ({clm}% vs {rlm}%)."),
                format!("Liver metastasis burden is balanced ({clm}% vs {rlm}%)."),
            ),
        );
    }
    if let (Some(cbm), Some(rbm)) = (cb.brain_mets_pct, rb.brain_mets_pct) {
        nc(
            w[3],
            (Some(cbm), Some(rbm), false, dec!(8)),
            (dec!(0.12), dec!(0.18), dec!(0.25)),
            (
                "Brain Metastases %",
                "Brain Metastases Prognostic Adjustment",
                "%",
            ),
            (
                format!("Candidate excluded/under-enrolled brain metastases ({cbm}% vs {rbm}%)."),
                format!("Candidate carried higher CNS/brain metastasis burden ({cbm}% vs {rbm}%)."),
                format!("Brain metastasis share is balanced ({cbm}% vs {rbm}%)."),
            ),
        );
    }
    if let (Some(cec), Some(rv)) = (cb.ecog_0_pct, rb.ecog_0_pct) {
        nc(
            w[1],
            (Some(cec), Some(rv), true, dec!(10)),
            (dec!(0.10), dec!(0.15), dec!(0.22)),
            (
                "ECOG 0 Performance Status %",
                "ECOG 0 Performance Status Adjustment",
                "%",
            ),
            (
                format!("Candidate enrolled a healthier ECOG 0 cohort ({cec}% vs {rv}%)."),
                format!("Candidate enrolled fewer ECOG 0 patients ({cec}% vs {rv}%)."),
                format!("ECOG 0 share is balanced ({cec}% vs {rv}%)."),
            ),
        );
    }
    if w[5] > Z
        && let (Some(cs), Some(rs)) = (cb.baseline_severity_score, rb.baseline_severity_score)
        && rs > Z
    {
        let rd = (((rs - cs) / rs) * dec!(100)).round_dp(1);
        let (tilt, bias, rat) = if rd >= dec!(12) {
            (
                FavorsCandidate,
                (dec!(3.0) * sc).round_dp(2),
                format!("Candidate enrolled milder baseline severity ({cs} vs {rs})."),
            )
        } else if rd <= dec!(-12) {
            (
                FavorsComparator,
                (dec!(-3.0) * sc).round_dp(2),
                format!("Candidate enrolled more severe baseline disease ({cs} vs {rs})."),
            )
        } else {
            (
                Neutral,
                Z,
                format!("Baseline severity scores are comparable ({cs} vs {rs})."),
            )
        };
        rec(
            "Baseline Disease Severity",
            format!("{cs}"),
            format!("{rs}"),
            w[5],
            tilt,
            bias,
            rat,
            None,
        );
    }
    if w[8] > Z && (cb.geography_mix != GM::Unknown || rb.geography_mix != GM::Unknown) {
        let narrow = matches!(cb.geography_mix, GM::SingleRegion | GM::AsiaMajority)
            && matches!(rb.geography_mix, GM::Global | GM::UsEuMajority);
        let (tilt, rat) = pick(
            narrow,
            (
                FavorsCandidate,
                "Single-region/Asia-only cohorts often show lower placebo noise and higher response rates than global multiregional Phase 3 studies.",
            ),
            (
                Neutral,
                "Geographic enrollment mix does not show a major single-region vs global skew.",
            ),
        );
        rec(
            "Geography Mix",
            cb.geography_mix.as_str().into(),
            rb.geography_mix.as_str().into(),
            w[8],
            tilt,
            Z,
            rat.into(),
            None,
        );
    }
    if w[9] > Z && (cb.biomarker_cutoff.is_some() || rb.biomarker_cutoff.is_some()) {
        let (cbm, rbm) = (
            cb.biomarker_cutoff.as_deref().unwrap_or("All-comers"),
            rb.biomarker_cutoff.as_deref().unwrap_or("All-comers"),
        );
        let (tilt, rat) = match (!is_all_comers(cbm), !is_all_comers(rbm)) {
            (true, false) => (
                FavorsCandidate,
                format!(
                    "Candidate selected biomarker-enriched patients ({cbm}) vs comparator ({rbm})."
                ),
            ),
            (false, true) => (
                FavorsComparator,
                format!(
                    "Candidate tested all-comers ({cbm}) vs comparator's biomarker-enriched cohort ({rbm})."
                ),
            ),
            _ => (
                Neutral,
                format!("Biomarker selection is aligned ({cbm} vs {rbm})."),
            ),
        };
        rec(
            "Biomarker Cutoff",
            cbm.into(),
            rbm.into(),
            w[9],
            tilt,
            Z,
            rat,
            None,
        );
    }

    let (t_lo, t_mid, t_hi): (Decimal, Decimal, Decimal) = (
        haircuts.iter().map(|h| h.low_pts).sum(),
        haircuts.iter().map(|h| h.mid_pts).sum(),
        haircuts.iter().map(|h| h.high_pts).sum(),
    );
    let (d_lo, d_mid, d_hi) = (
        (hd - t_lo.max(t_hi)).round_dp(2),
        (hd - t_mid).round_dp(2),
        (hd - t_lo.min(t_hi)).round_dp(2),
    );
    let w_sum = |t| {
        ledger
            .iter()
            .filter(|i| i.tilt == t)
            .map(|i| i.weight)
            .sum::<Decimal>()
    };
    let (tot_w, fc_w, fr_w): (Decimal, _, _) = (
        ledger.iter().map(|i| i.weight).sum(),
        w_sum(FavorsCandidate),
        w_sum(FavorsComparator),
    );
    let cpi = if tot_w > Z {
        ((fc_w * dec!(100)) / tot_w).round_dp(1).clamp(Z, dec!(100))
    } else {
        Z
    };
    let overall_tilt = if fc_w > fr_w + dec!(5) {
        FavorsCandidate
    } else if fr_w > fc_w + dec!(5) {
        FavorsComparator
    } else {
        Neutral
    };
    let (surv, u) = (d_mid > Z, &cand.efficacy_unit);
    let verdict = if hd > Z && !surv {
        format!(
            "Apparent +{hd}{u} headline lead evaporates after de-biasing ({d_lo} to {d_hi}, mid {d_mid}; Cherry-Pick Index {cpi})."
        )
    } else if surv {
        format!(
            "Differentiation holds after de-biasing: headline {hd}{u} -> de-biased {d_lo} to {d_hi} (mid +{d_mid}; Cherry-Pick Index {cpi})."
        )
    } else {
        format!(
            "Candidate trails comparator on both headline ({hd}{u}) and de-biased ({d_mid}) efficacy."
        )
    };
    DebiasedComparisonResult {
        candidate_name: cand.program_name.clone(),
        comparator_name: comp.program_name.clone(),
        therapeutic_area: ta,
        endpoint_name: cand.endpoint_name.clone(),
        candidate_headline_efficacy: cand.efficacy_value,
        comparator_headline_efficacy: comp.efficacy_value,
        headline_delta: hd,
        debiased_delta_low: d_lo,
        debiased_delta_mid: d_mid,
        debiased_delta_high: d_hi,
        cherry_pick_index: cpi,
        overall_tilt,
        confounder_ledger: ledger,
        applied_haircuts: haircuts,
        advantage_survives_debiasing: surv,
        verdict,
    }
}

fn is_all_comers(cutoff: &str) -> bool {
    let lo = cutoff.trim().to_ascii_lowercase();
    lo.is_empty() || lo == "none" || has_pipe(&lo, "all-comer|all comer|unselected")
}

/// Heuristic 0–100 dosing convenience score when an explicit score is not supplied.
#[must_use]
pub fn infer_dosing_convenience_score(schedule: &str) -> Decimal {
    let lo = schedule.to_ascii_lowercase();
    let base = if has_pipe(&lo, "po|oral") {
        dec!(85)
    } else if has_pipe(&lo, "sc|subq|subcutaneous") {
        dec!(70)
    } else if has_pipe(&lo, "iv|infusion") {
        dec!(45)
    } else {
        dec!(60)
    };
    let freq = if has_pipe(&lo, "q12w|q8w|q6m") {
        dec!(15)
    } else if has_pipe(&lo, "q4w|monthly") {
        dec!(10)
    } else if has_pipe(&lo, "q2w|qw|weekly|qd|daily") {
        dec!(5)
    } else if has_pipe(&lo, "bid|tid") {
        dec!(-10)
    } else {
        Z
    };
    (base + freq).clamp(Z, dec!(100))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::competitive_matrix::TrialBaselineVector;

    fn ent(
        n: (&str, &str, &str, &str),
        cand: bool,
        ep: (&str, Decimal, i64),
        ae: (Decimal, Decimal, &str, i32),
        baseline: TrialBaselineVector,
    ) -> CompetitiveProgramEntry {
        CompetitiveProgramEntry {
            program_name: n.0.into(),
            sponsor: n.1.into(),
            trial_name: n.2.into(),
            phase: n.3.into(),
            is_candidate: cand,
            endpoint_name: ep.0.into(),
            efficacy_value: ep.1,
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: ep.2,
            grade3_plus_ae_pct: Some(ae.0),
            ae_discontinuation_pct: Some(ae.1),
            dosing_schedule: ae.2.into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(ae.3),
            baseline,
        }
    }

    #[test]
    fn pasi90_biologic_naive_enrichment_erases_apparent_55_vs_45_lead() {
        let cand = ent(
            ("IL23-Next", "BioUpstart", "P2a Open-Label", "Phase 2a"),
            true,
            ("PASI-90 at Week 16", dec!(55.0), 45),
            (dec!(4.4), dec!(2.2), "PO QD", 2029),
            TrialBaselineVector {
                biologic_naive_pct: Some(dec!(80.0)),
                baseline_severity_score: Some(dec!(18.5)),
                study_design: SD::SingleArm,
                geography_mix: GM::SingleRegion,
                ..Default::default()
            },
        );
        let comp = ent(
            ("SoC-mAb", "BigPharma", "PIVOTAL-3", "Phase 3"),
            false,
            ("PASI-90 at Week 16", dec!(45.0), 320),
            (dec!(5.1), dec!(3.0), "SC Q8W", 2022),
            TrialBaselineVector {
                biologic_naive_pct: Some(dec!(40.0)),
                baseline_severity_score: Some(dec!(20.0)),
                study_design: SD::RandomizedDoubleBlind,
                geography_mix: GM::Global,
                ..Default::default()
            },
        );
        let r = compare_head_to_head(&[cand, comp], TAW::Immunology);
        let c = &r.pairwise_comparisons[0];
        assert!(
            (r.matrix_rows.len(), r.pairwise_comparisons.len()) == (2, 1)
                && !c.advantage_survives_debiasing
                && c.debiased_delta_mid < Z
                && c.cherry_pick_index >= dec!(60.0)
        );
        assert!((c.headline_delta, c.overall_tilt) == (dec!(10.00), FavorsCandidate));
        assert!(
            c.applied_haircuts
                .iter()
                .any(|h| h.label.contains("Biologic-Naive"))
                && c.applied_haircuts
                    .iter()
                    .any(|h| h.label.contains("Single-Arm"))
        );
    }

    #[test]
    fn oncology_single_arm_inv_vs_randomized_bicr_applies_transparent_haircuts() {
        let cand = ent(
            ("ONC-ADC", "BiotechA", "Phase 1b Expansion", "Phase 1b"),
            true,
            ("ORR", dec!(52.0), 40),
            (dec!(42.0), dec!(12.5), "IV Q3W", 2028),
            TrialBaselineVector {
                median_prior_lines: Some(dec!(1.0)),
                ecog_0_pct: Some(dec!(65.0)),
                liver_mets_pct: Some(dec!(15.0)),
                brain_mets_pct: Some(dec!(5.0)),
                assessment_method: AM::Inv,
                study_design: SD::SingleArm,
                biomarker_cutoff: Some("IHC 3+ only".into()),
                ..Default::default()
            },
        );
        let soc = ent(
            ("SoC-ADC", "BigOnc", "DESTINY-P3", "Phase 3"),
            false,
            ("ORR", dec!(40.0), 260),
            (dec!(46.0), dec!(14.0), "IV Q3W", 2023),
            TrialBaselineVector {
                median_prior_lines: Some(dec!(2.0)),
                ecog_0_pct: Some(dec!(45.0)),
                liver_mets_pct: Some(dec!(35.0)),
                brain_mets_pct: Some(dec!(18.0)),
                assessment_method: AM::Bicr,
                study_design: SD::RandomizedOpenLabel,
                biomarker_cutoff: Some("All-comers".into()),
                ..Default::default()
            },
        );
        let c = compare_pair_debiased(&cand, &soc, TAW::Oncology);
        let inv = c
            .applied_haircuts
            .iter()
            .find(|h| h.label.contains("INV -> BICR"))
            .unwrap();
        assert!(
            !c.advantage_survives_debiasing
                && c.debiased_delta_high < c.headline_delta
                && c.debiased_delta_low < c.debiased_delta_mid
        );
        assert!(
            (
                c.headline_delta,
                c.cherry_pick_index,
                inv.low_pts,
                inv.high_pts
            ) == (dec!(12.00), dec!(100.0), dec!(5.00), dec!(12.00))
        );
    }

    #[test]
    fn candidate_in_harder_population_receives_credit_and_zero_cherry_pick_index() {
        let cand = ent(
            ("ToughPop-Drug", "BiotechB", "Phase 3 Global", "Phase 3"),
            true,
            ("ORR", dec!(42.0), 220),
            (dec!(30.0), dec!(8.0), "PO QD", 2027),
            TrialBaselineVector {
                median_prior_lines: Some(dec!(3.0)),
                liver_mets_pct: Some(dec!(45.0)),
                assessment_method: AM::Bicr,
                study_design: SD::RandomizedDoubleBlind,
                ..Default::default()
            },
        );
        let riv = ent(
            ("EasyPop-Rival", "RivalCo", "Phase 2 Single-Arm", "Phase 2"),
            false,
            ("ORR", dec!(46.0), 55),
            (dec!(35.0), dec!(11.0), "IV Q2W", 2028),
            TrialBaselineVector {
                median_prior_lines: Some(dec!(1.5)),
                liver_mets_pct: Some(dec!(20.0)),
                assessment_method: AM::Inv,
                study_design: SD::SingleArm,
                ..Default::default()
            },
        );
        let c = compare_pair_debiased(&cand, &riv, TAW::Oncology);
        assert!(
            c.advantage_survives_debiasing
                && c.debiased_delta_mid > Z
                && (c.headline_delta, c.cherry_pick_index, c.overall_tilt)
                    == (dec!(-4.00), dec!(0.0), FavorsComparator)
        );
    }
}
