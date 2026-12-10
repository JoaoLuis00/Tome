//! Pure, zero-I/O MoA Inflection & White-Space Radar engine (Phase 8B Feature #1).
//!
//! Scores biological targets across three independent axes:
//! 1. **Causal Biology** (`0–100`): indication-matched Open Targets human genetics,
//!    oncology-strictly-gated DepMap lineage essentiality, and explicit genetic
//!    directionality verification (`directionality_verified`). gnomAD `LOEUF < 0.35`
//!    is surfaced as an informational haploinsufficiency flag — never a blunt penalty.
//! 2. **Industry Crowding** (`0–100`): primary source is active `INDUSTRY`-sponsored
//!    ClinicalTrials.gov v2 programs deduplicated by `(sponsor, intervention)`, falling
//!    back cleanly to Open Targets `known_drugs` or locally tracked programs.
//! 3. **Modality Unlock Inflection** (`0–100`): compartment (`subcellular_locations`) ×
//!    tractability gap detection (e.g., intracellular/nuclear target lacking SM clinical
//!    precedent unlocked by degraders/ASO/RNAi, or plasma-membrane target unlocked by
//!    ADCs/bispecifics/radioligands).

use std::collections::BTreeSet;

use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::moa_radar::{CrowdingSource, MoaArchetype, TargetRadarPoint};
use crate::domain::research::ClinicalTrialSearchHit;
use crate::domain::target_biology::{BiologicalTarget, TargetBiologyProfile};
use crate::engine::target_biology::summarize_target_biology;

const ACTIVE_TRIAL_STATUSES: &[&str] = &[
    "RECRUITING",
    "ACTIVE_NOT_RECRUITING",
    "NOT_YET_RECRUITING",
    "ENROLLING_BY_INVITATION",
];

const NON_INDUSTRY_SPONSOR_HINTS: &[&str] = &[
    "university",
    "hospital",
    "institute",
    "college",
    "center",
    "centre",
    "clinic",
    "national cancer",
    "national institute",
    "ministry",
    "academy",
    "foundation",
    "medical school",
    "veterans affairs",
];

/// Input bundle for scoring a single target on the MoA White-Space Radar.
#[derive(Debug, Clone)]
pub struct MoaRadarInput<'a> {
    pub target: &'a BiologicalTarget,
    /// Optional indication strings from linked programs (all evaluated, best genetics match chosen).
    pub indication_hints: &'a [String],
    /// Therapeutic area context (strictly gates DepMap essentiality to `Oncology`).
    pub therapeutic_area: TherapeuticArea,
    /// Optional live CT.gov v2 search hits for this target (`None` => fallback to OT/local).
    pub live_ctgov_trials: Option<&'a [ClinicalTrialSearchHit]>,
    /// Number of tracked local `DrugProgram`s linked to this target.
    pub tracked_program_count: usize,
    /// Distinct ticker symbols linked via tracked programs.
    pub linked_tickers: Vec<String>,
}

/// Count active `INDUSTRY`-sponsored programs from CT.gov v2 hits, deduplicated by
/// normalized `(sponsor, primary_intervention)` so multi-trial single assets do not
/// artificially inflate crowding.
#[must_use]
pub fn deduplicate_industry_ctgov_programs(trials: &[ClinicalTrialSearchHit]) -> usize {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();

    for hit in trials {
        let status_upper = hit.overall_status.trim().to_ascii_uppercase();
        if !status_upper.is_empty() && !ACTIVE_TRIAL_STATUSES.contains(&status_upper.as_str()) {
            continue;
        }

        let is_industry = match hit
            .protocol
            .as_ref()
            .and_then(|p| p.sponsor_class.as_deref())
        {
            Some(cls) => cls.trim().eq_ignore_ascii_case("INDUSTRY"),
            None => {
                let s_lower = hit.sponsor.to_ascii_lowercase();
                !s_lower.is_empty()
                    && !NON_INDUSTRY_SPONSOR_HINTS
                        .iter()
                        .any(|hint| s_lower.contains(hint))
            }
        };
        if !is_industry {
            continue;
        }

        let sponsor_key = normalize_entity_key(&hit.sponsor);
        if sponsor_key.is_empty() {
            continue;
        }

        let intervention_key = hit
            .interventions
            .iter()
            .map(|i| normalize_entity_key(i))
            .find(|k| !k.is_empty() && !is_generic_comparator(k))
            .unwrap_or_else(|| normalize_entity_key(&hit.brief_title));

        seen.insert((sponsor_key, intervention_key));
    }

    seen.len()
}

