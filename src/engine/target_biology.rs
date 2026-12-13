//! Pure, zero-I/O scientific analysis for target biology (Open Targets),
//! preclinical literature rigor checklists, and Europe PMC query generation.

use std::collections::BTreeSet;

use rust_decimal::{Decimal, dec};

use crate::domain::research::DrugProgram;
use crate::domain::target_biology::{
    BiologicalTarget, GeneticValidationTier, ModalityTractabilitySummary,
    PreclinicalRigorChecklist, PreclinicalRigorGrade, PreclinicalRigorSummary,
    TargetBiologyProfile, TargetBiologySummary,
};

const CRITICAL_ORGANS: &[(&str, &str, bool)] = &[
    // (needle, label, require_word_start)
    ("heart", "Heart", true),
    ("myocard", "Heart", true),
    ("cardiac", "Heart", true),
    ("brain", "Brain / CNS", true),
    ("cerebral", "Brain / CNS", true),
    ("frontal cortex", "Brain / CNS", true),
    ("prefrontal cortex", "Brain / CNS", true),
    ("cingulate cortex", "Brain / CNS", true),
    ("temporal cortex", "Brain / CNS", true),
    ("parietal cortex", "Brain / CNS", true),
    ("occipital cortex", "Brain / CNS", true),
    ("motor cortex", "Brain / CNS", true),
    ("hippocampus", "Brain / CNS", true),
    ("cerebellum", "Brain / CNS", true),
    ("liver", "Liver", true),
    ("hepat", "Liver", true),
    ("kidney", "Kidney", true),
    ("renal", "Kidney", true),
    ("bone marrow", "Bone Marrow", true),
    ("hematopoiet", "Bone Marrow", true),
    ("lung", "Lung", true),
    ("pulmon", "Lung", true),
];

const INDICATION_STOPWORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "from",
    "non",
    "cell",
    "cells",
    "cancer",
    "carcinoma",
    "tumor",
    "tumour",
    "neoplasm",
    "disease",
    "disorder",
    "syndrome",
    "acute",
    "chronic",
    "advanced",
    "metastatic",
    "locally",
    "relapsed",
    "refractory",
    "solid",
    "stage",
    "type",
    "line",
    "adult",
    "pediatric",
    "primary",
    "secondary",
];

const MODALITY_ORDER: &[(&str, &str)] = &[
    ("SM", "Small Molecule"),
    ("AB", "Antibody"),
    ("PR", "PROTAC / Degrader"),
    ("OC", "Other Clinical"),
];

/// Format a `[0, 1]` genetic validation score consistently without rounding
/// upward across tier thresholds (`0.50` Strong, `0.20` Moderate).
#[must_use]
pub fn format_genetic_score(score: Decimal) -> String {
    let clamped = score.clamp(Decimal::ZERO, Decimal::ONE);
    let floored = clamped.round_dp_with_strategy(2, rust_decimal::RoundingStrategy::ToZero);
    if clamped > Decimal::ZERO && floored.is_zero() {
        "<0.01".to_string()
    } else {
        format!("{floored:.2}")
    }
}

