//! Phase 8C Feature #7b pure engine: Unbound `Cmin,u / IC90` PK/PD Bridge
//! and Modality-Weighted Pre-BLA CMC Readiness Checklist.
//!
//! Zero I/O — exact `Decimal` math throughout.

use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::{Decimal, dec};

use crate::domain::research::DrugModality;
use crate::domain::translational_forensics::{
    CmcChecklistItem, CmcItemStatus, CnsPermeabilityTier, ModalityPkPdSpec, PkPdAlertSeverity,
    PkPdCoverageTier, PkPdCurvePoint, PkPdSimulationResult, PkPdWindowAlert, ProgramPkPdProfile,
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

const CURVE_POINTS: usize = 24;

fn f64_to_decimal(val: f64, dp: u32) -> Decimal {
    if !val.is_finite() {
        return Decimal::ZERO;
    }
    Decimal::from_f64(val).unwrap_or(Decimal::ZERO).round_dp(dp)
}

/// Deterministic Hill receptor occupancy in percent `[0.00, 100.00]`.
pub fn hill_receptor_occupancy_pct(conc_nm: Decimal, ic50_nm: Decimal, hill_n: Decimal) -> Decimal {
    if conc_nm <= Decimal::ZERO || ic50_nm <= Decimal::ZERO || hill_n <= Decimal::ZERO {
        return Decimal::ZERO;
    }
    let c = conc_nm.to_f64().unwrap_or(0.0);
    let ic50 = ic50_nm.to_f64().unwrap_or(0.0);
    let n = hill_n.to_f64().unwrap_or(1.0);
    if c <= 0.0 || ic50 <= 0.0 || n <= 0.0 {
        return Decimal::ZERO;
    }
    let ratio_pow = (ic50 / c).powf(n);
    let ro = 100.0 / (1.0 + ratio_pow);
    f64_to_decimal(ro.clamp(0.0, 100.0), 2)
}

struct NormalizedPkPdParams {
    modality: &'static str,
    fu_plasma: Decimal,
    compartment_multiplier: Decimal,
    half_life_hours: Decimal,
    dosing_interval_hours: Decimal,
    eff_cmax_total_nm: Decimal,
    eff_cmin_total_nm: Decimal,
    biochemical_ic50_nm: Decimal,
    active_ic50_nm: Decimal,
    hill_n: Decimal,
    free_noael_nm: Option<Decimal>,
    herg_ic50_nm: Option<Decimal>,
    tmdd_threshold_nm: Option<Decimal>,
    raw_cmin_total_nm: Decimal,
}

fn normalize_spec(spec: &ModalityPkPdSpec) -> Result<NormalizedPkPdParams, String> {
    let params = match spec {
        ModalityPkPdSpec::SmallMolecule {
            fu_plasma,
            kpuu,
            half_life_hours,
            dosing_interval_hours,
            cmax_total_nm,
            cmin_total_nm,
            biochemical_ic50_nm,
            cellular_ic50_nm,
            hill_n,
            free_noael_nm,
            herg_ic50_nm,
        } => NormalizedPkPdParams {
            modality: "small_molecule",
            fu_plasma: *fu_plasma,
            compartment_multiplier: *kpuu,
            half_life_hours: *half_life_hours,
            dosing_interval_hours: *dosing_interval_hours,
            eff_cmax_total_nm: *cmax_total_nm,
            eff_cmin_total_nm: *cmin_total_nm,
            biochemical_ic50_nm: *biochemical_ic50_nm,
            active_ic50_nm: *cellular_ic50_nm,
            hill_n: *hill_n,
            free_noael_nm: *free_noael_nm,
            herg_ic50_nm: *herg_ic50_nm,
            tmdd_threshold_nm: None,
            raw_cmin_total_nm: *cmin_total_nm,
        },
        ModalityPkPdSpec::MonoclonalAntibody {
            fu_plasma,
            kpuu,
            fcrn_half_life_days,
            dosing_interval_hours,
            cmax_total_nm,
            cmin_total_nm,
            tmdd_threshold_nm,
            biochemical_ic50_nm,
            cellular_ic50_nm,
            hill_n,
            free_noael_nm,
        } => NormalizedPkPdParams {
            modality: "monoclonal_antibody",
            fu_plasma: *fu_plasma,
            compartment_multiplier: *kpuu,
            half_life_hours: *fcrn_half_life_days * dec!(24),
            dosing_interval_hours: *dosing_interval_hours,
            eff_cmax_total_nm: *cmax_total_nm,
            eff_cmin_total_nm: *cmin_total_nm,
            biochemical_ic50_nm: *biochemical_ic50_nm,
            active_ic50_nm: *cellular_ic50_nm,
            hill_n: *hill_n,
            free_noael_nm: *free_noael_nm,
            herg_ic50_nm: None,
            tmdd_threshold_nm: *tmdd_threshold_nm,
            raw_cmin_total_nm: *cmin_total_nm,
        },
        ModalityPkPdSpec::Adc {
            fu_plasma,
            kpuu,
            half_life_hours,
            dosing_interval_hours,
            cmax_total_nm,
            cmin_total_nm,
            dar,
            payload_free_ic50_nm,
            biochemical_ic50_nm,
            hill_n,
            free_noael_nm,
            herg_ic50_nm,
        } => {
            if *dar <= Decimal::ZERO {
                return Err("ADC DAR must be > 0".to_string());
            }
            NormalizedPkPdParams {
                modality: "adc",
                fu_plasma: *fu_plasma,
                compartment_multiplier: *kpuu,
                half_life_hours: *half_life_hours,
                dosing_interval_hours: *dosing_interval_hours,
                eff_cmax_total_nm: *cmax_total_nm * *dar,
                eff_cmin_total_nm: *cmin_total_nm * *dar,
                biochemical_ic50_nm: *biochemical_ic50_nm,
                active_ic50_nm: *payload_free_ic50_nm,
                hill_n: *hill_n,
                free_noael_nm: *free_noael_nm,
                herg_ic50_nm: *herg_ic50_nm,
                tmdd_threshold_nm: None,
                raw_cmin_total_nm: *cmin_total_nm,
            }
        }
        ModalityPkPdSpec::Oligonucleotide {
            fu_plasma,
            kpuu,
            tissue_half_life_days,
            hepatic_uptake_ratio,
            dosing_interval_hours,
            cmax_total_nm,
            cmin_total_nm,
            biochemical_ic50_nm,
            cellular_ic50_nm,
            hill_n,
            free_noael_nm,
        } => {
            if *hepatic_uptake_ratio <= Decimal::ZERO {
                return Err("hepatic_uptake_ratio must be > 0".to_string());
            }
            NormalizedPkPdParams {
                modality: "oligonucleotide",
                fu_plasma: *fu_plasma,
                compartment_multiplier: *kpuu * *hepatic_uptake_ratio,
                half_life_hours: *tissue_half_life_days * dec!(24),
                dosing_interval_hours: *dosing_interval_hours,
                eff_cmax_total_nm: *cmax_total_nm,
                eff_cmin_total_nm: *cmin_total_nm,
                biochemical_ic50_nm: *biochemical_ic50_nm,
                active_ic50_nm: *cellular_ic50_nm,
                hill_n: *hill_n,
                free_noael_nm: *free_noael_nm,
                herg_ic50_nm: None,
                tmdd_threshold_nm: None,
                raw_cmin_total_nm: *cmin_total_nm,
            }
        }
    };

    if params.fu_plasma <= Decimal::ZERO || params.fu_plasma > Decimal::ONE {
        return Err("fu_plasma must be in (0, 1]".to_string());
    }
    if params.compartment_multiplier <= Decimal::ZERO {
        return Err("kpuu must be > 0".to_string());
    }
    if params.half_life_hours <= Decimal::ZERO {
        return Err("half-life must be > 0".to_string());
    }
    if params.dosing_interval_hours <= Decimal::ZERO {
        return Err("dosing_interval_hours must be > 0".to_string());
    }
    if params.eff_cmax_total_nm <= Decimal::ZERO || params.eff_cmin_total_nm <= Decimal::ZERO {
        return Err("cmax_total_nm and cmin_total_nm must be > 0".to_string());
    }
    if params.eff_cmax_total_nm < params.eff_cmin_total_nm {
        return Err("cmax_total_nm must be >= cmin_total_nm".to_string());
    }
    if params.biochemical_ic50_nm <= Decimal::ZERO || params.active_ic50_nm <= Decimal::ZERO {
        return Err("IC50 values must be > 0".to_string());
    }
    if params.hill_n <= Decimal::ZERO {
        return Err("hill_n must be > 0".to_string());
    }

    Ok(params)
}

/// Deterministic 1-compartment steady-state unbound PK/PD & modality window simulator.
///
/// Generates 24 normalized phase points across `[0, tau]`, Hill peak/trough receptor
/// occupancy, `Kp,uu`-adjusted compartment exposure, free NOAEL & hERG therapeutic
/// indices, and automatic `PPB/Compartment Mirage` / modality risk alerts.
pub fn simulate_modality_pk_pd(spec: &ModalityPkPdSpec) -> Result<PkPdSimulationResult, String> {
    let p = normalize_spec(spec)?;

    let t_half_f = p.half_life_hours.to_f64().unwrap_or(1.0);
    let tau_f = p.dosing_interval_hours.to_f64().unwrap_or(24.0);
    let ke_f = std::f64::consts::LN_2 / t_half_f;
    let denom = (1.0 - (-ke_f * tau_f).exp()).max(1e-9);
    let accum_f = 1.0 / denom;

    let elimination_rate_ke_per_hour = f64_to_decimal(ke_f, 6);
    let accumulation_ratio = f64_to_decimal(accum_f, 2);

    let cmax_unbound_plasma_nm = (p.eff_cmax_total_nm * p.fu_plasma).round_dp(4);
    let cmin_unbound_plasma_nm = (p.eff_cmin_total_nm * p.fu_plasma).round_dp(4);
    let cmax_unbound_compartment_nm =
        (p.eff_cmax_total_nm * p.fu_plasma * p.compartment_multiplier).round_dp(4);
    let cmin_unbound_compartment_nm =
        (p.eff_cmin_total_nm * p.fu_plasma * p.compartment_multiplier).round_dp(4);

    let ro_peak_pct =
        hill_receptor_occupancy_pct(cmax_unbound_compartment_nm, p.active_ic50_nm, p.hill_n);
    let ro_trough_pct =
        hill_receptor_occupancy_pct(cmin_unbound_compartment_nm, p.active_ic50_nm, p.hill_n);

    let cmin_u_over_cellular_ic50 = (cmin_unbound_compartment_nm / p.active_ic50_nm).round_dp(2);
    let biochemical_to_cellular_shift = (p.active_ic50_nm / p.biochemical_ic50_nm).round_dp(2);

    let ti_free_noael = p
        .free_noael_nm
        .filter(|v| *v > Decimal::ZERO && cmax_unbound_plasma_nm > Decimal::ZERO)
        .map(|noael| (noael / cmax_unbound_plasma_nm).round_dp(2));
    let ti_free_herg = p
        .herg_ic50_nm
        .filter(|v| *v > Decimal::ZERO && cmax_unbound_plasma_nm > Decimal::ZERO)
        .map(|herg| (herg / cmax_unbound_plasma_nm).round_dp(2));
    let ti_free_min = match (ti_free_noael, ti_free_herg) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };

    // 1-compartment steady-state exponential decay curve anchored to Cmax (t=0) and Cmin (t=tau).
    let cmax_f = p.eff_cmax_total_nm.to_f64().unwrap_or(1.0);
    let cmin_f = p.eff_cmin_total_nm.to_f64().unwrap_or(1.0);
    let k_obs_f = if cmax_f > cmin_f {
        (cmax_f / cmin_f).ln() / tau_f
    } else {
        0.0
    };

    let mut curve = Vec::with_capacity(CURVE_POINTS);
    let max_idx = (CURVE_POINTS - 1) as f64;
    for i in 0..CURVE_POINTS {
        let frac_f = (i as f64) / max_idx;
        let t_f = frac_f * tau_f;
        let total_conc_nm = if i == 0 {
            p.eff_cmax_total_nm.round_dp(4)
        } else if i == CURVE_POINTS - 1 {
            p.eff_cmin_total_nm.round_dp(4)
        } else {
            f64_to_decimal(cmax_f * (-k_obs_f * t_f).exp(), 4)
        };
        let unbound_plasma_nm = (total_conc_nm * p.fu_plasma).round_dp(4);
        let unbound_compartment_nm =
            (total_conc_nm * p.fu_plasma * p.compartment_multiplier).round_dp(4);
        let receptor_occupancy_pct =
            hill_receptor_occupancy_pct(unbound_compartment_nm, p.active_ic50_nm, p.hill_n);

        curve.push(PkPdCurvePoint {
            step_index: i as u8,
            time_hours: f64_to_decimal(t_f, 2),
            phase_fraction: f64_to_decimal(frac_f, 4),
            total_conc_nm,
            unbound_plasma_nm,
            unbound_compartment_nm,
            receptor_occupancy_pct,
        });
    }

    let mut alerts = Vec::new();
    let ppb_compartment_mirage = p.eff_cmin_total_nm >= p.biochemical_ic50_nm
        && (cmin_unbound_compartment_nm < p.active_ic50_nm || ro_trough_pct < dec!(50.00));

    if ppb_compartment_mirage {
        alerts.push(PkPdWindowAlert {
            code: "ppb_compartment_mirage".to_string(),
            title: "PPB/Compartment Mirage".to_string(),
            severity: PkPdAlertSeverity::Critical,
            message: format!(
                "Total trough ({} nM) exceeds biochemical IC50 ({} nM), but free compartment trough ({} nM) falls short of cellular potency ({} nM; RO_trough {}%).",
                p.eff_cmin_total_nm.round_dp(2),
                p.biochemical_ic50_nm.round_dp(2),
                cmin_unbound_compartment_nm.round_dp(2),
                p.active_ic50_nm.round_dp(2),
                ro_trough_pct
            ),
        });
    }

    if let Some(thresh) = p.tmdd_threshold_nm
        && thresh > Decimal::ZERO
        && p.raw_cmin_total_nm < thresh
    {
        alerts.push(PkPdWindowAlert {
            code: "tmdd_nonlinear_sink".to_string(),
            title: "TMDD Nonlinear Sink Risk".to_string(),
            severity: PkPdAlertSeverity::Warning,
            message: format!(
                "mAb trough ({} nM) drops below TMDD saturation threshold ({} nM), risking rapid target-mediated clearance.",
                p.raw_cmin_total_nm.round_dp(2),
                thresh.round_dp(2)
            ),
        });
    }

    if let Some(ti_noael) = ti_free_noael
        && ti_noael < dec!(3.00)
    {
        alerts.push(PkPdWindowAlert {
            code: "narrow_free_noael_ti".to_string(),
            title: "Narrow Free NOAEL Margin".to_string(),
            severity: if ti_noael < dec!(1.00) {
                PkPdAlertSeverity::Critical
            } else {
                PkPdAlertSeverity::Warning
            },
            message: format!(
                "Free NOAEL therapeutic index is {ti_noael}x (free Cmax {cmax_unbound_plasma_nm} nM)."
            ),
        });
    }

    if let Some(ti_herg) = ti_free_herg
        && ti_herg < dec!(30.00)
    {
        alerts.push(PkPdWindowAlert {
            code: "herg_liability".to_string(),
            title: "hERG Safety Margin Alert".to_string(),
            severity: if ti_herg < dec!(10.00) {
                PkPdAlertSeverity::Critical
            } else {
                PkPdAlertSeverity::Warning
            },
            message: format!(
                "Free hERG therapeutic index is {ti_herg}x (< 30x Redfern safety threshold)."
            ),
        });
    }

    let coverage_tier = if ro_trough_pct >= dec!(75.00) {
        PkPdCoverageTier::Robust
    } else if ro_trough_pct >= dec!(50.00) {
        PkPdCoverageTier::Marginal
    } else {
        PkPdCoverageTier::SubTherapeutic
    };

    Ok(PkPdSimulationResult {
        modality: p.modality.to_string(),
        effective_half_life_hours: p.half_life_hours.round_dp(2),
        dosing_interval_hours: p.dosing_interval_hours.round_dp(2),
        elimination_rate_ke_per_hour,
        accumulation_ratio,
        cmax_unbound_plasma_nm,
        cmin_unbound_plasma_nm,
        cmax_unbound_compartment_nm,
        cmin_unbound_compartment_nm,
        ro_peak_pct,
        ro_trough_pct,
        cmin_u_over_cellular_ic50,
        biochemical_to_cellular_shift,
        ti_free_noael,
        ti_free_herg,
        ti_free_min,
        ppb_compartment_mirage,
        coverage_tier,
        alerts,
        curve,
    })
}

