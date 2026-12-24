use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::ReadoutAuditReport;
use crate::domain::protocol_forensics::ForensicsSeverity::*;
use crate::domain::read_through::{
    EngineeredFixTag::{self, *},
    ProgramMoaAttributes, ReadThroughEvent,
    ReadThroughEventKind::*,
    RivalFailureAttribution::{self, *},
    SignedReadThroughAssessment,
    SignedReadThroughKind::{self, *},
};
use crate::domain::research::{ClinicalTrial, DrugProgram};
use crate::domain::safety_forensics::{SafetyForensicsFlagKind::*, TrialSafetyForensicsResponse};
use crate::domain::target_biology::{TargetActionType, TargetInteractionEdge};
use crate::engine::math::has_pipe;
use crate::engine::moa_exposure::is_opposite_action;
use crate::ids::BiologicalTargetId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTargetLinkInput {
    pub target_id: BiologicalTargetId,
    pub hgnc_symbol: String,
    pub action_type: TargetActionType,
}

fn why_stopped(trial: Option<&ClinicalTrial>) -> Option<String> {
    trial
        .and_then(|t| t.protocol.as_ref())
        .and_then(|p| p.why_stopped.as_deref())
        .map(str::to_ascii_lowercase)
}

/// Infer specific corroborating modality/safety/design flaws from a rival trial, audit, and safety forensics.
pub fn infer_corroborating_flaws(
    trial: Option<&ClinicalTrial>,
    readout_audit: Option<&ReadoutAuditReport>,
    safety_forensics: Option<&TrialSafetyForensicsResponse>,
) -> Vec<EngineeredFixTag> {
    let mut flaws = Vec::new();
    let mut push_u = |t| {
        if !flaws.contains(&t) {
            flaws.push(t);
        }
    };
    if let Some(sf) = safety_forensics {
        for f in &sf.flags {
            match f.kind {
                ToxicityCliff | AeDropoutAsymmetry => push_u(NarrowTherapeuticIndex),
                TargetOrganOverlap => push_u(OffTargetToxicity),
                NonMonotonicDoseResponse => push_u(DosingSchedule),
                BaselineArmImbalance => push_u(BiomarkerSelection),
                LoeDropoutSurge | ImmatureSafetyWindow => {}
            }
        }
    }
    if let Some(lo) = why_stopped(trial) {
        const RULES: &[(&str, EngineeredFixTag)] = &[
            (
                "tox|safety|clinical hold|adverse|therapeutic index|hepatotox|cardiotox",
                NarrowTherapeuticIndex,
            ),
            ("off-target|off target", OffTargetToxicity),
            ("pk|trough|exposure|half-life", PoorPkTrough),
            ("immunogenic|ada|anti-drug", ImmunogenicityAda),
            ("cns|blood-brain|bbb|delivery", SuboptimalDeliveryCns),
            ("linker|payload|bystander", PayloadLinkerInstability),
            ("biomarker|patient selection|unselected", BiomarkerSelection),
            ("dosing|schedule|regimen", DosingSchedule),
        ];
        for &(kws, tag) in RULES {
            if has_pipe(&lo, kws) {
                push_u(tag);
            }
        }
    }
    if let Some(au) = readout_audit
        && au.flags.iter().any(|f| {
            has_pipe(
                &format!("{} {}", f.code, f.detail).to_ascii_lowercase(),
                "subgroup|biomarker",
            )
        })
    {
        push_u(BiomarkerSelection);
    }
    flaws
}

/// Returns `true` when evidence indicates clean efficacy futility in a Grade A/B trial without safety confounding.
pub fn is_clean_efficacy_futility(
    trial: Option<&ClinicalTrial>,
    readout_audit: Option<&ReadoutAuditReport>,
    safety_forensics: Option<&TrialSafetyForensicsResponse>,
) -> bool {
    let sev = safety_forensics.is_some_and(|sf| {
        sf.flags.iter().any(|f| {
            matches!(
                f.kind,
                ToxicityCliff | AeDropoutAsymmetry | TargetOrganOverlap
            ) && matches!(f.severity, Warning | Critical)
        })
    });
    if sev
        || why_stopped(trial)
            .is_some_and(|l| has_pipe(&l, "safety|tox|clinical hold|adverse|immunogenic|linker|pk"))
    {
        return false;
    }
    readout_audit.is_some_and(|a| {
        matches!(a.grade.trim().to_ascii_uppercase().as_str(), "A" | "B")
            && a.statistical_verdict == "Failed / Negative"
    })
}