/// Summarize an Open Targets [`TargetBiologyProfile`] into genetic validation
/// score/tier, modality tractability, safety liabilities, and critical organ flags.
///
/// If `indication_hint` is provided and matches one of the associated diseases
/// (token match prioritizing specific non-stopword terms), genetic validation is
/// scored against the best matching disease first before falling back to the
/// strongest overall human genetic signal across all associated diseases.
pub fn summarize_target_biology(
    profile: &TargetBiologyProfile,
    indication_hint: Option<&str>,
) -> TargetBiologySummary {
    let hint_tokens: Vec<String> = indication_hint
        .map(|s| {
            let all_tokens: Vec<String> = s
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| w.len() >= 3)
                .map(str::to_string)
                .collect();
            let specific: Vec<String> = all_tokens
                .iter()
                .filter(|w| !INDICATION_STOPWORDS.contains(&w.as_str()))
                .cloned()
                .collect();
            if specific.is_empty() {
                all_tokens
            } else {
                specific
            }
        })
        .unwrap_or_default();

    let best_genetic =
        |d: &crate::domain::target_biology::TargetDiseaseAssociation| -> Option<Decimal> {
            match (d.genetic_association, d.somatic_mutation) {
                (Some(g), Some(s)) => Some(g.max(s)),
                (Some(g), None) => Some(g),
                (None, Some(s)) => Some(s),
                (None, None) => None,
            }
        };

    let mut matched_best: Option<(usize, Decimal, String)> = None;
    let mut global_best: Option<(Decimal, String)> = None;

    for assoc in &profile.associated_diseases {
        let Some(raw_score) = best_genetic(assoc) else {
            continue;
        };
        let gen_score = raw_score.clamp(Decimal::ZERO, Decimal::ONE).round_dp(4);
        if gen_score <= Decimal::ZERO {
            continue;
        }
        if global_best
            .as_ref()
            .is_none_or(|(best, _)| gen_score > *best)
        {
            global_best = Some((gen_score, assoc.disease_name.clone()));
        }

        if !hint_tokens.is_empty() {
            let disease_tokens: Vec<String> = assoc
                .disease_name
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect();
            let match_count = hint_tokens
                .iter()
                .filter(|tok| {
                    disease_tokens.iter().any(|dt| {
                        dt == *tok
                            || (tok.len() >= 4
                                && (dt.starts_with(tok.as_str()) || tok.starts_with(dt.as_str())))
                    })
                })
                .count();
            if match_count > 0
                && matched_best.as_ref().is_none_or(|(best_cnt, best_sc, _)| {
                    (match_count, gen_score) > (*best_cnt, *best_sc)
                })
            {
                matched_best = Some((match_count, gen_score, assoc.disease_name.clone()));
            }
        }
    }

    let chosen = matched_best
        .map(|(_, score, disease)| (score, disease))
        .or(global_best);
    let (genetic_validation_score, matched_disease) = match chosen {
        Some((score, disease)) => (Some(score), Some(disease)),
        None => (None, None),
    };

    let genetic_validation_tier = match genetic_validation_score {
        Some(s) if s >= dec!(0.50) => GeneticValidationTier::Strong,
        Some(s) if s >= dec!(0.20) => GeneticValidationTier::Moderate,
        Some(s) if s > Decimal::ZERO => GeneticValidationTier::Weak,
        _ => GeneticValidationTier::None,
    };

    // Modality tractability breakdown
    let mut tractability_summary = Vec::new();
    for (code, label) in MODALITY_ORDER {
        let positives: Vec<String> = profile
            .tractability
            .iter()
            .filter(|b| b.modality.eq_ignore_ascii_case(code) && b.value)
            .map(|b| b.label.clone())
            .collect();
        if profile
            .tractability
            .iter()
            .any(|b| b.modality.eq_ignore_ascii_case(code))
        {
            let highest = pick_highest_tractability_label(&positives);
            tractability_summary.push(ModalityTractabilitySummary {
                modality: (*code).to_string(),
                modality_label: (*label).to_string(),
                is_tractable: !positives.is_empty(),
                highest_evidence: highest,
                positive_buckets: positives,
            });
        }
    }

    // Critical organ safety / on-target-off-tumor risks
    let mut organ_set = BTreeSet::new();
    for liab in &profile.safety_liabilities {
        for organ in match_critical_organs(&liab.event) {
            organ_set.insert(organ.to_string());
        }
        for tissue in &liab.tissues {
            for organ in match_critical_organs(tissue) {
                organ_set.insert(organ.to_string());
            }
        }
    }
    for expr in &profile.baseline_expressions {
        // Flag high GTEx bulk RNA-seq (>= 25 TPM) in vital organs as on-target risk context
        let is_tpm = expr.unit.trim().is_empty() || expr.unit.trim().eq_ignore_ascii_case("tpm");
        let is_high_gtex = expr.datasource.eq_ignore_ascii_case("gtex")
            && is_tpm
            && expr.median.is_some_and(|m| m >= dec!(25));
        if is_high_gtex {
            for organ in match_critical_organs(&expr.tissue_name) {
                organ_set.insert(organ.to_string());
            }
        }
    }
    let critical_organ_risks: Vec<String> = organ_set.into_iter().collect();

    // Synthesize human-readable analyst flags
    let mut flags = Vec::new();
    match (genetic_validation_tier, genetic_validation_score) {
        (GeneticValidationTier::Strong, Some(s)) => {
            flags.push(format!(
                "Strong human genetic validation ({})",
                format_genetic_score(s)
            ));
        }
        (GeneticValidationTier::Moderate, Some(s)) => {
            flags.push(format!(
                "Moderate human genetic evidence ({})",
                format_genetic_score(s)
            ));
        }
        (GeneticValidationTier::Weak | GeneticValidationTier::None, _) => {
            flags.push("Limited human genetic validation in Open Targets".into());
        }
        _ => {}
    }

    for tr in &tractability_summary {
        if let Some(ref best) = tr.highest_evidence
            && (best.to_ascii_lowercase().contains("approved")
                || best.to_ascii_lowercase().contains("clinical"))
        {
            flags.push(format!("{}: {}", tr.modality_label, best));
        }
    }

    if !profile.safety_liabilities.is_empty() {
        flags.push(format!(
            "{} target safety liabilit{} flagged",
            profile.safety_liabilities.len(),
            if profile.safety_liabilities.len() == 1 {
                "y"
            } else {
                "ies"
            }
        ));
    }

    TargetBiologySummary {
        genetic_validation_score,
        genetic_validation_tier,
        matched_disease,
        associated_disease_count: profile.associated_diseases.len(),
        tractability_summary,
        safety_liability_count: profile.safety_liabilities.len(),
        critical_organ_risks,
        flags,
    }
}

