use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::research::DrugModality;
use crate::domain::translational_forensics::{
    CmcChecklistItem,
    CmcItemStatus::*,
    CnsPermeabilityTier::{self, *},
    ModalityPkPdSpec::{self, *},
    PkPdAlertSeverity::*,
    PkPdCoverageTier::*,
    PkPdCurvePoint, PkPdSimulationResult, PkPdWindowAlert, ProgramPkPdProfile,
};
use crate::engine::math::{dec_from_f64_dp, pick};

const Z: Decimal = Decimal::ZERO;

/// Compute unbound trough concentration (`Cmin,u` in nM), `Cmin,u / IC50`, `Cmin,u / IC90`, `peak_trough_ratio`, and `coverage_tier`.
pub fn compute_pk_pd_coverage(profile: &ProgramPkPdProfile) -> ProgramPkPdProfile {
    let mut o = profile.clone();
    let cu = match (o.cmin_total_ng_ml, o.fu_plasma, o.mw_da) {
        (Some(cm), Some(fu), Some(mw)) if cm > Z && fu > Z && fu <= Decimal::ONE && mw > Z => {
            Some(((cm * fu * dec!(1000)) / mw).round_dp(2))
        }
        _ => None,
    };
    let ratio = |a: Option<Decimal>, b: Option<Decimal>| match (a, b) {
        (Some(n), Some(d)) if n > Z && d > Z => Some((n / d).round_dp(2)),
        _ => None,
    };
    let (r50, r90, ptr) = (
        ratio(cu, o.ic50_nm),
        ratio(cu, o.ic90_nm),
        ratio(o.cmax_total_ng_ml, o.cmin_total_ng_ml),
    );
    let tier = if let Some(v) = r90 {
        if v >= dec!(1.00) {
            Robust
        } else if v >= dec!(0.50) {
            Marginal
        } else {
            SubTherapeutic
        }
    } else if let Some(v) = r50 {
        if v >= dec!(3.00) {
            Robust
        } else if v >= dec!(1.00) {
            Marginal
        } else {
            SubTherapeutic
        }
    } else {
        Incomplete
    };
    (
        o.cmin_unbound_nm,
        o.cmin_u_over_ic50,
        o.cmin_u_over_ic90,
        o.peak_trough_ratio,
        o.coverage_tier,
    ) = (cu, r50, r90, ptr, tier);
    o
}

/// Return a modality-tailored pre-BLA CMC readiness checklist whose item weights sum to 100.
pub fn default_cmc_checklist_for_modality(modality: DrugModality) -> Vec<CmcChecklistItem> {
    use DrugModality::*;
    let rows: [(&str, &str, u8); 4] = match modality {
        GeneTherapy | GeneEditing => [
            (
                "potency_assay",
                "Validated potency assay & FDA alignment",
                30,
            ),
            (
                "empty_full_capsid",
                "Empty/full capsid ratio & vector purity control",
                25,
            ),
            (
                "process_comparability",
                "Clinical-to-commercial vector comparability",
                25,
            ),
            (
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & viral clearance",
                20,
            ),
        ],
        CellTherapy => [
            (
                "potency_release",
                "Release potency & viability assay validation",
                30,
            ),
            (
                "vein_to_vein_chain",
                "Chain-of-identity & vein-to-vein turnaround",
                25,
            ),
            (
                "manufacturing_success",
                "Commercial-scale batch success rate (>95%)",
                25,
            ),
            (
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & cryopreservation",
                20,
            ),
        ],
        Adc => [
            (
                "dar_distribution",
                "Drug-to-Antibody Ratio (DAR) & conjugation control",
                30,
            ),
            (
                "free_payload_spec",
                "Free payload / linker stability & impurity specs",
                25,
            ),
            (
                "dual_supply_chain",
                "mAb + linker-payload dual CDMO comparability",
                25,
            ),
            (
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & high-potency containment",
                20,
            ),
        ],
        Aso | Mrna | Rnai => [
            (
                "oligo_purity",
                "Oligo/mRNA sequence integrity & impurity profile",
                30,
            ),
            (
                "lnp_encapsulation",
                "Delivery/LNP encapsulation & stability control",
                25,
            ),
            (
                "process_comparability",
                "Commercial synthesis scale-up comparability",
                25,
            ),
            (
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & cold-chain validation",
                20,
            ),
        ],
        Antibody | Bispecific => [
            (
                "cell_line_comparability",
                "Commercial cell-line & glycosylation comparability",
                30,
            ),
            (
                "potency_assay",
                "Validated bioassay / binding potency release spec",
                25,
            ),
            (
                "formulation_stability",
                "Drug product formulation & shelf-life stability",
                25,
            ),
            (
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & PPQ batches",
                20,
            ),
        ],
        SmallMolecule | Degrader | Peptide | Radioligand | Other => [
            (
                "api_polymorph_control",
                "API route, polymorph & nitrosamine/impurity control",
                30,
            ),
            (
                "dissolution_bioequiv",
                "Commercial formulation dissolution & bioequivalence",
                25,
            ),
            (
                "ppq_stability",
                "PPQ validation batches & ICH stability data",
                25,
            ),
            (
                "pai_readiness",
                "Pre-Approval Inspection (PAI) & secondary API site",
                20,
            ),
        ],
    };
    rows.into_iter()
        .map(|(k, l, w)| CmcChecklistItem {
            key: k.into(),
            label: l.into(),
            weight_pct: w,
            status: Unknown,
            notes: String::new(),
        })
        .collect()
}

