use chrono::NaiveDate;
use rust_decimal::{Decimal, dec};

use crate::domain::commercial_ip::{
    ExpeditedDesignation::{self, *},
    FdaDivisionPrecedent,
    FdaReviewDivision::{self, *},
    RegulatoryCompressionInput, RegulatoryCompressionReport,
};
use crate::engine::math::{has_pipe, pick};

pub const DEFAULT_PRV_VALUE_USD: Decimal = dec!(100_000_000);
pub const PRV_EV_FLOOR_THRESHOLD: Decimal = dec!(0.70);
pub const RPDD_DESIGNATION_SUNSET_YEAR: i32 = 2024;
pub const RPDD_DESIGNATION_SUNSET_MONTH: u32 = 12;
pub const RPDD_DESIGNATION_SUNSET_DAY: u32 = 20;
pub const RPDD_APPROVAL_SUNSET_YEAR: i32 = 2026;
pub const RPDD_APPROVAL_SUNSET_MONTH: u32 = 9;
pub const RPDD_APPROVAL_SUNSET_DAY: u32 = 30;

type PrecRow = (
    &'static str,
    &'static str,
    FdaReviewDivision,
    i32,
    bool,
    u32,
    &'static str,
    &'static [ExpeditedDesignation],
    &'static str,
);

