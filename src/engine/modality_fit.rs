//! Phase 9B Feature #7 deterministic engine:
//! - Modality-to-Target Fit Kill-Switch Matrix (`evaluate_modality_fit`)
//! - Genetic Directionality & PheWAS On-Target Toxicity Preview
//!   (`evaluate_genetic_directionality`, `preview_phewas_on_target_tox`)
//! - Oncology 2-Hop Escape-Pathway Stress Tester (`stress_test_escape_pathways`)
//!
//! Pure, stateless, deterministic Rust — zero I/O, zero LLM, `Decimal` math only.

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;
use rust_decimal::dec;

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::modality_fit::{
    AdcFitParams, BiologicFitParams, DeliveryTissueRoute, DirectionalityCheckResult,
    DirectionalityConcordance, EscapeDefenseStatus, EscapePathwayStressTest, EscapeRouteCategory,
    EscapeRouteRank, EscapeStressTestInput, EscapeStressTestStatus, KillSwitchCategory,
    ModalityFitAssessment, ModalityFitInput, ModalityFitVerdict, ModalityKillSwitchFlag,
    MrnaTurnoverRate, OligoFitParams, PathwayEdgeKind, PathwayInteractionEdge, PhewasAssociation,
    PhewasToxPreview, PhewasToxSignal, ProtacFitParams, TargetFunctionClass, TargetLocalization,
    TumorVsNormalExpression,
};
use crate::domain::protocol_forensics::{ForensicsSeverity, RiskTier};
use crate::domain::research::DrugModality;
use crate::domain::safety_forensics::{ExpressionLevel, NormalTissueExpression};
use crate::domain::target_biology::{
    GeneticDirectionality, TargetActionType, TargetGeneticConstraint, TargetSafetyLiability,
};

/// Vital normal organs where high target expression creates acute on-target
/// off-tumor toxicity or antigen-sink liabilities for cytotoxic/T-cell modalities.
const VITAL_ORGANS: &[&str] = &[
    "heart",
    "cardiac",
    "lung",
    "pulmonary",
    "liver",
    "hepatic",
    "brain",
    "cns",
    "nervous system",
    "kidney",
    "renal",
    "bone marrow",
    "hematopoietic",
    "gastrointestinal",
    "colon",
    "intestine",
    "eye",
    "cornea",
    "retina",
    "skin",
];

fn is_vital_organ(organ: &str) -> bool {
    let lower = organ.trim().to_ascii_lowercase();
    VITAL_ORGANS.iter().any(|v| lower.contains(v))
}

fn normalize_symbol(raw: &str) -> String {
    raw.trim().to_ascii_uppercase()
}

// ---------------------------------------------------------------------------
// 1. Genetic Directionality Concordance
// ---------------------------------------------------------------------------

/// Verify LoF vs. GoF human-genetics polarity concordance against the program's
/// pharmacological [`TargetActionType`].
///
/// Flags:
/// - Inhibitor / Antagonist / Degrader / GeneSilencer / Antibody on `LossOfFunctionDisease`
///   as a hard `DiscordantKillSwitch`.
/// - Agonist on `GainOfFunctionInhibit` or `LossOfFunctionProtect` as `DiscordantKillSwitch`.
#[must_use]
pub fn evaluate_genetic_directionality(
    directionality: GeneticDirectionality,
    action_type: TargetActionType,
) -> DirectionalityCheckResult {
    if directionality == GeneticDirectionality::Unverified {
        return DirectionalityCheckResult {
            genetic_directionality: directionality,
            action_type,
            concordance: DirectionalityConcordance::Unverified,
            rationale: format!(
                "Human genetic directionality is unverified for {} action; causal polarity cannot be confirmed.",
                action_type.label()
            ),
        };
    }

    let is_antagonistic = matches!(
        action_type,
        TargetActionType::Inhibitor
            | TargetActionType::Antagonist
            | TargetActionType::Degrader
            | TargetActionType::GeneSilencer
            | TargetActionType::Antibody
    );
    let is_agonistic = matches!(action_type, TargetActionType::Agonist);

    match (directionality, is_antagonistic, is_agonistic) {
        (GeneticDirectionality::LossOfFunctionDisease, true, _) => DirectionalityCheckResult {
            genetic_directionality: directionality,
            action_type,
            concordance: DirectionalityConcordance::DiscordantKillSwitch,
            rationale: format!(
                "Polarity mismatch: human genetics indicates loss-of-function causes disease, but program uses {} (inhibitory/depleting) action.",
                action_type.label()
            ),
        },
        (
            GeneticDirectionality::GainOfFunctionInhibit
            | GeneticDirectionality::LossOfFunctionProtect,
            _,
            true,
        ) => DirectionalityCheckResult {
            genetic_directionality: directionality,
            action_type,
            concordance: DirectionalityConcordance::DiscordantKillSwitch,
            rationale: format!(
                "Polarity mismatch: human genetics indicates {} ({}) supports inhibition/silencing, but program uses Agonist activation.",
                directionality.label(),
                directionality.as_str()
            ),
        },
        (
            GeneticDirectionality::GainOfFunctionInhibit
            | GeneticDirectionality::LossOfFunctionProtect,
            true,
            _,
        ) => DirectionalityCheckResult {
            genetic_directionality: directionality,
            action_type,
            concordance: DirectionalityConcordance::Concordant,
            rationale: format!(
                "Polarity concordant: {} aligns with {} pharmacology.",
                directionality.label(),
                action_type.label()
            ),
        },
        (GeneticDirectionality::LossOfFunctionDisease, _, true) => DirectionalityCheckResult {
            genetic_directionality: directionality,
            action_type,
            concordance: DirectionalityConcordance::Concordant,
            rationale: "Polarity concordant: LoF disease-causing genetics supports Agonist / functional restoration."
                .into(),
        },
        // Binder (e.g., ADC target), Modulator, Other
        _ => DirectionalityCheckResult {
            genetic_directionality: directionality,
            action_type,
            concordance: DirectionalityConcordance::Concordant,
            rationale: format!(
                "Verified genetics ({}) paired with {} action (non-strict polarity class; confirm mechanistic relevance).",
                directionality.label(),
                action_type.label()
            ),
        },
    }
}

// ---------------------------------------------------------------------------
// 2. Deterministic PheWAS / Human-Genetics On-Target Toxicity Preview
// ---------------------------------------------------------------------------

