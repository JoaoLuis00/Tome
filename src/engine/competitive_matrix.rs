//! Pure, zero-I/O Head-to-Head Competitive Matrix & Cross-Trial De-Biaser
//! (Phase 9A Feature #3).
//!
//! - Builds a structured multi-program competitive matrix across efficacy,
//!   safety, dosing convenience, timeline, and study design.
//! - Computes a therapeutic-area-weighted **Confounder Ledger** &
//!   **Cherry-Pick Index** (0–100) for every candidate-vs-comparator pair.
//! - Applies transparent empirical translation haircuts (e.g., INV→BICR
//!   5–12 pt ORR drop, Single-Arm→RCT 4–10 pt compression, biologic-naive
//!   enrichment in I&I, and oncology prognostic imbalances) so both headline
//!   delta and de-biased head-to-head ranges are surfaced deterministically.

use rust_decimal::{Decimal, dec};

use crate::domain::competitive_matrix::{
    AssessmentMethod, CompetitiveMatrixReport, CompetitiveMatrixRow, CompetitiveProgramEntry,
    ConfounderLedgerItem, ConfounderTilt, DebiasedComparisonResult, GeographyMix, StudyDesignType,
    TherapeuticAreaWeighting, TranslationHaircut,
};

struct TaWeights {
    prior_lines: Decimal,
    ecog_0: Decimal,
    liver_mets: Decimal,
    brain_mets: Decimal,
    biologic_naive: Decimal,
    baseline_severity: Decimal,
    assessment_method: Decimal,
    study_design: Decimal,
    geography_mix: Decimal,
    biomarker_cutoff: Decimal,
}

fn weights_for_ta(ta: TherapeuticAreaWeighting) -> TaWeights {
    match ta {
        TherapeuticAreaWeighting::Oncology => TaWeights {
            prior_lines: dec!(20),
            ecog_0: dec!(15),
            liver_mets: dec!(18),
            brain_mets: dec!(12),
            biologic_naive: dec!(0),
            baseline_severity: dec!(5),
            assessment_method: dec!(12),
            study_design: dec!(10),
            geography_mix: dec!(3),
            biomarker_cutoff: dec!(5),
        },
        TherapeuticAreaWeighting::Immunology => TaWeights {
            prior_lines: dec!(10),
            ecog_0: dec!(0),
            liver_mets: dec!(0),
            brain_mets: dec!(0),
            biologic_naive: dec!(40),
            baseline_severity: dec!(20),
            assessment_method: dec!(5),
            study_design: dec!(15),
            geography_mix: dec!(5),
            biomarker_cutoff: dec!(5),
        },
        TherapeuticAreaWeighting::CnsGeneral => TaWeights {
            prior_lines: dec!(10),
            ecog_0: dec!(15),
            liver_mets: dec!(0),
            brain_mets: dec!(0),
            biologic_naive: dec!(0),
            baseline_severity: dec!(30),
            assessment_method: dec!(10),
            study_design: dec!(20),
            geography_mix: dec!(10),
            biomarker_cutoff: dec!(5),
        },
    }
}