/// Returns the seeded table of canonical FDA Division Accelerated Approval precedents.
pub fn fda_division_precedents() -> Vec<FdaDivisionPrecedent> {
    const ROWS: &[PrecRow] = &[
        (
            "Retevmo (selpercatinib)",
            "RET-altered NSCLC / thyroid cancer",
            Oncology,
            2020,
            true,
            105,
            "ORR and DoR (BICR)",
            &[Btd, Orphan],
            "LIBRETTO-001 Phase 1/2 single-arm registrational cohort",
        ),
        (
            "Lumakras (sotorasib)",
            "KRAS G12C-mutated NSCLC",
            Oncology,
            2021,
            true,
            124,
            "ORR and DoR (BICR)",
            &[Btd, Orphan, FastTrack],
            "CodeBreaK 100 Phase 1/2 single-arm expansion",
        ),
        (
            "Krazati (adagrasib)",
            "KRAS G12C-mutated NSCLC",
            Oncology,
            2022,
            true,
            112,
            "ORR and DoR",
            &[Btd, Orphan],
            "KRYSTAL-1 Phase 1/2 single-arm cohort",
        ),
        (
            "Keytruda (pembrolizumab MSI-H)",
            "Tissue-agnostic MSI-H/dMMR solid tumors",
            Oncology,
            2017,
            true,
            149,
            "ORR and DoR",
            &[Btd],
            "Pooled single-arm Phase 1/2 cohorts",
        ),
        (
            "Blincyto (blinatumomab)",
            "Relapsed/refractory B-cell ALL",
            Oncology,
            2014,
            true,
            185,
            "CR/CRh and MRD negativity",
            &[Btd, Orphan],
            "Single-arm Phase 2 registrational study",
        ),
        (
            "Elevidys (delandistrogene moxeparvovec)",
            "Duchenne muscular dystrophy (DMD)",
            Neurology,
            2023,
            true,
            40,
            "Micro-dystrophin expression",
            &[Orphan, Rpdd, FastTrack],
            "Small-N biomarker AA with RPDD PRV award",
        ),
        (
            "Qalsody (tofersen)",
            "SOD1-ALS",
            Neurology,
            2023,
            false,
            108,
            "Plasma NfL (neurofilament light) reduction",
            &[Orphan, FastTrack],
            "FDA accepted plasma NfL as reasonably likely surrogate",
        ),
        (
            "Amondys 45 (casimersen)",
            "DMD exon 45 skipping",
            Neurology,
            2021,
            false,
            43,
            "Skeletal muscle dystrophin increase",
            &[Orphan, FastTrack],
            "Interim biomarker cohort from ESSENCE",
        ),
        (
            "Zolgensma (onasemnogene abeparvovec)",
            "Spinal muscular atrophy (SMA)",
            RareDisease,
            2019,
            true,
            21,
            "Event-free survival / motor milestone achievement",
            &[Btd, Orphan, Rpdd, FastTrack],
            "Single-arm STR1VE/START cohorts with RPDD PRV",
        ),
        (
            "Skysona (elivaldogene autotemcel)",
            "Cerebral adrenoleukodystrophy (CALD)",
            RareDisease,
            2022,
            true,
            32,
            "Major functional disability (MFD)-free survival",
            &[Btd, Orphan, Rpdd],
            "Single-arm Phase 2/3 gene therapy with RPDD PRV",
        ),
        (
            "Oxbryta (voxelotor)",
            "Sickle cell disease",
            RareDisease,
            2019,
            false,
            90,
            "Hemoglobin response (>1 g/dL increase)",
            &[Btd, Orphan, FastTrack],
            "Surrogate hemoglobin endpoint AA",
        ),
        (
            "Filspari (sparsentan)",
            "IgA nephropathy (IgAN)",
            CardioRenal,
            2023,
            false,
            281,
            "UPCR proteinuria reduction at 36 weeks",
            &[Orphan],
            "Interim UPCR surrogate cohort from PROTECT",
        ),
        (
            "Tarpeyo (budesonide delayed-release)",
            "IgA nephropathy (IgAN)",
            CardioRenal,
            2021,
            false,
            199,
            "UPCR proteinuria reduction at 9 months",
            &[Orphan],
            "NefIgArd Part A surrogate UPCR AA",
        ),
        (
            "Spevigo (spesolimab)",
            "Generalized pustular psoriasis (GPP) flares",
            Immunology,
            2022,
            false,
            53,
            "GPPGA pustulation subscore of 0",
            &[Btd, Orphan],
            "Small-N Effisayil 1 pivotal Phase 2",
        ),
        (
            "Rezdiffra (resmetirom)",
            "Noncirrhotic MASH with liver fibrosis",
            Immunology,
            2024,
            false,
            888,
            "MASH resolution / >=1 stage fibrosis improvement",
            &[Btd, FastTrack],
            "Histologic surrogate AA in MAESTRO-NASH",
        ),
        (
            "Pretomanid",
            "XDR / treatment-intolerant MDR tuberculosis",
            Infectious,
            2019,
            true,
            109,
            "Sputum culture conversion (6-month negative)",
            &[Orphan, FastTrack],
            "Single-arm Nix-TB registrational study",
        ),
        (
            "Rukobia (fostemsavir)",
            "Heavily treatment-experienced multidrug-resistant HIV-1",
            Infectious,
            2020,
            true,
            99,
            "HIV-1 RNA viral load reduction",
            &[Btd, FastTrack],
            "Non-randomized cohort in BRIGHTE",
        ),
    ];
    ROWS.iter()
        .map(|&(d, i, div, yr, sa, n, sr, ds, nt)| FdaDivisionPrecedent {
            drug_name: d.into(),
            indication: i.into(),
            division: div,
            approval_year: yr,
            single_arm: sa,
            enrollment_n: n,
            surrogate_endpoint: sr.into(),
            expedited_designations: ds.to_vec(),
            notes: nt.into(),
        })
        .collect()
}