/// Attribute a rival clinical failure or trial halt to its most likely root cause.
pub fn attribute_rival_failure(
    trial: Option<&ClinicalTrial>,
    readout_audit: Option<&ReadoutAuditReport>,
    safety_forensics: Option<&TrialSafetyForensicsResponse>,
) -> RivalFailureAttribution {
    if is_clean_efficacy_futility(trial, readout_audit, safety_forensics) {
        return BiologyRefuted;
    }
    let why = why_stopped(trial);
    let wh = |kws| why.as_deref().is_some_and(|l| has_pipe(l, kws));
    if safety_forensics.is_some_and(|sf| {
        sf.flags.iter().any(|f| {
            matches!(
                f.kind,
                ToxicityCliff | AeDropoutAsymmetry | TargetOrganOverlap | NonMonotonicDoseResponse
            )
        })
    }) || wh(
        "safety|tox|clinical hold|adverse|pk|trough|immunogenic|ada|linker|payload|delivery|cmc",
    ) {
        return FixableModalityOrSafetyFlaw;
    }
    if wh("futility|lack of efficacy|did not meet") {
        return BiologyRefuted;
    }
    if readout_audit.is_some_and(|a| {
        matches!(a.grade.trim().to_ascii_uppercase().as_str(), "D" | "F")
            || a.flags.iter().any(|f| {
                has_pipe(
                    &format!("{} {}", f.code, f.detail).to_ascii_lowercase(),
                    "underpower|dropout|imbalance|post_hoc|single_arm",
                )
            })
    }) || wh("enrollment|recruitment|business|strategic|funding|operational")
    {
        return TrialDesignFlaw;
    }
    if readout_audit.is_some_and(|a| a.statistical_verdict == "Failed / Negative") {
        BiologyRefuted
    } else {
        Indeterminate
    }
}