/// Builds a multi-program competitive matrix and runs pairwise cross-trial
/// de-biasing between the designated candidate (`is_candidate == true`, or the
/// first entry if none is marked) and every other comparator program.
#[must_use]
pub fn compare_head_to_head(
    entries: &[CompetitiveProgramEntry],
    therapeutic_area: TherapeuticAreaWeighting,
) -> CompetitiveMatrixReport {
    if entries.is_empty() {
        return CompetitiveMatrixReport {
            therapeutic_area,
            candidate_name: String::new(),
            matrix_rows: Vec::new(),
            pairwise_comparisons: Vec::new(),
            summary: "No competitive programs supplied.".into(),
        };
    }

    let candidate_idx = entries.iter().position(|e| e.is_candidate).unwrap_or(0);
    let candidate = &entries[candidate_idx];

    let matrix_rows: Vec<CompetitiveMatrixRow> = entries
        .iter()
        .enumerate()
        .map(|(idx, e)| CompetitiveMatrixRow {
            program_name: e.program_name.clone(),
            sponsor: e.sponsor.clone(),
            trial_name: e.trial_name.clone(),
            phase: e.phase.clone(),
            is_candidate: idx == candidate_idx,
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

    let pairwise_comparisons: Vec<DebiasedComparisonResult> = entries
        .iter()
        .enumerate()
        .filter(|&(idx, _)| idx != candidate_idx)
        .map(|(_, comp)| compare_pair_debiased(candidate, comp, therapeutic_area))
        .collect();

    let surviving = pairwise_comparisons
        .iter()
        .filter(|c| c.advantage_survives_debiasing)
        .count();
    let max_cpi = pairwise_comparisons
        .iter()
        .map(|c| c.cherry_pick_index)
        .max()
        .unwrap_or(Decimal::ZERO);

    let summary = if pairwise_comparisons.is_empty() {
        format!(
            "{} listed without comparators; add >=1 SoC or rival program to compute de-biased deltas.",
            candidate.program_name
        )
    } else {
        format!(
            "{} vs {} comparator(s): de-biased lead holds in {}/{} pair(s) (max Cherry-Pick Index {}).",
            candidate.program_name,
            pairwise_comparisons.len(),
            surviving,
            pairwise_comparisons.len(),
            max_cpi.round_dp(1)
        )
    };

    CompetitiveMatrixReport {
        therapeutic_area,
        candidate_name: candidate.program_name.clone(),
        matrix_rows,
        pairwise_comparisons,
        summary,
    }
}

/// Pairwise cross-trial de-biaser comparing `candidate` against `comparator`.
#[must_use]
pub fn compare_pair_debiased(
    candidate: &CompetitiveProgramEntry,
    comparator: &CompetitiveProgramEntry,
    therapeutic_area: TherapeuticAreaWeighting,
) -> DebiasedComparisonResult {
    let weights = weights_for_ta(therapeutic_area);
    let is_pct = candidate.efficacy_unit.trim() == "%";
    let scale = if is_pct { Decimal::ONE } else { dec!(0.15) };

    let headline_delta = if candidate.higher_is_better {
        (candidate.efficacy_value - comparator.efficacy_value).round_dp(2)
    } else {
        (comparator.efficacy_value - candidate.efficacy_value).round_dp(2)
    };

    let mut ledger: Vec<ConfounderLedgerItem> = Vec::new();
    let mut haircuts: Vec<TranslationHaircut> = Vec::new();

    // 1. Assessment Method (INV vs BICR)
    if weights.assessment_method > Decimal::ZERO
        && (candidate.baseline.assessment_method != AssessmentMethod::Unknown
            || comparator.baseline.assessment_method != AssessmentMethod::Unknown)
    {
        let (tilt, low, mid, high, rationale): (_, _, _, _, String) = match (
            candidate.baseline.assessment_method,
            comparator.baseline.assessment_method,
        ) {
            (AssessmentMethod::Inv, AssessmentMethod::Bicr) => (
                ConfounderTilt::FavorsCandidate,
                (dec!(5.0) * scale).round_dp(2),
                (dec!(8.5) * scale).round_dp(2),
                (dec!(12.0) * scale).round_dp(2),
                "Investigator-assessed ORR historically inflates response rates by 5–12 pts vs BICR.".into(),
            ),
            (AssessmentMethod::Bicr, AssessmentMethod::Inv) => (
                ConfounderTilt::FavorsComparator,
                (dec!(-12.0) * scale).round_dp(2),
                (dec!(-8.5) * scale).round_dp(2),
                (dec!(-5.0) * scale).round_dp(2),
                "Candidate uses stricter BICR against comparator's INV read (credits candidate).".into(),
            ),
            _ => (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                "Assessment methodology is matched or not directly discordant.".into(),
            ),
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Assessment Method (INV vs BICR)".into(),
            candidate_value: candidate.baseline.assessment_method.as_str().into(),
            comparator_value: comparator.baseline.assessment_method.as_str().into(),
            weight: weights.assessment_method,
            tilt,
            estimated_bias_pts: mid,
            rationale: rationale.clone(),
        });
        if mid != Decimal::ZERO {
            haircuts.push(TranslationHaircut {
                label: "INV -> BICR Central Review Haircut".into(),
                low_pts: low,
                mid_pts: mid,
                high_pts: high,
                rationale,
            });
        }
    }

    // 2. Study Design (Single-Arm vs RCT)
    if weights.study_design > Decimal::ZERO
        && (candidate.baseline.study_design != StudyDesignType::Unknown
            || comparator.baseline.study_design != StudyDesignType::Unknown)
    {
        let cand_single = candidate.baseline.study_design == StudyDesignType::SingleArm;
        let comp_rct = comparator.baseline.study_design.is_randomized();
        let cand_rct = candidate.baseline.study_design.is_randomized();
        let comp_single = comparator.baseline.study_design == StudyDesignType::SingleArm;

        let (tilt, low, mid, high, rationale): (_, _, _, _, String) = if cand_single && comp_rct {
            (
                ConfounderTilt::FavorsCandidate,
                (dec!(4.0) * scale).round_dp(2),
                (dec!(7.0) * scale).round_dp(2),
                (dec!(10.0) * scale).round_dp(2),
                "Single-arm Phase 1b/2a trials suffer selection/regression-to-mean compression of 4–10 pts in Phase 3 RCTs.".into(),
            )
        } else if cand_rct && comp_single {
            (
                ConfounderTilt::FavorsComparator,
                (dec!(-10.0) * scale).round_dp(2),
                (dec!(-7.0) * scale).round_dp(2),
                (dec!(-4.0) * scale).round_dp(2),
                "Candidate already cleared randomized controlled rigor vs single-arm comparator."
                    .into(),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                "Study randomization design is comparable.".into(),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Study Design (Single-Arm vs RCT)".into(),
            candidate_value: candidate.baseline.study_design.as_str().into(),
            comparator_value: comparator.baseline.study_design.as_str().into(),
            weight: weights.study_design,
            tilt,
            estimated_bias_pts: mid,
            rationale: rationale.clone(),
        });
        if mid != Decimal::ZERO {
            haircuts.push(TranslationHaircut {
                label: "Single-Arm -> RCT Compression Haircut".into(),
                low_pts: low,
                mid_pts: mid,
                high_pts: high,
                rationale,
            });
        }
    }

    // 3. Biologic-Naive Share (Immunology / I&I primary confounder)
    if weights.biologic_naive > Decimal::ZERO
        && let (Some(c_bn), Some(r_bn)) = (
            candidate.baseline.biologic_naive_pct,
            comparator.baseline.biologic_naive_pct,
        )
    {
        let diff = c_bn - r_bn; // positive => candidate has more biologic-naive patients (easier)
        let (tilt, low, mid, high, rationale) = if diff >= dec!(10) {
            let l = (diff * dec!(0.25) * scale).round_dp(2);
            let m = (diff * dec!(0.35) * scale).round_dp(2);
            let h = (diff * dec!(0.45) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsCandidate,
                l,
                m,
                h,
                format!(
                    "Candidate enrolled +{} pp more biologic-naive patients ({c_bn}% vs {r_bn}%), inflating I&I response rates by ~{l}–{h} pts.",
                    diff.round_dp(1)
                ),
            )
        } else if diff <= dec!(-10) {
            let abs_d = diff.abs();
            let l = -(abs_d * dec!(0.45) * scale).round_dp(2);
            let m = -(abs_d * dec!(0.35) * scale).round_dp(2);
            let h = -(abs_d * dec!(0.25) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsComparator,
                l,
                m,
                h,
                format!(
                    "Candidate enrolled a more biologic-experienced cohort ({c_bn}% vs {r_bn}% biologic-naive), disadvantaging candidate headline efficacy."
                ),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                format!("Biologic-naive shares are balanced ({c_bn}% vs {r_bn}%)."),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Biologic-Naive Share".into(),
            candidate_value: format!("{c_bn}%"),
            comparator_value: format!("{r_bn}%"),
            weight: weights.biologic_naive,
            tilt,
            estimated_bias_pts: mid,
            rationale: rationale.clone(),
        });
        if mid != Decimal::ZERO {
            haircuts.push(TranslationHaircut {
                label: "Biologic-Naive Enrichment Adjustment".into(),
                low_pts: low,
                mid_pts: mid,
                high_pts: high,
                rationale,
            });
        }
    }

    // 4. Median Prior Lines of Therapy (lower = favors that arm)
    if weights.prior_lines > Decimal::ZERO
        && let (Some(c_pl), Some(r_pl)) = (
            candidate.baseline.median_prior_lines,
            comparator.baseline.median_prior_lines,
        )
    {
        let diff = r_pl - c_pl; // positive => candidate has fewer prior lines (easier)
        let (tilt, low, mid, high, rationale) = if diff >= dec!(0.8) {
            let l = (diff * dec!(3.0) * scale).round_dp(2);
            let m = (diff * dec!(5.0) * scale).round_dp(2);
            let h = (diff * dec!(7.0) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsCandidate,
                l,
                m,
                h,
                format!(
                    "Candidate treated an earlier-line population ({c_pl} vs {r_pl} median prior lines)."
                ),
            )
        } else if diff <= dec!(-0.8) {
            let abs_d = diff.abs();
            let l = -(abs_d * dec!(7.0) * scale).round_dp(2);
            let m = -(abs_d * dec!(5.0) * scale).round_dp(2);
            let h = -(abs_d * dec!(3.0) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsComparator,
                l,
                m,
                h,
                format!(
                    "Candidate treated a more heavily pre-treated cohort ({c_pl} vs {r_pl} median prior lines)."
                ),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                format!("Median prior lines are comparable ({c_pl} vs {r_pl})."),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Median Prior Lines".into(),
            candidate_value: format!("{c_pl}"),
            comparator_value: format!("{r_pl}"),
            weight: weights.prior_lines,
            tilt,
            estimated_bias_pts: mid,
            rationale: rationale.clone(),
        });
        if mid != Decimal::ZERO {
            haircuts.push(TranslationHaircut {
                label: "Prior-Line Imbalance Adjustment".into(),
                low_pts: low,
                mid_pts: mid,
                high_pts: high,
                rationale,
            });
        }
    }

    // 5. Liver Metastases % (lower = favors that arm in oncology)
    if weights.liver_mets > Decimal::ZERO
        && let (Some(c_lm), Some(r_lm)) = (
            candidate.baseline.liver_mets_pct,
            comparator.baseline.liver_mets_pct,
        )
    {
        let diff = r_lm - c_lm; // positive => candidate has fewer liver mets (easier)
        let (tilt, low, mid, high, rationale) = if diff >= dec!(10) {
            let l = (diff * dec!(0.15) * scale).round_dp(2);
            let m = (diff * dec!(0.22) * scale).round_dp(2);
            let h = (diff * dec!(0.30) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsCandidate,
                l,
                m,
                h,
                format!(
                    "Candidate had {} pp fewer liver-metastasis patients ({c_lm}% vs {r_lm}%), a strong positive prognostic skew.",
                    diff.round_dp(1)
                ),
            )
        } else if diff <= dec!(-10) {
            let abs_d = diff.abs();
            let l = -(abs_d * dec!(0.30) * scale).round_dp(2);
            let m = -(abs_d * dec!(0.22) * scale).round_dp(2);
            let h = -(abs_d * dec!(0.15) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsComparator,
                l,
                m,
                h,
                format!("Candidate enrolled higher liver-metastasis burden ({c_lm}% vs {r_lm}%)."),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                format!("Liver metastasis burden is balanced ({c_lm}% vs {r_lm}%)."),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Liver Metastases %".into(),
            candidate_value: format!("{c_lm}%"),
            comparator_value: format!("{r_lm}%"),
            weight: weights.liver_mets,
            tilt,
            estimated_bias_pts: mid,
            rationale: rationale.clone(),
        });
        if mid != Decimal::ZERO {
            haircuts.push(TranslationHaircut {
                label: "Liver Metastases Prognostic Adjustment".into(),
                low_pts: low,
                mid_pts: mid,
                high_pts: high,
                rationale,
            });
        }
    }

    // 6. Brain Metastases % (lower = favors that arm)
    if weights.brain_mets > Decimal::ZERO
        && let (Some(c_bm), Some(r_bm)) = (
            candidate.baseline.brain_mets_pct,
            comparator.baseline.brain_mets_pct,
        )
    {
        let diff = r_bm - c_bm;
        let (tilt, low, mid, high, rationale) = if diff >= dec!(8) {
            let l = (diff * dec!(0.12) * scale).round_dp(2);
            let m = (diff * dec!(0.18) * scale).round_dp(2);
            let h = (diff * dec!(0.25) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsCandidate,
                l,
                m,
                h,
                format!("Candidate excluded/under-enrolled brain metastases ({c_bm}% vs {r_bm}%)."),
            )
        } else if diff <= dec!(-8) {
            let abs_d = diff.abs();
            let l = -(abs_d * dec!(0.25) * scale).round_dp(2);
            let m = -(abs_d * dec!(0.18) * scale).round_dp(2);
            let h = -(abs_d * dec!(0.12) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsComparator,
                l,
                m,
                h,
                format!(
                    "Candidate carried higher CNS/brain metastasis burden ({c_bm}% vs {r_bm}%)."
                ),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                format!("Brain metastasis share is balanced ({c_bm}% vs {r_bm}%)."),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Brain Metastases %".into(),
            candidate_value: format!("{c_bm}%"),
            comparator_value: format!("{r_bm}%"),
            weight: weights.brain_mets,
            tilt,
            estimated_bias_pts: mid,
            rationale: rationale.clone(),
        });
        if mid != Decimal::ZERO {
            haircuts.push(TranslationHaircut {
                label: "Brain Metastases Prognostic Adjustment".into(),
                low_pts: low,
                mid_pts: mid,
                high_pts: high,
                rationale,
            });
        }
    }

    // 7. ECOG 0 % (higher = healthier patients = favors that arm)
    if weights.ecog_0 > Decimal::ZERO
        && let (Some(c_ec), Some(r_ec)) = (
            candidate.baseline.ecog_0_pct,
            comparator.baseline.ecog_0_pct,
        )
    {
        let diff = c_ec - r_ec;
        let (tilt, low, mid, high, rationale) = if diff >= dec!(10) {
            let l = (diff * dec!(0.10) * scale).round_dp(2);
            let m = (diff * dec!(0.15) * scale).round_dp(2);
            let h = (diff * dec!(0.22) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsCandidate,
                l,
                m,
                h,
                format!("Candidate enrolled a healthier ECOG 0 cohort ({c_ec}% vs {r_ec}%)."),
            )
        } else if diff <= dec!(-10) {
            let abs_d = diff.abs();
            let l = -(abs_d * dec!(0.22) * scale).round_dp(2);
            let m = -(abs_d * dec!(0.15) * scale).round_dp(2);
            let h = -(abs_d * dec!(0.10) * scale).round_dp(2);
            (
                ConfounderTilt::FavorsComparator,
                l,
                m,
                h,
                format!("Candidate enrolled fewer ECOG 0 patients ({c_ec}% vs {r_ec}%)."),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                format!("ECOG 0 share is balanced ({c_ec}% vs {r_ec}%)."),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "ECOG 0 Performance Status %".into(),
            candidate_value: format!("{c_ec}%"),
            comparator_value: format!("{r_ec}%"),
            weight: weights.ecog_0,
            tilt,
            estimated_bias_pts: mid,
            rationale: rationale.clone(),
        });
        if mid != Decimal::ZERO {
            haircuts.push(TranslationHaircut {
                label: "ECOG 0 Performance Status Adjustment".into(),
                low_pts: low,
                mid_pts: mid,
                high_pts: high,
                rationale,
            });
        }
    }

    // 8. Baseline Severity Score (lower = milder baseline disease)
    if weights.baseline_severity > Decimal::ZERO
        && let (Some(c_sev), Some(r_sev)) = (
            candidate.baseline.baseline_severity_score,
            comparator.baseline.baseline_severity_score,
        )
        && r_sev > Decimal::ZERO
    {
        let rel_diff_pct = (((r_sev - c_sev) / r_sev) * dec!(100)).round_dp(1);
        let (tilt, bias, rationale) = if rel_diff_pct >= dec!(12) {
            (
                ConfounderTilt::FavorsCandidate,
                (dec!(3.0) * scale).round_dp(2),
                format!("Candidate enrolled milder baseline severity ({c_sev} vs {r_sev})."),
            )
        } else if rel_diff_pct <= dec!(-12) {
            (
                ConfounderTilt::FavorsComparator,
                (dec!(-3.0) * scale).round_dp(2),
                format!("Candidate enrolled more severe baseline disease ({c_sev} vs {r_sev})."),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                Decimal::ZERO,
                format!("Baseline severity scores are comparable ({c_sev} vs {r_sev})."),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Baseline Disease Severity".into(),
            candidate_value: format!("{c_sev}"),
            comparator_value: format!("{r_sev}"),
            weight: weights.baseline_severity,
            tilt,
            estimated_bias_pts: bias,
            rationale,
        });
    }

    // 9. Geography Mix (SingleRegion / AsiaMajority vs Global)
    if weights.geography_mix > Decimal::ZERO
        && (candidate.baseline.geography_mix != GeographyMix::Unknown
            || comparator.baseline.geography_mix != GeographyMix::Unknown)
    {
        let cand_narrow = matches!(
            candidate.baseline.geography_mix,
            GeographyMix::SingleRegion | GeographyMix::AsiaMajority
        );
        let comp_global = matches!(
            comparator.baseline.geography_mix,
            GeographyMix::Global | GeographyMix::UsEuMajority
        );
        let (tilt, rationale) = if cand_narrow && comp_global {
            (
                ConfounderTilt::FavorsCandidate,
                "Single-region/Asia-only cohorts often show lower placebo noise and higher response rates than global multiregional Phase 3 studies.".into(),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                "Geographic enrollment mix does not show a major single-region vs global skew."
                    .into(),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Geography Mix".into(),
            candidate_value: candidate.baseline.geography_mix.as_str().into(),
            comparator_value: comparator.baseline.geography_mix.as_str().into(),
            weight: weights.geography_mix,
            tilt,
            estimated_bias_pts: Decimal::ZERO,
            rationale,
        });
    }

    // 10. Biomarker Cutoff Enrichment
    if weights.biomarker_cutoff > Decimal::ZERO
        && (candidate.baseline.biomarker_cutoff.is_some()
            || comparator.baseline.biomarker_cutoff.is_some())
    {
        let c_bm = candidate
            .baseline
            .biomarker_cutoff
            .as_deref()
            .unwrap_or("All-comers");
        let r_bm = comparator
            .baseline
            .biomarker_cutoff
            .as_deref()
            .unwrap_or("All-comers");
        let c_enriched = !is_all_comers(c_bm);
        let r_enriched = !is_all_comers(r_bm);
        let (tilt, rationale) = if c_enriched && !r_enriched {
            (
                ConfounderTilt::FavorsCandidate,
                format!(
                    "Candidate selected biomarker-enriched patients ({c_bm}) vs comparator ({r_bm})."
                ),
            )
        } else if !c_enriched && r_enriched {
            (
                ConfounderTilt::FavorsComparator,
                format!(
                    "Candidate tested all-comers ({c_bm}) vs comparator's biomarker-enriched cohort ({r_bm})."
                ),
            )
        } else {
            (
                ConfounderTilt::Neutral,
                format!("Biomarker selection is aligned ({c_bm} vs {r_bm})."),
            )
        };
        ledger.push(ConfounderLedgerItem {
            dimension: "Biomarker Cutoff".into(),
            candidate_value: c_bm.to_string(),
            comparator_value: r_bm.to_string(),
            weight: weights.biomarker_cutoff,
            tilt,
            estimated_bias_pts: Decimal::ZERO,
            rationale,
        });
    }

    // Aggregate haircuts
    let total_low: Decimal = haircuts.iter().map(|h| h.low_pts).sum();
    let total_mid: Decimal = haircuts.iter().map(|h| h.mid_pts).sum();
    let total_high: Decimal = haircuts.iter().map(|h| h.high_pts).sum();

    // Conservative bound subtracts max(total_low, total_high); optimistic subtracts min
    let max_haircut = total_low.max(total_high);
    let min_haircut = total_low.min(total_high);

    let debiased_delta_low = (headline_delta - max_haircut).round_dp(2);
    let debiased_delta_mid = (headline_delta - total_mid).round_dp(2);
    let debiased_delta_high = (headline_delta - min_haircut).round_dp(2);

    // Cherry-Pick Index (0–100): weighted share of evaluated confounder weight favoring candidate
    let total_weight: Decimal = ledger.iter().map(|i| i.weight).sum();
    let favors_cand_weight: Decimal = ledger
        .iter()
        .filter(|i| i.tilt == ConfounderTilt::FavorsCandidate)
        .map(|i| i.weight)
        .sum();
    let favors_comp_weight: Decimal = ledger
        .iter()
        .filter(|i| i.tilt == ConfounderTilt::FavorsComparator)
        .map(|i| i.weight)
        .sum();

    let cherry_pick_index = if total_weight > Decimal::ZERO {
        ((favors_cand_weight * dec!(100)) / total_weight)
            .round_dp(1)
            .clamp(Decimal::ZERO, dec!(100))
    } else {
        Decimal::ZERO
    };

    let overall_tilt = if favors_cand_weight > favors_comp_weight + dec!(5) {
        ConfounderTilt::FavorsCandidate
    } else if favors_comp_weight > favors_cand_weight + dec!(5) {
        ConfounderTilt::FavorsComparator
    } else {
        ConfounderTilt::Neutral
    };

    let advantage_survives_debiasing = debiased_delta_mid > Decimal::ZERO;

    let verdict = if headline_delta > Decimal::ZERO && !advantage_survives_debiasing {
        format!(
            "Apparent +{headline_delta}{} headline lead evaporates after de-biasing ({debiased_delta_low} to {debiased_delta_high}, mid {debiased_delta_mid}; Cherry-Pick Index {cherry_pick_index}).",
            candidate.efficacy_unit
        )
    } else if advantage_survives_debiasing {
        format!(
            "Differentiation holds after de-biasing: headline {headline_delta}{} -> de-biased {debiased_delta_low} to {debiased_delta_high} (mid +{debiased_delta_mid}; Cherry-Pick Index {cherry_pick_index}).",
            candidate.efficacy_unit
        )
    } else {
        format!(
            "Candidate trails comparator on both headline ({headline_delta}{}) and de-biased ({debiased_delta_mid}) efficacy.",
            candidate.efficacy_unit
        )
    };

    DebiasedComparisonResult {
        candidate_name: candidate.program_name.clone(),
        comparator_name: comparator.program_name.clone(),
        therapeutic_area,
        endpoint_name: candidate.endpoint_name.clone(),
        candidate_headline_efficacy: candidate.efficacy_value,
        comparator_headline_efficacy: comparator.efficacy_value,
        headline_delta,
        debiased_delta_low,
        debiased_delta_mid,
        debiased_delta_high,
        cherry_pick_index,
        overall_tilt,
        confounder_ledger: ledger,
        applied_haircuts: haircuts,
        advantage_survives_debiasing,
        verdict,
    }
}

fn is_all_comers(cutoff: &str) -> bool {
    let lower = cutoff.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.contains("all-comer")
        || lower.contains("all comer")
        || lower.contains("unselected")
        || lower == "none"
}

/// Heuristic 0–100 dosing convenience score when an explicit score is not supplied.
#[must_use]
pub fn infer_dosing_convenience_score(schedule: &str) -> Decimal {
    let lower = schedule.to_ascii_lowercase();
    let route_base = if lower.contains("po") || lower.contains("oral") {
        dec!(85)
    } else if lower.contains("sc") || lower.contains("subq") || lower.contains("subcutaneous") {
        dec!(70)
    } else if lower.contains("iv") || lower.contains("infusion") {
        dec!(45)
    } else {
        dec!(60)
    };
    let freq_adj = if lower.contains("q12w") || lower.contains("q8w") || lower.contains("q6m") {
        dec!(15)
    } else if lower.contains("q4w") || lower.contains("monthly") {
        dec!(10)
    } else if lower.contains("q2w")
        || lower.contains("qw")
        || lower.contains("weekly")
        || lower.contains("qd")
        || lower.contains("daily")
    {
        dec!(5)
    } else if lower.contains("bid") || lower.contains("tid") {
        dec!(-10)
    } else {
        Decimal::ZERO
    };
    (route_base + freq_adj).clamp(Decimal::ZERO, dec!(100))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::competitive_matrix::TrialBaselineVector;

    #[test]
    fn pasi90_biologic_naive_enrichment_erases_apparent_55_vs_45_lead() {
        // Classic I&I cross-trial illusion:
        // Candidate reports 55% PASI-90 in a Phase 2a cohort that was 80% biologic-naive,
        // compared against a Phase 3 RCT SoC benchmark of 45% PASI-90 in a 40% biologic-naive cohort.
        let candidate = CompetitiveProgramEntry {
            program_name: "IL23-Next".into(),
            sponsor: "BioUpstart".into(),
            trial_name: "P2a Open-Label".into(),
            phase: "Phase 2a".into(),
            is_candidate: true,
            endpoint_name: "PASI-90 at Week 16".into(),
            efficacy_value: dec!(55.0),
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: 45,
            grade3_plus_ae_pct: Some(dec!(4.4)),
            ae_discontinuation_pct: Some(dec!(2.2)),
            dosing_schedule: "PO QD".into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(2029),
            baseline: TrialBaselineVector {
                biologic_naive_pct: Some(dec!(80.0)),
                baseline_severity_score: Some(dec!(18.5)),
                study_design: StudyDesignType::SingleArm,
                geography_mix: GeographyMix::SingleRegion,
                ..Default::default()
            },
        };

        let comparator = CompetitiveProgramEntry {
            program_name: "SoC-mAb".into(),
            sponsor: "BigPharma".into(),
            trial_name: "PIVOTAL-3".into(),
            phase: "Phase 3".into(),
            is_candidate: false,
            endpoint_name: "PASI-90 at Week 16".into(),
            efficacy_value: dec!(45.0),
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: 320,
            grade3_plus_ae_pct: Some(dec!(5.1)),
            ae_discontinuation_pct: Some(dec!(3.0)),
            dosing_schedule: "SC Q8W".into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(2022),
            baseline: TrialBaselineVector {
                biologic_naive_pct: Some(dec!(40.0)),
                baseline_severity_score: Some(dec!(20.0)),
                study_design: StudyDesignType::RandomizedDoubleBlind,
                geography_mix: GeographyMix::Global,
                ..Default::default()
            },
        };

        let report = compare_head_to_head(
            &[candidate, comparator],
            TherapeuticAreaWeighting::Immunology,
        );
        assert_eq!(report.matrix_rows.len(), 2);
        assert_eq!(report.pairwise_comparisons.len(), 1);

        let cmp = &report.pairwise_comparisons[0];
        assert_eq!(cmp.headline_delta, dec!(10.00));
        assert!(!cmp.advantage_survives_debiasing);
        assert!(cmp.debiased_delta_mid < Decimal::ZERO);
        assert_eq!(cmp.overall_tilt, ConfounderTilt::FavorsCandidate);
        assert!(cmp.cherry_pick_index >= dec!(60.0));
        assert!(
            cmp.applied_haircuts
                .iter()
                .any(|h| h.label.contains("Biologic-Naive"))
        );
        assert!(
            cmp.applied_haircuts
                .iter()
                .any(|h| h.label.contains("Single-Arm"))
        );
    }

    #[test]
    fn oncology_single_arm_inv_vs_randomized_bicr_applies_transparent_haircuts() {
        let candidate = CompetitiveProgramEntry {
            program_name: "ONC-ADC".into(),
            sponsor: "BiotechA".into(),
            trial_name: "Phase 1b Expansion".into(),
            phase: "Phase 1b".into(),
            is_candidate: true,
            endpoint_name: "ORR".into(),
            efficacy_value: dec!(52.0),
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: 40,
            grade3_plus_ae_pct: Some(dec!(42.0)),
            ae_discontinuation_pct: Some(dec!(12.5)),
            dosing_schedule: "IV Q3W".into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(2028),
            baseline: TrialBaselineVector {
                median_prior_lines: Some(dec!(1.0)),
                ecog_0_pct: Some(dec!(65.0)),
                liver_mets_pct: Some(dec!(15.0)),
                brain_mets_pct: Some(dec!(5.0)),
                assessment_method: AssessmentMethod::Inv,
                study_design: StudyDesignType::SingleArm,
                biomarker_cutoff: Some("IHC 3+ only".into()),
                ..Default::default()
            },
        };

        let soc = CompetitiveProgramEntry {
            program_name: "SoC-ADC".into(),
            sponsor: "BigOnc".into(),
            trial_name: "DESTINY-P3".into(),
            phase: "Phase 3".into(),
            is_candidate: false,
            endpoint_name: "ORR".into(),
            efficacy_value: dec!(40.0),
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: 260,
            grade3_plus_ae_pct: Some(dec!(46.0)),
            ae_discontinuation_pct: Some(dec!(14.0)),
            dosing_schedule: "IV Q3W".into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(2023),
            baseline: TrialBaselineVector {
                median_prior_lines: Some(dec!(2.0)),
                ecog_0_pct: Some(dec!(45.0)),
                liver_mets_pct: Some(dec!(35.0)),
                brain_mets_pct: Some(dec!(18.0)),
                assessment_method: AssessmentMethod::Bicr,
                study_design: StudyDesignType::RandomizedOpenLabel,
                biomarker_cutoff: Some("All-comers".into()),
                ..Default::default()
            },
        };

        let cmp = compare_pair_debiased(&candidate, &soc, TherapeuticAreaWeighting::Oncology);
        assert_eq!(cmp.headline_delta, dec!(12.00));
        assert!(!cmp.advantage_survives_debiasing);
        assert!(cmp.debiased_delta_high < cmp.headline_delta);
        assert!(cmp.debiased_delta_low < cmp.debiased_delta_mid);
        assert_eq!(cmp.cherry_pick_index, dec!(100.0));

        let inv_haircut = cmp
            .applied_haircuts
            .iter()
            .find(|h| h.label.contains("INV -> BICR"))
            .expect("expected INV -> BICR haircut");
        assert_eq!(inv_haircut.low_pts, dec!(5.00));
        assert_eq!(inv_haircut.high_pts, dec!(12.00));
    }

    #[test]
    fn candidate_in_harder_population_receives_credit_and_zero_cherry_pick_index() {
        let candidate = CompetitiveProgramEntry {
            program_name: "ToughPop-Drug".into(),
            sponsor: "BiotechB".into(),
            trial_name: "Phase 3 Global".into(),
            phase: "Phase 3".into(),
            is_candidate: true,
            endpoint_name: "ORR".into(),
            efficacy_value: dec!(42.0),
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: 220,
            grade3_plus_ae_pct: Some(dec!(30.0)),
            ae_discontinuation_pct: Some(dec!(8.0)),
            dosing_schedule: "PO QD".into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(2027),
            baseline: TrialBaselineVector {
                median_prior_lines: Some(dec!(3.0)),
                liver_mets_pct: Some(dec!(45.0)),
                assessment_method: AssessmentMethod::Bicr,
                study_design: StudyDesignType::RandomizedDoubleBlind,
                ..Default::default()
            },
        };

        let rival = CompetitiveProgramEntry {
            program_name: "EasyPop-Rival".into(),
            sponsor: "RivalCo".into(),
            trial_name: "Phase 2 Single-Arm".into(),
            phase: "Phase 2".into(),
            is_candidate: false,
            endpoint_name: "ORR".into(),
            efficacy_value: dec!(46.0),
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: 55,
            grade3_plus_ae_pct: Some(dec!(35.0)),
            ae_discontinuation_pct: Some(dec!(11.0)),
            dosing_schedule: "IV Q2W".into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(2028),
            baseline: TrialBaselineVector {
                median_prior_lines: Some(dec!(1.5)),
                liver_mets_pct: Some(dec!(20.0)),
                assessment_method: AssessmentMethod::Inv,
                study_design: StudyDesignType::SingleArm,
                ..Default::default()
            },
        };

        let cmp = compare_pair_debiased(&candidate, &rival, TherapeuticAreaWeighting::Oncology);
        assert_eq!(cmp.headline_delta, dec!(-4.00));
        assert!(cmp.advantage_survives_debiasing);
        assert!(cmp.debiased_delta_mid > Decimal::ZERO);
        assert_eq!(cmp.cherry_pick_index, dec!(0.0));
        assert_eq!(cmp.overall_tilt, ConfounderTilt::FavorsComparator);
    }
}