/// Evaluates whether an early/mid-stage trial is a stealth-registrational AA candidate.
pub fn evaluate_regulatory_compression(
    inp: &RegulatoryCompressionInput,
) -> RegulatoryCompressionReport {
    let div_precs: Vec<_> = fda_division_precedents()
        .into_iter()
        .filter(|p| p.division == inp.division)
        .collect();
    let (mut score, mut rat, ds, ph) = (
        0i32,
        Vec::new(),
        inp.division.as_str(),
        inp.trial_phase.to_ascii_lowercase(),
    );
    if has_pipe(&ph, "1/2|1b/2|phase 2|phase ii|pivotal") {
        score += 15;
        rat.push(format!(
            "Trial phase '{}' matches historical AA registrational cohort format (+15).",
            inp.trial_phase
        ));
    } else if has_pipe(&ph, "phase 1|phase i") {
        score += 5;
    }

    let comp: Vec<_> = div_precs
        .iter()
        .filter(|p| !inp.single_arm || p.single_arm)
        .cloned()
        .collect();
    let pool = pick(comp.is_empty(), &div_precs, &comp);
    let mut matched: Vec<_> = pool
        .iter()
        .filter(|p| inp.enrollment_n >= p.enrollment_n * 75 / 100)
        .cloned()
        .collect();
    if let Some(mn) = pool.iter().map(|p| p.enrollment_n).min() {
        let en = inp.enrollment_n;
        if en >= mn {
            score += 30;
            rat.push(format!("Enrollment N={en} meets/exceeds {ds} division AA precedent floor (min N={mn}) (+30)."));
        } else if en * 100 >= mn * 75 {
            score += 15;
            rat.push(format!("Enrollment N={en} is within 75% of {ds} division AA precedent floor (min N={mn}) (+15)."));
        } else {
            rat.push(format!(
                "Enrollment N={en} is below {ds} division AA precedent floor (min N={mn})."
            ));
        }
    }

    if inp.single_arm && div_precs.iter().any(|p| p.single_arm) {
        score += 10;
        rat.push(format!(
            "Single-arm design aligns with prior {ds} division single-arm AA precedents (+10)."
        ));
    } else if !inp.single_arm {
        score += 5;
    }

    if let Some(ep) = inp
        .surrogate_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if matches_div_surr(inp.division, ep) {
            score += 25;
            rat.push(format!(
                "Surrogate endpoint '{ep}' matches FDA-accepted {ds} AA surrogate (+25)."
            ));
        } else {
            score += 10;
            rat.push(format!("Surrogate endpoint '{ep}' specified, though unverified against canonical {ds} AA surrogates (+10)."));
        }
    }

    let dp = inp
        .expedited_designations
        .iter()
        .map(|d| match d {
            Btd | Rmat => 15,
            Orphan => 10,
            Rpdd | FastTrack => 5,
        })
        .sum::<i32>()
        .min(25);
    if dp > 0 {
        score += dp;
        rat.push(format!(
            "Expedited FDA designations contribute +{dp} (capped at +25)."
        ));
    }
    if matched.is_empty() {
        matched = pool.iter().take(3).cloned().collect();
    }

    let prv_el = inp.expedited_designations.contains(&Rpdd);
    let (prv_v, prv_r, prv_fl, rpdd_w) = if prv_el {
        let pv = inp
            .prv_estimated_value_usd
            .filter(|&v| v > Decimal::ZERO)
            .unwrap_or(DEFAULT_PRV_VALUE_USD);
        let (ratio, flag) = match inp.enterprise_value_usd {
            Some(ev) if ev > Decimal::ZERO => {
                let r = (pv / ev).round_dp(4);
                let fl = r >= PRV_EV_FLOOR_THRESHOLD;
                if fl {
                    rat.push(format!(
                        "PRV floor triggered: estimated PRV (${pv}) / EV (${ev}) = {r} (>= 0.70)."
                    ));
                }
                (Some(r), fl)
            }
            Some(ev) => {
                rat.push(format!(
                    "PRV floor triggered: negative/zero EV (${ev}) with PRV-eligible RPDD program."
                ));
                (None, true)
            }
            None => (None, false),
        };
        let sunset = NaiveDate::from_ymd_opt(
            RPDD_APPROVAL_SUNSET_YEAR,
            RPDD_APPROVAL_SUNSET_MONTH,
            RPDD_APPROVAL_SUNSET_DAY,
        )
        .unwrap();
        let warn = if inp.rpdd_granted_before_sunset == Some(false) {
            "STATUTORY SUNSET BLOCK: FDA authority to grant new RPDD designations lapsed on 2024-12-20; PRV eligibility requires Congressional reauthorization.".into()
        } else if let Some(pa) = inp.projected_approval_date.filter(|p| *p > sunset) {
            format!(
                "STATUTORY SUNSET RISK: Projected approval ({pa}) exceeds the 2026-09-30 RPDD voucher-award sunset for grandfathered designations; PRV award depends on Congressional reauthorization."
            )
        } else {
            "RPDD statutory sunset notice: Grandfathered RPDD programs (designated on or before 2024-12-20) must receive NDA/BLA approval on or before 2026-09-30 to receive a PRV unless Congress reauthorizes the program.".into()
        };
        (Some(pv), ratio, flag, Some(warn))
    } else {
        (None, None, false, None)
    };

    RegulatoryCompressionReport {
        stealth_registrational_score: score.clamp(0, 100) as u8,
        matched_precedents: matched,
        prv_eligible: prv_el,
        prv_estimated_value_usd: prv_v,
        prv_to_ev_ratio: prv_r,
        prv_floor_flag: prv_fl,
        rpdd_sunset_warning: rpdd_w,
        rationale: rat,
    }
}