/// Score a CMC readiness checklist, returning `(readiness_score_pct, readiness_tier)`.
pub fn score_cmc_checklist(items: &[CmcChecklistItem]) -> (Option<Decimal>, String) {
    let (mut earned, mut assessed, mut hi_risk) = (Z, Z, false);
    for it in items {
        let w = Decimal::from(it.weight_pct);
        match it.status {
            Pass => {
                assessed += w;
                earned += w;
            }
            InProgress => {
                assessed += w;
                earned += w * dec!(0.5);
            }
            Risk => {
                assessed += w;
                hi_risk |= it.weight_pct >= 25;
            }
            NotApplicable | Unknown => {}
        }
    }
    if assessed == Z {
        return (None, "incomplete".into());
    }
    let sc = ((earned * dec!(100)) / assessed).round_dp(1);
    let tier = if hi_risk || sc < dec!(50.0) {
        "at_risk"
    } else if sc >= dec!(80.0) {
        "ready"
    } else {
        "in_progress"
    };
    (Some(sc), tier.into())
}

fn to_dec(val: f64, dp: u32) -> Decimal {
    dec_from_f64_dp(val, dp).unwrap_or(Z)
}

/// Deterministic Hill receptor occupancy in percent `[0.00, 100.00]`.
pub fn hill_receptor_occupancy_pct(conc_nm: Decimal, ic50_nm: Decimal, hill_n: Decimal) -> Decimal {
    if conc_nm <= Z || ic50_nm <= Z || hill_n <= Z {
        return Z;
    }
    let (c, ic, n) = (
        conc_nm.to_f64().unwrap_or(0.0),
        ic50_nm.to_f64().unwrap_or(0.0),
        hill_n.to_f64().unwrap_or(1.0),
    );
    if c <= 0.0 || ic <= 0.0 || n <= 0.0 {
        Z
    } else {
        to_dec((100.0 / (1.0 + (ic / c).powf(n))).clamp(0.0, 100.0), 2)
    }
}

struct NP {
    mod_k: &'static str,
    fu: Decimal,
    comp: Decimal,
    hl: Decimal,
    tau: Decimal,
    cmax: Decimal,
    cmin: Decimal,
    bio: Decimal,
    act: Decimal,
    hill: Decimal,
    noael: Option<Decimal>,
    herg: Option<Decimal>,
    tmdd: Option<Decimal>,
    raw_cmin: Decimal,
}

#[allow(clippy::too_many_arguments)]
fn np(
    mod_k: &'static str,
    fk: (Decimal, Decimal),
    ht: (Decimal, Decimal),
    cc: (Decimal, Decimal),
    ic_h: (Decimal, Decimal, Decimal),
    safe: (Option<Decimal>, Option<Decimal>, Option<Decimal>),
    raw_cmin: Decimal,
) -> NP {
    NP {
        mod_k,
        fu: fk.0,
        comp: fk.1,
        hl: ht.0,
        tau: ht.1,
        cmax: cc.0,
        cmin: cc.1,
        bio: ic_h.0,
        act: ic_h.1,
        hill: ic_h.2,
        noael: safe.0,
        herg: safe.1,
        tmdd: safe.2,
        raw_cmin,
    }
}