fn pick_highest_tractability_label(positives: &[String]) -> Option<String> {
    const PRIORITY: &[&str] = &[
        "approved drug",
        "advanced clinical",
        "phase 1 clinical",
        "structure with ligand",
        "high-quality ligand",
        "high-quality pocket",
        "druggable family",
        "uniport loc high conf",
        "uniprot loc high conf",
        "go cc high conf",
        "literature",
    ];
    for needle in PRIORITY {
        if let Some(found) = positives
            .iter()
            .find(|p| p.to_ascii_lowercase().contains(needle))
        {
            return Some(found.clone());
        }
    }
    positives.first().cloned()
}

fn contains_at_word_start(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(needle) {
        let abs = offset + pos;
        let boundary_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        if boundary_ok {
            return true;
        }
        offset = abs + 1;
    }
    false
}

fn match_critical_organs(text: &str) -> Vec<&'static str> {
    let lower = text.to_ascii_lowercase();
    let mut hits = Vec::new();
    for (needle, label, word_start) in CRITICAL_ORGANS {
        let matched = if *word_start {
            contains_at_word_start(&lower, needle)
        } else {
            lower.contains(needle)
        };
        if matched && !hits.contains(label) {
            hits.push(*label);
        }
    }
    hits
}

/// Score a 7-criterion [`PreclinicalRigorChecklist`] into a 0–100 [`Decimal`]
/// score, A–F grade, and red-flag callouts. Returns `None` if no criteria have
/// been evaluated yet (unless the paper is a preprint, which still yields a
/// checklist score only once at least one criterion is evaluated).
pub fn score_preclinical_rigor(
    checklist: &PreclinicalRigorChecklist,
    is_preprint: bool,
) -> Option<PreclinicalRigorSummary> {
    // Weighted rubric totaling 100 points when all 7 items are evaluated:
    // - Independent replication: 20
    // - Randomized: 15
    // - Blinded assessment: 15
    // - Sample size justified: 15
    // - Human primary cells / PDX: 15
    // - Dose-response & PK/PD: 10
    // - Peer reviewed: 10
    let peer_reviewed = checklist
        .peer_reviewed
        .or(if is_preprint { Some(false) } else { None });

    let items: [(&str, Option<bool>, Decimal, &str); 7] = [
        (
            "Independent replication",
            checklist.independent_replication,
            dec!(20),
            "Not independently replicated by an external lab",
        ),
        (
            "Randomization",
            checklist.randomized,
            dec!(15),
            "Preclinical arms not randomized",
        ),
        (
            "Blinded assessment",
            checklist.blinded_assessment,
            dec!(15),
            "Outcome assessment not blinded",
        ),
        (
            "Sample size justified",
            checklist.sample_size_justified,
            dec!(15),
            "Sample size / statistical power not justified",
        ),
        (
            "Human primary cells / PDX",
            checklist.human_primary_cells_or_pdx,
            dec!(15),
            "Relies only on immortalized cell lines / non-human models",
        ),
        (
            "Dose-response & PK/PD",
            checklist.dose_response_and_pk_pd,
            dec!(10),
            "Missing dose-response or PK/PD target engagement bridge",
        ),
        (
            "Peer reviewed",
            peer_reviewed,
            dec!(10),
            "Preprint or not yet peer-reviewed",
        ),
    ];

    if !checklist.has_any_assessment() {
        return None;
    }

    let mut evaluated_weight = Decimal::ZERO;
    let mut earned_weight = Decimal::ZERO;
    let mut evaluated_count: u8 = 0;
    let mut passed_count: u8 = 0;
    let mut red_flags = Vec::new();

    for (_name, value, weight, flag_msg) in items {
        if let Some(passed) = value {
            evaluated_count += 1;
            evaluated_weight += weight;
            if passed {
                passed_count += 1;
                earned_weight += weight;
            } else {
                red_flags.push(flag_msg.to_string());
            }
        }
    }

    if evaluated_weight.is_zero() {
        return None;
    }

    let score = ((earned_weight * dec!(100)) / evaluated_weight).round_dp(1);
    let grade = if score >= dec!(85) {
        PreclinicalRigorGrade::A
    } else if score >= dec!(70) {
        PreclinicalRigorGrade::B
    } else if score >= dec!(55) {
        PreclinicalRigorGrade::C
    } else if score >= dec!(40) {
        PreclinicalRigorGrade::D
    } else {
        PreclinicalRigorGrade::F
    };

    Some(PreclinicalRigorSummary {
        score,
        grade,
        evaluated_count,
        passed_count,
        total_criteria: 7,
        red_flags,
    })
}