/// Synthesize a deterministic on-target toxicity preview from PheWAS associations,
/// Open Targets safety liabilities, vital-organ normal tissue expression, and
/// gnomAD genetic constraint (`pLI` / `LOEUF`).
#[must_use]
pub fn preview_phewas_on_target_tox(
    target_symbol: &str,
    phewas_associations: &[PhewasAssociation],
    safety_liabilities: &[TargetSafetyLiability],
    normal_tissues: &[NormalTissueExpression],
    genetic_constraint: Option<&TargetGeneticConstraint>,
) -> PhewasToxPreview {
    let symbol = normalize_symbol(target_symbol);
    let mut signals: Vec<PhewasToxSignal> = Vec::new();
    let mut seen_keys: BTreeSet<(String, String)> = BTreeSet::new();

    // 1. PheWAS associations
    for assoc in phewas_associations {
        let organ = if assoc.organ_system.trim().is_empty() {
            "systemic".to_string()
        } else {
            assoc.organ_system.trim().to_ascii_lowercase()
        };
        let pheno = assoc.phenotype.trim().to_string();
        if pheno.is_empty() {
            continue;
        }
        let genome_wide_sig = assoc.p_value_neg_log10.is_some_and(|p| p >= dec!(7.3));
        let suggestive_sig = assoc.p_value_neg_log10.is_some_and(|p| p >= dec!(5.0));
        let is_protective = assoc
            .effect_direction
            .as_deref()
            .is_some_and(|d| d.to_ascii_lowercase().contains("protect"));

        if is_protective && !assoc.is_severe_adverse {
            continue;
        }

        let severity = if assoc.is_severe_adverse && (genome_wide_sig || is_vital_organ(&organ)) {
            ForensicsSeverity::Critical
        } else if assoc.is_severe_adverse || genome_wide_sig {
            ForensicsSeverity::Warning
        } else if suggestive_sig {
            ForensicsSeverity::Info
        } else {
            continue;
        };

        let key = (organ.clone(), pheno.to_ascii_lowercase());
        if seen_keys.insert(key) {
            let p_note = assoc
                .p_value_neg_log10
                .map(|p| format!(" (-log10 p = {p})"))
                .unwrap_or_default();
            let src = if assoc.source.trim().is_empty() {
                "phewas".to_string()
            } else {
                assoc.source.trim().to_string()
            };
            signals.push(PhewasToxSignal {
                organ_system: organ.clone(),
                phenotype: pheno.clone(),
                severity,
                evidence_source: src,
                rationale: format!(
                    "Human PheWAS links {symbol} to {pheno} in {organ}{p_note}; monitor for on-target class toxicity."
                ),
            });
        }
    }

    // 2. Open Targets / curated target safety liabilities
    for liab in safety_liabilities {
        let event = liab.event.trim();
        if event.is_empty() {
            continue;
        }
        let organ = liab
            .tissues
            .first()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "systemic".to_string());
        let severity = if is_vital_organ(&organ) {
            ForensicsSeverity::Critical
        } else {
            ForensicsSeverity::Warning
        };
        let key = (organ.clone(), event.to_ascii_lowercase());
        if seen_keys.insert(key) {
            signals.push(PhewasToxSignal {
                organ_system: organ.clone(),
                phenotype: event.to_string(),
                severity,
                evidence_source: liab
                    .datasource
                    .clone()
                    .unwrap_or_else(|| "open_targets_safety".into()),
                rationale: format!(
                    "Curated target safety liability for {symbol}: {event} ({organ})."
                ),
            });
        }
    }

    // 3. Vital-organ high normal-tissue expression preview
    for nt in normal_tissues {
        if !is_vital_organ(&nt.organ) {
            continue;
        }
        let high_protein = nt.protein_level == Some(ExpressionLevel::High);
        let high_rna = nt.rna_tpm.is_some_and(|tpm| tpm >= dec!(50));
        if !high_protein && !high_rna {
            continue;
        }
        let organ = nt.organ.trim().to_ascii_lowercase();
        let pheno = format!("High normal {} expression", nt.tissue_name.trim());
        let key = (organ.clone(), pheno.to_ascii_lowercase());
        if seen_keys.insert(key) {
            let tpm_note = nt
                .rna_tpm
                .map(|t| format!(" (RNA {t} TPM)"))
                .unwrap_or_default();
            signals.push(PhewasToxSignal {
                organ_system: organ.clone(),
                phenotype: pheno,
                severity: ForensicsSeverity::Warning,
                evidence_source: nt.source.clone(),
                rationale: format!(
                    "Elevated baseline {symbol} expression in vital organ {}{tpm_note} creates on-target toxicity liability.",
                    nt.tissue_name.trim()
                ),
            });
        }
    }

    // 4. gnomAD genetic constraint (contextual haploinsufficiency flag, not blunt penalty)
    let high_constraint_warning = genetic_constraint.is_some_and(|gc| {
        gc.pli.is_some_and(|p| p >= dec!(0.90)) || gc.loeuf.is_some_and(|l| l <= dec!(0.35))
    });

    // Deterministic sort: Critical > Warning > Info, then organ_system, then phenotype
    signals.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.organ_system.cmp(&b.organ_system))
            .then_with(|| a.phenotype.cmp(&b.phenotype))
    });

    let critical_count = signals
        .iter()
        .filter(|s| s.severity == ForensicsSeverity::Critical)
        .count();
    let warning_count = signals
        .iter()
        .filter(|s| s.severity == ForensicsSeverity::Warning)
        .count();

    let risk_tier = if critical_count > 0 || warning_count >= 3 {
        RiskTier::High
    } else if warning_count > 0 || high_constraint_warning {
        RiskTier::Moderate
    } else {
        RiskTier::Low
    };

    let summary = if signals.is_empty() && !high_constraint_warning {
        format!(
            "No adverse PheWAS, safety liability, or vital-organ expression signals detected for {symbol}."
        )
    } else {
        let constraint_note = if high_constraint_warning {
            " High gnomAD LoF constraint (pLI >= 0.90 or LOEUF <= 0.35) noted."
        } else {
            ""
        };
        format!(
            "{symbol} on-target toxicity preview ({risk_tier} risk): {critical_count} critical, {warning_count} warning signal(s).{constraint_note}"
        )
    };

    PhewasToxPreview {
        risk_tier,
        signals,
        high_constraint_warning,
        summary,
    }
}

// ---------------------------------------------------------------------------
// 3. Modality-to-Target Fit Kill-Switch Matrix
// ---------------------------------------------------------------------------

/// Evaluate biological and translational fit between a drug modality and its
/// biological target, surfacing hard kill-switches and structured risk flags.
#[must_use]
pub fn evaluate_modality_fit(input: &ModalityFitInput) -> ModalityFitAssessment {
    let symbol = normalize_symbol(&input.target_symbol);
    let mut flags: Vec<ModalityKillSwitchFlag> = Vec::new();

    // 1. Genetic directionality concordance
    let directionality_check =
        evaluate_genetic_directionality(input.genetic_directionality, input.action_type);
    if directionality_check.concordance == DirectionalityConcordance::DiscordantKillSwitch {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::GeneticDirectionalityMismatch,
            severity: ForensicsSeverity::Critical,
            is_kill_switch: true,
            title: "Genetic directionality polarity mismatch".into(),
            detail: directionality_check.rationale.clone(),
        });
    }

    // 2. PheWAS / human-genetics on-target toxicity preview
    let phewas_tox_preview = preview_phewas_on_target_tox(
        &symbol,
        &input.phewas_associations,
        &input.safety_liabilities,
        &input.expression.normal_tissues,
        input.genetic_constraint.as_ref(),
    );
    for sig in phewas_tox_preview
        .signals
        .iter()
        .filter(|s| s.severity == ForensicsSeverity::Critical)
    {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::HumanGeneticsSafetyLiability,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: format!("On-target genetics liability ({})", sig.organ_system),
            detail: sig.rationale.clone(),
        });
    }

    // 3. Modality-specific kill-switch evaluation
    match input.modality {
        DrugModality::Adc => evaluate_adc_fit(
            &symbol,
            input.localization,
            &input.expression,
            input.adc.as_ref(),
            &mut flags,
        ),
        DrugModality::Degrader => evaluate_protac_fit(
            &symbol,
            input.localization,
            input.function_class,
            input.protac.as_ref(),
            &mut flags,
        ),
        DrugModality::Rnai | DrugModality::Aso => {
            evaluate_oligo_fit(&symbol, input.oligo.as_ref(), &mut flags);
        }
        DrugModality::Antibody | DrugModality::Bispecific => evaluate_biologic_fit(
            &symbol,
            input.modality,
            input.localization,
            &input.expression,
            input.biologic.as_ref(),
            &mut flags,
        ),
        DrugModality::Radioligand | DrugModality::CellTherapy => {
            if input.localization.is_intracellular()
                || input.localization == TargetLocalization::Secreted
            {
                flags.push(ModalityKillSwitchFlag {
                    category: KillSwitchCategory::TargetLocalizationMismatch,
                    severity: ForensicsSeverity::Critical,
                    is_kill_switch: true,
                    title: format!("{} requires cell-surface target", input.modality.label()),
                    detail: format!(
                        "{symbol} is localized as {:?}, which is inaccessible to {} surface binding.",
                        input.localization,
                        input.modality.label()
                    ),
                });
            }
        }
        DrugModality::SmallMolecule => {
            if input.function_class == TargetFunctionClass::ScaffoldingNonEnzymatic {
                flags.push(ModalityKillSwitchFlag {
                    category: KillSwitchCategory::TargetFunctionMismatch,
                    severity: ForensicsSeverity::Warning,
                    is_kill_switch: false,
                    title: "Non-enzymatic scaffolding target for small molecule".into(),
                    detail: format!(
                        "{symbol} is classified as a non-enzymatic scaffold; occupancy-driven small molecules often fail to ablate scaffolding signaling (consider PROTAC/degrader)."
                    ),
                });
            }
        }
        _ => {}
    }

    // Check if we have meaningful inputs at all
    let has_any_signal = input.localization != TargetLocalization::Unknown
        || input.function_class != TargetFunctionClass::Unknown
        || input.genetic_directionality != GeneticDirectionality::Unverified
        || !input.expression.normal_tissues.is_empty()
        || input.expression.tumor_rna_tpm.is_some()
        || input.adc.is_some()
        || input.protac.is_some()
        || input.oligo.is_some()
        || input.biologic.is_some()
        || !input.phewas_associations.is_empty()
        || !input.safety_liabilities.is_empty();

    // Sort flags deterministically: kill_switch desc, severity desc, title asc
    flags.sort_by(|a, b| {
        b.is_kill_switch
            .cmp(&a.is_kill_switch)
            .then_with(|| b.severity.cmp(&a.severity))
            .then_with(|| a.title.cmp(&b.title))
    });

    let kill_switch_count = flags.iter().filter(|f| f.is_kill_switch).count();
    let warning_count = flags
        .iter()
        .filter(|f| !f.is_kill_switch && f.severity == ForensicsSeverity::Warning)
        .count();

    let mut score = dec!(100);
    for flag in &flags {
        if flag.is_kill_switch {
            score -= dec!(40);
        } else if flag.severity == ForensicsSeverity::Critical {
            score -= dec!(25);
        } else if flag.severity == ForensicsSeverity::Warning {
            score -= dec!(15);
        }
    }
    if score < Decimal::ZERO {
        score = Decimal::ZERO;
    }

    let (verdict, risk_tier) = if !has_any_signal {
        (ModalityFitVerdict::InsufficientData, RiskTier::Moderate)
    } else if kill_switch_count > 0 {
        (ModalityFitVerdict::KillSwitchTriggered, RiskTier::High)
    } else if warning_count > 0 || score < dec!(80) {
        (
            ModalityFitVerdict::ConditionalFit,
            if warning_count >= 2 || score < dec!(65) {
                RiskTier::High
            } else {
                RiskTier::Moderate
            },
        )
    } else {
        (ModalityFitVerdict::StrongFit, RiskTier::Low)
    };

    let summary = match verdict {
        ModalityFitVerdict::InsufficientData => format!(
            "Insufficient target/modality inputs to score {} fit for {symbol}.",
            input.modality.label()
        ),
        ModalityFitVerdict::KillSwitchTriggered => format!(
            "{} on {symbol}: {} hard kill-switch(es) triggered (score {score}/100).",
            input.modality.label(),
            kill_switch_count
        ),
        ModalityFitVerdict::ConditionalFit => format!(
            "{} on {symbol}: conditional fit with {warning_count} warning(s) (score {score}/100).",
            input.modality.label()
        ),
        ModalityFitVerdict::StrongFit => format!(
            "{} on {symbol}: strong biological & translational fit (score {score}/100).",
            input.modality.label()
        ),
    };

    ModalityFitAssessment {
        target_symbol: symbol,
        modality: input.modality,
        verdict,
        fit_score: score,
        risk_tier,
        kill_switch_count,
        flags,
        directionality_check,
        phewas_tox_preview,
        summary,
    }
}

