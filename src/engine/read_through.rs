//! Phase 8C Feature #2 pure engine: Forensic Second-Wave Arbitrage &
//! Signed Class Read-Through.
//!
//! Zero I/O — deterministic `Decimal` evaluation enforcing the hard scientific
//! guard that `CompetitiveClearance` can never fire on clean efficacy futility
//! in a Grade A/B trial regardless of manual `engineered_fix_for` tags.

use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::ReadoutAuditReport;
use crate::domain::protocol_forensics::ForensicsSeverity;
use crate::domain::read_through::{
    EngineeredFixTag, ProgramMoaAttributes, ReadThroughEvent, ReadThroughEventKind,
    RivalFailureAttribution, SignedReadThroughAssessment, SignedReadThroughKind,
};
use crate::domain::research::{ClinicalTrial, DrugProgram};
use crate::domain::safety_forensics::{SafetyForensicsFlagKind, TrialSafetyForensicsResponse};
use crate::domain::target_biology::{TargetActionType, TargetInteractionEdge};
use crate::engine::moa_exposure::is_opposite_action;
use crate::ids::BiologicalTargetId;

const CURATED_INTERACTION_MIN_SCORE: Decimal = dec!(0.80);

/// Peer target link descriptor passed into [`evaluate_signed_read_through`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTargetLinkInput {
    pub target_id: BiologicalTargetId,
    pub hgnc_symbol: String,
    pub action_type: TargetActionType,
}

/// Infer specific corroborating modality/safety/design flaws from a rival trial,
/// statistical readout audit, and intra-trial safety forensics.
pub fn infer_corroborating_flaws(
    trial: Option<&ClinicalTrial>,
    readout_audit: Option<&ReadoutAuditReport>,
    safety_forensics: Option<&TrialSafetyForensicsResponse>,
) -> Vec<EngineeredFixTag> {
    let mut flaws: Vec<EngineeredFixTag> = Vec::new();
    let mut push_unique = |tag: EngineeredFixTag| {
        if !flaws.contains(&tag) {
            flaws.push(tag);
        }
    };

    if let Some(sf) = safety_forensics {
        for flag in &sf.flags {
            match flag.kind {
                SafetyForensicsFlagKind::ToxicityCliff
                | SafetyForensicsFlagKind::AeDropoutAsymmetry => {
                    push_unique(EngineeredFixTag::NarrowTherapeuticIndex);
                }
                SafetyForensicsFlagKind::TargetOrganOverlap => {
                    push_unique(EngineeredFixTag::OffTargetToxicity);
                }
                SafetyForensicsFlagKind::NonMonotonicDoseResponse => {
                    push_unique(EngineeredFixTag::DosingSchedule);
                }
                SafetyForensicsFlagKind::BaselineArmImbalance => {
                    push_unique(EngineeredFixTag::BiomarkerSelection);
                }
                SafetyForensicsFlagKind::LoeDropoutSurge
                | SafetyForensicsFlagKind::ImmatureSafetyWindow => {}
            }
        }
    }

    if let Some(why) = trial
        .and_then(|t| t.protocol.as_ref())
        .and_then(|p| p.why_stopped.as_deref())
    {
        let lower = why.to_ascii_lowercase();
        if lower.contains("tox")
            || lower.contains("safety")
            || lower.contains("clinical hold")
            || lower.contains("adverse")
            || lower.contains("therapeutic index")
            || lower.contains("hepatotox")
            || lower.contains("cardiotox")
        {
            push_unique(EngineeredFixTag::NarrowTherapeuticIndex);
        }
        if lower.contains("off-target") || lower.contains("off target") {
            push_unique(EngineeredFixTag::OffTargetToxicity);
        }
        if lower.contains("pk")
            || lower.contains("trough")
            || lower.contains("exposure")
            || lower.contains("half-life")
        {
            push_unique(EngineeredFixTag::PoorPkTrough);
        }
        if lower.contains("immunogenic") || lower.contains("ada") || lower.contains("anti-drug") {
            push_unique(EngineeredFixTag::ImmunogenicityAda);
        }
        if lower.contains("cns")
            || lower.contains("blood-brain")
            || lower.contains("bbb")
            || lower.contains("delivery")
        {
            push_unique(EngineeredFixTag::SuboptimalDeliveryCns);
        }
        if lower.contains("linker") || lower.contains("payload") || lower.contains("bystander") {
            push_unique(EngineeredFixTag::PayloadLinkerInstability);
        }
        if lower.contains("biomarker")
            || lower.contains("patient selection")
            || lower.contains("unselected")
        {
            push_unique(EngineeredFixTag::BiomarkerSelection);
        }
        if lower.contains("dosing") || lower.contains("schedule") || lower.contains("regimen") {
            push_unique(EngineeredFixTag::DosingSchedule);
        }
    }

    if let Some(audit) = readout_audit {
        for flag in &audit.flags {
            let lower = format!("{} {}", flag.code, flag.detail).to_ascii_lowercase();
            if lower.contains("subgroup") || lower.contains("biomarker") {
                push_unique(EngineeredFixTag::BiomarkerSelection);
            }
        }
    }

    flaws
}