fn normalize_spec(spec: &ModalityPkPdSpec) -> Result<NP, String> {
    let p = match *spec {
        SmallMolecule {
            fu_plasma: fu,
            kpuu,
            half_life_hours: hl,
            dosing_interval_hours: tau,
            cmax_total_nm: cmax,
            cmin_total_nm: cmin,
            biochemical_ic50_nm: bio,
            cellular_ic50_nm: act,
            hill_n: h,
            free_noael_nm: nl,
            herg_ic50_nm: hg,
        } => np(
            "small_molecule",
            (fu, kpuu),
            (hl, tau),
            (cmax, cmin),
            (bio, act, h),
            (nl, hg, None),
            cmin,
        ),
        MonoclonalAntibody {
            fu_plasma: fu,
            kpuu,
            fcrn_half_life_days: days,
            dosing_interval_hours: tau,
            cmax_total_nm: cmax,
            cmin_total_nm: cmin,
            tmdd_threshold_nm: tm,
            biochemical_ic50_nm: bio,
            cellular_ic50_nm: act,
            hill_n: h,
            free_noael_nm: nl,
        } => np(
            "monoclonal_antibody",
            (fu, kpuu),
            (days * dec!(24), tau),
            (cmax, cmin),
            (bio, act, h),
            (nl, None, tm),
            cmin,
        ),
        Adc {
            fu_plasma: fu,
            kpuu,
            half_life_hours: hl,
            dosing_interval_hours: tau,
            cmax_total_nm: cmax,
            cmin_total_nm: cmin,
            dar,
            payload_free_ic50_nm: act,
            biochemical_ic50_nm: bio,
            hill_n: h,
            free_noael_nm: nl,
            herg_ic50_nm: hg,
        } => {
            if dar <= Z {
                return Err("ADC DAR must be > 0".into());
            }
            np(
                "adc",
                (fu, kpuu),
                (hl, tau),
                (cmax * dar, cmin * dar),
                (bio, act, h),
                (nl, hg, None),
                cmin,
            )
        }
        Oligonucleotide {
            fu_plasma: fu,
            kpuu,
            tissue_half_life_days: days,
            hepatic_uptake_ratio: hur,
            dosing_interval_hours: tau,
            cmax_total_nm: cmax,
            cmin_total_nm: cmin,
            biochemical_ic50_nm: bio,
            cellular_ic50_nm: act,
            hill_n: h,
            free_noael_nm: nl,
        } => {
            if hur <= Z {
                return Err("hepatic_uptake_ratio must be > 0".into());
            }
            np(
                "oligonucleotide",
                (fu, kpuu * hur),
                (days * dec!(24), tau),
                (cmax, cmin),
                (bio, act, h),
                (nl, None, None),
                cmin,
            )
        }
    };
    for (bad, msg) in [
        (
            p.fu <= Z || p.fu > Decimal::ONE,
            "fu_plasma must be in (0, 1]",
        ),
        (p.comp <= Z, "kpuu must be > 0"),
        (p.hl <= Z, "half-life must be > 0"),
        (p.tau <= Z, "dosing_interval_hours must be > 0"),
        (
            p.cmax <= Z || p.cmin <= Z,
            "cmax_total_nm and cmin_total_nm must be > 0",
        ),
        (p.cmax < p.cmin, "cmax_total_nm must be >= cmin_total_nm"),
        (p.bio <= Z || p.act <= Z, "IC50 values must be > 0"),
        (p.hill <= Z, "hill_n must be > 0"),
    ] {
        if bad {
            return Err(msg.into());
        }
    }
    Ok(p)
}