fn evaluate_adc_fit(
    symbol: &str,
    localization: TargetLocalization,
    expression: &TumorVsNormalExpression,
    adc: Option<&AdcFitParams>,
    flags: &mut Vec<ModalityKillSwitchFlag>,
) {
    // 1. Localization check: ADCs require cell-surface binding
    if localization.is_intracellular() || localization == TargetLocalization::Secreted {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::TargetLocalizationMismatch,
            severity: ForensicsSeverity::Critical,
            is_kill_switch: true,
            title: "ADC target is not cell-surface localized".into(),
            detail: format!(
                "{symbol} is {:?}; ADCs require cell-surface/transmembrane antigen engagement for targeted payload delivery.",
                localization
            ),
        });
    }

    // 2. Normal-organ antigen sink & tumor-vs-normal selectivity window
    let mut high_sink_organs: Vec<String> = Vec::new();
    let mut moderate_sink_organs: Vec<String> = Vec::new();
    let mut worst_ratio: Option<(Decimal, String)> = None;

    for nt in &expression.normal_tissues {
        if !is_vital_organ(&nt.organ) {
            continue;
        }
        let high_prot = nt.protein_level == Some(ExpressionLevel::High);
        let med_prot = nt.protein_level == Some(ExpressionLevel::Medium);
        let high_tpm = nt.rna_tpm.is_some_and(|t| t >= dec!(50));
        let med_tpm = nt.rna_tpm.is_some_and(|t| t >= dec!(15) && t < dec!(50));

        if high_prot || high_tpm {
            high_sink_organs.push(nt.organ.clone());
        } else if med_prot || med_tpm {
            moderate_sink_organs.push(nt.organ.clone());
        }

        if let (Some(tumor_tpm), Some(normal_tpm)) = (expression.tumor_rna_tpm, nt.rna_tpm)
            && normal_tpm > Decimal::ZERO
        {
            let ratio = (tumor_tpm / normal_tpm).round_dp(2);
            if worst_ratio.as_ref().is_none_or(|(r, _)| ratio < *r) {
                worst_ratio = Some((ratio, nt.organ.clone()));
            }
        }
    }

    if !high_sink_organs.is_empty() || worst_ratio.as_ref().is_some_and(|(r, _)| *r < dec!(2.0)) {
        let ratio_note = worst_ratio
            .as_ref()
            .map(|(r, org)| format!(" Worst tumor/normal ratio is {r}x in {org}."))
            .unwrap_or_default();
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::NormalOrganAntigenSink,
            severity: ForensicsSeverity::Critical,
            is_kill_switch: true,
            title: "Severe normal-organ ADC antigen sink risk".into(),
            detail: format!(
                "{symbol} shows high expression in vital normal organ(s) ({}){ratio_note} Narrow ADC therapeutic index.",
                if high_sink_organs.is_empty() {
                    "tumor/normal ratio < 2x".to_string()
                } else {
                    high_sink_organs.join(", ")
                }
            ),
        });
    } else if !moderate_sink_organs.is_empty()
        || worst_ratio.as_ref().is_some_and(|(r, _)| *r < dec!(5.0))
    {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::NormalOrganAntigenSink,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "Moderate normal-organ ADC expression window".into(),
            detail: format!(
                "{symbol} has moderate normal-organ expression ({}); monitor for on-target ADC toxicity and TMDD.",
                if moderate_sink_organs.is_empty() {
                    "tumor/normal ratio < 5x".to_string()
                } else {
                    moderate_sink_organs.join(", ")
                }
            ),
        });
    }

    let Some(params) = adc else {
        return;
    };

    // 3. Internalization & soluble shedding
    match params.internalization_rate {
        Some(ExpressionLevel::None) => {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::InternalizationOrShedding,
                severity: ForensicsSeverity::Critical,
                is_kill_switch: true,
                title: "Non-internalizing ADC target".into(),
                detail: format!(
                    "{symbol} exhibits negligible receptor internalization; intracellular payload release is blocked unless non-internalizing extracellular cleavage is engineered."
                ),
            });
        }
        Some(ExpressionLevel::Low) if params.bystander_effect_expected != Some(true) => {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::InternalizationOrShedding,
                severity: ForensicsSeverity::Warning,
                is_kill_switch: false,
                title: "Low ADC target internalization rate".into(),
                detail: format!(
                    "{symbol} has slow internalization without confirmed bystander effect, risking sub-therapeutic intracellular payload accumulation."
                ),
            });
        }
        _ => {}
    }

    if params.soluble_shedding_present == Some(true) {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::InternalizationOrShedding,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "Soluble antigen shedding decoy risk".into(),
            detail: format!(
                "Circulating shed {symbol} ectodomain can sequester ADC in plasma, reducing tumor exposure and driving non-target clearance."
            ),
        });
    }

    // 4. Payload cross-resistance & prior-line overlap (Topo1 vs. MMAE/DM1)
    if let Some(payload) = params.payload_class {
        let same_class_overlap = params.prior_line_payload_classes.contains(&payload);
        let microtubule_cross_overlap = payload.is_microtubule_family()
            && params
                .prior_line_payload_classes
                .iter()
                .any(|prior| prior.is_microtubule_family() && *prior != payload);

        if same_class_overlap {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::PayloadCrossResistance,
                severity: ForensicsSeverity::Critical,
                is_kill_switch: true,
                title: format!("Same-class ADC payload cross-resistance ({})", payload.label()),
                detail: format!(
                    "Target population has prior-line exposure to {}; sequencing the same payload class risks rapid cross-resistance (efflux/target-site resistance) and attenuated ORR/PFS.",
                    payload.label()
                ),
            });
        } else if microtubule_cross_overlap {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::PayloadCrossResistance,
                severity: ForensicsSeverity::Warning,
                is_kill_switch: false,
                title: "Microtubule payload family cross-resistance (MMAE/DM1)".into(),
                detail: format!(
                    "Program uses {} after prior microtubule ADC exposure; MMAE and DM1 share P-gp/MDR1 efflux and tubulin resistance mechanisms.",
                    payload.label()
                ),
            });
        }
    }
}