/// Returns `true` when evidence indicates a clean efficacy futility failure in a
/// high-credibility (Grade A or B) trial without safety/toxicity confounding.
pub fn is_clean_efficacy_futility(
    trial: Option<&ClinicalTrial>,
    readout_audit: Option<&ReadoutAuditReport>,
    safety_forensics: Option<&TrialSafetyForensicsResponse>,
) -> bool {
    let has_severe_safety_signal = safety_forensics.is_some_and(|sf| {
        sf.flags.iter().any(|f| {
            matches!(
                f.kind,
                SafetyForensicsFlagKind::ToxicityCliff
                    | SafetyForensicsFlagKind::AeDropoutAsymmetry
                    | SafetyForensicsFlagKind::TargetOrganOverlap
            ) && matches!(
                f.severity,
                ForensicsSeverity::Warning | ForensicsSeverity::Critical
            )
        })
    });
    if has_severe_safety_signal {
        return false;
    }

    let why_mentions_safety = trial
        .and_then(|t| t.protocol.as_ref())
        .and_then(|p| p.why_stopped.as_deref())
        .is_some_and(|w| {
            let l = w.to_ascii_lowercase();
            l.contains("safety")
                || l.contains("tox")
                || l.contains("clinical hold")
                || l.contains("adverse")
                || l.contains("immunogenic")
                || l.contains("linker")
                || l.contains("pk")
        });
    if why_mentions_safety {
        return false;
    }

    if let Some(audit) = readout_audit {
        let grade_ab = matches!(audit.grade.trim().to_ascii_uppercase().as_str(), "A" | "B");
        let failed = audit.statistical_verdict == "Failed / Negative";
        if grade_ab && failed {
            return true;
        }
    }

    false
}

