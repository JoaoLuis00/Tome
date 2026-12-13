//! FDA Regulatory Compression, Stealth-Registrational Trial Forensics, and
//! Rare Pediatric Disease Priority Review Voucher (PRV) Floor Engine.
//!
//! Pure, stateless, zero-I/O business logic.

use chrono::NaiveDate;
use rust_decimal::{Decimal, dec};

use crate::domain::commercial_ip::{
    ExpeditedDesignation, FdaDivisionPrecedent, FdaReviewDivision, RegulatoryCompressionInput,
    RegulatoryCompressionReport,
};

/// Historical median Priority Review Voucher (PRV) secondary-market transfer price ($100M).
pub const DEFAULT_PRV_VALUE_USD: Decimal = dec!(100_000_000);

/// PRV / Enterprise Value threshold at or above which the PRV acts as a hard valuation floor.
pub const PRV_EV_FLOOR_THRESHOLD: Decimal = dec!(0.70);

/// Statutory authorization lapse date for new FDA Rare Pediatric Disease Designations (RPDD).
pub const RPDD_DESIGNATION_SUNSET_YEAR: i32 = 2024;
pub const RPDD_DESIGNATION_SUNSET_MONTH: u32 = 12;
pub const RPDD_DESIGNATION_SUNSET_DAY: u32 = 20;

/// Statutory sunset date for awarding a PRV to previously designated RPDD applications
/// absent Congressional reauthorization (September 30, 2026).
pub const RPDD_APPROVAL_SUNSET_YEAR: i32 = 2026;
pub const RPDD_APPROVAL_SUNSET_MONTH: u32 = 9;
pub const RPDD_APPROVAL_SUNSET_DAY: u32 = 30;