/// Count distinct active clinical-stage drugs from Open Targets `known_drugs` as an
/// offline-safe secondary crowding estimate.
#[must_use]
pub fn count_open_targets_active_drugs(profile: &TargetBiologyProfile) -> usize {
    let mut distinct: BTreeSet<String> = BTreeSet::new();
    for drug in &profile.known_drugs {
        if drug.phase.unwrap_or(0) == 0 {
            continue;
        }
        if let Some(status) = drug.status.as_deref() {
            let st = status.trim().to_ascii_uppercase();
            if matches!(st.as_str(), "TERMINATED" | "WITHDRAWN" | "SUSPENDED") {
                continue;
            }
        }
        let key = if !drug.drug_id.trim().is_empty() {
            drug.drug_id.trim().to_ascii_uppercase()
        } else {
            normalize_entity_key(&drug.drug_name)
        };
        if !key.is_empty() {
            distinct.insert(key);
        }
    }
    distinct.len()
}

/// Pure deterministic scorer producing a [`TargetRadarPoint`] for one biological target.
#[must_use]
pub fn score_moa_white_space(input: MoaRadarInput<'_>) -> TargetRadarPoint {
    let target = input.target;
    let profile = target.open_targets_profile.as_ref();
    let mut rationale: Vec<String> = Vec::new();

    // 1. Best indication-matched human genetics from Open Targets across all linked hints
    let (top_genetics_score, top_disease_name, tractable_modalities) = if let Some(prof) = profile {
        let mut best_summary = summarize_target_biology(prof, None);
        for hint in input.indication_hints {
            let candidate = summarize_target_biology(prof, Some(hint));
            let better = match (
                candidate.genetic_validation_score,
                best_summary.genetic_validation_score,
            ) {
                (Some(c), Some(b)) => c > b,
                (Some(_), None) => true,
                _ => false,
            };
            if better
                || (best_summary.matched_disease.is_none() && candidate.matched_disease.is_some())
            {
                best_summary = candidate;
            }
        }
        let tractable: Vec<String> = best_summary
            .tractability_summary
            .iter()
            .filter(|m| m.is_tractable)
            .map(|m| m.modality.clone())
            .collect();
        (
            best_summary.genetic_validation_score,
            best_summary.matched_disease,
            tractable,
        )
    } else {
        (None, None, Vec::new())
    };

    // Genetics component: 0..=65 points
    let genetics_pts = match top_genetics_score {
        Some(g) => {
            let pts = (g.clamp(Decimal::ZERO, Decimal::ONE) * dec!(65)).round_dp(1);
            if let Some(disease) = top_disease_name.as_deref() {
                rationale.push(format!("Human genetics {:.2} in {disease}", g.round_dp(2)));
            }
            pts
        }
        None => {
            rationale.push("No Open Targets human genetic association synced yet".into());
            Decimal::ZERO
        }
    };

    // 2. DepMap essentiality — strictly gated to TherapeuticArea::Oncology
    let depmap_min_effect = profile.and_then(|prof| {
        prof.depmap_essentiality
            .iter()
            .filter_map(|d| d.gene_effect)
            .min()
    });
    let depmap_gated_out = input.therapeutic_area != TherapeuticArea::Oncology;
    let depmap_pts = if depmap_gated_out {
        Decimal::ZERO
    } else if let Some(min_eff) = depmap_min_effect {
        // Negative Chronos gene effect indicates essentiality (-0.50 moderate, <= -1.0 strong)
        if min_eff <= dec!(-0.30) {
            let mag = (-min_eff).min(Decimal::ONE);
            let pts = (mag * dec!(20)).round_dp(1);
            rationale.push(format!(
                "Oncology DepMap dependency min gene effect {:.2} (+{} pts)",
                min_eff.round_dp(2),
                pts
            ));
            pts
        } else {
            Decimal::ZERO
        }
    } else {
        Decimal::ZERO
    };

    // 3. Genetic directionality verification (+15 pts when verified; warning flag when absent/unverified)
    let directionality_verified = target.directionality_verified;
    let is_dir_verified = directionality_verified.is_some_and(|d| d.is_verified());
    let directionality_warning = if is_dir_verified {
        None
    } else {
        Some(
            "Directionality unverified — confirm GoF/LoF alignment before relying on genetic score"
                .to_string(),
        )
    };
    let directionality_pts = if is_dir_verified {
        if let Some(dir) = directionality_verified {
            rationale.push(format!("Directionality verified: {}", dir.label()));
        }
        dec!(15)
    } else {
        rationale
            .push("Directionality unverified — confirm GoF/LoF alignment before sizing up".into());
        Decimal::ZERO
    };

    // 4. gnomAD LOEUF haploinsufficiency context — informational flag ONLY, zero blunt penalty
    let gnomad_loeuf = profile
        .and_then(|p| p.genetic_constraint.as_ref())
        .and_then(|gc| gc.loeuf);
    let haploinsufficiency_flag = gnomad_loeuf.is_some_and(|l| l < dec!(0.35));
    if let Some(loeuf) = gnomad_loeuf
        && haploinsufficiency_flag
    {
        rationale.push(format!(
            "Informational: gnomAD LOEUF {:.2} (<0.35 haploinsufficiency-sensitive; verify therapeutic window)",
            loeuf.round_dp(2)
        ));
    }

    let causal_biology_score = (genetics_pts + depmap_pts + directionality_pts)
        .clamp(Decimal::ZERO, dec!(100))
        .round_dp(1);

    // 5. Industry crowding (CT.gov live primary -> OT known_drugs -> local tracked)
    let (industry_active_programs, crowding_source) = if let Some(trials) = input.live_ctgov_trials
    {
        (
            deduplicate_industry_ctgov_programs(trials),
            CrowdingSource::CtgovIndustryLive,
        )
    } else if let Some(prof) = profile
        && !prof.known_drugs.is_empty()
    {
        (
            count_open_targets_active_drugs(prof),
            CrowdingSource::OpenTargetsFallback,
        )
    } else {
        (input.tracked_program_count, CrowdingSource::LocalTracked)
    };

    let crowding_score = compute_crowding_score(industry_active_programs);
    rationale.push(format!(
        "Crowding {}/100 from {} active program(s) ({})",
        crowding_score,
        industry_active_programs,
        crowding_source.as_str()
    ));

    // 6. Modality-target compartment unlock detector
    let subcellular_locations: Vec<String> = profile
        .map(|p| p.subcellular_locations.clone())
        .unwrap_or_default();
    let (modality_unlock_score, unlock_modalities, unlock_note) =
        detect_modality_unlock(profile, &subcellular_locations, &tractable_modalities);
    if let Some(note) = unlock_note {
        rationale.push(note);
    }

    // 7. White-space composite score (0..=100)
    // Core = Causal Biology × (1 - Crowding/100), lifted slightly when a modality unlock exists
    let open_room = (dec!(100) - crowding_score).max(Decimal::ZERO);
    let base_ws = (causal_biology_score * open_room) / dec!(100);
    let unlock_lift = if modality_unlock_score >= dec!(55) {
        ((modality_unlock_score - dec!(50)) * dec!(0.20)).min(dec!(10))
    } else {
        Decimal::ZERO
    };
    let white_space_score = (base_ws + unlock_lift)
        .clamp(Decimal::ZERO, dec!(100))
        .round_dp(1);

    // 8. Archetype classification
    let archetype = classify_archetype(causal_biology_score, crowding_score, modality_unlock_score);

    let mut linked_tickers = input.linked_tickers;
    linked_tickers.sort();
    linked_tickers.dedup();

    TargetRadarPoint {
        target_id: target.id,
        hgnc_symbol: target.hgnc_symbol.clone(),
        name: target.name.clone(),
        pathway: target.pathway.clone(),
        directionality_verified,
        directionality_warning,
        causal_biology_score,
        crowding_score,
        white_space_score,
        modality_unlock_score,
        archetype,
        industry_active_programs,
        crowding_source,
        top_disease_name,
        top_genetics_score,
        depmap_min_effect,
        depmap_gated_out,
        gnomad_loeuf,
        haploinsufficiency_flag,
        subcellular_locations,
        tractable_modalities,
        unlock_modalities,
        tracked_program_count: input.tracked_program_count,
        linked_tickers,
        rationale,
    }
}