/// Attribute a rival clinical failure or trial halt to its most likely root cause.
pub fn attribute_rival_failure(
    trial: Option<&ClinicalTrial>,
    readout_audit: Option<&ReadoutAuditReport>,
    safety_forensics: Option<&TrialSafetyForensicsResponse>,
) -> RivalFailureAttribution {
    if is_clean_efficacy_futility(trial, readout_audit, safety_forensics) {
        return RivalFailureAttribution::BiologyRefuted;
    }

    let has_safety_or_modality_flaw = safety_forensics.is_some_and(|sf| {
        sf.flags.iter().any(|f| {
            matches!(
                f.kind,
                SafetyForensicsFlagKind::ToxicityCliff
                    | SafetyForensicsFlagKind::AeDropoutAsymmetry
                    | SafetyForensicsFlagKind::TargetOrganOverlap
                    | SafetyForensicsFlagKind::NonMonotonicDoseResponse
            )
        })
    }) || trial
        .and_then(|t| t.protocol.as_ref())
        .and_then(|p| p.why_stopped.as_deref())
        .is_some_and(|w| {
            let l = w.to_ascii_lowercase();
            l.contains("safety")
                || l.contains("tox")
                || l.contains("clinical hold")
                || l.contains("adverse")
                || l.contains("pk")
                || l.contains("trough")
                || l.contains("immunogenic")
                || l.contains("ada")
                || l.contains("linker")
                || l.contains("payload")
                || l.contains("delivery")
                || l.contains("cmc")
        });

    if has_safety_or_modality_flaw {
        return RivalFailureAttribution::FixableModalityOrSafetyFlaw;
    }

    let why_mentions_futility = trial
        .and_then(|t| t.protocol.as_ref())
        .and_then(|p| p.why_stopped.as_deref())
        .is_some_and(|w| {
            let l = w.to_ascii_lowercase();
            l.contains("futility") || l.contains("lack of efficacy") || l.contains("did not meet")
        });
    if why_mentions_futility {
        return RivalFailureAttribution::BiologyRefuted;
    }

    let has_design_flaw = readout_audit.is_some_and(|a| {
        matches!(a.grade.trim().to_ascii_uppercase().as_str(), "D" | "F")
            || a.flags.iter().any(|f| {
                let l = format!("{} {}", f.code, f.detail).to_ascii_lowercase();
                l.contains("underpower")
                    || l.contains("dropout")
                    || l.contains("imbalance")
                    || l.contains("post_hoc")
                    || l.contains("single_arm")
            })
    }) || trial
        .and_then(|t| t.protocol.as_ref())
        .and_then(|p| p.why_stopped.as_deref())
        .is_some_and(|w| {
            let l = w.to_ascii_lowercase();
            l.contains("enrollment")
                || l.contains("recruitment")
                || l.contains("business")
                || l.contains("strategic")
                || l.contains("funding")
                || l.contains("operational")
        });

    if has_design_flaw {
        return RivalFailureAttribution::TrialDesignFlaw;
    }

    if let Some(audit) = readout_audit
        && audit.statistical_verdict == "Failed / Negative"
    {
        return RivalFailureAttribution::BiologyRefuted;
    }

    RivalFailureAttribution::Indeterminate
}

fn is_curated_pathway_edge(edge: &TargetInteractionEdge) -> bool {
    let db = edge.source_database.trim().to_ascii_lowercase();
    let curated = db == "reactome" || db == "signor";
    let score_ok = edge
        .score
        .is_some_and(|s| s >= CURATED_INTERACTION_MIN_SCORE);
    curated && score_ok
}