/// Deterministic 1-compartment steady-state unbound PK/PD & modality window simulator.
pub fn simulate_modality_pk_pd(spec: &ModalityPkPdSpec) -> Result<PkPdSimulationResult, String> {
    let p = normalize_spec(spec)?;
    let (hl_f, tau_f) = (p.hl.to_f64().unwrap_or(1.0), p.tau.to_f64().unwrap_or(24.0));
    let ke_f = std::f64::consts::LN_2 / hl_f;
    let accum = to_dec(1.0 / (1.0 - (-ke_f * tau_f).exp()).max(1e-9), 2);
    let (cmax_upl, cmin_upl) = ((p.cmax * p.fu).round_dp(4), (p.cmin * p.fu).round_dp(4));
    let (cmax_ucp, cmin_ucp) = (
        (cmax_upl * p.comp).round_dp(4),
        (cmin_upl * p.comp).round_dp(4),
    );
    let (ro_pk, ro_tr) = (
        hill_receptor_occupancy_pct(cmax_ucp, p.act, p.hill),
        hill_receptor_occupancy_pct(cmin_ucp, p.act, p.hill),
    );
    let ti = |opt: Option<Decimal>| {
        opt.filter(|v| *v > Z && cmax_upl > Z)
            .map(|v| (v / cmax_upl).round_dp(2))
    };
    let (ti_noael, ti_herg) = (ti(p.noael), ti(p.herg));
    let ti_min = [ti_noael, ti_herg].into_iter().flatten().min();

    let (cmax_f, cmin_f) = (
        p.cmax.to_f64().unwrap_or(1.0),
        p.cmin.to_f64().unwrap_or(1.0),
    );
    let k_obs = if cmax_f > cmin_f {
        (cmax_f / cmin_f).ln() / tau_f
    } else {
        0.0
    };
    let curve = (0..24)
        .map(|i| {
            let (fr, tf) = (i as f64 / 23.0, (i as f64 / 23.0) * tau_f);
            let tot = if i == 0 {
                p.cmax.round_dp(4)
            } else if i == 23 {
                p.cmin.round_dp(4)
            } else {
                to_dec(cmax_f * (-k_obs * tf).exp(), 4)
            };
            let (upl, ucp) = ((tot * p.fu).round_dp(4), (tot * p.fu * p.comp).round_dp(4));
            PkPdCurvePoint {
                step_index: i as u8,
                time_hours: to_dec(tf, 2),
                phase_fraction: to_dec(fr, 4),
                total_conc_nm: tot,
                unbound_plasma_nm: upl,
                unbound_compartment_nm: ucp,
                receptor_occupancy_pct: hill_receptor_occupancy_pct(ucp, p.act, p.hill),
            }
        })
        .collect();

    let mut alerts = Vec::new();
    let mut push = |code: &str, title: &str, severity, message: String| {
        alerts.push(PkPdWindowAlert {
            code: code.into(),
            title: title.into(),
            severity,
            message,
        })
    };
    let mirage = p.cmin >= p.bio && (cmin_ucp < p.act || ro_tr < dec!(50.00));
    if mirage {
        let (cm2, bi2, uc2, ac2) = (
            p.cmin.round_dp(2),
            p.bio.round_dp(2),
            cmin_ucp.round_dp(2),
            p.act.round_dp(2),
        );
        push(
            "ppb_compartment_mirage",
            "PPB/Compartment Mirage",
            Critical,
            format!(
                "Total trough ({cm2} nM) exceeds biochemical IC50 ({bi2} nM), but free compartment trough ({uc2} nM) falls short of cellular potency ({ac2} nM; RO_trough {ro_tr}%)."
            ),
        );
    }
    if let Some(th) = p.tmdd.filter(|&v| v > Z && p.raw_cmin < v) {
        let (rc2, th2) = (p.raw_cmin.round_dp(2), th.round_dp(2));
        push(
            "tmdd_nonlinear_sink",
            "TMDD Nonlinear Sink Risk",
            Warning,
            format!(
                "mAb trough ({rc2} nM) drops below TMDD saturation threshold ({th2} nM), risking rapid target-mediated clearance."
            ),
        );
    }
    if let Some(t) = ti_noael.filter(|&v| v < dec!(3.00)) {
        push(
            "narrow_free_noael_ti",
            "Narrow Free NOAEL Margin",
            pick(t < dec!(1.00), Critical, Warning),
            format!("Free NOAEL therapeutic index is {t}x (free Cmax {cmax_upl} nM)."),
        );
    }
    if let Some(t) = ti_herg.filter(|&v| v < dec!(30.00)) {
        push(
            "herg_liability",
            "hERG Safety Margin Alert",
            pick(t < dec!(10.00), Critical, Warning),
            format!("Free hERG therapeutic index is {t}x (< 30x Redfern safety threshold)."),
        );
    }
    let coverage_tier = if ro_tr >= dec!(75.00) {
        Robust
    } else if ro_tr >= dec!(50.00) {
        Marginal
    } else {
        SubTherapeutic
    };
    Ok(PkPdSimulationResult {
        modality: p.mod_k.into(),
        effective_half_life_hours: p.hl.round_dp(2),
        dosing_interval_hours: p.tau.round_dp(2),
        elimination_rate_ke_per_hour: to_dec(ke_f, 6),
        accumulation_ratio: accum,
        cmax_unbound_plasma_nm: cmax_upl,
        cmin_unbound_plasma_nm: cmin_upl,
        cmax_unbound_compartment_nm: cmax_ucp,
        cmin_unbound_compartment_nm: cmin_ucp,
        ro_peak_pct: ro_pk,
        ro_trough_pct: ro_tr,
        cmin_u_over_cellular_ic50: (cmin_ucp / p.act).round_dp(2),
        biochemical_to_cellular_shift: (p.act / p.bio).round_dp(2),
        ti_free_noael: ti_noael,
        ti_free_herg: ti_herg,
        ti_free_min: ti_min,
        ppb_compartment_mirage: mirage,
        coverage_tier,
        alerts,
        curve,
    })
}