fn evaluate_protac_fit(
    symbol: &str,
    localization: TargetLocalization,
    function_class: TargetFunctionClass,
    protac: Option<&ProtacFitParams>,
    flags: &mut Vec<ModalityKillSwitchFlag>,
) {
    // 1. Intracellular localization constraint (UPS/proteasome is cytosolic/nuclear)
    if localization == TargetLocalization::Secreted {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::TargetLocalizationMismatch,
            severity: ForensicsSeverity::Critical,
            is_kill_switch: true,
            title: "Secreted target incompatible with intracellular PROTAC/degrader".into(),
            detail: format!(
                "{symbol} is secreted/extracellular; cytosolic E3 ubiquitin ligases (CRBN/VHL) and the 26S proteasome cannot degrade secreted targets."
            ),
        });
    } else if localization == TargetLocalization::CellSurface {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::TargetLocalizationMismatch,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "Cell-surface target constraint for cytosolic degrader".into(),
            detail: format!(
                "{symbol} is cell-surface localized; standard CRBN/VHL degraders require an accessible cytosolic domain (otherwise require LYTAC/AbTAC lysosomal degradation)."
            ),
        });
    }

    // 2. Scaffolding vs. enzymatic target function rationale
    if matches!(
        function_class,
        TargetFunctionClass::ScaffoldingNonEnzymatic | TargetFunctionClass::TranscriptionFactor
    ) {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::TargetFunctionMismatch,
            severity: ForensicsSeverity::Info,
            is_kill_switch: false,
            title: "Strong degrader rationale on non-enzymatic/scaffolding target".into(),
            detail: format!(
                "{symbol} is {:?}; event-driven degradation ablates scaffolding/transcriptional functions inaccessible to occupancy-driven inhibitors.",
                function_class
            ),
        });
    }

    let Some(params) = protac else {
        return;
    };

    // 3. E3 ligase expression in target tissue
    if let Some(level) = params.e3_ligase_tissue_expression {
        let ligase_label = params.e3_ligase.map_or("E3 ligase", |e| e.label());
        match level {
            ExpressionLevel::None | ExpressionLevel::Low => {
                flags.push(ModalityKillSwitchFlag {
                    category: KillSwitchCategory::E3LigaseExpressionGap,
                    severity: ForensicsSeverity::Critical,
                    is_kill_switch: true,
                    title: format!("Insufficient {ligase_label} expression in target tissue"),
                    detail: format!(
                        "{ligase_label} expression is {:?} in the target tissue, creating intrinsic resistance and poor ternary-complex ubiquitination of {symbol}.",
                        level
                    ),
                });
            }
            ExpressionLevel::Medium | ExpressionLevel::High => {}
        }
    }

    // 4. Hook effect & ternary complex validation
    if params.hook_effect_risk == Some(true) {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::HookEffectOrDegradationConstraint,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "PROTAC hook-effect dosing window risk".into(),
            detail: format!(
                "High-concentration binary complex saturation (hook effect) flagged for {symbol} degrader; requires tight PK/PD Cmax-Cmin window control."
            ),
        });
    }
    if params.ternary_complex_validated == Some(false) {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::HookEffectOrDegradationConstraint,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "Unvalidated ternary complex cooperativity".into(),
            detail: format!(
                "No validated cooperative E3-degrader-{symbol} ternary complex reported; cellular DC50/Dmax translation remains uncertain."
            ),
        });
    }
}

fn evaluate_oligo_fit(
    symbol: &str,
    oligo: Option<&OligoFitParams>,
    flags: &mut Vec<ModalityKillSwitchFlag>,
) {
    let Some(params) = oligo else {
        return;
    };

    // 1. Hepatic (GalNAc) vs. extra-hepatic delivery feasibility
    match params.delivery_route {
        Some(DeliveryTissueRoute::HepaticGalNac) => {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::DeliveryFeasibilityBarrier,
                severity: ForensicsSeverity::Info,
                is_kill_switch: false,
                title: "Validated hepatic GalNAc delivery route".into(),
                detail: format!(
                    "ASGPR-mediated GalNAc delivery for {symbol} is clinically de-risked with durable hepatic knockdown."
                ),
            });
        }
        Some(DeliveryTissueRoute::CnsIntrathecal) => {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::DeliveryFeasibilityBarrier,
                severity: ForensicsSeverity::Warning,
                is_kill_switch: false,
                title: "CNS intrathecal oligo delivery constraint".into(),
                detail: format!(
                    "Intrathecal administration for {symbol} is clinically feasible but carries invasive lumbar-puncture burden and rostral-caudal CSF distribution gradients."
                ),
            });
        }
        Some(DeliveryTissueRoute::LungInhaled | DeliveryTissueRoute::MuscleConjugate) => {
            let route_label = params.delivery_route.unwrap().label();
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::DeliveryFeasibilityBarrier,
                severity: ForensicsSeverity::Warning,
                is_kill_switch: false,
                title: format!("Emerging extra-hepatic delivery ({route_label})"),
                detail: format!(
                    "{route_label} delivery for {symbol} has higher endosomal-escape and tissue-penetration translational risk than hepatic GalNAc."
                ),
            });
        }
        Some(DeliveryTissueRoute::OcularIntravitreal) => {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::DeliveryFeasibilityBarrier,
                severity: ForensicsSeverity::Warning,
                is_kill_switch: false,
                title: "Local ocular intravitreal delivery burden".into(),
                detail: format!(
                    "Intravitreal oligo delivery for {symbol} avoids systemic barriers but requires repeat intraocular injection durability."
                ),
            });
        }
        Some(DeliveryTissueRoute::TumorSystemic | DeliveryTissueRoute::SystemicOther) => {
            let route_label = params.delivery_route.unwrap().label();
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::DeliveryFeasibilityBarrier,
                severity: ForensicsSeverity::Critical,
                is_kill_switch: true,
                title: format!("Extra-hepatic delivery kill-switch ({route_label})"),
                detail: format!(
                    "Systemic extra-hepatic oligo delivery ({route_label}) for {symbol} faces severe endothelial, renal-clearance, and endosomal-escape barriers without a validated tissue-tropic conjugate."
                ),
            });
        }
        None => {
            if let Some(organ) = params.target_organ.as_deref() {
                let lower = organ.trim().to_ascii_lowercase();
                if !lower.is_empty() && !lower.contains("liver") && !lower.contains("hepatic") {
                    flags.push(ModalityKillSwitchFlag {
                        category: KillSwitchCategory::DeliveryFeasibilityBarrier,
                        severity: ForensicsSeverity::Warning,
                        is_kill_switch: false,
                        title: format!("Unspecified extra-hepatic delivery route ({organ})"),
                        detail: format!(
                            "Target organ '{organ}' for {symbol} is extra-hepatic; specify a validated delivery conjugate/route."
                        ),
                    });
                }
            }
        }
    }

    // 2. mRNA / protein turnover kinetics fit
    match params.mrna_turnover {
        Some(MrnaTurnoverRate::Slow) => {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::MrnaTurnoverMismatch,
                severity: ForensicsSeverity::Warning,
                is_kill_switch: false,
                title: "Slow target protein/mRNA turnover".into(),
                detail: format!(
                    "Slow turnover of {symbol} delays pharmacodynamic knockdown onset and can mask efficacy in short-duration clinical readouts."
                ),
            });
        }
        Some(MrnaTurnoverRate::Fast) => {
            flags.push(ModalityKillSwitchFlag {
                category: KillSwitchCategory::MrnaTurnoverMismatch,
                severity: ForensicsSeverity::Info,
                is_kill_switch: false,
                title: "Fast mRNA turnover supports rapid knockdown readout".into(),
                detail: format!(
                    "Rapid {symbol} transcript turnover enables quick biomarker knockdown once RISC/RNase-H loading is achieved."
                ),
            });
        }
        _ => {}
    }
}