/// Evaluate a rival event's signed read-through onto a single peer program.
///
/// Supports direct shared target (`hop_distance: 0`) and curated 1-hop
/// Reactome/Signor (`score >= 0.8`) neighbor read-through (`hop_distance: 1`),
/// plus `TargetActionType` sign awareness.
///
/// **Hard scientific guard**: `CompetitiveClearance` MUST NEVER fire on clean
/// efficacy futility in a Grade A/B trial regardless of manual
/// `engineered_fix_for` tags (`clearance_guard_triggered: true`, outcome
/// `ContagionRisk`).
pub fn evaluate_signed_read_through(
    event: &ReadThroughEvent,
    peer_program: &DrugProgram,
    peer_asset_ticker: &str,
    peer_links: &[PeerTargetLinkInput],
    peer_moa_attrs: Option<&ProgramMoaAttributes>,
    target_interactions: &[TargetInteractionEdge],
) -> Option<SignedReadThroughAssessment> {
    if peer_program.id == event.source_program_id {
        return None;
    }

    // 1. Resolve direct target match (hop 0) or curated 1-hop Reactome/Signor neighbor (hop 1).
    let (matched_link, hop_distance, interaction_source, interaction_score) = if let Some(direct) =
        peer_links.iter().find(|l| {
            l.target_id == event.source_target_id
                || l.hgnc_symbol
                    .eq_ignore_ascii_case(&event.source_target_symbol)
        }) {
        (direct, 0u8, None, None)
    } else {
        let mut best_neighbor: Option<(&PeerTargetLinkInput, &TargetInteractionEdge)> = None;
        for edge in target_interactions
            .iter()
            .filter(|e| is_curated_pathway_edge(e))
        {
            if let Some(link) = peer_links
                .iter()
                .find(|l| l.hgnc_symbol.eq_ignore_ascii_case(&edge.target_b_symbol))
            {
                let replace = match best_neighbor {
                    None => true,
                    Some((_, prev)) => {
                        edge.score.unwrap_or(Decimal::ZERO) > prev.score.unwrap_or(Decimal::ZERO)
                    }
                };
                if replace {
                    best_neighbor = Some((link, edge));
                }
            }
        }
        let (link, edge) = best_neighbor?;
        (link, 1u8, Some(edge.source_database.clone()), edge.score)
    };

    let attribution = event.failure_attribution.unwrap_or(match event.kind {
        ReadThroughEventKind::RivalSafetyHold => {
            RivalFailureAttribution::FixableModalityOrSafetyFlaw
        }
        ReadThroughEventKind::RivalFailure | ReadThroughEventKind::RivalTrialHalt => {
            if event.clean_efficacy_futility {
                RivalFailureAttribution::BiologyRefuted
            } else {
                RivalFailureAttribution::Indeterminate
            }
        }
        ReadThroughEventKind::RivalPositiveReadout => RivalFailureAttribution::Indeterminate,
    });

    // 2. Action-type sign awareness: opposite pharmacological actions are orthogonal.
    if is_opposite_action(event.source_action_type, matched_link.action_type) {
        let rationale = format!(
            "Opposite pharmacological action on {} ({} vs {}): {} is biologically orthogonal.",
            matched_link.hgnc_symbol,
            event.source_action_type.label(),
            matched_link.action_type.label(),
            event.kind.as_str().replace('_', " "),
        );
        return Some(SignedReadThroughAssessment {
            peer_program_id: peer_program.id,
            peer_program_name: peer_program.name.clone(),
            peer_asset_id: peer_program.asset_id,
            peer_asset_ticker: peer_asset_ticker.to_string(),
            target_id: matched_link.target_id,
            target_symbol: matched_link.hgnc_symbol.clone(),
            source_action_type: event.source_action_type,
            peer_action_type: matched_link.action_type,
            hop_distance,
            interaction_source,
            interaction_score,
            outcome: SignedReadThroughKind::OrthogonalNeutral,
            short_label: SignedReadThroughKind::OrthogonalNeutral
                .short_label()
                .to_string(),
            attribution,
            clearance_guard_triggered: false,
            matched_fix_tags: Vec::new(),
            confidence_weight: dec!(0.00),
            rationale,
        });
    }

    let base_weight = if hop_distance == 0 {
        dec!(1.00)
    } else {
        dec!(0.60)
    };
    let hop_phrase = if hop_distance == 0 {
        format!("shared target {}", matched_link.hgnc_symbol)
    } else {
        format!(
            "1-hop {} neighbor {} ({})",
            interaction_source.as_deref().unwrap_or("pathway"),
            matched_link.hgnc_symbol,
            interaction_score
                .map(|s| format!("score {}", s.round_dp(2)))
                .unwrap_or_else(|| "curated".into())
        )
    };

    // 3. Positive rival readout -> ValidationTailwind.
    if event.kind == ReadThroughEventKind::RivalPositiveReadout {
        let rationale = format!(
            "Positive rival readout ({} {}) de-risks {} via aligned {} action.",
            event.source_asset_ticker,
            event.source_program_name,
            hop_phrase,
            matched_link.action_type.label(),
        );
        return Some(SignedReadThroughAssessment {
            peer_program_id: peer_program.id,
            peer_program_name: peer_program.name.clone(),
            peer_asset_id: peer_program.asset_id,
            peer_asset_ticker: peer_asset_ticker.to_string(),
            target_id: matched_link.target_id,
            target_symbol: matched_link.hgnc_symbol.clone(),
            source_action_type: event.source_action_type,
            peer_action_type: matched_link.action_type,
            hop_distance,
            interaction_source,
            interaction_score,
            outcome: SignedReadThroughKind::ValidationTailwind,
            short_label: SignedReadThroughKind::ValidationTailwind
                .short_label()
                .to_string(),
            attribution,
            clearance_guard_triggered: false,
            matched_fix_tags: Vec::new(),
            confidence_weight: base_weight,
            rationale,
        });
    }

    // 4. Hard scientific guard: Grade A/B clean efficacy futility NEVER yields CompetitiveClearance.
    let grade_ab = event
        .readout_grade
        .as_deref()
        .is_some_and(|g| matches!(g.trim().to_ascii_uppercase().as_str(), "A" | "B"));
    let clean_futility_guard = event.clean_efficacy_futility
        || (grade_ab && attribution == RivalFailureAttribution::BiologyRefuted);

    if clean_futility_guard {
        let rationale = format!(
            "Biology refuted in clean Grade {} efficacy futility ({} {}); clearance guard blocks CompetitiveClearance despite any MoA tags on {}.",
            event.readout_grade.as_deref().unwrap_or("A/B"),
            event.source_asset_ticker,
            event.source_program_name,
            hop_phrase,
        );
        return Some(SignedReadThroughAssessment {
            peer_program_id: peer_program.id,
            peer_program_name: peer_program.name.clone(),
            peer_asset_id: peer_program.asset_id,
            peer_asset_ticker: peer_asset_ticker.to_string(),
            target_id: matched_link.target_id,
            target_symbol: matched_link.hgnc_symbol.clone(),
            source_action_type: event.source_action_type,
            peer_action_type: matched_link.action_type,
            hop_distance,
            interaction_source,
            interaction_score,
            outcome: SignedReadThroughKind::ContagionRisk,
            short_label: SignedReadThroughKind::ContagionRisk
                .short_label()
                .to_string(),
            attribution: RivalFailureAttribution::BiologyRefuted,
            clearance_guard_triggered: true,
            matched_fix_tags: Vec::new(),
            confidence_weight: base_weight,
            rationale,
        });
    }

    // 5. Corroborated CompetitiveClearance vs ContagionRisk vs OrthogonalNeutral.
    let peer_fixes = peer_moa_attrs
        .map(|a| a.engineered_fix_for.as_slice())
        .unwrap_or(&[]);

    let matched_fix_tags: Vec<EngineeredFixTag> = if event.corroborating_flaws.is_empty() {
        if attribution == RivalFailureAttribution::FixableModalityOrSafetyFlaw {
            peer_fixes.to_vec()
        } else {
            Vec::new()
        }
    } else {
        peer_fixes
            .iter()
            .copied()
            .filter(|t| event.corroborating_flaws.contains(t))
            .collect()
    };

    let (outcome, weight, rationale) = match attribution {
        RivalFailureAttribution::FixableModalityOrSafetyFlaw => {
            if !matched_fix_tags.is_empty() {
                let tags_str = matched_fix_tags
                    .iter()
                    .map(|t| t.label())
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    SignedReadThroughKind::CompetitiveClearance,
                    base_weight,
                    format!(
                        "Rival {} ({}) failed on fixable modality/safety flaw; {} is engineered to address {} across {}.",
                        event.source_asset_ticker,
                        event.source_program_name,
                        peer_program.name,
                        tags_str,
                        hop_phrase,
                    ),
                )
            } else {
                (
                    SignedReadThroughKind::ContagionRisk,
                    (base_weight * dec!(0.80)).round_dp(2),
                    format!(
                        "Rival {} ({}) hit a modality/safety flaw across {} and {} has no corroborated engineered fix tag.",
                        event.source_asset_ticker,
                        event.source_program_name,
                        hop_phrase,
                        peer_program.name,
                    ),
                )
            }
        }
        RivalFailureAttribution::TrialDesignFlaw => {
            if !matched_fix_tags.is_empty() {
                let tags_str = matched_fix_tags
                    .iter()
                    .map(|t| t.label())
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    SignedReadThroughKind::CompetitiveClearance,
                    (base_weight * dec!(0.75)).round_dp(2),
                    format!(
                        "Rival {} ({}) suffered a trial design flaw; {} addresses {} across {}.",
                        event.source_asset_ticker,
                        event.source_program_name,
                        peer_program.name,
                        tags_str,
                        hop_phrase,
                    ),
                )
            } else {
                (
                    SignedReadThroughKind::OrthogonalNeutral,
                    dec!(0.25),
                    format!(
                        "Rival {} ({}) halted on trial design/operational issues across {}; biology remains unrefuted.",
                        event.source_asset_ticker, event.source_program_name, hop_phrase,
                    ),
                )
            }
        }
        RivalFailureAttribution::BiologyRefuted => (
            SignedReadThroughKind::ContagionRisk,
            base_weight,
            format!(
                "Rival {} ({}) efficacy failure refutes biology across {}.",
                event.source_asset_ticker, event.source_program_name, hop_phrase,
            ),
        ),
        RivalFailureAttribution::Indeterminate => (
            SignedReadThroughKind::ContagionRisk,
            (base_weight * dec!(0.65)).round_dp(2),
            format!(
                "Rival {} ({}) negative event across {} has indeterminate attribution; defaulting to caution (contagion).",
                event.source_asset_ticker, event.source_program_name, hop_phrase,
            ),
        ),
    };

    Some(SignedReadThroughAssessment {
        peer_program_id: peer_program.id,
        peer_program_name: peer_program.name.clone(),
        peer_asset_id: peer_program.asset_id,
        peer_asset_ticker: peer_asset_ticker.to_string(),
        target_id: matched_link.target_id,
        target_symbol: matched_link.hgnc_symbol.clone(),
        source_action_type: event.source_action_type,
        peer_action_type: matched_link.action_type,
        hop_distance,
        interaction_source,
        interaction_score,
        outcome,
        short_label: outcome.short_label().to_string(),
        attribution,
        clearance_guard_triggered: false,
        matched_fix_tags,
        confidence_weight: weight,
        rationale,
    })
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::clinical_evidence::{
        ReadoutAuditFlag, ReadoutAuditReport, ReadoutFlagSeverity,
    };
    use crate::domain::protocol_forensics::RiskTier;
    use crate::domain::research::{
        ClinicalTrial, DrugModality, ProgramStage, TrialProtocolDetails,
    };
    use crate::domain::safety_forensics::{SafetyForensicsFlag, TrialSafetyForensicsResponse};
    use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId};

    fn sample_program(name: &str) -> DrugProgram {
        let now = Utc::now();
        DrugProgram {
            id: DrugProgramId::new(),
            asset_id: AssetId::new(),
            name: name.into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "Inhibitor".into(),
            indication: "NSCLC".into(),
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
        }
    }

    fn grade_a_failed_audit() -> ReadoutAuditReport {
        ReadoutAuditReport {
            credibility_score: dec!(88.0),
            grade: "A".into(),
            statistical_verdict: "Failed / Negative".into(),
            max_dropout_pct: Some(dec!(5.0)),
            dropout_imbalance_pp: Some(dec!(1.0)),
            power_estimate: None,
            flags: Vec::new(),
        }
    }

    #[test]
    fn hard_guard_blocks_competitive_clearance_on_grade_ab_clean_efficacy_futility() {
        let target_id = BiologicalTargetId::new();
        let peer = sample_program("NEXTGEN-1");
        let audit = grade_a_failed_audit();
        assert_eq!(
            attribute_rival_failure(None, Some(&audit), None),
            RivalFailureAttribution::BiologyRefuted
        );
        assert!(is_clean_efficacy_futility(None, Some(&audit), None));

        let event = ReadThroughEvent {
            kind: ReadThroughEventKind::RivalFailure,
            source_program_id: DrugProgramId::new(),
            source_program_name: "RIVAL-1".into(),
            source_asset_ticker: "RIVL".into(),
            source_target_id: target_id,
            source_target_symbol: "TYK2".into(),
            source_action_type: TargetActionType::Inhibitor,
            failure_attribution: Some(RivalFailureAttribution::BiologyRefuted),
            readout_grade: Some("A".into()),
            clean_efficacy_futility: true,
            corroborating_flaws: vec![EngineeredFixTag::NarrowTherapeuticIndex],
            summary: "Clean Phase 3 futility".into(),
        };
        let peer_links = vec![PeerTargetLinkInput {
            target_id,
            hgnc_symbol: "TYK2".into(),
            action_type: TargetActionType::Inhibitor,
        }];
        let peer_moa = ProgramMoaAttributes {
            program_id: peer.id,
            engineered_fix_for: vec![
                EngineeredFixTag::NarrowTherapeuticIndex,
                EngineeredFixTag::OffTargetToxicity,
            ],
            differentiation_notes: "Allosteric selective binder".into(),
            updated_at: Utc::now(),
        };

        let assessment =
            evaluate_signed_read_through(&event, &peer, "PEER", &peer_links, Some(&peer_moa), &[])
                .expect("direct target assessment");
        assert_eq!(assessment.outcome, SignedReadThroughKind::ContagionRisk);
        assert!(assessment.clearance_guard_triggered);
        assert!(assessment.matched_fix_tags.is_empty());
    }

    #[test]
    fn corroborated_safety_flaw_yields_competitive_clearance() {
        let target_id = BiologicalTargetId::new();
        let peer = sample_program("CLEAN-2");
        let safety = TrialSafetyForensicsResponse {
            trial_id: ClinicalTrialId::new(),
            nct_id: "NCT01234567".into(),
            program_id: None,
            has_structured_safety: true,
            arms: Vec::new(),
            flags: vec![SafetyForensicsFlag {
                kind: SafetyForensicsFlagKind::ToxicityCliff,
                severity: ForensicsSeverity::Critical,
                title: "Toxicity cliff".into(),
                detail: "High-dose SAE spike".into(),
            }],
            faers_top_reactions: Vec::new(),
            overlapping_organs: Vec::new(),
            curated_benchmarks: Vec::new(),
            control_stress_tests: Vec::new(),
            overall_risk_tier: RiskTier::High,
            summary: "Tox cliff".into(),
        };
        let attr = attribute_rival_failure(None, None, Some(&safety));
        assert_eq!(attr, RivalFailureAttribution::FixableModalityOrSafetyFlaw);
        let flaws = infer_corroborating_flaws(None, None, Some(&safety));
        assert!(flaws.contains(&EngineeredFixTag::NarrowTherapeuticIndex));

        let event = ReadThroughEvent {
            kind: ReadThroughEventKind::RivalSafetyHold,
            source_program_id: DrugProgramId::new(),
            source_program_name: "TOX-1".into(),
            source_asset_ticker: "TOXC".into(),
            source_target_id: target_id,
            source_target_symbol: "KRAS".into(),
            source_action_type: TargetActionType::Inhibitor,
            failure_attribution: Some(attr),
            readout_grade: None,
            clean_efficacy_futility: false,
            corroborating_flaws: flaws,
            summary: "Dose-limiting hepatotoxicity".into(),
        };
        let peer_links = vec![PeerTargetLinkInput {
            target_id,
            hgnc_symbol: "KRAS".into(),
            action_type: TargetActionType::Inhibitor,
        }];
        let peer_moa = ProgramMoaAttributes {
            program_id: peer.id,
            engineered_fix_for: vec![EngineeredFixTag::NarrowTherapeuticIndex],
            differentiation_notes: "Wider therapeutic window".into(),
            updated_at: Utc::now(),
        };

        let assessment =
            evaluate_signed_read_through(&event, &peer, "CLN", &peer_links, Some(&peer_moa), &[])
                .expect("assessment");
        assert_eq!(
            assessment.outcome,
            SignedReadThroughKind::CompetitiveClearance
        );
        assert!(!assessment.clearance_guard_triggered);
        assert_eq!(
            assessment.matched_fix_tags,
            vec![EngineeredFixTag::NarrowTherapeuticIndex]
        );
    }

    #[test]
    fn opposite_action_yields_orthogonal_neutral_and_curated_one_hop_works() {
        let src_target = BiologicalTargetId::new();
        let neighbor_target = BiologicalTargetId::new();
        let peer = sample_program("NEIGHBOR-1");

        let event = ReadThroughEvent {
            kind: ReadThroughEventKind::RivalPositiveReadout,
            source_program_id: DrugProgramId::new(),
            source_program_name: "SRC-1".into(),
            source_asset_ticker: "SRC".into(),
            source_target_id: src_target,
            source_target_symbol: "IL23A".into(),
            source_action_type: TargetActionType::Inhibitor,
            failure_attribution: None,
            readout_grade: Some("A".into()),
            clean_efficacy_futility: false,
            corroborating_flaws: Vec::new(),
            summary: "Positive Ph3".into(),
        };

        // Opposite action on direct target -> OrthogonalNeutral
        let opp_links = vec![PeerTargetLinkInput {
            target_id: src_target,
            hgnc_symbol: "IL23A".into(),
            action_type: TargetActionType::Agonist,
        }];
        let opp = evaluate_signed_read_through(&event, &peer, "OPP", &opp_links, None, &[])
            .expect("opp assessment");
        assert_eq!(opp.outcome, SignedReadThroughKind::OrthogonalNeutral);
        assert_eq!(opp.confidence_weight, dec!(0.00));

        // 1-hop curated Reactome neighbor >= 0.8 -> ValidationTailwind with hop_distance 1
        let neighbor_links = vec![PeerTargetLinkInput {
            target_id: neighbor_target,
            hgnc_symbol: "TYK2".into(),
            action_type: TargetActionType::Inhibitor,
        }];
        let interactions = vec![
            TargetInteractionEdge {
                target_b_ensembl_id: "ENSG00000105397".into(),
                target_b_symbol: "TYK2".into(),
                source_database: "reactome".into(),
                score: Some(dec!(0.88)),
                interaction_type: Some("pathway".into()),
            },
            TargetInteractionEdge {
                target_b_ensembl_id: "ENSG00000000001".into(),
                target_b_symbol: "LOWSCORE".into(),
                source_database: "reactome".into(),
                score: Some(dec!(0.40)),
                interaction_type: None,
            },
        ];
        let hop1 = evaluate_signed_read_through(
            &event,
            &peer,
            "NBR",
            &neighbor_links,
            None,
            &interactions,
        )
        .expect("1-hop assessment");
        assert_eq!(hop1.hop_distance, 1);
        assert_eq!(hop1.outcome, SignedReadThroughKind::ValidationTailwind);
        assert_eq!(hop1.interaction_source.as_deref(), Some("reactome"));
        assert_eq!(hop1.confidence_weight, dec!(0.60));

        // Low-score neighbor (< 0.8) is ignored
        let low_links = vec![PeerTargetLinkInput {
            target_id: BiologicalTargetId::new(),
            hgnc_symbol: "LOWSCORE".into(),
            action_type: TargetActionType::Inhibitor,
        }];
        assert!(
            evaluate_signed_read_through(&event, &peer, "LOW", &low_links, None, &interactions)
                .is_none()
        );
    }

    #[test]
    fn trial_design_flaw_attributed_from_operational_why_stopped_or_low_grade() {
        let now = Utc::now();
        let trial = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: None,
            nct_id: "NCT09999999".into(),
            brief_title: "Study".into(),
            phase: "PHASE2".into(),
            overall_status: "TERMINATED".into(),
            enrollment: Some(20),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            conditions: Vec::new(),
            interventions: Vec::new(),
            endpoint_hardness_override: None,
            source: "manual".into(),
            external_id: None,
            last_synced_at: Some(now),
            notes: String::new(),
            created_at: now,
            updated_at: now,
            protocol: Some(TrialProtocolDetails {
                why_stopped: Some("Slow patient enrollment and strategic reprioritization".into()),
                ..Default::default()
            }),
        };
        assert_eq!(
            attribute_rival_failure(Some(&trial), None, None),
            RivalFailureAttribution::TrialDesignFlaw
        );

        let low_grade = ReadoutAuditReport {
            credibility_score: dec!(35.0),
            grade: "D".into(),
            statistical_verdict: "Nominal / Unadjusted".into(),
            max_dropout_pct: None,
            dropout_imbalance_pp: None,
            power_estimate: None,
            flags: vec![ReadoutAuditFlag {
                code: "post_hoc_subgroup".into(),
                severity: ReadoutFlagSeverity::Critical,
                title: "Post-hoc".into(),
                detail: "Unplanned subgroup".into(),
            }],
        };
        assert_eq!(
            attribute_rival_failure(None, Some(&low_grade), None),
            RivalFailureAttribution::TrialDesignFlaw
        );
    }
}
