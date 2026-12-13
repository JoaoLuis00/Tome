//! Phase 8C Feature #7b pure engine: Unbound `Cmin,u / IC90` PK/PD Bridge
//! and Modality-Weighted Pre-BLA CMC Readiness Checklist.
//!
//! Zero I/O — exact `Decimal` math throughout.

use rust_decimal::{Decimal, dec};

use crate::domain::research::DrugModality;
use crate::domain::translational_forensics::{
    CmcChecklistItem, CmcItemStatus, PkPdCoverageTier, ProgramPkPdProfile,
};

/// Compute unbound trough concentration (`Cmin,u` in nM), `Cmin,u / IC50`,
/// `Cmin,u / IC90`, `peak_trough_ratio`, and `coverage_tier` using exact `Decimal` math.
///
/// Unit conversion:
/// `Cmin,u (nM) = (Cmin_total (ng/mL) * fu_plasma * 1000) / MW (Da)`
pub fn compute_pk_pd_coverage(profile: &ProgramPkPdProfile) -> ProgramPkPdProfile {
    let mut out = profile.clone();

    let cmin_unbound_nm = match (out.cmin_total_ng_ml, out.fu_plasma, out.mw_da) {
        (Some(cmin), Some(fu), Some(mw))
            if cmin > Decimal::ZERO
                && fu > Decimal::ZERO
                && fu <= Decimal::ONE
                && mw > Decimal::ZERO =>
        {
            Some(((cmin * fu * dec!(1000)) / mw).round_dp(2))
        }
        _ => None,
    };

    let cmin_u_over_ic50 = match (cmin_unbound_nm, out.ic50_nm) {
        (Some(cu), Some(ic50)) if ic50 > Decimal::ZERO => Some((cu / ic50).round_dp(2)),
        _ => None,
    };

    let cmin_u_over_ic90 = match (cmin_unbound_nm, out.ic90_nm) {
        (Some(cu), Some(ic90)) if ic90 > Decimal::ZERO => Some((cu / ic90).round_dp(2)),
        _ => None,
    };

    let peak_trough_ratio = match (out.cmax_total_ng_ml, out.cmin_total_ng_ml) {
        (Some(cmax), Some(cmin)) if cmax > Decimal::ZERO && cmin > Decimal::ZERO => {
            Some((cmax / cmin).round_dp(2))
        }
        _ => None,
    };

    let coverage_tier = if let Some(r90) = cmin_u_over_ic90 {
        if r90 >= dec!(1.00) {
            PkPdCoverageTier::Robust
        } else if r90 >= dec!(0.50) {
            PkPdCoverageTier::Marginal
        } else {
            PkPdCoverageTier::SubTherapeutic
        }
    } else if let Some(r50) = cmin_u_over_ic50 {
        if r50 >= dec!(3.00) {
            PkPdCoverageTier::Robust
        } else if r50 >= dec!(1.00) {
            PkPdCoverageTier::Marginal
        } else {
            PkPdCoverageTier::SubTherapeutic
        }
    } else {
        PkPdCoverageTier::Incomplete
    };

    out.cmin_unbound_nm = cmin_unbound_nm;
    out.cmin_u_over_ic50 = cmin_u_over_ic50;
    out.cmin_u_over_ic90 = cmin_u_over_ic90;
    out.peak_trough_ratio = peak_trough_ratio;
    out.coverage_tier = coverage_tier;
    out
}

fn item(key: &str, label: &str, weight_pct: u8) -> CmcChecklistItem {
    CmcChecklistItem {
        key: key.to_string(),
        label: label.to_string(),
        weight_pct,
        status: CmcItemStatus::Unknown,
        notes: String::new(),
    }
}