fn compute_crowding_score(active_programs: usize) -> Decimal {
    // Concave saturation curve: first 5 competitors add crowding fast, >=18 saturates at 100.
    let score = match active_programs {
        0 => dec!(0),
        1 => dec!(12),
        2 => dec!(24),
        3 => dec!(35),
        4 => dec!(44),
        5 => dec!(52),
        6 => dec!(59),
        7 => dec!(65),
        8 => dec!(70),
        9 => dec!(74),
        10 => dec!(78),
        11 => dec!(82),
        12 => dec!(85),
        13..=14 => dec!(90),
        15..=17 => dec!(95),
        _ => dec!(100),
    };
    score.round_dp(1)
}

fn detect_modality_unlock(
    profile: Option<&TargetBiologyProfile>,
    locations: &[String],
    tractable_modalities: &[String],
) -> (Decimal, Vec<String>, Option<String>) {
    let Some(prof) = profile else {
        return (Decimal::ZERO, Vec::new(), None);
    };

    let loc_lower: Vec<String> = locations.iter().map(|l| l.to_ascii_lowercase()).collect();
    let is_intracellular = loc_lower.iter().any(|l| {
        l.contains("nucleus")
            || l.contains("nucleoplasm")
            || l.contains("cytosol")
            || l.contains("cytoplasm")
            || l.contains("intracellular")
            || l.contains("mitochondr")
            || l.contains("endoplasmic")
    });
    let is_membrane = loc_lower.iter().any(|l| {
        l.contains("plasma membrane")
            || l.contains("cell membrane")
            || l.contains("cell surface")
            || l.contains("membrane")
    });
    let is_secreted = loc_lower
        .iter()
        .any(|l| l.contains("secreted") || l.contains("extracellular") || l.contains("vesicle"));

    let has_sm_clinical = prof.tractability.iter().any(|b| {
        b.modality.eq_ignore_ascii_case("SM")
            && b.value
            && b.label.to_ascii_lowercase().contains("clinical")
    });
    let has_sm_pocket = tractable_modalities
        .iter()
        .any(|m| m.eq_ignore_ascii_case("SM"));
    let has_ab_tractable = tractable_modalities
        .iter()
        .any(|m| m.eq_ignore_ascii_case("AB"));
    let has_pr_tractable = tractable_modalities
        .iter()
        .any(|m| m.eq_ignore_ascii_case("PR"));

    let mut unlock_modalities: Vec<String> = Vec::new();
    let mut score = dec!(20);
    let mut note: Option<String> = None;

    if is_intracellular && !has_sm_clinical {
        // Historically "undruggable" intracellular/nuclear target -> Degrader / ASO / RNAi unlock
        unlock_modalities.push("Degrader / PROTAC".into());
        unlock_modalities.push("ASO / RNAi".into());
        score = if has_pr_tractable {
            dec!(85)
        } else if !has_sm_pocket {
            dec!(78)
        } else {
            dec!(68)
        };
        note = Some(
            "Modality unlock: intracellular/nuclear target without clinical SM precedent — Degrader/PROTAC or RNAi/ASO unlock"
                .into(),
        );
    } else if is_membrane {
        if has_ab_tractable {
            unlock_modalities.push("ADC".into());
            unlock_modalities.push("Bispecific".into());
            unlock_modalities.push("Radioligand".into());
            score = if !has_sm_clinical { dec!(72) } else { dec!(55) };
            note = Some(
                "Cell-surface compartment enables ADC, bispecific, or radioligand differentiation"
                    .into(),
            );
        } else {
            unlock_modalities.push("Antibody".into());
            unlock_modalities.push("Bispecific".into());
            score = dec!(60);
            note = Some(
                "Membrane localization supports next-gen biologic / bispecific engagement".into(),
            );
        }
    } else if is_secreted {
        unlock_modalities.push("Blocking Antibody".into());
        unlock_modalities.push("ASO / RNAi".into());
        score = if !has_ab_tractable {
            dec!(62)
        } else {
            dec!(45)
        };
        note = Some(
            "Secreted target suitable for neutralizing mAb or upstream hepatic knockdown".into(),
        );
    } else if has_pr_tractable && !has_sm_clinical {
        unlock_modalities.push("Degrader / PROTAC".into());
        score = dec!(70);
        note = Some(
            "PROTAC tractability without clinical SM precedent indicates modality unlock".into(),
        );
    }

    (
        score.clamp(Decimal::ZERO, dec!(100)).round_dp(1),
        unlock_modalities,
        note,
    )
}