/// Returns the seeded, curated table of canonical FDA Division Accelerated Approval precedents.
pub fn fda_division_precedents() -> Vec<FdaDivisionPrecedent> {
    vec![
        // ---- Oncology (CDER OOD / CBER OTP) ----
        FdaDivisionPrecedent {
            drug_name: "Retevmo (selpercatinib)".into(),
            indication: "RET-altered NSCLC / thyroid cancer".into(),
            division: FdaReviewDivision::Oncology,
            approval_year: 2020,
            single_arm: true,
            enrollment_n: 105,
            surrogate_endpoint: "ORR and DoR (BICR)".into(),
            expedited_designations: vec![ExpeditedDesignation::Btd, ExpeditedDesignation::Orphan],
            notes: "LIBRETTO-001 Phase 1/2 single-arm registrational cohort".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Lumakras (sotorasib)".into(),
            indication: "KRAS G12C-mutated NSCLC".into(),
            division: FdaReviewDivision::Oncology,
            approval_year: 2021,
            single_arm: true,
            enrollment_n: 124,
            surrogate_endpoint: "ORR and DoR (BICR)".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Btd,
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "CodeBreaK 100 Phase 1/2 single-arm expansion".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Krazati (adagrasib)".into(),
            indication: "KRAS G12C-mutated NSCLC".into(),
            division: FdaReviewDivision::Oncology,
            approval_year: 2022,
            single_arm: true,
            enrollment_n: 112,
            surrogate_endpoint: "ORR and DoR".into(),
            expedited_designations: vec![ExpeditedDesignation::Btd, ExpeditedDesignation::Orphan],
            notes: "KRYSTAL-1 Phase 1/2 single-arm cohort".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Keytruda (pembrolizumab MSI-H)".into(),
            indication: "Tissue-agnostic MSI-H/dMMR solid tumors".into(),
            division: FdaReviewDivision::Oncology,
            approval_year: 2017,
            single_arm: true,
            enrollment_n: 149,
            surrogate_endpoint: "ORR and DoR".into(),
            expedited_designations: vec![ExpeditedDesignation::Btd],
            notes: "Pooled single-arm Phase 1/2 cohorts".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Blincyto (blinatumomab)".into(),
            indication: "Relapsed/refractory B-cell ALL".into(),
            division: FdaReviewDivision::Oncology,
            approval_year: 2014,
            single_arm: true,
            enrollment_n: 185,
            surrogate_endpoint: "CR/CRh and MRD negativity".into(),
            expedited_designations: vec![ExpeditedDesignation::Btd, ExpeditedDesignation::Orphan],
            notes: "Single-arm Phase 2 registrational study".into(),
        },
        // ---- Neurology (CDER DN1/DN2 / CBER) ----
        FdaDivisionPrecedent {
            drug_name: "Elevidys (delandistrogene moxeparvovec)".into(),
            indication: "Duchenne muscular dystrophy (DMD)".into(),
            division: FdaReviewDivision::Neurology,
            approval_year: 2023,
            single_arm: true,
            enrollment_n: 40,
            surrogate_endpoint: "Micro-dystrophin expression".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::Rpdd,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "Small-N biomarker AA with RPDD PRV award".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Qalsody (tofersen)".into(),
            indication: "SOD1-ALS".into(),
            division: FdaReviewDivision::Neurology,
            approval_year: 2023,
            single_arm: false,
            enrollment_n: 108,
            surrogate_endpoint: "Plasma NfL (neurofilament light) reduction".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "FDA accepted plasma NfL as reasonably likely surrogate".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Amondys 45 (casimersen)".into(),
            indication: "DMD exon 45 skipping".into(),
            division: FdaReviewDivision::Neurology,
            approval_year: 2021,
            single_arm: false,
            enrollment_n: 43,
            surrogate_endpoint: "Skeletal muscle dystrophin increase".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "Interim biomarker cohort from ESSENCE".into(),
        },
        // ---- Rare Disease (CDER DRD / CBER OTP) ----
        FdaDivisionPrecedent {
            drug_name: "Zolgensma (onasemnogene abeparvovec)".into(),
            indication: "Spinal muscular atrophy (SMA)".into(),
            division: FdaReviewDivision::RareDisease,
            approval_year: 2019,
            single_arm: true,
            enrollment_n: 21,
            surrogate_endpoint: "Event-free survival / motor milestone achievement".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Btd,
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::Rpdd,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "Single-arm STR1VE/START cohorts with RPDD PRV".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Skysona (elivaldogene autotemcel)".into(),
            indication: "Cerebral adrenoleukodystrophy (CALD)".into(),
            division: FdaReviewDivision::RareDisease,
            approval_year: 2022,
            single_arm: true,
            enrollment_n: 32,
            surrogate_endpoint: "Major functional disability (MFD)-free survival".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Btd,
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::Rpdd,
            ],
            notes: "Single-arm Phase 2/3 gene therapy with RPDD PRV".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Oxbryta (voxelotor)".into(),
            indication: "Sickle cell disease".into(),
            division: FdaReviewDivision::RareDisease,
            approval_year: 2019,
            single_arm: false,
            enrollment_n: 90,
            surrogate_endpoint: "Hemoglobin response (>1 g/dL increase)".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Btd,
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "Surrogate hemoglobin endpoint AA".into(),
        },
        // ---- Cardio-Renal (CDER DCN / DCard) ----
        FdaDivisionPrecedent {
            drug_name: "Filspari (sparsentan)".into(),
            indication: "IgA nephropathy (IgAN)".into(),
            division: FdaReviewDivision::CardioRenal,
            approval_year: 2023,
            single_arm: false,
            enrollment_n: 281,
            surrogate_endpoint: "UPCR proteinuria reduction at 36 weeks".into(),
            expedited_designations: vec![ExpeditedDesignation::Orphan],
            notes: "Interim UPCR surrogate cohort from PROTECT".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Tarpeyo (budesonide delayed-release)".into(),
            indication: "IgA nephropathy (IgAN)".into(),
            division: FdaReviewDivision::CardioRenal,
            approval_year: 2021,
            single_arm: false,
            enrollment_n: 199,
            surrogate_endpoint: "UPCR proteinuria reduction at 9 months".into(),
            expedited_designations: vec![ExpeditedDesignation::Orphan],
            notes: "NefIgArd Part A surrogate UPCR AA".into(),
        },
        // ---- Immunology & Inflammation (CDER DDI / DII / Hepatology) ----
        FdaDivisionPrecedent {
            drug_name: "Spevigo (spesolimab)".into(),
            indication: "Generalized pustular psoriasis (GPP) flares".into(),
            division: FdaReviewDivision::Immunology,
            approval_year: 2022,
            single_arm: false,
            enrollment_n: 53,
            surrogate_endpoint: "GPPGA pustulation subscore of 0".into(),
            expedited_designations: vec![ExpeditedDesignation::Btd, ExpeditedDesignation::Orphan],
            notes: "Small-N Effisayil 1 pivotal Phase 2".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Rezdiffra (resmetirom)".into(),
            indication: "Noncirrhotic MASH with liver fibrosis".into(),
            division: FdaReviewDivision::Immunology,
            approval_year: 2024,
            single_arm: false,
            enrollment_n: 888,
            surrogate_endpoint: "MASH resolution / >=1 stage fibrosis improvement".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Btd,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "Histologic surrogate AA in MAESTRO-NASH".into(),
        },
        // ---- Infectious Disease (CDER DAI / DAV) ----
        FdaDivisionPrecedent {
            drug_name: "Pretomanid".into(),
            indication: "XDR / treatment-intolerant MDR tuberculosis".into(),
            division: FdaReviewDivision::Infectious,
            approval_year: 2019,
            single_arm: true,
            enrollment_n: 109,
            surrogate_endpoint: "Sputum culture conversion (6-month negative)".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "Single-arm Nix-TB registrational study".into(),
        },
        FdaDivisionPrecedent {
            drug_name: "Rukobia (fostemsavir)".into(),
            indication: "Heavily treatment-experienced multidrug-resistant HIV-1".into(),
            division: FdaReviewDivision::Infectious,
            approval_year: 2020,
            single_arm: true,
            enrollment_n: 99,
            surrogate_endpoint: "HIV-1 RNA viral load reduction".into(),
            expedited_designations: vec![
                ExpeditedDesignation::Btd,
                ExpeditedDesignation::FastTrack,
            ],
            notes: "Non-randomized cohort in BRIGHTE".into(),
        },
    ]
}