/// Return a modality-tailored pre-BLA CMC readiness checklist whose item weights sum to 100.
pub fn default_cmc_checklist_for_modality(modality: DrugModality) -> Vec<CmcChecklistItem> {
    match modality {
        DrugModality::GeneTherapy | DrugModality::GeneEditing => vec![
            item(
                "potency_assay",
                "Validated potency assay & FDA alignment",
                30,
            ),
            item(
                "empty_full_capsid",
                "Empty/full capsid ratio & vector purity control",
                25,
            ),
            item(
                "process_comparability",
                "Clinical-to-commercial vector comparability",
                25,
            ),
            item(
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & viral clearance",
                20,
            ),
        ],
        DrugModality::CellTherapy => vec![
            item(
                "potency_release",
                "Release potency & viability assay validation",
                30,
            ),
            item(
                "vein_to_vein_chain",
                "Chain-of-identity & vein-to-vein turnaround",
                25,
            ),
            item(
                "manufacturing_success",
                "Commercial-scale batch success rate (>95%)",
                25,
            ),
            item(
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & cryopreservation",
                20,
            ),
        ],
        DrugModality::Adc => vec![
            item(
                "dar_distribution",
                "Drug-to-Antibody Ratio (DAR) & conjugation control",
                30,
            ),
            item(
                "free_payload_spec",
                "Free payload / linker stability & impurity specs",
                25,
            ),
            item(
                "dual_supply_chain",
                "mAb + linker-payload dual CDMO comparability",
                25,
            ),
            item(
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & high-potency containment",
                20,
            ),
        ],
        DrugModality::Aso | DrugModality::Mrna | DrugModality::Rnai => vec![
            item(
                "oligo_purity",
                "Oligo/mRNA sequence integrity & impurity profile",
                30,
            ),
            item(
                "lnp_encapsulation",
                "Delivery/LNP encapsulation & stability control",
                25,
            ),
            item(
                "process_comparability",
                "Commercial synthesis scale-up comparability",
                25,
            ),
            item(
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & cold-chain validation",
                20,
            ),
        ],
        DrugModality::Antibody | DrugModality::Bispecific => vec![
            item(
                "cell_line_comparability",
                "Commercial cell-line & glycosylation comparability",
                30,
            ),
            item(
                "potency_assay",
                "Validated bioassay / binding potency release spec",
                25,
            ),
            item(
                "formulation_stability",
                "Drug product formulation & shelf-life stability",
                25,
            ),
            item(
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & PPQ batches",
                20,
            ),
        ],
        DrugModality::SmallMolecule
        | DrugModality::Degrader
        | DrugModality::Peptide
        | DrugModality::Radioligand
        | DrugModality::Other => vec![
            item(
                "api_polymorph_control",
                "API route, polymorph & nitrosamine/impurity control",
                30,
            ),
            item(
                "dissolution_bioequiv",
                "Commercial formulation dissolution & bioequivalence",
                25,
            ),
            item(
                "ppq_stability",
                "PPQ validation batches & ICH stability data",
                25,
            ),
            item(
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & secondary API site",
                20,
            ),
        ],
    }
}