fn classify_archetype(
    causal_biology_score: Decimal,
    crowding_score: Decimal,
    modality_unlock_score: Decimal,
) -> MoaArchetype {
    if causal_biology_score >= dec!(55) && crowding_score < dec!(40) {
        MoaArchetype::ValidatedWhiteSpace
    } else if modality_unlock_score >= dec!(65)
        && causal_biology_score >= dec!(35)
        && crowding_score < dec!(70)
    {
        MoaArchetype::ModalityUnlockInflection
    } else if causal_biology_score >= dec!(50) && crowding_score < dec!(72) {
        MoaArchetype::BestInClassFastFollower
    } else if crowding_score < dec!(40) && causal_biology_score >= dec!(35) {
        MoaArchetype::ValidatedWhiteSpace
    } else {
        MoaArchetype::CrowdedMeToo
    }
}

fn normalize_entity_key(raw: &str) -> String {
    raw.to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_generic_comparator(normalized: &str) -> bool {
    matches!(
        normalized,
        "placebo" | "standard of care" | "soc" | "saline" | "vehicle" | "best supportive care"
    )
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::research::TrialProtocolDetails;
    use crate::domain::target_biology::{
        DepMapLineageDependency, GeneticDirectionality, TargetDiseaseAssociation,
        TargetGeneticConstraint, TargetKnownDrugRef, TargetTractabilityBucket,
    };
    use crate::ids::BiologicalTargetId;

    fn sample_target(
        dir: Option<GeneticDirectionality>,
        profile: TargetBiologyProfile,
    ) -> BiologicalTarget {
        let now = Utc::now();
        BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: profile.approved_symbol.clone(),
            name: profile.approved_name.clone(),
            ensembl_id: Some(profile.ensembl_id.clone()),
            uniprot_id: None,
            biotype: Some("protein_coding".into()),
            pathway: Some("MAPK".into()),
            biology_summary: String::new(),
            directionality_verified: dir,
            open_targets_profile: Some(profile),
            synced_at: Some(now),
            created_at: now,
            updated_at: now,
        }
    }

    fn base_profile(symbol: &str) -> TargetBiologyProfile {
        TargetBiologyProfile {
            ensembl_id: "ENSG00000133703".into(),
            approved_symbol: symbol.into(),
            approved_name: format!("{symbol} protein"),
            biotype: Some("protein_coding".into()),
            uniprot_id: None,
            function_descriptions: vec![],
            pathways: vec![],
            associated_diseases: vec![TargetDiseaseAssociation {
                disease_id: "EFO_0001".into(),
                disease_name: "Non-small cell lung carcinoma".into(),
                overall_score: dec!(0.88),
                genetic_association: Some(dec!(0.85)),
                somatic_mutation: Some(dec!(0.90)),
                known_drug: None,
                animal_model: None,
                literature: None,
                affected_pathway: None,
            }],
            tractability: vec![
                TargetTractabilityBucket {
                    modality: "PR".into(),
                    label: "Literature".into(),
                    value: true,
                },
                TargetTractabilityBucket {
                    modality: "SM".into(),
                    label: "Clinical Precedence".into(),
                    value: false,
                },
            ],
            baseline_expressions: vec![],
            safety_liabilities: vec![],
            subcellular_locations: vec!["Nucleus".into(), "Cytosol".into()],
            genetic_constraint: Some(TargetGeneticConstraint {
                pli: Some(dec!(0.99)),
                loeuf: Some(dec!(0.22)),
                oe_lof: Some(dec!(0.12)),
            }),
            depmap_essentiality: vec![DepMapLineageDependency {
                lineage: "Lung".into(),
                gene_effect: Some(dec!(-0.85)),
                dependent_cell_lines: Some(42),
                total_cell_lines: Some(110),
            }],
            interactions: vec![],
            known_drugs: vec![],
            fetched_at: Utc::now(),
        }
    }

    #[test]
    fn depmap_is_strictly_gated_to_oncology_and_loeuf_is_informational_only() {
        let profile = base_profile("WRN");
        let target = sample_target(Some(GeneticDirectionality::GainOfFunctionInhibit), profile);

        let onc = score_moa_white_space(MoaRadarInput {
            target: &target,
            indication_hints: &["lung cancer".into()],
            therapeutic_area: TherapeuticArea::Oncology,
            live_ctgov_trials: None,
            tracked_program_count: 1,
            linked_tickers: vec!["VRTX".into()],
        });
        let imm = score_moa_white_space(MoaRadarInput {
            target: &target,
            indication_hints: &["lung cancer".into()],
            therapeutic_area: TherapeuticArea::Immunology,
            live_ctgov_trials: None,
            tracked_program_count: 1,
            linked_tickers: vec!["VRTX".into()],
        });

        assert!(!onc.depmap_gated_out);
        assert!(imm.depmap_gated_out);
        assert!(onc.causal_biology_score > imm.causal_biology_score);
        // LOEUF < 0.35 sets informational flag, does NOT subtract a blunt penalty
        assert!(onc.haploinsufficiency_flag);
        assert_eq!(onc.gnomad_loeuf, Some(dec!(0.22)));
        // 0.90*65 = 58.5 + 0.85*20 = 17.0 + 15.0 directionality = 90.5
        assert_eq!(onc.causal_biology_score, dec!(90.5));
        assert_eq!(imm.causal_biology_score, dec!(73.5));
    }

    #[test]
    fn unverified_directionality_raises_warning_and_withholds_confidence_bonus() {
        let profile = base_profile("TYK2");
        let unverified = sample_target(None, profile.clone());
        let verified = sample_target(Some(GeneticDirectionality::LossOfFunctionProtect), profile);

        let p_unv = score_moa_white_space(MoaRadarInput {
            target: &unverified,
            indication_hints: &[],
            therapeutic_area: TherapeuticArea::Immunology,
            live_ctgov_trials: None,
            tracked_program_count: 1,
            linked_tickers: vec![],
        });
        let p_ver = score_moa_white_space(MoaRadarInput {
            target: &verified,
            indication_hints: &[],
            therapeutic_area: TherapeuticArea::Immunology,
            live_ctgov_trials: None,
            tracked_program_count: 1,
            linked_tickers: vec![],
        });

        assert!(p_unv.directionality_warning.is_some());
        assert!(p_ver.directionality_warning.is_none());
        assert_eq!(
            p_ver.causal_biology_score - p_unv.causal_biology_score,
            dec!(15.0)
        );
    }

    #[test]
    fn deduplicates_ctgov_industry_trials_and_ignores_academic_or_terminated() {
        let mk_hit = |nct: &str, sponsor: &str, cls: &str, status: &str, drug: &str| {
            ClinicalTrialSearchHit {
                nct_id: nct.into(),
                brief_title: format!("Study of {drug}"),
                sponsor: sponsor.into(),
                phase: "Phase 2".into(),
                overall_status: status.into(),
                conditions: vec!["NSCLC".into()],
                interventions: vec![drug.into()],
                enrollment: Some(120),
                primary_completion_date: None,
                primary_completion_precision: None,
                completion_date: None,
                protocol: Some(TrialProtocolDetails {
                    sponsor_class: Some(cls.into()),
                    ..Default::default()
                }),
            }
        };

        let hits = vec![
            mk_hit(
                "NCT00000001",
                "BioCo Inc.",
                "INDUSTRY",
                "RECRUITING",
                "BC-101",
            ),
            // Duplicate (same sponsor + intervention in a second trial)
            mk_hit(
                "NCT00000002",
                "BioCo Inc.",
                "INDUSTRY",
                "ACTIVE_NOT_RECRUITING",
                "BC-101",
            ),
            // Distinct sponsor
            mk_hit(
                "NCT00000003",
                "Rival Pharma",
                "INDUSTRY",
                "RECRUITING",
                "RP-200",
            ),
            // Academic — excluded
            mk_hit(
                "NCT00000004",
                "Stanford University",
                "OTHER",
                "RECRUITING",
                "BC-101",
            ),
            // Terminated — excluded
            mk_hit(
                "NCT00000005",
                "Failed Bio",
                "INDUSTRY",
                "TERMINATED",
                "FB-99",
            ),
        ];

        assert_eq!(deduplicate_industry_ctgov_programs(&hits), 2);
    }

    #[test]
    fn intracellular_target_without_sm_clinical_triggers_modality_unlock() {
        let mut prof = base_profile("STAT6");
        prof.known_drugs = (0..6)
            .map(|i| TargetKnownDrugRef {
                drug_id: format!("CHEMBL{i}"),
                drug_name: format!("Comp-{i}"),
                drug_type: Some("Small molecule".into()),
                phase: Some(2),
                status: Some("Recruiting".into()),
                disease_name: Some("Asthma".into()),
                mechanism_of_action: None,
            })
            .collect();
        let target = sample_target(Some(GeneticDirectionality::LossOfFunctionProtect), prof);
        let point = score_moa_white_space(MoaRadarInput {
            target: &target,
            indication_hints: &[],
            therapeutic_area: TherapeuticArea::Immunology,
            live_ctgov_trials: None,
            tracked_program_count: 1,
            linked_tickers: vec![],
        });

        assert_eq!(point.crowding_source, CrowdingSource::OpenTargetsFallback);
        assert_eq!(point.industry_active_programs, 6);
        assert!(point.modality_unlock_score >= dec!(75));
        assert!(
            point
                .unlock_modalities
                .iter()
                .any(|m| m.contains("Degrader"))
        );
        assert_eq!(point.archetype, MoaArchetype::ModalityUnlockInflection);
    }
}