/// Evaluates whether an early/mid-stage trial is a stealth-registrational Accelerated Approval
/// candidate against FDA division precedents, computes PRV / EV floor ratios, and surfaces
/// statutory RPDD sunset warnings.
pub fn evaluate_regulatory_compression(
    input: &RegulatoryCompressionInput,
) -> RegulatoryCompressionReport {
    let all_precedents = fda_division_precedents();
    let division_precedents: Vec<FdaDivisionPrecedent> = all_precedents
        .into_iter()
        .filter(|p| p.division == input.division)
        .collect();

    let mut score: i32 = 0;
    let mut rationale: Vec<String> = Vec::new();

    // 1. Trial phase signal: Phase 1/2, 1b/2a, or Phase 2 expansion cohorts are the prime
    //    stealth-registrational candidates.
    let phase_norm = input.trial_phase.to_ascii_lowercase();
    if phase_norm.contains("1/2")
        || phase_norm.contains("1b/2")
        || phase_norm.contains("phase 2")
        || phase_norm.contains("phase ii")
        || phase_norm.contains("pivotal")
    {
        score += 15;
        rationale.push(format!(
            "Trial phase '{}' matches historical AA registrational cohort format (+15).",
            input.trial_phase
        ));
    } else if phase_norm.contains("phase 1") || phase_norm.contains("phase i") {
        score += 5;
    }

    // 2. Enrollment N benchmarked against division AA precedents.
    let comparable_precedents: Vec<FdaDivisionPrecedent> = division_precedents
        .iter()
        .filter(|p| !input.single_arm || p.single_arm)
        .cloned()
        .collect();
    let benchmark_pool = if comparable_precedents.is_empty() {
        &division_precedents
    } else {
        &comparable_precedents
    };

    let min_precedent_n = benchmark_pool.iter().map(|p| p.enrollment_n).min();
    let mut matched_precedents: Vec<FdaDivisionPrecedent> = benchmark_pool
        .iter()
        .filter(|p| input.enrollment_n >= (p.enrollment_n * 75 / 100))
        .cloned()
        .collect();

    if let Some(min_n) = min_precedent_n {
        if input.enrollment_n >= min_n {
            score += 30;
            rationale.push(format!(
                "Enrollment N={} meets/exceeds {} division AA precedent floor (min N={}) (+30).",
                input.enrollment_n,
                input.division.as_str(),
                min_n
            ));
        } else if input.enrollment_n * 100 >= min_n * 75 {
            score += 15;
            rationale.push(format!(
                "Enrollment N={} is within 75% of {} division AA precedent floor (min N={}) (+15).",
                input.enrollment_n,
                input.division.as_str(),
                min_n
            ));
        } else {
            rationale.push(format!(
                "Enrollment N={} is below {} division AA precedent floor (min N={}).",
                input.enrollment_n,
                input.division.as_str(),
                min_n
            ));
        }
    }

    // 3. Single-arm design alignment with division precedents.
    let division_accepts_single_arm = division_precedents.iter().any(|p| p.single_arm);
    if input.single_arm && division_accepts_single_arm {
        score += 10;
        rationale.push(format!(
            "Single-arm design aligns with prior {} division single-arm AA precedents (+10).",
            input.division.as_str()
        ));
    } else if !input.single_arm {
        score += 5;
    }

    // 4. Surrogate endpoint alignment with FDA-accepted division surrogates.
    if let Some(endpoint) = input
        .surrogate_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if matches_division_surrogate(input.division, endpoint) {
            score += 25;
            rationale.push(format!(
                "Surrogate endpoint '{}' matches FDA-accepted {} AA surrogate (+25).",
                endpoint,
                input.division.as_str()
            ));
        } else {
            score += 10;
            rationale.push(format!(
                "Surrogate endpoint '{}' specified, though unverified against canonical {} AA surrogates (+10).",
                endpoint,
                input.division.as_str()
            ));
        }
    }

    // 5. Expedited designations (BTD/RMAT carry highest FDA alignment weight).
    let mut designation_pts: i32 = 0;
    for d in &input.expedited_designations {
        designation_pts += match d {
            ExpeditedDesignation::Btd => 15,
            ExpeditedDesignation::Rmat => 15,
            ExpeditedDesignation::Orphan => 10,
            ExpeditedDesignation::Rpdd => 5,
            ExpeditedDesignation::FastTrack => 5,
        };
    }
    let capped_designation_pts = designation_pts.min(25);
    if capped_designation_pts > 0 {
        score += capped_designation_pts;
        rationale.push(format!(
            "Expedited FDA designations contribute +{capped_designation_pts} (capped at +25)."
        ));
    }

    // If no enrollment-matched precedents were found, return the closest division precedents
    // so callers still see the division's reference bar.
    if matched_precedents.is_empty() {
        matched_precedents = benchmark_pool.iter().take(3).cloned().collect();
    }

    let stealth_registrational_score = score.clamp(0, 100) as u8;

    // 6. PRV eligibility, PRV / EV floor ratio, and RPDD statutory sunset warnings.
    let prv_eligible = input
        .expedited_designations
        .contains(&ExpeditedDesignation::Rpdd);
    let (prv_estimated_value_usd, prv_to_ev_ratio, prv_floor_flag, rpdd_sunset_warning) =
        if prv_eligible {
            let prv_val = input
                .prv_estimated_value_usd
                .filter(|v| *v > Decimal::ZERO)
                .unwrap_or(DEFAULT_PRV_VALUE_USD);

            let (ratio, floor_flag) = match input.enterprise_value_usd {
                Some(ev) if ev > Decimal::ZERO => {
                    let r = (prv_val / ev).round_dp(4);
                    let flag = r >= PRV_EV_FLOOR_THRESHOLD;
                    if flag {
                        rationale.push(format!(
                            "PRV floor triggered: estimated PRV (${prv_val}) / EV (${ev}) = {r} (>= 0.70)."
                        ));
                    }
                    (Some(r), flag)
                }
                Some(ev) => {
                    rationale.push(format!(
                        "PRV floor triggered: negative/zero EV (${ev}) with PRV-eligible RPDD program."
                    ));
                    (None, true)
                }
                None => (None, false),
            };

            let warning = build_rpdd_sunset_warning(
                input.rpdd_granted_before_sunset,
                input.projected_approval_date,
            );
            (Some(prv_val), ratio, floor_flag, Some(warning))
        } else {
            (None, None, false, None)
        };

    RegulatoryCompressionReport {
        stealth_registrational_score,
        matched_precedents,
        prv_eligible,
        prv_estimated_value_usd,
        prv_to_ev_ratio,
        prv_floor_flag,
        rpdd_sunset_warning,
        rationale,
    }
}