fn evaluate_biologic_fit(
    symbol: &str,
    modality: DrugModality,
    localization: TargetLocalization,
    expression: &TumorVsNormalExpression,
    biologic: Option<&BiologicFitParams>,
    flags: &mut Vec<ModalityKillSwitchFlag>,
) {
    // 1. Cell-surface vs. intracellular localization
    if localization.is_intracellular() {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::TargetLocalizationMismatch,
            severity: ForensicsSeverity::Critical,
            is_kill_switch: true,
            title: format!("{} cannot engage intracellular target", modality.label()),
            detail: format!(
                "{symbol} is intracellular ({:?}); standard mAbs and bispecifics cannot cross intact plasma membranes.",
                localization
            ),
        });
    }

    let is_tce = biologic.is_some_and(|b| b.is_t_cell_engager);

    // 2. CRS / on-target off-tumor sink risk
    let vital_elevated_organs: Vec<String> = expression
        .normal_tissues
        .iter()
        .filter(|nt| {
            is_vital_organ(&nt.organ)
                && (nt.protein_level.is_some_and(|l| l.is_elevated())
                    || nt.rna_tpm.is_some_and(|t| t >= dec!(20)))
        })
        .map(|nt| nt.organ.clone())
        .collect();

    if is_tce && !vital_elevated_organs.is_empty() {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::CytokineReleaseOrOffTumorSink,
            severity: ForensicsSeverity::Critical,
            is_kill_switch: true,
            title: "T-cell engager on-target off-tumor & CRS kill-switch".into(),
            detail: format!(
                "T-cell engager targeting {symbol} overlaps elevated normal expression in vital organ(s) ({}); high risk of severe CRS and fatal on-target off-tumor cytotoxicity.",
                vital_elevated_organs.join(", ")
            ),
        });
    } else if is_tce {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::CytokineReleaseOrOffTumorSink,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "T-cell engager CRS / step-up dosing liability".into(),
            detail: format!(
                "T-cell engaging bispecific on {symbol} carries inherent CRS/ICANS risk requiring step-up dosing and inpatient monitoring."
            ),
        });
    } else if !vital_elevated_organs.is_empty()
        || biologic.is_some_and(|b| b.high_circulating_antigen_sink == Some(true))
    {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::CytokineReleaseOrOffTumorSink,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "Normal-organ or circulating antigen sink (TMDD)".into(),
            detail: format!(
                "{} targeting {symbol} faces normal-tissue/circulating antigen sink ({}), potentially driving non-linear TMDD clearance and higher dosing requirements.",
                modality.label(),
                if vital_elevated_organs.is_empty() {
                    "high circulating antigen".to_string()
                } else {
                    vital_elevated_organs.join(", ")
                }
            ),
        });
    }

    // 3. Shedding / decoy receptor risk
    if biologic.is_some_and(|b| b.soluble_decoy_or_shedding == Some(true)) {
        flags.push(ModalityKillSwitchFlag {
            category: KillSwitchCategory::InternalizationOrShedding,
            severity: ForensicsSeverity::Warning,
            is_kill_switch: false,
            title: "Soluble decoy / receptor shedding risk".into(),
            detail: format!(
                "Soluble shed {symbol} acts as a decoy sink in circulation, neutralizing {} binding before target-tissue engagement.",
                modality.label()
            ),
        });
    }
}

// ---------------------------------------------------------------------------
// 4. Oncology Escape-Pathway Stress Tester (2-Hop Directed Graph)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CandidateRoute {
    category: EscapeRouteCategory,
    node_path: Vec<String>,
    escape_gene: String,
    pathway_name: String,
    risk_score: Decimal,
    mechanism_summary: String,
}

fn edge_confidence_or_default(edge: &PathwayInteractionEdge) -> Decimal {
    edge.confidence
        .unwrap_or(dec!(0.70))
        .clamp(dec!(0.10), dec!(1.00))
}

fn score_candidate(base: Decimal, confidence: Decimal, convergence_bonus: Decimal) -> Decimal {
    let scaled = (base * (dec!(0.60) + dec!(0.40) * confidence)) + convergence_bonus;
    scaled.round_dp(1).clamp(Decimal::ZERO, dec!(100))
}

fn matches_gene_token(gene: &str, tokens: &[String]) -> Option<String> {
    let g = normalize_symbol(gene);
    if g.is_empty() {
        return None;
    }
    for raw in tokens {
        let upper = raw.trim().to_ascii_uppercase();
        if upper.is_empty() {
            continue;
        }
        // Exact match or token boundary match (e.g. "KRAS G12C", "MET amplification")
        if upper == g
            || upper
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                .any(|part| part == g)
        {
            return Some(raw.trim().to_string());
        }
    }
    None
}