fn linear_desirability(val: Decimal, ideal_high: Decimal, zero_high: Decimal) -> Decimal {
    if val <= ideal_high {
        Decimal::ONE
    } else if val >= zero_high {
        Decimal::ZERO
    } else {
        (zero_high - val) / (zero_high - ideal_high)
    }
}

/// Deterministic CNS MPO (0.00–6.00) and BBB permeability heuristic from PubChem
/// physicochemical properties, returning `(cns_mpo_score, tier, estimated_kpuu)`.
pub fn compute_cns_mpo_and_bbb(
    mw_da: Option<Decimal>,
    xlogp: Option<Decimal>,
    tpsa: Option<Decimal>,
    hbd: Option<u32>,
    hba: Option<u32>,
) -> (Option<Decimal>, CnsPermeabilityTier, Decimal) {
    let mut sum = Decimal::ZERO;
    let mut count = 0u32;

    if let Some(mw) = mw_da {
        sum += linear_desirability(mw, dec!(360), dec!(500));
        count += 1;
    }
    if let Some(logp) = xlogp {
        sum += linear_desirability(logp, dec!(3.0), dec!(5.0));
        count += 1;
    }
    if let Some(t) = tpsa {
        let d = if t >= dec!(40) && t <= dec!(90) {
            Decimal::ONE
        } else if t <= dec!(20) || t >= dec!(120) {
            Decimal::ZERO
        } else if t < dec!(40) {
            (t - dec!(20)) / dec!(20)
        } else {
            (dec!(120) - t) / dec!(30)
        };
        sum += d;
        count += 1;
    }
    if let Some(donors) = hbd {
        let d_val = Decimal::from(donors);
        sum += linear_desirability(d_val, dec!(0.5), dec!(3.5));
        count += 1;
    }
    if let Some(acceptors) = hba {
        let a_val = Decimal::from(acceptors);
        sum += linear_desirability(a_val, dec!(4), dec!(10));
        count += 1;
    }

    if count == 0 {
        return (None, CnsPermeabilityTier::Low, dec!(0.03));
    }

    let score = ((sum / Decimal::from(count)) * dec!(6)).round_dp(2);
    let (tier, est_kpuu) = if score >= dec!(4.00) {
        (CnsPermeabilityTier::High, dec!(0.50))
    } else if score >= dec!(2.50) {
        (CnsPermeabilityTier::Moderate, dec!(0.15))
    } else {
        (CnsPermeabilityTier::Low, dec!(0.03))
    };

    (Some(score), tier, est_kpuu)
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

    #[test]
    fn small_molecule_robust_window_and_monotonic_curve() {
        let spec = ModalityPkPdSpec::SmallMolecule {
            fu_plasma: dec!(0.20),
            kpuu: dec!(0.50),
            half_life_hours: dec!(12),
            dosing_interval_hours: dec!(24),
            cmax_total_nm: dec!(2000),
            cmin_total_nm: dec!(500),
            biochemical_ic50_nm: dec!(5),
            cellular_ic50_nm: dec!(10),
            hill_n: dec!(1.0),
            free_noael_nm: Some(dec!(2000)),
            herg_ic50_nm: Some(dec!(20000)),
        };

        let res = simulate_modality_pk_pd(&spec).expect("valid small molecule spec");
        assert_eq!(res.modality, "small_molecule");
        assert_eq!(res.curve.len(), 24);
        assert_eq!(res.cmax_unbound_plasma_nm, dec!(400.0000));
        assert_eq!(res.cmin_unbound_plasma_nm, dec!(100.0000));
        assert_eq!(res.cmax_unbound_compartment_nm, dec!(200.0000));
        assert_eq!(res.cmin_unbound_compartment_nm, dec!(50.0000));
        assert_eq!(res.cmin_u_over_cellular_ic50, dec!(5.00));
        assert_eq!(res.biochemical_to_cellular_shift, dec!(2.00));
        assert_eq!(res.ti_free_noael, Some(dec!(5.00)));
        assert_eq!(res.ti_free_herg, Some(dec!(50.00)));
        assert_eq!(res.ti_free_min, Some(dec!(5.00)));
        assert!(!res.ppb_compartment_mirage);
        assert_eq!(res.coverage_tier, PkPdCoverageTier::Robust);
        assert!(res.alerts.is_empty());

        // Curve starts at Cmax, ends at Cmin, monotonically non-increasing.
        assert_eq!(res.curve.first().unwrap().total_conc_nm, dec!(2000.0000));
        assert_eq!(res.curve.last().unwrap().total_conc_nm, dec!(500.0000));
        assert_eq!(
            res.curve.first().unwrap().receptor_occupancy_pct,
            res.ro_peak_pct
        );
        assert_eq!(
            res.curve.last().unwrap().receptor_occupancy_pct,
            res.ro_trough_pct
        );
        for pair in res.curve.windows(2) {
            assert!(pair[0].total_conc_nm >= pair[1].total_conc_nm);
            assert!(pair[0].receptor_occupancy_pct >= pair[1].receptor_occupancy_pct);
        }
    }

    #[test]
    fn ppb_compartment_mirage_triggers_when_total_looks_active_but_free_fails() {
        // High PPB (fu=0.01) + poor CNS penetration (kpuu=0.10):
        // Total Cmin = 500 nM >= biochemical IC50 (5 nM), looks 100x active on total!
        // Free compartment Cmin = 500 * 0.01 * 0.10 = 0.50 nM << cellular IC50 (20 nM).
        let spec = ModalityPkPdSpec::SmallMolecule {
            fu_plasma: dec!(0.01),
            kpuu: dec!(0.10),
            half_life_hours: dec!(8),
            dosing_interval_hours: dec!(24),
            cmax_total_nm: dec!(2000),
            cmin_total_nm: dec!(500),
            biochemical_ic50_nm: dec!(5),
            cellular_ic50_nm: dec!(20),
            hill_n: dec!(1.0),
            free_noael_nm: Some(dec!(40)), // TI = 40 / 20 = 2.0x -> warning
            herg_ic50_nm: Some(dec!(150)), // TI = 150 / 20 = 7.5x -> critical
        };

        let res = simulate_modality_pk_pd(&spec).expect("valid spec");
        assert!(res.ppb_compartment_mirage);
        assert_eq!(res.coverage_tier, PkPdCoverageTier::SubTherapeutic);
        assert!(res.ro_trough_pct < dec!(50.00));
        assert!(res.alerts.iter().any(|a| a.code == "ppb_compartment_mirage"
            && a.title == "PPB/Compartment Mirage"
            && a.severity == PkPdAlertSeverity::Critical));
        assert!(res.alerts.iter().any(|a| a.code == "narrow_free_noael_ti"));
        assert!(
            res.alerts
                .iter()
                .any(|a| a.code == "herg_liability" && a.severity == PkPdAlertSeverity::Critical)
        );
    }

    #[test]
    fn monoclonal_antibody_fcrn_and_tmdd_sink_alert() {
        let spec = ModalityPkPdSpec::MonoclonalAntibody {
            fu_plasma: dec!(1.0),
            kpuu: dec!(0.20),
            fcrn_half_life_days: dec!(21),
            dosing_interval_hours: dec!(504), // Q3W
            cmax_total_nm: dec!(800),
            cmin_total_nm: dec!(150),
            tmdd_threshold_nm: Some(dec!(200)),
            biochemical_ic50_nm: dec!(2),
            cellular_ic50_nm: dec!(5),
            hill_n: dec!(1.2),
            free_noael_nm: Some(dec!(5000)),
        };

        let res = simulate_modality_pk_pd(&spec).expect("valid mAb spec");
        assert_eq!(res.modality, "monoclonal_antibody");
        assert_eq!(res.effective_half_life_hours, dec!(504.00));
        assert_eq!(res.cmin_unbound_compartment_nm, dec!(30.0000));
        assert_eq!(res.coverage_tier, PkPdCoverageTier::Robust);
        assert!(!res.ppb_compartment_mirage);
        assert!(res.alerts.iter().any(|a| a.code == "tmdd_nonlinear_sink"));
    }

    #[test]
    fn adc_scales_payload_exposure_by_dar() {
        // Intact ADC Cmin = 10 nM, DAR = 8 -> payload-equivalent total = 80 nM.
        // fu_plasma = 0.25, kpuu = 0.50 -> free compartment payload Cmin = 10.0 nM vs 2.0 nM IC50.
        let spec = ModalityPkPdSpec::Adc {
            fu_plasma: dec!(0.25),
            kpuu: dec!(0.50),
            half_life_hours: dec!(96),
            dosing_interval_hours: dec!(504),
            cmax_total_nm: dec!(100),
            cmin_total_nm: dec!(10),
            dar: dec!(8),
            payload_free_ic50_nm: dec!(2),
            biochemical_ic50_nm: dec!(1),
            hill_n: dec!(1.0),
            free_noael_nm: Some(dec!(1000)),
            herg_ic50_nm: None,
        };

        let res = simulate_modality_pk_pd(&spec).expect("valid ADC spec");
        assert_eq!(res.modality, "adc");
        assert_eq!(res.cmax_unbound_plasma_nm, dec!(200.0000));
        assert_eq!(res.cmin_unbound_compartment_nm, dec!(10.0000));
        assert_eq!(res.cmin_u_over_cellular_ic50, dec!(5.00));
        assert_eq!(res.coverage_tier, PkPdCoverageTier::Robust);
        assert!(!res.ppb_compartment_mirage);
    }

    #[test]
    fn oligonucleotide_tissue_half_life_and_hepatic_uptake() {
        // GalNAc siRNA: low plasma trough (20 nM) amplified by 15x hepatic uptake -> 30 nM free tissue.
        let spec = ModalityPkPdSpec::Oligonucleotide {
            fu_plasma: dec!(0.10),
            kpuu: dec!(1.0),
            tissue_half_life_days: dec!(45),
            hepatic_uptake_ratio: dec!(15),
            dosing_interval_hours: dec!(2160), // quarterly
            cmax_total_nm: dec!(200),
            cmin_total_nm: dec!(20),
            biochemical_ic50_nm: dec!(2),
            cellular_ic50_nm: dec!(5),
            hill_n: dec!(1.0),
            free_noael_nm: Some(dec!(400)),
        };

        let res = simulate_modality_pk_pd(&spec).expect("valid oligo spec");
        assert_eq!(res.modality, "oligonucleotide");
        assert_eq!(res.effective_half_life_hours, dec!(1080.00));
        assert_eq!(res.cmin_unbound_compartment_nm, dec!(30.0000));
        assert_eq!(res.cmin_u_over_cellular_ic50, dec!(6.00));
        assert_eq!(res.coverage_tier, PkPdCoverageTier::Robust);
        assert!(!res.ppb_compartment_mirage);
    }

    #[test]
    fn simulator_rejects_invalid_inputs() {
        let bad_fu = ModalityPkPdSpec::SmallMolecule {
            fu_plasma: dec!(1.5),
            kpuu: dec!(1.0),
            half_life_hours: dec!(12),
            dosing_interval_hours: dec!(24),
            cmax_total_nm: dec!(100),
            cmin_total_nm: dec!(50),
            biochemical_ic50_nm: dec!(5),
            cellular_ic50_nm: dec!(10),
            hill_n: dec!(1.0),
            free_noael_nm: None,
            herg_ic50_nm: None,
        };
        assert!(simulate_modality_pk_pd(&bad_fu).is_err());

        let inverted_pk = ModalityPkPdSpec::SmallMolecule {
            fu_plasma: dec!(0.1),
            kpuu: dec!(1.0),
            half_life_hours: dec!(12),
            dosing_interval_hours: dec!(24),
            cmax_total_nm: dec!(20),
            cmin_total_nm: dec!(50),
            biochemical_ic50_nm: dec!(5),
            cellular_ic50_nm: dec!(10),
            hill_n: dec!(1.0),
            free_noael_nm: None,
            herg_ic50_nm: None,
        };
        assert!(simulate_modality_pk_pd(&inverted_pk).is_err());
    }

    #[test]
    fn cns_mpo_and_bbb_heuristic_tiers() {
        // Ideal CNS-penetrant small molecule
        let (score_hi, tier_hi, kpuu_hi) = compute_cns_mpo_and_bbb(
            Some(dec!(340)),
            Some(dec!(2.5)),
            Some(dec!(65)),
            Some(1),
            Some(4),
        );
        assert!(score_hi.unwrap() >= dec!(5.00));
        assert_eq!(tier_hi, CnsPermeabilityTier::High);
        assert_eq!(kpuu_hi, dec!(0.50));

        // Polar high-MW peripheral molecule
        let (score_lo, tier_lo, kpuu_lo) = compute_cns_mpo_and_bbb(
            Some(dec!(620)),
            Some(dec!(5.5)),
            Some(dec!(145)),
            Some(5),
            Some(11),
        );
        assert_eq!(score_lo, Some(dec!(0.00)));
        assert_eq!(tier_lo, CnsPermeabilityTier::Low);
        assert_eq!(kpuu_lo, dec!(0.03));
    }
}