fn build_rpdd_sunset_warning(
    granted_before_sunset: Option<bool>,
    projected_approval_date: Option<NaiveDate>,
) -> String {
    let approval_sunset = NaiveDate::from_ymd_opt(
        RPDD_APPROVAL_SUNSET_YEAR,
        RPDD_APPROVAL_SUNSET_MONTH,
        RPDD_APPROVAL_SUNSET_DAY,
    )
    .expect("valid RPDD approval sunset date");

    if granted_before_sunset == Some(false) {
        return "STATUTORY SUNSET BLOCK: FDA authority to grant new RPDD designations lapsed on 2024-12-20; PRV eligibility requires Congressional reauthorization.".into();
    }

    if let Some(proj) = projected_approval_date
        && proj > approval_sunset
    {
        return format!(
            "STATUTORY SUNSET RISK: Projected approval ({proj}) exceeds the 2026-09-30 RPDD voucher-award sunset for grandfathered designations; PRV award depends on Congressional reauthorization."
        );
    }

    "RPDD statutory sunset notice: Grandfathered RPDD programs (designated on or before 2024-12-20) must receive NDA/BLA approval on or before 2026-09-30 to receive a PRV unless Congress reauthorizes the program.".into()
}

fn matches_division_surrogate(division: FdaReviewDivision, endpoint: &str) -> bool {
    let lower = endpoint.to_ascii_lowercase();
    let keywords: &[&str] = match division {
        FdaReviewDivision::Oncology => &[
            "orr",
            "objective response",
            "dor",
            "duration of response",
            "cr",
            "complete response",
            "mrd",
            "pcr",
            "pathologic complete",
        ],
        FdaReviewDivision::Neurology => &[
            "nfl",
            "neurofilament",
            "dystrophin",
            "micro-dystrophin",
            "amyloid",
            "tau",
        ],
        FdaReviewDivision::RareDisease => &[
            "hemoglobin",
            "transfusion",
            "growth velocity",
            "mfd",
            "motor milestone",
            "substrate",
            "gag",
            "biomarker",
        ],
        FdaReviewDivision::CardioRenal => &[
            "upcr",
            "proteinuria",
            "egfr",
            "ttr",
            "transthyretin",
            "ldl",
            "blood pressure",
        ],
        FdaReviewDivision::Immunology => &[
            "mash",
            "nash",
            "fibrosis",
            "gppga",
            "pustulation",
            "mg-adl",
            "endoscopic",
        ],
        FdaReviewDivision::Infectious => &[
            "viral load",
            "hiv-1 rna",
            "sputum",
            "culture conversion",
            "microbiological",
            "svr",
        ],
    };
    keywords.iter().any(|kw| lower.contains(kw))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rust_decimal::dec;

    use super::*;

    #[test]
    fn seeded_precedents_cover_all_six_fda_divisions() {
        let precedents = fda_division_precedents();
        for div in [
            FdaReviewDivision::Oncology,
            FdaReviewDivision::Neurology,
            FdaReviewDivision::RareDisease,
            FdaReviewDivision::CardioRenal,
            FdaReviewDivision::Immunology,
            FdaReviewDivision::Infectious,
        ] {
            assert!(
                precedents.iter().any(|p| p.division == div),
                "missing precedent for {div:?}"
            );
        }
    }

    #[test]
    fn stealth_registrational_oncology_phase_1_2_scores_high() {
        let input = RegulatoryCompressionInput {
            division: FdaReviewDivision::Oncology,
            trial_phase: "Phase 1/2".into(),
            single_arm: true,
            enrollment_n: 120,
            surrogate_endpoint: Some("ORR and DoR by BICR".into()),
            expedited_designations: vec![ExpeditedDesignation::Btd, ExpeditedDesignation::Orphan],
            enterprise_value_usd: Some(dec!(400_000_000)),
            prv_estimated_value_usd: None,
            projected_approval_date: None,
            rpdd_granted_before_sunset: None,
        };

        let report = evaluate_regulatory_compression(&input);
        assert!(
            report.stealth_registrational_score >= 90,
            "expected >= 90, got {}",
            report.stealth_registrational_score
        );
        assert!(!report.matched_precedents.is_empty());
        assert!(!report.prv_eligible);
        assert!(!report.prv_floor_flag);
        assert!(report.rpdd_sunset_warning.is_none());
    }

    #[test]
    fn prv_floor_flags_at_or_above_70_percent_and_surfaces_sunset_warning() {
        let input = RegulatoryCompressionInput {
            division: FdaReviewDivision::RareDisease,
            trial_phase: "Phase 1/2".into(),
            single_arm: true,
            enrollment_n: 30,
            surrogate_endpoint: Some("Motor milestone achievement".into()),
            expedited_designations: vec![
                ExpeditedDesignation::Btd,
                ExpeditedDesignation::Orphan,
                ExpeditedDesignation::Rpdd,
            ],
            enterprise_value_usd: Some(dec!(120_000_000)),
            prv_estimated_value_usd: None, // defaults to $100M -> 100/120 = 0.8333 >= 0.70
            projected_approval_date: NaiveDate::from_ymd_opt(2027, 4, 15),
            rpdd_granted_before_sunset: Some(true),
        };

        let report = evaluate_regulatory_compression(&input);
        assert!(report.prv_eligible);
        assert_eq!(report.prv_estimated_value_usd, Some(dec!(100_000_000)));
        assert_eq!(report.prv_to_ev_ratio, Some(dec!(0.8333)));
        assert!(report.prv_floor_flag);
        let warning = report
            .rpdd_sunset_warning
            .as_deref()
            .expect("must warn on post-2026-09-30 approval");
        assert!(warning.contains("2026-09-30"));
        assert!(warning.contains("STATUTORY SUNSET RISK"));
    }

    #[test]
    fn rpdd_granted_after_sunset_surfaces_block_warning() {
        let input = RegulatoryCompressionInput {
            division: FdaReviewDivision::Neurology,
            trial_phase: "Phase 2".into(),
            single_arm: true,
            enrollment_n: 45,
            surrogate_endpoint: Some("Micro-dystrophin expression".into()),
            expedited_designations: vec![ExpeditedDesignation::Rpdd],
            enterprise_value_usd: Some(dec!(250_000_000)), // 100/250 = 0.40 < 0.70
            prv_estimated_value_usd: None,
            projected_approval_date: NaiveDate::from_ymd_opt(2026, 6, 1),
            rpdd_granted_before_sunset: Some(false),
        };

        let report = evaluate_regulatory_compression(&input);
        assert!(report.prv_eligible);
        assert!(!report.prv_floor_flag);
        assert_eq!(report.prv_to_ev_ratio, Some(dec!(0.4000)));
        let warning = report.rpdd_sunset_warning.as_deref().unwrap();
        assert!(warning.contains("STATUTORY SUNSET BLOCK"));
        assert!(warning.contains("2024-12-20"));
    }
}