/// Score a CMC readiness checklist, returning `(readiness_score_pct, readiness_tier)`.
///
/// - `NotApplicable` items are excluded from the denominator.
/// - `Pass` earns 100% of weight, `InProgress` earns 50%, `Risk` earns 0%.
/// - If no items are assessed (`Unknown` / `NotApplicable` only), returns `(None, "incomplete")`.
pub fn score_cmc_checklist(items: &[CmcChecklistItem]) -> (Option<Decimal>, String) {
    let mut earned = Decimal::ZERO;
    let mut assessed_weight = Decimal::ZERO;
    let mut has_high_weight_risk = false;

    for item in items {
        let w = Decimal::from(item.weight_pct);
        match item.status {
            CmcItemStatus::Pass => {
                assessed_weight += w;
                earned += w;
            }
            CmcItemStatus::InProgress => {
                assessed_weight += w;
                earned += w * dec!(0.5);
            }
            CmcItemStatus::Risk => {
                assessed_weight += w;
                if item.weight_pct >= 25 {
                    has_high_weight_risk = true;
                }
            }
            CmcItemStatus::NotApplicable | CmcItemStatus::Unknown => {}
        }
    }

    if assessed_weight == Decimal::ZERO {
        return (None, "incomplete".to_string());
    }

    let score = ((earned * dec!(100)) / assessed_weight).round_dp(1);
    let tier = if has_high_weight_risk || score < dec!(50.0) {
        "at_risk"
    } else if score >= dec!(80.0) {
        "ready"
    } else {
        "in_progress"
    };

    (Some(score), tier.to_string())
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::ids::DrugProgramId;

    fn base_profile() -> ProgramPkPdProfile {
        ProgramPkPdProfile {
            program_id: DrugProgramId::new(),
            cmin_total_ng_ml: Some(dec!(500)),
            cmax_total_ng_ml: Some(dec!(2000)),
            fu_plasma: Some(dec!(0.10)),
            mw_da: Some(dec!(500)),
            ic50_nm: Some(dec!(10)),
            ic90_nm: Some(dec!(50)),
            notes: String::new(),
            cmin_unbound_nm: None,
            cmin_u_over_ic50: None,
            cmin_u_over_ic90: None,
            peak_trough_ratio: None,
            coverage_tier: PkPdCoverageTier::Incomplete,
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn pk_pd_unbound_coverage_exact_decimal_math() {
        // Cmin,u = (500 * 0.10 * 1000) / 500 = 100.00 nM
        let robust = compute_pk_pd_coverage(&base_profile());
        assert_eq!(robust.cmin_unbound_nm, Some(dec!(100.00)));
        assert_eq!(robust.cmin_u_over_ic50, Some(dec!(10.00)));
        assert_eq!(robust.cmin_u_over_ic90, Some(dec!(2.00)));
        assert_eq!(robust.peak_trough_ratio, Some(dec!(4.00)));
        assert_eq!(robust.coverage_tier, PkPdCoverageTier::Robust);

        // Marginal: Cmin,u / IC90 = 0.75
        let mut p_marg = base_profile();
        p_marg.ic90_nm = Some(dec!(133.3333));
        let marginal = compute_pk_pd_coverage(&p_marg);
        assert_eq!(marginal.coverage_tier, PkPdCoverageTier::Marginal);

        // Sub-therapeutic: Cmin,u / IC90 = 0.25
        let mut p_sub = base_profile();
        p_sub.ic90_nm = Some(dec!(400));
        let sub = compute_pk_pd_coverage(&p_sub);
        assert_eq!(sub.cmin_u_over_ic90, Some(dec!(0.25)));
        assert_eq!(sub.coverage_tier, PkPdCoverageTier::SubTherapeutic);

        // Incomplete when missing MW
        let mut p_inc = base_profile();
        p_inc.mw_da = None;
        let inc = compute_pk_pd_coverage(&p_inc);
        assert_eq!(inc.coverage_tier, PkPdCoverageTier::Incomplete);
        assert!(inc.cmin_unbound_nm.is_none());
    }

    #[test]
    fn modality_cmc_checklists_sum_to_100_and_score_correctly() {
        for modality in [
            DrugModality::GeneTherapy,
            DrugModality::CellTherapy,
            DrugModality::Adc,
            DrugModality::Aso,
            DrugModality::Antibody,
            DrugModality::SmallMolecule,
        ] {
            let items = default_cmc_checklist_for_modality(modality);
            let sum: u16 = items.iter().map(|i| u16::from(i.weight_pct)).sum();
            assert_eq!(sum, 100, "weights for {modality:?} must sum to 100");
            assert_eq!(
                score_cmc_checklist(&items),
                (None, "incomplete".to_string())
            );
        }

        let mut adc = default_cmc_checklist_for_modality(DrugModality::Adc);
        adc[0].status = CmcItemStatus::Pass; // 30
        adc[1].status = CmcItemStatus::Pass; // 25
        adc[2].status = CmcItemStatus::InProgress; // 12.5 / 25
        adc[3].status = CmcItemStatus::NotApplicable; // excluded
        // (30 + 25 + 12.5) / 80 = 67.5 / 80 = 84.4% -> ready
        let (score, tier) = score_cmc_checklist(&adc);
        assert_eq!(score, Some(dec!(84.4)));
        assert_eq!(tier, "ready");

        // High-weight Risk forces at_risk even if other items pass
        adc[0].status = CmcItemStatus::Risk;
        let (_, risk_tier) = score_cmc_checklist(&adc);
        assert_eq!(risk_tier, "at_risk");
    }
}