fn matches_div_surr(div: FdaReviewDivision, ep: &str) -> bool {
    let pats = match div {
        Oncology => {
            "orr|objective response|dor|duration of response|cr|complete response|mrd|pcr|pathologic complete"
        }
        Neurology => "nfl|neurofilament|dystrophin|micro-dystrophin|amyloid|tau",
        RareDisease => {
            "hemoglobin|transfusion|growth velocity|mfd|motor milestone|substrate|gag|biomarker"
        }
        CardioRenal => "upcr|proteinuria|egfr|ttr|transthyretin|ldl|blood pressure",
        Immunology => "mash|nash|fibrosis|gppga|pustulation|mg-adl|endoscopic",
        Infectious => "viral load|hiv-1 rna|sputum|culture conversion|microbiological|svr",
    };
    has_pipe(&ep.to_ascii_lowercase(), pats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_fixtures::ymd;

    #[allow(clippy::too_many_arguments)]
    fn rci(
        div: FdaReviewDivision,
        ph: &str,
        n: u32,
        sur: &str,
        ds: Vec<ExpeditedDesignation>,
        ev: i64,
        pa: Option<NaiveDate>,
        pre: Option<bool>,
    ) -> RegulatoryCompressionInput {
        RegulatoryCompressionInput {
            division: div,
            trial_phase: ph.into(),
            single_arm: true,
            enrollment_n: n,
            surrogate_endpoint: Some(sur.into()),
            expedited_designations: ds,
            enterprise_value_usd: Some(Decimal::from(ev)),
            prv_estimated_value_usd: None,
            projected_approval_date: pa,
            rpdd_granted_before_sunset: pre,
        }
    }

    #[test]
    fn seeded_precedents_cover_all_six_fda_divisions() {
        let p = fda_division_precedents();
        for d in [
            Oncology,
            Neurology,
            RareDisease,
            CardioRenal,
            Immunology,
            Infectious,
        ] {
            assert!(p.iter().any(|x| x.division == d));
        }
    }

    #[test]
    fn stealth_registrational_oncology_phase_1_2_scores_high() {
        let r = evaluate_regulatory_compression(&rci(
            Oncology,
            "Phase 1/2",
            120,
            "ORR and DoR by BICR",
            vec![Btd, Orphan],
            400_000_000,
            None,
            None,
        ));
        assert!(
            r.stealth_registrational_score >= 90
                && !r.matched_precedents.is_empty()
                && !r.prv_eligible
                && !r.prv_floor_flag
                && r.rpdd_sunset_warning.is_none()
        );
    }

    #[test]
    fn prv_floor_flags_at_or_above_70_percent_and_surfaces_sunset_warning() {
        let r = evaluate_regulatory_compression(&rci(
            RareDisease,
            "Phase 1/2",
            30,
            "Motor milestone achievement",
            vec![Btd, Orphan, Rpdd],
            120_000_000,
            Some(ymd(2027, 4, 15)),
            Some(true),
        ));
        let w = r.rpdd_sunset_warning.unwrap();
        assert!(
            (
                r.prv_eligible,
                r.prv_estimated_value_usd,
                r.prv_to_ev_ratio,
                r.prv_floor_flag
            ) == (true, Some(dec!(100_000_000)), Some(dec!(0.8333)), true)
        );
        assert!(w.contains("2026-09-30") && w.contains("STATUTORY SUNSET RISK"));
    }

    #[test]
    fn rpdd_granted_after_sunset_surfaces_block_warning() {
        let r = evaluate_regulatory_compression(&rci(
            Neurology,
            "Phase 2",
            45,
            "Micro-dystrophin expression",
            vec![Rpdd],
            250_000_000,
            Some(ymd(2026, 6, 1)),
            Some(false),
        ));
        let w = r.rpdd_sunset_warning.unwrap();
        assert!(
            (r.prv_eligible, r.prv_floor_flag, r.prv_to_ev_ratio)
                == (true, false, Some(dec!(0.4000)))
        );
        assert!(w.contains("STATUTORY SUNSET BLOCK") && w.contains("2024-12-20"));
    }
}