/// Stress-test oncology escape/bypass pathways from directed 2-hop pathway edges
/// around `input.target_symbol`.
///
/// - Strictly gated to `TherapeuticArea::Oncology` (returns `InsufficientData` otherwise).
/// - Returns `InsufficientData` when `edges` is empty or no valid escape paths connect
///   to `target_symbol` — never fabricates bypasses.
/// - Ranks the top 3 routes across `ParallelCompensatory`, `DownstreamReactivation`,
///   and `UpstreamFeedback`, and evaluates trial defense (`ComboDefended`,
///   `BiomarkerExcluded`, `UndefendedEscape`).
#[must_use]
pub fn stress_test_escape_pathways(input: &EscapeStressTestInput) -> EscapePathwayStressTest {
    let target = normalize_symbol(&input.target_symbol);

    if input.therapeutic_area != TherapeuticArea::Oncology {
        let reason = format!(
            "Escape-pathway stress testing is strictly gated to oncology (received {}).",
            input.therapeutic_area.as_str()
        );
        return EscapePathwayStressTest {
            target_symbol: target,
            therapeutic_area: input.therapeutic_area,
            status: EscapeStressTestStatus::InsufficientData,
            insufficient_data_reason: Some(reason.clone()),
            top_routes: Vec::new(),
            overall_risk_tier: RiskTier::Low,
            undefended_count: 0,
            summary: reason,
        };
    }

    if target.is_empty() || input.edges.is_empty() {
        let reason = if target.is_empty() {
            "Target gene symbol is empty; cannot evaluate escape pathways.".to_string()
        } else {
            format!(
                "No directed pathway interaction edges supplied for {target}; returning InsufficientData rather than fabricating bypasses."
            )
        };
        return EscapePathwayStressTest {
            target_symbol: target,
            therapeutic_area: input.therapeutic_area,
            status: EscapeStressTestStatus::InsufficientData,
            insufficient_data_reason: Some(reason.clone()),
            top_routes: Vec::new(),
            overall_risk_tier: RiskTier::Low,
            undefended_count: 0,
            summary: reason,
        };
    }

    // Normalize edges and build adjacency indices
    let normalized_edges: Vec<PathwayInteractionEdge> = input
        .edges
        .iter()
        .filter_map(|e| {
            let src = normalize_symbol(&e.source_symbol);
            let dst = normalize_symbol(&e.target_symbol);
            if src.is_empty() || dst.is_empty() || src == dst {
                return None;
            }
            Some(PathwayInteractionEdge {
                source_symbol: src,
                target_symbol: dst,
                edge_kind: e.edge_kind,
                pathway_id: e.pathway_id.clone(),
                pathway_name: e.pathway_name.clone(),
                confidence: e.confidence,
                source_database: e.source_database.clone(),
            })
        })
        .collect();

    let mut outgoing: BTreeMap<String, Vec<&PathwayInteractionEdge>> = BTreeMap::new();
    let mut incoming: BTreeMap<String, Vec<&PathwayInteractionEdge>> = BTreeMap::new();
    for edge in &normalized_edges {
        outgoing
            .entry(edge.source_symbol.clone())
            .or_default()
            .push(edge);
        incoming
            .entry(edge.target_symbol.clone())
            .or_default()
            .push(edge);
    }

    let mut candidates: Vec<CandidateRoute> = Vec::new();

    // A. Explicit ParallelCompensatory edges touching target
    for edge in &normalized_edges {
        if edge.edge_kind == PathwayEdgeKind::CompensatesParallel {
            let bypass_gene = if edge.source_symbol == target {
                edge.target_symbol.clone()
            } else if edge.target_symbol == target {
                edge.source_symbol.clone()
            } else {
                continue;
            };
            let conf = edge_confidence_or_default(edge);
            candidates.push(CandidateRoute {
                category: EscapeRouteCategory::ParallelCompensatory,
                node_path: vec![target.clone(), bypass_gene.clone()],
                escape_gene: bypass_gene.clone(),
                pathway_name: edge.pathway_name.clone(),
                risk_score: score_candidate(dec!(84), conf, dec!(4)),
                mechanism_summary: format!(
                    "{bypass_gene} provides a direct parallel compensatory bypass around {target} inhibition in {}.",
                    edge.pathway_name
                ),
            });
        }
    }

    // B. 1-hop & 2-hop downstream nodes from target
    if let Some(hop1_edges) = outgoing.get(&target) {
        for e1 in hop1_edges {
            let mid = &e1.target_symbol;
            let conf1 = edge_confidence_or_default(e1);

            // B1. Parallel compensatory convergence: target -> mid (Activates) AND parallel P -> mid (Activates)
            if e1.edge_kind == PathwayEdgeKind::Activates
                && let Some(inc_mid) = incoming.get(mid)
            {
                for alt in inc_mid {
                    if alt.source_symbol != target && alt.edge_kind == PathwayEdgeKind::Activates {
                        let conf_alt = edge_confidence_or_default(alt);
                        let avg_conf = (conf1 + conf_alt) / dec!(2);
                        candidates.push(CandidateRoute {
                            category: EscapeRouteCategory::ParallelCompensatory,
                            node_path: vec![target.clone(), alt.source_symbol.clone(), mid.clone()],
                            escape_gene: alt.source_symbol.clone(),
                            pathway_name: alt.pathway_name.clone(),
                            risk_score: score_candidate(dec!(82), avg_conf, dec!(3)),
                            mechanism_summary: format!(
                                "Parallel receptor/node {} bypasses {target} blockade by independently activating shared downstream effector {mid} ({}).",
                                alt.source_symbol, alt.pathway_name
                            ),
                        });
                    }
                }
            }

            // B2. 2-hop DownstreamReactivation: target -> mid (Activates) -> leaf (Activates)
            if e1.edge_kind == PathwayEdgeKind::Activates
                && let Some(hop2_edges) = outgoing.get(mid)
            {
                for e2 in hop2_edges {
                    if e2.target_symbol == target {
                        continue;
                    }
                    if e2.edge_kind == PathwayEdgeKind::Activates {
                        let conf2 = edge_confidence_or_default(e2);
                        let avg_conf = (conf1 + conf2) / dec!(2);
                        candidates.push(CandidateRoute {
                            category: EscapeRouteCategory::DownstreamReactivation,
                            node_path: vec![target.clone(), mid.clone(), e2.target_symbol.clone()],
                            escape_gene: mid.clone(),
                            pathway_name: e2.pathway_name.clone(),
                            risk_score: score_candidate(dec!(76), avg_conf, Decimal::ZERO),
                            mechanism_summary: format!(
                                "Downstream reactivation via {mid} -> {} can restore pathway flux independent of upstream {target} inhibition ({}).",
                                e2.target_symbol, e2.pathway_name
                            ),
                        });
                    } else if e2.edge_kind == PathwayEdgeKind::FeedbackLoop
                        || e2.edge_kind == PathwayEdgeKind::Inhibits
                    {
                        // Relief of negative feedback: target -> mid --| upstream/target
                        let conf2 = edge_confidence_or_default(e2);
                        let avg_conf = (conf1 + conf2) / dec!(2);
                        candidates.push(CandidateRoute {
                            category: EscapeRouteCategory::UpstreamFeedback,
                            node_path: vec![target.clone(), mid.clone(), e2.target_symbol.clone()],
                            escape_gene: e2.target_symbol.clone(),
                            pathway_name: e2.pathway_name.clone(),
                            risk_score: score_candidate(dec!(72), avg_conf, Decimal::ZERO),
                            mechanism_summary: format!(
                                "Inhibiting {target} relieves {mid}-mediated negative feedback on {}, driving rebound signaling ({}).",
                                e2.target_symbol, e2.pathway_name
                            ),
                        });
                    }
                }
            }

            // B3. Explicit FeedbackLoop edge from target -> mid
            if e1.edge_kind == PathwayEdgeKind::FeedbackLoop {
                candidates.push(CandidateRoute {
                    category: EscapeRouteCategory::UpstreamFeedback,
                    node_path: vec![target.clone(), mid.clone()],
                    escape_gene: mid.clone(),
                    pathway_name: e1.pathway_name.clone(),
                    risk_score: score_candidate(dec!(74), conf1, dec!(2)),
                    mechanism_summary: format!(
                        "Direct feedback loop between {target} and {mid} can trigger rebound pathway activation upon target inhibition ({}).",
                        e1.pathway_name
                    ),
                });
            }
        }
    }

    // C. Incoming FeedbackLoop edges into target (upstream feedback relief)
    if let Some(inc_target) = incoming.get(&target) {
        for e_in in inc_target {
            if e_in.edge_kind == PathwayEdgeKind::FeedbackLoop {
                let conf = edge_confidence_or_default(e_in);
                candidates.push(CandidateRoute {
                    category: EscapeRouteCategory::UpstreamFeedback,
                    node_path: vec![e_in.source_symbol.clone(), target.clone()],
                    escape_gene: e_in.source_symbol.clone(),
                    pathway_name: e_in.pathway_name.clone(),
                    risk_score: score_candidate(dec!(73), conf, dec!(2)),
                    mechanism_summary: format!(
                        "Upstream feedback regulator {} can drive adaptive rebound reactivation of {target} signaling ({}).",
                        e_in.source_symbol, e_in.pathway_name
                    ),
                });
            }
        }
    }

    if candidates.is_empty() {
        let reason = format!(
            "Supplied pathway edges contain no connected 2-hop escape routes around {target}; returning InsufficientData."
        );
        return EscapePathwayStressTest {
            target_symbol: target,
            therapeutic_area: input.therapeutic_area,
            status: EscapeStressTestStatus::InsufficientData,
            insufficient_data_reason: Some(reason.clone()),
            top_routes: Vec::new(),
            overall_risk_tier: RiskTier::Low,
            undefended_count: 0,
            summary: reason,
        };
    }

    // Deduplicate by (escape_gene, category), retaining highest risk_score
    let mut best_by_key: BTreeMap<(String, EscapeRouteCategory), CandidateRoute> = BTreeMap::new();
    for cand in candidates {
        let key = (cand.escape_gene.clone(), cand.category);
        match best_by_key.get(&key) {
            Some(existing) if existing.risk_score >= cand.risk_score => {}
            _ => {
                best_by_key.insert(key, cand);
            }
        }
    }

    let mut ranked: Vec<CandidateRoute> = best_by_key.into_values().collect();
    ranked.sort_by(|a, b| {
        b.risk_score
            .cmp(&a.risk_score)
            .then_with(|| a.escape_gene.cmp(&b.escape_gene))
            .then_with(|| a.category.as_str().cmp(b.category.as_str()))
    });
    ranked.truncate(3);

    let top_routes: Vec<EscapeRouteRank> = ranked
        .into_iter()
        .enumerate()
        .map(|(idx, cand)| {
            let non_target_nodes: Vec<&str> = cand
                .node_path
                .iter()
                .map(String::as_str)
                .filter(|n| *n != target)
                .collect();

            let combo_hit = non_target_nodes
                .iter()
                .find_map(|gene| matches_gene_token(gene, &input.combination_targets));
            let biomarker_hit = non_target_nodes
                .iter()
                .find_map(|gene| matches_gene_token(gene, &input.excluded_biomarkers));

            let (defense_status, defense_rationale) = if let Some(matched) = combo_hit {
                (
                    EscapeDefenseStatus::ComboDefended,
                    format!(
                        "Regimen co-targets {matched}, directly defending against {} escape.",
                        cand.escape_gene
                    ),
                )
            } else if let Some(matched) = biomarker_hit {
                (
                    EscapeDefenseStatus::BiomarkerExcluded,
                    format!(
                        "Trial eligibility excludes biomarker '{matched}', mitigating pre-existing {} escape clones.",
                        cand.escape_gene
                    ),
                )
            } else {
                (
                    EscapeDefenseStatus::UndefendedEscape,
                    format!(
                        "No combination co-target or eligibility exclusion covers {} ({}).",
                        cand.escape_gene,
                        cand.category.label()
                    ),
                )
            };

            EscapeRouteRank {
                rank: (idx + 1) as u8,
                category: cand.category,
                node_path: cand.node_path,
                escape_gene: cand.escape_gene,
                pathway_name: cand.pathway_name,
                risk_score: cand.risk_score,
                defense_status,
                defense_rationale,
                mechanism_summary: cand.mechanism_summary,
            }
        })
        .collect();

    let undefended_count = top_routes
        .iter()
        .filter(|r| r.defense_status == EscapeDefenseStatus::UndefendedEscape)
        .count();
    let max_undefended_score = top_routes
        .iter()
        .filter(|r| r.defense_status == EscapeDefenseStatus::UndefendedEscape)
        .map(|r| r.risk_score)
        .max()
        .unwrap_or(Decimal::ZERO);

    let overall_risk_tier = if undefended_count >= 2 || max_undefended_score >= dec!(75) {
        RiskTier::High
    } else if undefended_count == 1 {
        RiskTier::Moderate
    } else {
        RiskTier::Low
    };

    let summary = format!(
        "{target} escape-pathway stress test ({overall_risk_tier} risk): ranked {} route(s), {} undefended.",
        top_routes.len(),
        undefended_count
    );

    EscapePathwayStressTest {
        target_symbol: target,
        therapeutic_area: input.therapeutic_area,
        status: EscapeStressTestStatus::Evaluated,
        insufficient_data_reason: None,
        top_routes,
        overall_risk_tier,
        undefended_count,
        summary,
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::modality_fit::AdcPayloadClass;

    fn base_input(
        target: &str,
        modality: DrugModality,
        action: TargetActionType,
    ) -> ModalityFitInput {
        ModalityFitInput {
            target_symbol: target.into(),
            modality,
            action_type: action,
            therapeutic_area: TherapeuticArea::Oncology,
            localization: TargetLocalization::CellSurface,
            function_class: TargetFunctionClass::ReceptorSignaling,
            expression: TumorVsNormalExpression::default(),
            genetic_directionality: GeneticDirectionality::GainOfFunctionInhibit,
            genetic_constraint: None,
            safety_liabilities: Vec::new(),
            phewas_associations: Vec::new(),
            adc: None,
            protac: None,
            oligo: None,
            biologic: None,
        }
    }

    fn normal_tissue(
        organ: &str,
        tissue: &str,
        tpm: Decimal,
        prot: Option<ExpressionLevel>,
    ) -> NormalTissueExpression {
        NormalTissueExpression {
            gene_symbol: "ERBB2".into(),
            organ: organ.into(),
            tissue_name: tissue.into(),
            rna_tpm: Some(tpm),
            protein_level: prot,
            source: "gtex_v8".into(),
        }
    }

    #[test]
    fn adc_kill_switches_trigger_on_antigen_sink_and_same_class_payload_overlap() {
        let mut input = base_input("HER3", DrugModality::Adc, TargetActionType::Binder);
        input.expression = TumorVsNormalExpression {
            tumor_rna_tpm: Some(dec!(80)),
            tumor_protein_level: Some(ExpressionLevel::High),
            normal_tissues: vec![normal_tissue(
                "lung",
                "Lung",
                dec!(60),
                Some(ExpressionLevel::High),
            )],
        };
        input.adc = Some(AdcFitParams {
            payload_class: Some(AdcPayloadClass::Topo1Inhibitor),
            prior_line_payload_classes: vec![AdcPayloadClass::Topo1Inhibitor],
            internalization_rate: Some(ExpressionLevel::High),
            soluble_shedding_present: Some(true),
            bystander_effect_expected: Some(true),
        });

        let res = evaluate_modality_fit(&input);
        assert_eq!(res.verdict, ModalityFitVerdict::KillSwitchTriggered);
        assert_eq!(res.risk_tier, RiskTier::High);
        assert!(res.kill_switch_count >= 2);
        assert!(
            res.flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::NormalOrganAntigenSink
                    && f.is_kill_switch)
        );
        assert!(
            res.flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::PayloadCrossResistance
                    && f.is_kill_switch)
        );
        assert!(
            res.flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::InternalizationOrShedding)
        );
    }

    #[test]
    fn adc_microtubule_mmae_after_dm1_flags_cross_resistance_warning() {
        let mut input = base_input("TROP2", DrugModality::Adc, TargetActionType::Binder);
        input.expression.tumor_rna_tpm = Some(dec!(120));
        input.adc = Some(AdcFitParams {
            payload_class: Some(AdcPayloadClass::MicrotubuleMmae),
            prior_line_payload_classes: vec![AdcPayloadClass::MicrotubuleDm1],
            internalization_rate: Some(ExpressionLevel::Medium),
            soluble_shedding_present: Some(false),
            bystander_effect_expected: Some(true),
        });

        let res = evaluate_modality_fit(&input);
        assert_eq!(res.verdict, ModalityFitVerdict::ConditionalFit);
        assert!(
            res.flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::PayloadCrossResistance
                    && !f.is_kill_switch)
        );
    }

    #[test]
    fn protac_kill_switches_on_low_e3_ligase_and_secreted_target() {
        let mut input = base_input("IRAK4", DrugModality::Degrader, TargetActionType::Degrader);
        input.localization = TargetLocalization::IntracellularCytoplasmic;
        input.function_class = TargetFunctionClass::ScaffoldingNonEnzymatic;
        input.protac = Some(ProtacFitParams {
            e3_ligase: Some(crate::domain::modality_fit::E3LigaseClass::Crbn),
            e3_ligase_tissue_expression: Some(ExpressionLevel::Low),
            hook_effect_risk: Some(true),
            ternary_complex_validated: Some(true),
        });

        let res = evaluate_modality_fit(&input);
        assert_eq!(res.verdict, ModalityFitVerdict::KillSwitchTriggered);
        assert!(
            res.flags.iter().any(
                |f| f.category == KillSwitchCategory::E3LigaseExpressionGap && f.is_kill_switch
            )
        );
        assert!(
            res.flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::HookEffectOrDegradationConstraint)
        );
        assert!(
            res.flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::TargetFunctionMismatch
                    && f.severity == ForensicsSeverity::Info)
        );

        // Secreted target is also a hard kill-switch for intracellular PROTAC
        input.localization = TargetLocalization::Secreted;
        let res_sec = evaluate_modality_fit(&input);
        assert!(res_sec.flags.iter().any(|f| f.category
            == KillSwitchCategory::TargetLocalizationMismatch
            && f.is_kill_switch));
    }

    #[test]
    fn oligo_hepatic_galnac_strong_fit_vs_systemic_tumor_kill_switch() {
        let mut hepatic = base_input("PCSK9", DrugModality::Rnai, TargetActionType::GeneSilencer);
        hepatic.therapeutic_area = TherapeuticArea::Cardiometabolic;
        hepatic.genetic_directionality = GeneticDirectionality::LossOfFunctionProtect;
        hepatic.oligo = Some(OligoFitParams {
            delivery_route: Some(DeliveryTissueRoute::HepaticGalNac),
            target_organ: Some("liver".into()),
            mrna_turnover: Some(MrnaTurnoverRate::Fast),
            conjugate_or_carrier: Some("GalNAc".into()),
        });

        let res_hep = evaluate_modality_fit(&hepatic);
        assert_eq!(res_hep.verdict, ModalityFitVerdict::StrongFit);
        assert_eq!(res_hep.fit_score, dec!(100));

        let mut tumor_aso = base_input("KRAS", DrugModality::Aso, TargetActionType::GeneSilencer);
        tumor_aso.oligo = Some(OligoFitParams {
            delivery_route: Some(DeliveryTissueRoute::TumorSystemic),
            target_organ: Some("pancreas".into()),
            mrna_turnover: Some(MrnaTurnoverRate::Slow),
            conjugate_or_carrier: None,
        });

        let res_tumor = evaluate_modality_fit(&tumor_aso);
        assert_eq!(res_tumor.verdict, ModalityFitVerdict::KillSwitchTriggered);
        assert!(res_tumor.flags.iter().any(|f| f.category
            == KillSwitchCategory::DeliveryFeasibilityBarrier
            && f.is_kill_switch));
        assert!(
            res_tumor
                .flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::MrnaTurnoverMismatch)
        );
    }

    #[test]
    fn biologic_tce_kill_switch_on_intracellular_or_vital_organ_overlap() {
        let mut tce = base_input("DLL3", DrugModality::Bispecific, TargetActionType::Antibody);
        tce.expression.normal_tissues = vec![normal_tissue(
            "heart",
            "Heart - Left Ventricle",
            dec!(35),
            Some(ExpressionLevel::Medium),
        )];
        tce.biologic = Some(BiologicFitParams {
            is_t_cell_engager: true,
            soluble_decoy_or_shedding: Some(true),
            high_circulating_antigen_sink: Some(false),
            fc_effector_active: Some(false),
        });

        let res = evaluate_modality_fit(&tce);
        assert_eq!(res.verdict, ModalityFitVerdict::KillSwitchTriggered);
        assert!(res.flags.iter().any(|f| f.category
            == KillSwitchCategory::CytokineReleaseOrOffTumorSink
            && f.is_kill_switch));
        assert!(
            res.flags
                .iter()
                .any(|f| f.category == KillSwitchCategory::InternalizationOrShedding)
        );

        let mut intra_mab = base_input("TP53", DrugModality::Antibody, TargetActionType::Antibody);
        intra_mab.localization = TargetLocalization::IntracellularNuclear;
        let res_intra = evaluate_modality_fit(&intra_mab);
        assert_eq!(res_intra.verdict, ModalityFitVerdict::KillSwitchTriggered);
        assert!(res_intra.flags.iter().any(|f| f.category
            == KillSwitchCategory::TargetLocalizationMismatch
            && f.is_kill_switch));
    }

    #[test]
    fn genetic_directionality_polarity_mismatch_triggers_kill_switch() {
        let lof_inhibit = evaluate_genetic_directionality(
            GeneticDirectionality::LossOfFunctionDisease,
            TargetActionType::Inhibitor,
        );
        assert_eq!(
            lof_inhibit.concordance,
            DirectionalityConcordance::DiscordantKillSwitch
        );

        let lof_degrader = evaluate_genetic_directionality(
            GeneticDirectionality::LossOfFunctionDisease,
            TargetActionType::Degrader,
        );
        assert_eq!(
            lof_degrader.concordance,
            DirectionalityConcordance::DiscordantKillSwitch
        );

        let gof_agonist = evaluate_genetic_directionality(
            GeneticDirectionality::GainOfFunctionInhibit,
            TargetActionType::Agonist,
        );
        assert_eq!(
            gof_agonist.concordance,
            DirectionalityConcordance::DiscordantKillSwitch
        );

        let lof_protect_inhibitor = evaluate_genetic_directionality(
            GeneticDirectionality::LossOfFunctionProtect,
            TargetActionType::Inhibitor,
        );
        assert_eq!(
            lof_protect_inhibitor.concordance,
            DirectionalityConcordance::Concordant
        );

        // End-to-end through evaluate_modality_fit
        let mut input = base_input(
            "BRCA1",
            DrugModality::SmallMolecule,
            TargetActionType::Inhibitor,
        );
        input.genetic_directionality = GeneticDirectionality::LossOfFunctionDisease;
        let fit = evaluate_modality_fit(&input);
        assert_eq!(fit.verdict, ModalityFitVerdict::KillSwitchTriggered);
        assert!(fit.flags.iter().any(|f| f.category
            == KillSwitchCategory::GeneticDirectionalityMismatch
            && f.is_kill_switch));
    }

    #[test]
    fn phewas_tox_preview_synthesizes_genetics_and_constraint() {
        let preview = preview_phewas_on_target_tox(
            "ERBB2",
            &[PhewasAssociation {
                phenotype: "Dilated cardiomyopathy".into(),
                organ_system: "heart".into(),
                p_value_neg_log10: Some(dec!(9.4)),
                effect_direction: Some("lof_risk".into()),
                is_severe_adverse: true,
                source: "ukb_phewas".into(),
            }],
            &[],
            &[],
            Some(&TargetGeneticConstraint {
                pli: Some(dec!(0.98)),
                loeuf: Some(dec!(0.22)),
                oe_lof: Some(dec!(0.15)),
            }),
        );

        assert_eq!(preview.risk_tier, RiskTier::High);
        assert!(preview.high_constraint_warning);
        assert_eq!(preview.signals.len(), 1);
        assert_eq!(preview.signals[0].severity, ForensicsSeverity::Critical);
    }

    fn edge(
        src: &str,
        dst: &str,
        kind: PathwayEdgeKind,
        pw: &str,
        conf: Decimal,
    ) -> PathwayInteractionEdge {
        PathwayInteractionEdge {
            source_symbol: src.into(),
            target_symbol: dst.into(),
            edge_kind: kind,
            pathway_id: "R-HSA-177929".into(),
            pathway_name: pw.into(),
            confidence: Some(conf),
            source_database: "reactome".into(),
        }
    }

    #[test]
    fn escape_pathway_stress_test_ranks_top_3_and_evaluates_defenses() {
        let input = EscapeStressTestInput {
            target_symbol: "EGFR".into(),
            therapeutic_area: TherapeuticArea::Oncology,
            edges: vec![
                // Parallel bypass: EGFR -> PIK3CA and MET -> PIK3CA
                edge(
                    "EGFR",
                    "PIK3CA",
                    PathwayEdgeKind::Activates,
                    "Signaling by EGFR",
                    dec!(0.95),
                ),
                edge(
                    "MET",
                    "PIK3CA",
                    PathwayEdgeKind::Activates,
                    "Signaling by MET",
                    dec!(0.92),
                ),
                // Direct parallel compensatory: EGFR <-> ERBB3
                edge(
                    "EGFR",
                    "ERBB3",
                    PathwayEdgeKind::CompensatesParallel,
                    "Signaling by ERBB2/3",
                    dec!(0.90),
                ),
                // Downstream reactivation: EGFR -> KRAS -> RAF1
                edge(
                    "EGFR",
                    "KRAS",
                    PathwayEdgeKind::Activates,
                    "MAPK cascade",
                    dec!(0.90),
                ),
                edge(
                    "KRAS",
                    "RAF1",
                    PathwayEdgeKind::Activates,
                    "MAPK cascade",
                    dec!(0.88),
                ),
                // Upstream feedback: DUSP6 -> EGFR feedback
                edge(
                    "DUSP6",
                    "EGFR",
                    PathwayEdgeKind::FeedbackLoop,
                    "MAPK negative feedback",
                    dec!(0.80),
                ),
            ],
            combination_targets: vec!["MET".into()],
            excluded_biomarkers: vec!["KRAS G12C".into()],
        };

        let res = stress_test_escape_pathways(&input);
        assert_eq!(res.status, EscapeStressTestStatus::Evaluated);
        assert_eq!(res.top_routes.len(), 3);
        assert_eq!(res.top_routes[0].rank, 1);
        assert_eq!(res.top_routes[1].rank, 2);
        assert_eq!(res.top_routes[2].rank, 3);

        // ERBB3 is undefended, MET is combo-defended, KRAS is biomarker-excluded
        let erbb3 = res
            .top_routes
            .iter()
            .find(|r| r.escape_gene == "ERBB3")
            .unwrap();
        assert_eq!(erbb3.defense_status, EscapeDefenseStatus::UndefendedEscape);
        assert_eq!(erbb3.category, EscapeRouteCategory::ParallelCompensatory);

        let met = res
            .top_routes
            .iter()
            .find(|r| r.escape_gene == "MET")
            .unwrap();
        assert_eq!(met.defense_status, EscapeDefenseStatus::ComboDefended);

        let kras = res
            .top_routes
            .iter()
            .find(|r| r.escape_gene == "KRAS")
            .unwrap();
        assert_eq!(kras.defense_status, EscapeDefenseStatus::BiomarkerExcluded);
        assert_eq!(kras.category, EscapeRouteCategory::DownstreamReactivation);

        assert_eq!(res.undefended_count, 1);
        assert_eq!(res.overall_risk_tier, RiskTier::High); // ERBB3 risk_score >= 75
    }

    #[test]
    fn escape_pathway_stress_test_returns_insufficient_data_outside_oncology_or_when_empty() {
        let non_onc = stress_test_escape_pathways(&EscapeStressTestInput {
            target_symbol: "PCSK9".into(),
            therapeutic_area: TherapeuticArea::Cardiometabolic,
            edges: vec![edge(
                "PCSK9",
                "LDLR",
                PathwayEdgeKind::Inhibits,
                "LDL clearance",
                dec!(0.9),
            )],
            combination_targets: Vec::new(),
            excluded_biomarkers: Vec::new(),
        });
        assert_eq!(non_onc.status, EscapeStressTestStatus::InsufficientData);
        assert!(non_onc.top_routes.is_empty());
        assert!(non_onc.insufficient_data_reason.is_some());

        let empty_edges = stress_test_escape_pathways(&EscapeStressTestInput {
            target_symbol: "EGFR".into(),
            therapeutic_area: TherapeuticArea::Oncology,
            edges: Vec::new(),
            combination_targets: Vec::new(),
            excluded_biomarkers: Vec::new(),
        });
        assert_eq!(empty_edges.status, EscapeStressTestStatus::InsufficientData);
        assert!(empty_edges.top_routes.is_empty());

        let disconnected = stress_test_escape_pathways(&EscapeStressTestInput {
            target_symbol: "EGFR".into(),
            therapeutic_area: TherapeuticArea::Oncology,
            edges: vec![edge(
                "CDK4",
                "RB1",
                PathwayEdgeKind::Inhibits,
                "Cell cycle",
                dec!(0.9),
            )],
            combination_targets: Vec::new(),
            excluded_biomarkers: Vec::new(),
        });
        assert_eq!(
            disconnected.status,
            EscapeStressTestStatus::InsufficientData
        );
        assert!(disconnected.top_routes.is_empty());
    }
}