/// Evaluate a rival event's signed read-through onto a single peer program.
pub fn evaluate_signed_read_through(
    ev: &ReadThroughEvent,
    peer: &DrugProgram,
    peer_ticker: &str,
    peer_links: &[PeerTargetLinkInput],
    peer_moa: Option<&ProgramMoaAttributes>,
    interactions: &[TargetInteractionEdge],
) -> Option<SignedReadThroughAssessment> {
    if peer.id == ev.source_program_id {
        return None;
    }
    let (link, hop, isrc, isc) = if let Some(d) = peer_links.iter().find(|l| {
        l.target_id == ev.source_target_id
            || l.hgnc_symbol.eq_ignore_ascii_case(&ev.source_target_symbol)
    }) {
        (d, 0u8, None, None)
    } else {
        let (l, e) = interactions
            .iter()
            .filter(|e| {
                matches!(
                    e.source_database.trim().to_ascii_lowercase().as_str(),
                    "reactome" | "signor"
                ) && e.score.is_some_and(|s| s >= dec!(0.80))
            })
            .filter_map(|e| {
                peer_links
                    .iter()
                    .find(|l| l.hgnc_symbol.eq_ignore_ascii_case(&e.target_b_symbol))
                    .map(|l| (l, e))
            })
            .max_by_key(|(_, e)| e.score.unwrap_or(Decimal::ZERO))?;
        (l, 1u8, Some(e.source_database.clone()), e.score)
    };

    let attr = ev.failure_attribution.unwrap_or(match ev.kind {
        RivalSafetyHold => FixableModalityOrSafetyFlaw,
        RivalFailure | RivalTrialHalt if ev.clean_efficacy_futility => BiologyRefuted,
        _ => Indeterminate,
    });
    let mk = |outcome: SignedReadThroughKind, attribution, guard, tags, wt, rat| {
        Some(SignedReadThroughAssessment {
            peer_program_id: peer.id,
            peer_program_name: peer.name.clone(),
            peer_asset_id: peer.asset_id,
            peer_asset_ticker: peer_ticker.into(),
            target_id: link.target_id,
            target_symbol: link.hgnc_symbol.clone(),
            source_action_type: ev.source_action_type,
            peer_action_type: link.action_type,
            hop_distance: hop,
            interaction_source: isrc.clone(),
            interaction_score: isc,
            outcome,
            short_label: outcome.short_label().into(),
            attribution,
            clearance_guard_triggered: guard,
            matched_fix_tags: tags,
            confidence_weight: wt,
            rationale: rat,
        })
    };

    let (lsym, sa, pa) = (
        &link.hgnc_symbol,
        ev.source_action_type.label(),
        link.action_type.label(),
    );
    if is_opposite_action(ev.source_action_type, link.action_type) {
        let ek = ev.kind.as_str().replace('_', " ");
        return mk(
            OrthogonalNeutral,
            attr,
            false,
            Vec::new(),
            dec!(0.00),
            format!(
                "Opposite pharmacological action on {lsym} ({sa} vs {pa}): {ek} is biologically orthogonal."
            ),
        );
    }

    let base_w = if hop == 0 { dec!(1.00) } else { dec!(0.60) };
    let hop_ph = if hop == 0 {
        format!("shared target {lsym}")
    } else {
        format!(
            "1-hop {} neighbor {lsym} ({})",
            isrc.as_deref().unwrap_or("pathway"),
            isc.map_or_else(|| "curated".into(), |s| format!("score {}", s.round_dp(2)))
        )
    };
    let (st, sp, pn) = (&ev.source_asset_ticker, &ev.source_program_name, &peer.name);
    if ev.kind == RivalPositiveReadout {
        return mk(
            ValidationTailwind,
            attr,
            false,
            Vec::new(),
            base_w,
            format!(
                "Positive rival readout ({st} {sp}) de-risks {hop_ph} via aligned {pa} action."
            ),
        );
    }
    let grade_ab = ev
        .readout_grade
        .as_deref()
        .is_some_and(|g| matches!(g.trim().to_ascii_uppercase().as_str(), "A" | "B"));
    if ev.clean_efficacy_futility || (grade_ab && attr == BiologyRefuted) {
        let gr = ev.readout_grade.as_deref().unwrap_or("A/B");
        return mk(
            ContagionRisk,
            BiologyRefuted,
            true,
            Vec::new(),
            base_w,
            format!(
                "Biology refuted in clean Grade {gr} efficacy futility ({st} {sp}); clearance guard blocks CompetitiveClearance despite any MoA tags on {hop_ph}."
            ),
        );
    }

    let fixes = peer_moa.map_or(&[][..], |a| a.engineered_fix_for.as_slice());
    let tags: Vec<_> = if ev.corroborating_flaws.is_empty() {
        if attr == FixableModalityOrSafetyFlaw {
            fixes.to_vec()
        } else {
            Vec::new()
        }
    } else {
        fixes
            .iter()
            .copied()
            .filter(|t| ev.corroborating_flaws.contains(t))
            .collect()
    };
    let ts = tags
        .iter()
        .map(|t| t.label())
        .collect::<Vec<_>>()
        .join(", ");
    let (out, w, rat) = match attr {
        FixableModalityOrSafetyFlaw if !tags.is_empty() => (
            CompetitiveClearance,
            base_w,
            format!(
                "Rival {st} ({sp}) failed on fixable modality/safety flaw; {pn} is engineered to address {ts} across {hop_ph}."
            ),
        ),
        FixableModalityOrSafetyFlaw => (
            ContagionRisk,
            (base_w * dec!(0.80)).round_dp(2),
            format!(
                "Rival {st} ({sp}) hit a modality/safety flaw across {hop_ph} and {pn} has no corroborated engineered fix tag."
            ),
        ),
        TrialDesignFlaw if !tags.is_empty() => (
            CompetitiveClearance,
            (base_w * dec!(0.75)).round_dp(2),
            format!(
                "Rival {st} ({sp}) suffered a trial design flaw; {pn} addresses {ts} across {hop_ph}."
            ),
        ),
        TrialDesignFlaw => (
            OrthogonalNeutral,
            dec!(0.25),
            format!(
                "Rival {st} ({sp}) halted on trial design/operational issues across {hop_ph}; biology remains unrefuted."
            ),
        ),
        BiologyRefuted => (
            ContagionRisk,
            base_w,
            format!("Rival {st} ({sp}) efficacy failure refutes biology across {hop_ph}."),
        ),
        Indeterminate => (
            ContagionRisk,
            (base_w * dec!(0.65)).round_dp(2),
            format!(
                "Rival {st} ({sp}) negative event across {hop_ph} has indeterminate attribution; defaulting to caution (contagion)."
            ),
        ),
    };
    mk(out, attr, false, tags, w, rat)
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
    use crate::domain::research::{ClinicalTrial, ProgramStage, TrialProtocolDetails};
    use crate::domain::safety_forensics::{SafetyForensicsFlag, TrialSafetyForensicsResponse};
    use crate::domain::target_biology::TargetActionType::*;
    use crate::engine::test_fixtures::{program, trial};
    use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId};

    fn smp(nm: &str) -> DrugProgram {
        DrugProgram {
            mechanism_of_action: "Inhibitor".into(),
            indication: "NSCLC".into(),
            ownership_pct: None,
            ..program(AssetId::new(), nm, ProgramStage::Phase2)
        }
    }
    fn ga_fail() -> ReadoutAuditReport {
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
    fn rtev(
        kind: crate::domain::read_through::ReadThroughEventKind,
        tid: BiologicalTargetId,
        sp_tk: (&str, &str, &str),
        fa: Option<RivalFailureAttribution>,
        cef: bool,
        flaws: Vec<EngineeredFixTag>,
    ) -> ReadThroughEvent {
        ReadThroughEvent {
            kind,
            source_program_id: DrugProgramId::new(),
            source_program_name: sp_tk.0.into(),
            source_asset_ticker: sp_tk.1.into(),
            source_target_id: tid,
            source_target_symbol: sp_tk.2.into(),
            source_action_type: Inhibitor,
            failure_attribution: fa,
            readout_grade: Some("A".into()),
            clean_efficacy_futility: cef,
            corroborating_flaws: flaws,
            summary: "evt".into(),
        }
    }

    #[test]
    fn hard_guard_blocks_competitive_clearance_on_grade_ab_clean_efficacy_futility() {
        let (tid, peer, audit) = (BiologicalTargetId::new(), smp("NEXTGEN-1"), ga_fail());
        assert!(
            attribute_rival_failure(None, Some(&audit), None) == BiologyRefuted
                && is_clean_efficacy_futility(None, Some(&audit), None)
        );
        let ev = rtev(
            RivalFailure,
            tid,
            ("RIVAL-1", "RIVL", "TYK2"),
            Some(BiologyRefuted),
            true,
            vec![NarrowTherapeuticIndex],
        );
        let links = [PeerTargetLinkInput {
            target_id: tid,
            hgnc_symbol: "TYK2".into(),
            action_type: Inhibitor,
        }];
        let moa = ProgramMoaAttributes {
            program_id: peer.id,
            engineered_fix_for: vec![NarrowTherapeuticIndex, OffTargetToxicity],
            differentiation_notes: "Allosteric selective binder".into(),
            updated_at: Utc::now(),
        };
        let a = evaluate_signed_read_through(&ev, &peer, "PEER", &links, Some(&moa), &[]).unwrap();
        assert!(
            (
                a.outcome,
                a.clearance_guard_triggered,
                a.matched_fix_tags.is_empty()
            ) == (ContagionRisk, true, true)
        );
    }

    #[test]
    fn corroborated_safety_flaw_yields_competitive_clearance() {
        let (tid, peer) = (BiologicalTargetId::new(), smp("CLEAN-2"));
        let sf = TrialSafetyForensicsResponse {
            trial_id: ClinicalTrialId::new(),
            nct_id: "NCT01234567".into(),
            program_id: None,
            has_structured_safety: true,
            arms: Vec::new(),
            flags: vec![SafetyForensicsFlag {
                kind: ToxicityCliff,
                severity: Critical,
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
        let (attr, flaws) = (
            attribute_rival_failure(None, None, Some(&sf)),
            infer_corroborating_flaws(None, None, Some(&sf)),
        );
        assert!(attr == FixableModalityOrSafetyFlaw && flaws.contains(&NarrowTherapeuticIndex));
        let ev = rtev(
            RivalSafetyHold,
            tid,
            ("TOX-1", "TOXC", "KRAS"),
            Some(attr),
            false,
            flaws,
        );
        let moa = ProgramMoaAttributes {
            program_id: peer.id,
            engineered_fix_for: vec![NarrowTherapeuticIndex],
            differentiation_notes: "Wider therapeutic window".into(),
            updated_at: Utc::now(),
        };
        let a = evaluate_signed_read_through(
            &ev,
            &peer,
            "CLN",
            &[PeerTargetLinkInput {
                target_id: tid,
                hgnc_symbol: "KRAS".into(),
                action_type: Inhibitor,
            }],
            Some(&moa),
            &[],
        )
        .unwrap();
        assert!(
            (a.outcome, a.clearance_guard_triggered, a.matched_fix_tags)
                == (CompetitiveClearance, false, vec![NarrowTherapeuticIndex])
        );
    }

    #[test]
    fn opposite_action_yields_orthogonal_neutral_and_curated_one_hop_works() {
        let (src_t, nbr_t, peer) = (
            BiologicalTargetId::new(),
            BiologicalTargetId::new(),
            smp("NEIGHBOR-1"),
        );
        let ev = rtev(
            RivalPositiveReadout,
            src_t,
            ("SRC-1", "SRC", "IL23A"),
            None,
            false,
            Vec::new(),
        );
        let opp = evaluate_signed_read_through(
            &ev,
            &peer,
            "OPP",
            &[PeerTargetLinkInput {
                target_id: src_t,
                hgnc_symbol: "IL23A".into(),
                action_type: Agonist,
            }],
            None,
            &[],
        )
        .unwrap();
        assert!((opp.outcome, opp.confidence_weight) == (OrthogonalNeutral, dec!(0.00)));
        let ints = vec![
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
            &ev,
            &peer,
            "NBR",
            &[PeerTargetLinkInput {
                target_id: nbr_t,
                hgnc_symbol: "TYK2".into(),
                action_type: Inhibitor,
            }],
            None,
            &ints,
        )
        .unwrap();
        assert!(
            (
                hop1.hop_distance,
                hop1.outcome,
                hop1.interaction_source.as_deref(),
                hop1.confidence_weight
            ) == (1, ValidationTailwind, Some("reactome"), dec!(0.60))
        );
        assert!(
            evaluate_signed_read_through(
                &ev,
                &peer,
                "LOW",
                &[PeerTargetLinkInput {
                    target_id: BiologicalTargetId::new(),
                    hgnc_symbol: "LOWSCORE".into(),
                    action_type: Inhibitor
                }],
                None,
                &ints
            )
            .is_none()
        );
    }

    #[test]
    fn trial_design_flaw_attributed_from_operational_why_stopped_or_low_grade() {
        let t = ClinicalTrial {
            enrollment: Some(20),
            protocol: Some(TrialProtocolDetails {
                why_stopped: Some("Slow patient enrollment and strategic reprioritization".into()),
                ..Default::default()
            }),
            ..trial(AssetId::new(), "NCT09999999", "PHASE2", "TERMINATED")
        };
        let low = ReadoutAuditReport {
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
        assert!(
            attribute_rival_failure(Some(&t), None, None) == TrialDesignFlaw
                && attribute_rival_failure(None, Some(&low), None) == TrialDesignFlaw
        );
    }
}