fn sanitize_lucene_phrase(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c == '"' || c == '\\' || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_valid_nct_id(raw: &str) -> bool {
    raw.len() == 11 && raw.starts_with("NCT") && raw[3..].bytes().all(|b| b.is_ascii_digit())
}

/// Build deduplicated `(query_tag, europe_pmc_query)` tuples for syncing
/// literature for a drug program, its linked targets, and its NCT trial IDs.
pub fn build_literature_search_queries(
    program: Option<&DrugProgram>,
    targets: &[BiologicalTarget],
    nct_ids: &[String],
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();

    if let Some(prog) = program {
        let name = sanitize_lucene_phrase(&prog.name);
        if name.len() >= 3 {
            let q = format!("\"{name}\"");
            if seen.insert(q.to_ascii_lowercase()) {
                out.push((format!("drug:{name}"), q));
            }
        }
    }

    for nct in nct_ids {
        let trimmed = nct.trim().to_ascii_uppercase();
        if is_valid_nct_id(&trimmed) {
            let q = format!("\"{trimmed}\"");
            if seen.insert(q.to_ascii_lowercase()) {
                out.push((format!("nct:{trimmed}"), q));
            }
        }
    }

    for target in targets {
        let sym = sanitize_lucene_phrase(&target.hgnc_symbol);
        if sym.len() >= 2 {
            // Pair short gene symbols with therapeutic/clinical context or indication to cut noise.
            let q = if let Some(ind_clean) = program
                .map(|p| sanitize_lucene_phrase(&p.indication))
                .filter(|s| s.len() >= 3)
            {
                let words: Vec<&str> = ind_clean.split_whitespace().collect();
                if words.len() <= 3 && ind_clean.len() <= 32 {
                    format!("\"{sym}\" AND \"{ind_clean}\"")
                } else {
                    let key_terms: Vec<String> = words
                        .into_iter()
                        .map(|w| {
                            w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                                .to_string()
                        })
                        .filter(|w| {
                            w.len() >= 3
                                && !INDICATION_STOPWORDS.contains(&w.to_ascii_lowercase().as_str())
                        })
                        .take(3)
                        .collect();
                    if key_terms.is_empty() {
                        format!("\"{sym}\" AND (therapeutic OR inhibitor OR clinical OR target)")
                    } else if key_terms.len() == 1 {
                        format!("\"{sym}\" AND \"{}\"", key_terms[0])
                    } else {
                        let clause = key_terms
                            .iter()
                            .map(|t| format!("\"{t}\""))
                            .collect::<Vec<_>>()
                            .join(" OR ");
                        format!("\"{sym}\" AND ({clause})")
                    }
                }
            } else {
                format!("\"{sym}\" AND (therapeutic OR inhibitor OR clinical OR target)")
            };
            if seen.insert(q.to_ascii_lowercase()) {
                out.push((format!("target:{sym}"), q));
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::target_biology::{
        TargetBaselineExpression, TargetDiseaseAssociation, TargetSafetyEffect,
        TargetSafetyLiability, TargetTractabilityBucket,
    };

    fn sample_profile() -> TargetBiologyProfile {
        TargetBiologyProfile {
            ensembl_id: "ENSG00000133703".into(),
            approved_symbol: "KRAS".into(),
            approved_name: "KRAS proto-oncogene, GTPase".into(),
            biotype: Some("protein_coding".into()),
            uniprot_id: Some("P01116".into()),
            function_descriptions: vec!["Ras GTPase".into()],
            pathways: vec![],
            associated_diseases: vec![
                TargetDiseaseAssociation {
                    disease_id: "EFO_0003060".into(),
                    disease_name: "non-small cell lung carcinoma".into(),
                    overall_score: dec!(0.85),
                    genetic_association: Some(dec!(0.35)),
                    somatic_mutation: Some(dec!(0.88)),
                    known_drug: Some(dec!(0.90)),
                    animal_model: None,
                    literature: Some(dec!(0.75)),
                    affected_pathway: None,
                },
                TargetDiseaseAssociation {
                    disease_id: "EFO_0002618".into(),
                    disease_name: "pancreatic carcinoma".into(),
                    overall_score: dec!(0.91),
                    genetic_association: Some(dec!(0.40)),
                    somatic_mutation: Some(dec!(0.95)),
                    known_drug: None,
                    animal_model: None,
                    literature: None,
                    affected_pathway: None,
                },
            ],
            tractability: vec![
                TargetTractabilityBucket {
                    modality: "SM".into(),
                    label: "Approved Drug".into(),
                    value: true,
                },
                TargetTractabilityBucket {
                    modality: "SM".into(),
                    label: "Structure with Ligand".into(),
                    value: true,
                },
                TargetTractabilityBucket {
                    modality: "AB".into(),
                    label: "Approved Drug".into(),
                    value: false,
                },
            ],
            baseline_expressions: vec![TargetBaselineExpression {
                tissue_id: Some("UBERON_0002107".into()),
                tissue_name: "liver".into(),
                datatype: "bulk rna-seq".into(),
                datasource: "gtex".into(),
                unit: "TPM".into(),
                median: Some(dec!(32.5)),
                max: Some(dec!(55.0)),
                specificity_score: None,
            }],
            safety_liabilities: vec![TargetSafetyLiability {
                event: "cardiac arrhythmia".into(),
                event_id: Some("EFO_0004269".into()),
                datasource: Some("Force et al.".into()),
                literature: Some("123456".into()),
                url: None,
                effects: vec![TargetSafetyEffect {
                    direction: Some("Inhibition".into()),
                    dosing: Some("Chronic".into()),
                }],
                tissues: vec!["heart".into()],
            }],
            subcellular_locations: vec![],
            genetic_constraint: None,
            depmap_essentiality: vec![],
            interactions: vec![],
            known_drugs: vec![],
            fetched_at: Utc::now(),
        }
    }

    #[test]
    fn summarizes_target_biology_with_indication_hint() {
        let profile = sample_profile();
        let summary = summarize_target_biology(&profile, Some("NSCLC lung cancer"));
        assert_eq!(
            summary.genetic_validation_tier,
            GeneticValidationTier::Strong
        );
        assert_eq!(summary.genetic_validation_score, Some(dec!(0.8800)));
        assert_eq!(
            summary.matched_disease.as_deref(),
            Some("non-small cell lung carcinoma")
        );
        assert_eq!(summary.safety_liability_count, 1);
        assert!(summary.critical_organ_risks.contains(&"Heart".to_string()));
        assert!(summary.critical_organ_risks.contains(&"Liver".to_string()));
        assert_eq!(summary.tractability_summary.len(), 2);
        assert!(summary.tractability_summary[0].is_tractable);
        assert_eq!(
            summary.tractability_summary[0].highest_evidence.as_deref(),
            Some("Approved Drug")
        );
    }

    #[test]
    fn scores_preclinical_rigor_and_flags_weaknesses() {
        let empty = PreclinicalRigorChecklist::default();
        assert!(score_preclinical_rigor(&empty, false).is_none());

        let strong = PreclinicalRigorChecklist {
            sample_size_justified: Some(true),
            randomized: Some(true),
            blinded_assessment: Some(true),
            independent_replication: Some(true),
            human_primary_cells_or_pdx: Some(true),
            dose_response_and_pk_pd: Some(true),
            peer_reviewed: Some(true),
            notes: String::new(),
        };
        let res = score_preclinical_rigor(&strong, false).unwrap();
        assert_eq!(res.score, dec!(100.0));
        assert_eq!(res.grade, PreclinicalRigorGrade::A);
        assert!(res.red_flags.is_empty());

        let weak_preprint = PreclinicalRigorChecklist {
            independent_replication: Some(false),
            blinded_assessment: Some(false),
            randomized: Some(true),
            ..Default::default()
        };
        let weak_res = score_preclinical_rigor(&weak_preprint, true).unwrap();
        // Earned: 15 (randomized) out of 20+15+15+10 = 60 -> 25.0 -> F
        assert_eq!(weak_res.score, dec!(25.0));
        assert_eq!(weak_res.grade, PreclinicalRigorGrade::F);
        assert_eq!(weak_res.red_flags.len(), 3);
    }

    #[test]
    fn critical_organ_and_indication_matching_avoid_false_positives() {
        let mut profile = sample_profile();
        profile.safety_liabilities.clear();
        profile.baseline_expressions = vec![
            TargetBaselineExpression {
                tissue_id: Some("UBERON_0002369".into()),
                tissue_name: "adrenal gland".into(),
                datatype: "bulk rna-seq".into(),
                datasource: "gtex".into(),
                unit: "TPM".into(),
                median: Some(dec!(80.0)),
                max: None,
                specificity_score: None,
            },
            TargetBaselineExpression {
                tissue_id: Some("UBERON_0001225".into()),
                tissue_name: "kidney - cortex".into(),
                datatype: "bulk rna-seq".into(),
                datasource: "gtex".into(),
                unit: "TPM".into(),
                median: Some(dec!(40.0)),
                max: None,
                specificity_score: None,
            },
            TargetBaselineExpression {
                tissue_id: Some("UBERON_0002107".into()),
                tissue_name: "liver".into(),
                datatype: "proteomics".into(),
                datasource: "gtex".into(),
                unit: "PPB".into(),
                median: Some(dec!(500.0)),
                max: None,
                specificity_score: None,
            },
        ];

        // "Breast cancer" must NOT match "pancreatic carcinoma" via generic "cancer"
        profile.associated_diseases = vec![
            TargetDiseaseAssociation {
                disease_id: "EFO_0000305".into(),
                disease_name: "breast carcinoma".into(),
                overall_score: dec!(0.60),
                genetic_association: Some(dec!(0.4960)),
                somatic_mutation: None,
                known_drug: None,
                animal_model: None,
                literature: None,
                affected_pathway: None,
            },
            TargetDiseaseAssociation {
                disease_id: "EFO_0003060".into(),
                disease_name: "non-small cell lung cancer".into(),
                overall_score: dec!(0.95),
                genetic_association: Some(dec!(0.95)),
                somatic_mutation: None,
                known_drug: None,
                animal_model: None,
                literature: None,
                affected_pathway: None,
            },
        ];

        let summary = summarize_target_biology(&profile, Some("Breast cancer"));
        assert_eq!(summary.matched_disease.as_deref(), Some("breast carcinoma"));
        assert_eq!(
            summary.genetic_validation_tier,
            GeneticValidationTier::Moderate
        );
        // 0.4960 must NOT round upward to "(0.50)" while tier is Moderate
        assert!(summary.flags.iter().any(|f| f.contains("(0.49)")));
        // adrenal gland must NOT flag Kidney; kidney - cortex flags Kidney but NOT Brain / CNS;
        // non-TPM liver PPB must NOT flag Liver
        assert_eq!(summary.critical_organ_risks, vec!["Kidney".to_string()]);
    }

    #[test]
    fn literature_queries_sanitize_lucene_and_validate_nct() {
        use crate::domain::research::{DrugModality, ProgramStage};
        use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId};

        let now = Utc::now();
        let prog = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: AssetId::new(),
            name: "  \"\"\" ".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: String::new(),
            indication: "2L+ locally advanced or metastatic NSCLC\\lung".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: None,
            probability_of_success: None,
            ownership_pct: None,
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        let target = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "KRAS\"\\".into(),
            name: "KRAS".into(),
            ensembl_id: None,
            uniprot_id: None,
            biotype: None,
            pathway: None,
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        };

        let queries = build_literature_search_queries(
            Some(&prog),
            &[target],
            &["NCT\" OR *".into(), "NCT05551234".into()],
        );
        // Garbage drug name and malformed NCT rejected
        assert!(!queries.iter().any(|(tag, _)| tag.starts_with("drug:")));
        assert_eq!(
            queries
                .iter()
                .filter(|(tag, _)| tag.starts_with("nct:"))
                .count(),
            1
        );
        let target_q = &queries
            .iter()
            .find(|(tag, _)| tag.starts_with("target:"))
            .unwrap()
            .1;
        assert!(!target_q.contains('\\'));
        assert!(target_q.contains("\"KRAS\""));
        assert!(target_q.contains("NSCLC"));
    }
}