fn lin_des(v: Decimal, hi: Decimal, z: Decimal) -> Decimal {
    if v <= hi {
        Decimal::ONE
    } else if v >= z {
        Z
    } else {
        (z - v) / (z - hi)
    }
}

/// Deterministic CNS MPO (0.00–6.00) and BBB permeability heuristic from PubChem properties.
pub fn compute_cns_mpo_and_bbb(
    mw_da: Option<Decimal>,
    xlogp: Option<Decimal>,
    tpsa: Option<Decimal>,
    hbd: Option<u32>,
    hba: Option<u32>,
) -> (Option<Decimal>, CnsPermeabilityTier, Decimal) {
    let mut vals: Vec<Decimal> = Vec::new();
    if let Some(mw) = mw_da {
        vals.push(lin_des(mw, dec!(360), dec!(500)));
    }
    if let Some(lp) = xlogp {
        vals.push(lin_des(lp, dec!(3.0), dec!(5.0)));
    }
    if let Some(t) = tpsa {
        vals.push(if t >= dec!(40) && t <= dec!(90) {
            Decimal::ONE
        } else if t <= dec!(20) || t >= dec!(120) {
            Z
        } else if t < dec!(40) {
            (t - dec!(20)) / dec!(20)
        } else {
            (dec!(120) - t) / dec!(30)
        });
    }
    if let Some(d) = hbd {
        vals.push(lin_des(Decimal::from(d), dec!(0.5), dec!(3.5)));
    }
    if let Some(a) = hba {
        vals.push(lin_des(Decimal::from(a), dec!(4), dec!(10)));
    }
    if vals.is_empty() {
        return (None, Low, dec!(0.03));
    }
    let sc =
        ((vals.iter().copied().sum::<Decimal>() / Decimal::from(vals.len())) * dec!(6)).round_dp(2);
    let (tier, kp) = if sc >= dec!(4.00) {
        (High, dec!(0.50))
    } else if sc >= dec!(2.50) {
        (Moderate, dec!(0.15))
    } else {
        (Low, dec!(0.03))
    };
    (Some(sc), tier, kp)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::ids::DrugProgramId;

    fn bp() -> ProgramPkPdProfile {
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
            coverage_tier: Incomplete,
            updated_at: Utc::now(),
        }
    }

    fn sm(
        fk: (Decimal, Decimal),
        ht: (Decimal, Decimal),
        cc: (Decimal, Decimal),
        ba: (Decimal, Decimal),
        safe: (Option<Decimal>, Option<Decimal>),
    ) -> ModalityPkPdSpec {
        SmallMolecule {
            fu_plasma: fk.0,
            kpuu: fk.1,
            half_life_hours: ht.0,
            dosing_interval_hours: ht.1,
            cmax_total_nm: cc.0,
            cmin_total_nm: cc.1,
            biochemical_ic50_nm: ba.0,
            cellular_ic50_nm: ba.1,
            hill_n: dec!(1.0),
            free_noael_nm: safe.0,
            herg_ic50_nm: safe.1,
        }
    }

    #[test]
    fn pk_pd_unbound_coverage_exact_decimal_math() {
        let rb = compute_pk_pd_coverage(&bp());
        assert!(
            (
                rb.cmin_unbound_nm,
                rb.cmin_u_over_ic50,
                rb.cmin_u_over_ic90,
                rb.peak_trough_ratio,
                rb.coverage_tier
            ) == (
                Some(dec!(100.00)),
                Some(dec!(10.00)),
                Some(dec!(2.00)),
                Some(dec!(4.00)),
                Robust
            )
        );
        assert_eq!(
            compute_pk_pd_coverage(&ProgramPkPdProfile {
                ic90_nm: Some(dec!(133.3333)),
                ..bp()
            })
            .coverage_tier,
            Marginal
        );
        let sub = compute_pk_pd_coverage(&ProgramPkPdProfile {
            ic90_nm: Some(dec!(400)),
            ..bp()
        });
        assert!((sub.cmin_u_over_ic90, sub.coverage_tier) == (Some(dec!(0.25)), SubTherapeutic));
        let inc = compute_pk_pd_coverage(&ProgramPkPdProfile {
            mw_da: None,
            ..bp()
        });
        assert!(inc.coverage_tier == Incomplete && inc.cmin_unbound_nm.is_none());
    }

    #[test]
    fn modality_cmc_checklists_sum_to_100_and_score_correctly() {
        use DrugModality::*;
        for m in [GeneTherapy, CellTherapy, Adc, Aso, Antibody, SmallMolecule] {
            let items = default_cmc_checklist_for_modality(m);
            assert!(
                items.iter().map(|i| u16::from(i.weight_pct)).sum::<u16>() == 100
                    && score_cmc_checklist(&items) == (None, "incomplete".into())
            );
        }
        let mut adc = default_cmc_checklist_for_modality(DrugModality::Adc);
        for (i, st) in [Pass, Pass, InProgress, NotApplicable]
            .into_iter()
            .enumerate()
        {
            adc[i].status = st;
        }
        assert_eq!(
            score_cmc_checklist(&adc),
            (Some(dec!(84.4)), "ready".into())
        );
        adc[0].status = Risk;
        assert_eq!(score_cmc_checklist(&adc).1, "at_risk");
    }

    #[test]
    fn small_molecule_robust_window_and_monotonic_curve() {
        let r = simulate_modality_pk_pd(&sm(
            (dec!(0.20), dec!(0.50)),
            (dec!(12), dec!(24)),
            (dec!(2000), dec!(500)),
            (dec!(5), dec!(10)),
            (Some(dec!(2000)), Some(dec!(20000))),
        ))
        .unwrap();
        assert!((r.modality.as_str(), r.curve.len()) == ("small_molecule", 24));
        assert!(
            (
                r.cmax_unbound_plasma_nm,
                r.cmin_unbound_plasma_nm,
                r.cmax_unbound_compartment_nm,
                r.cmin_unbound_compartment_nm
            ) == (
                dec!(400.0000),
                dec!(100.0000),
                dec!(200.0000),
                dec!(50.0000)
            )
        );
        assert!(
            (
                r.cmin_u_over_cellular_ic50,
                r.biochemical_to_cellular_shift,
                r.ti_free_noael,
                r.ti_free_herg,
                r.ti_free_min
            ) == (
                dec!(5.00),
                dec!(2.00),
                Some(dec!(5.00)),
                Some(dec!(50.00)),
                Some(dec!(5.00))
            )
        );
        assert!(!r.ppb_compartment_mirage && r.coverage_tier == Robust && r.alerts.is_empty());
        assert!(
            (
                r.curve[0].total_conc_nm,
                r.curve[23].total_conc_nm,
                r.curve[0].receptor_occupancy_pct,
                r.curve[23].receptor_occupancy_pct
            ) == (
                dec!(2000.0000),
                dec!(500.0000),
                r.ro_peak_pct,
                r.ro_trough_pct
            )
        );
        assert!(
            r.curve
                .windows(2)
                .all(|w| w[0].total_conc_nm >= w[1].total_conc_nm
                    && w[0].receptor_occupancy_pct >= w[1].receptor_occupancy_pct)
        );
    }

    #[test]
    fn ppb_compartment_mirage_triggers_when_total_looks_active_but_free_fails() {
        let r = simulate_modality_pk_pd(&sm(
            (dec!(0.01), dec!(0.10)),
            (dec!(8), dec!(24)),
            (dec!(2000), dec!(500)),
            (dec!(5), dec!(20)),
            (Some(dec!(40)), Some(dec!(150))),
        ))
        .unwrap();
        assert!(
            r.ppb_compartment_mirage
                && r.coverage_tier == SubTherapeutic
                && r.ro_trough_pct < dec!(50.00)
        );
        assert!(r.alerts.iter().any(|a| a.code == "ppb_compartment_mirage"
            && a.title == "PPB/Compartment Mirage"
            && a.severity == Critical));
        assert!(
            r.alerts.iter().any(|a| a.code == "narrow_free_noael_ti")
                && r.alerts
                    .iter()
                    .any(|a| a.code == "herg_liability" && a.severity == Critical)
        );
    }

    #[test]
    fn monoclonal_antibody_fcrn_and_tmdd_sink_alert() {
        let r = simulate_modality_pk_pd(&MonoclonalAntibody {
            fu_plasma: dec!(1.0),
            kpuu: dec!(0.20),
            fcrn_half_life_days: dec!(21),
            dosing_interval_hours: dec!(504),
            cmax_total_nm: dec!(800),
            cmin_total_nm: dec!(150),
            tmdd_threshold_nm: Some(dec!(200)),
            biochemical_ic50_nm: dec!(2),
            cellular_ic50_nm: dec!(5),
            hill_n: dec!(1.2),
            free_noael_nm: Some(dec!(5000)),
        })
        .unwrap();
        assert!(
            (
                r.modality.as_str(),
                r.effective_half_life_hours,
                r.cmin_unbound_compartment_nm,
                r.coverage_tier
            ) == ("monoclonal_antibody", dec!(504.00), dec!(30.0000), Robust)
        );
        assert!(
            !r.ppb_compartment_mirage && r.alerts.iter().any(|a| a.code == "tmdd_nonlinear_sink")
        );
    }

    #[test]
    fn adc_scales_payload_exposure_by_dar() {
        let r = simulate_modality_pk_pd(&Adc {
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
        })
        .unwrap();
        assert!(
            (
                r.modality.as_str(),
                r.cmax_unbound_plasma_nm,
                r.cmin_unbound_compartment_nm,
                r.cmin_u_over_cellular_ic50,
                r.coverage_tier
            ) == ("adc", dec!(200.0000), dec!(10.0000), dec!(5.00), Robust)
                && !r.ppb_compartment_mirage
        );
    }

    #[test]
    fn oligonucleotide_tissue_half_life_and_hepatic_uptake() {
        let r = simulate_modality_pk_pd(&Oligonucleotide {
            fu_plasma: dec!(0.10),
            kpuu: dec!(1.0),
            tissue_half_life_days: dec!(45),
            hepatic_uptake_ratio: dec!(15),
            dosing_interval_hours: dec!(2160),
            cmax_total_nm: dec!(200),
            cmin_total_nm: dec!(20),
            biochemical_ic50_nm: dec!(2),
            cellular_ic50_nm: dec!(5),
            hill_n: dec!(1.0),
            free_noael_nm: Some(dec!(400)),
        })
        .unwrap();
        assert!(
            (
                r.modality.as_str(),
                r.effective_half_life_hours,
                r.cmin_unbound_compartment_nm,
                r.cmin_u_over_cellular_ic50,
                r.coverage_tier
            ) == (
                "oligonucleotide",
                dec!(1080.00),
                dec!(30.0000),
                dec!(6.00),
                Robust
            ) && !r.ppb_compartment_mirage
        );
    }

    #[test]
    fn simulator_rejects_invalid_inputs() {
        assert!(
            simulate_modality_pk_pd(&sm(
                (dec!(1.5), dec!(1.0)),
                (dec!(12), dec!(24)),
                (dec!(100), dec!(50)),
                (dec!(5), dec!(10)),
                (None, None)
            ))
            .is_err()
        );
        assert!(
            simulate_modality_pk_pd(&sm(
                (dec!(0.1), dec!(1.0)),
                (dec!(12), dec!(24)),
                (dec!(20), dec!(50)),
                (dec!(5), dec!(10)),
                (None, None)
            ))
            .is_err()
        );
    }

    #[test]
    fn cns_mpo_and_bbb_heuristic_tiers() {
        let (shi, thi, khi) = compute_cns_mpo_and_bbb(
            Some(dec!(340)),
            Some(dec!(2.5)),
            Some(dec!(65)),
            Some(1),
            Some(4),
        );
        assert!(shi.unwrap() >= dec!(5.00) && thi == High && khi == dec!(0.50));
        assert_eq!(
            compute_cns_mpo_and_bbb(
                Some(dec!(620)),
                Some(dec!(5.5)),
                Some(dec!(145)),
                Some(5),
                Some(11)
            ),
            (Some(dec!(0.00)), Low, dec!(0.03))
        );
    }
}
