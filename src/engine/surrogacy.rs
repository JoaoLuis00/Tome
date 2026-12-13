//! Phase 9B Feature #6 pure engine: Biomarker Surrogacy Calibration Registry,
//! 4-Link Translational Chain Auditor, and Structured Preclinical Study Trap Rubric.
//!
//! Zero I/O — deterministic `Decimal` arithmetic throughout.

use rust_decimal::{Decimal, dec};

use crate::domain::surrogacy::{
    AlertSeverity, FdaPrecedentStrength, HistoricalClassMiss, Link1ExposureInput,
    Link2TargetEngagementInput, Link3PdBiomarkerInput, Link4SurrogacyInput, LinkStatus,
    PreclinicalAnimalModel, PreclinicalDomainScore, PreclinicalDosingRegimen, PreclinicalRedFlag,
    PreclinicalStudyInput, PreclinicalTranslatabilityTier, PreclinicalTrapAudit,
    PreclinicalTrapKind, SurrogateCalibrationEntry, SurrogateTherapeuticArea, TranslationalAlert,
    TranslationalAlertKind, TranslationalChainAudit, TranslationalChainInput,
    TranslationalConfidenceTier, TranslationalLink, TranslationalLinkAssessment,
};

// ---------------------------------------------------------------------------
// 1. Seeded Canonical Surrogate Calibration Registry
// ---------------------------------------------------------------------------

fn miss(
    drug_or_class: &str,
    biomarker_outcome: &str,
    clinical_outcome: &str,
    year: Option<u16>,
) -> HistoricalClassMiss {
    HistoricalClassMiss {
        drug_or_class: drug_or_class.to_string(),
        biomarker_outcome: biomarker_outcome.to_string(),
        clinical_outcome: clinical_outcome.to_string(),
        year,
    }
}

#[allow(clippy::too_many_arguments)]
fn entry(
    id: &str,
    biomarker_name: &str,
    aliases: &[&str],
    therapeutic_area: SurrogateTherapeuticArea,
    indication_context: &str,
    clinical_endpoint: &str,
    r_squared_to_clinical: Decimal,
    fda_precedent_strength: FdaPrecedentStrength,
    historical_class_misses: Vec<HistoricalClassMiss>,
    rationale: &str,
) -> SurrogateCalibrationEntry {
    SurrogateCalibrationEntry {
        id: id.to_string(),
        biomarker_name: biomarker_name.to_string(),
        aliases: aliases.iter().map(|a| (*a).to_string()).collect(),
        therapeutic_area,
        indication_context: indication_context.to_string(),
        clinical_endpoint: clinical_endpoint.to_string(),
        r_squared_to_clinical,
        fda_precedent_strength,
        historical_class_misses,
        rationale: rationale.to_string(),
    }
}

/// Returns the canonical seeded registry of 30 well-known clinical and PD
/// biomarker surrogates across Oncology, CNS/Neurology, Cardiometabolic,
/// Immunology, Rare Disease, and Liver/MASH.
pub fn seeded_surrogate_registry() -> Vec<SurrogateCalibrationEntry> {
    use FdaPrecedentStrength::{Exploratory, FailedHistorical, ReasonablyLikely, Validated};
    use SurrogateTherapeuticArea::{
        Cardiometabolic, CnsNeurology, Immunology, LiverMash, Oncology, RareDisease,
    };

    vec![
        // --- Oncology (6) ---
        entry(
            "mrd_hematology",
            "Minimal Residual Disease (MRD) Negativity",
            &["MRD", "MRD-CR", "uMRD"],
            Oncology,
            "Multiple myeloma, AML, ALL, CLL",
            "PFS / EFS / OS",
            dec!(0.78),
            ReasonablyLikely,
            vec![],
            "FDA ODAC (2024) unanimously backed MRD-CR as an Accelerated Approval endpoint in multiple myeloma based on meta-analytic trial-level association with PFS/OS.",
        ),
        entry(
            "pcr_early_breast",
            "Pathologic Complete Response (pCR)",
            &["pCR", "tpCR"],
            Oncology,
            "Neoadjuvant high-risk early breast cancer (HER2+, TNBC)",
            "EFS / OS",
            dec!(0.42),
            ReasonablyLikely,
            vec![miss(
                "NeoALTTO (lapatinib + trastuzumab)",
                "Doubled pCR rate vs trastuzumab alone",
                "Failed to significantly improve EFS/OS in confirmatory ALTTO trial",
                Some(2014),
            )],
            "Strong patient-level prognostic marker, but modest trial-level R^2 (CTNeoBC); FDA accepts pCR for Accelerated Approval only with mandatory EFS/OS confirmation.",
        ),
        entry(
            "orr_solid_tumors",
            "Objective Response Rate (ORR / RECIST)",
            &["ORR", "RECIST ORR", "cORR"],
            Oncology,
            "Refractory solid tumors (single-arm / randomized Phase 2)",
            "OS / PFS",
            dec!(0.38),
            ReasonablyLikely,
            vec![miss(
                "PI3K inhibitors in indolent NHL / multiple solid-tumor ORR withdrawals",
                "High single-arm ORR (>40-60%)",
                "Confirmatory randomized trials showed neutral or detrimental OS",
                Some(2022),
            )],
            "Frequent Accelerated Approval endpoint when paired with durability (DoR), but weak trial-level correlation with OS across many solid tumors.",
        ),
        entry(
            "psa50_mcrpc",
            "PSA50 Response (>=50% PSA Decline)",
            &["PSA50", "PSA90", "PSA response"],
            Oncology,
            "Metastatic castration-resistant prostate cancer (mCRPC)",
            "rPFS / OS",
            dec!(0.28),
            Exploratory,
            vec![miss(
                "Prostate cancer vaccines & non-AR agents (e.g., cabozantinib COMET-1)",
                "Discordant PSA declines or bone-scan shifts",
                "Failed to improve OS in Phase 3",
                Some(2014),
            )],
            "Useful early PD/activity signal for AR-axis therapies, but not accepted by FDA as a standalone registrational surrogate for OS.",
        ),
        entry(
            "ctdna_clearance",
            "Circulating Tumor DNA (ctDNA) Molecular Clearance",
            &["ctDNA", "ctDNA clearance", "MRD solid"],
            Oncology,
            "Adjuvant & metastatic solid tumors (CRC, NSCLC, bladder)",
            "DFS / OS",
            dec!(0.52),
            Exploratory,
            vec![],
            "Strong prognostic marker for recurrence and emerging enrichment biomarker, but lacks sufficient multi-trial R^2 for FDA registrational surrogacy.",
        ),
        entry(
            "lugano_cr_lymphoma",
            "Complete Metabolic Response (Lugano PET-CR)",
            &["PET-CR", "Lugano CR", "CMR"],
            Oncology,
            "Aggressive and indolent non-Hodgkin lymphoma / Hodgkin lymphoma",
            "PFS / OS",
            dec!(0.64),
            ReasonablyLikely,
            vec![],
            "End-of-induction PET-CR correlates meaningfully with durable remission and supports Accelerated Approval in relapsed/refractory lymphomas.",
        ),
        // --- CNS / Neurology (5) ---
        entry(
            "amyloid_pet_ad",
            "Amyloid-Beta PET Plaque Clearance (Centiloids)",
            &["amyloid PET", "Abeta PET", "Centiloid"],
            CnsNeurology,
            "Early Alzheimer's disease",
            "CDR-SB / cognitive decline",
            dec!(0.34),
            ReasonablyLikely,
            vec![
                miss(
                    "BACE inhibitors (verubecestat, atabecestat) & gantenerumab",
                    "Substantial CSF Abeta lowering or partial amyloid plaque reduction",
                    "Failed cognitive primary endpoints (some BACE inhibitors worsened cognition)",
                    Some(2018),
                ),
                miss(
                    "Bapineuzumab / solanezumab",
                    "Target engagement and modest amyloid biomarker shifts",
                    "Failed Phase 3 cognitive endpoints",
                    Some(2012),
                ),
            ],
            "FDA granted Accelerated Approval (aducanumab, lecanemab) on deep plaque clearance (<20-25 Centiloids), but historical partial-clearance misses show strict threshold dependence.",
        ),
        entry(
            "p_tau217_ad",
            "Plasma p-tau217 Reduction",
            &["p-tau217", "ptau217", "plasma p-tau"],
            CnsNeurology,
            "Alzheimer's disease",
            "CDR-SB / iADRS",
            dec!(0.46),
            Exploratory,
            vec![],
            "High diagnostic accuracy for amyloid/tau pathology and responsive to anti-amyloid antibodies, but not yet validated as a standalone registrational surrogate.",
        ),
        entry(
            "nfl_neurodegeneration",
            "Neurofilament Light Chain (NfL) Reduction",
            &["NfL", "pNfL", "CSF NfL"],
            CnsNeurology,
            "SOD1-ALS and neurodegenerative disorders",
            "ALSFRS-R / survival / disability progression",
            dec!(0.58),
            ReasonablyLikely,
            vec![],
            "FDA accepted plasma NfL reduction as reasonably likely to predict clinical benefit for tofersen in SOD1-ALS; broader sporadic neurodegeneration surrogacy remains indication-specific.",
        ),
        entry(
            "mri_gd_lesions_ms",
            "Brain MRI Gd+ T1 / New T2 Lesions",
            &["MRI Gd+", "Gd+ lesions", "T2 lesions"],
            CnsNeurology,
            "Relapsing-remitting multiple sclerosis (RRMS)",
            "Annualized relapse rate (ARR)",
            dec!(0.81),
            Validated,
            vec![],
            "Well-established meta-analytic trial-level correlation with relapse rate in RRMS; does not strongly predict non-relapsing progressive disability (SPMS/PPMS).",
        ),
        entry(
            "csf_mhtt_hd",
            "CSF Mutant Huntingtin (mHTT) Lowering",
            &["mHTT", "CSF mHTT"],
            CnsNeurology,
            "Huntington's disease",
            "cUHDRS / TFC",
            dec!(0.15),
            FailedHistorical,
            vec![miss(
                "Tominersen (GENERATION HD1)",
                "Dose-dependent 40-60% reduction in CSF mHTT",
                "Failed Phase 3 clinical endpoints; high-dose arm performed worse than placebo",
                Some(2021),
            )],
            "Non-allele-selective ASO achieved robust CSF mHTT lowering yet worsened clinical outcomes, demonstrating major translational disconnect.",
        ),
        // --- Cardiometabolic (6) ---
        entry(
            "hba1c_t2d",
            "Glycated Hemoglobin (HbA1c)",
            &["HbA1c", "A1c"],
            Cardiometabolic,
            "Type 2 and Type 1 diabetes mellitus",
            "Microvascular complications",
            dec!(0.88),
            Validated,
            vec![miss(
                "Rosiglitazone / muraglitazar",
                "Robust HbA1c reduction",
                "Elevated cardiovascular risk prompted FDA CVOT guidance",
                Some(2007),
            )],
            "Gold-standard validated surrogate for glycemic control and microvascular risk; macrovascular CV safety still requires dedicated CVOT evaluation.",
        ),
        entry(
            "ldl_c_ascvd",
            "LDL Cholesterol (LDL-C) Lowering",
            &["LDL-C", "LDL"],
            Cardiometabolic,
            "Hypercholesterolemia / ASCVD",
            "MACE (CV death, MI, stroke)",
            dec!(0.86),
            Validated,
            vec![],
            "Extensive CTT meta-analyses and Mendelian randomization confirm ~22% MACE reduction per 1 mmol/L LDL-C lowering across statins, ezetimibe, and PCSK9i.",
        ),
        entry(
            "lpa_cvd",
            "Lipoprotein(a) [Lp(a)] Lowering",
            &["Lp(a)", "Lpa", "lipoprotein(a)"],
            Cardiometabolic,
            "Elevated Lp(a) atherosclerotic cardiovascular disease",
            "MACE",
            dec!(0.48),
            Exploratory,
            vec![],
            "Strong human genetic causality via LPA locus, but awaiting definitive Phase 3 CVOT confirmation (HORIZON / OCEAN(a)) to establish trial-level R^2.",
        ),
        entry(
            "hdl_c_cetp",
            "HDL Cholesterol (HDL-C) Elevation",
            &["HDL-C", "HDL"],
            Cardiometabolic,
            "ASCVD (CETP inhibitors / niacin)",
            "MACE",
            dec!(0.08),
            FailedHistorical,
            vec![
                miss(
                    "Torcetrapib (ILLUMINATE)",
                    "Raised HDL-C by ~72%",
                    "Increased all-cause mortality and MACE; trial terminated early",
                    Some(2006),
                ),
                miss(
                    "Dalcetrapib / evacetrapib / niacin (AIM-HIGH, HPS2-THRIVE)",
                    "Raised HDL-C by 30-130%",
                    "No reduction in MACE in large Phase 3 outcomes trials",
                    Some(2016),
                ),
            ],
            "Classic cautionary example of a strong observational epidemiologic correlate that failed Mendelian randomization and multiple Phase 3 RCTs.",
        ),
        entry(
            "sbp_hypertension",
            "Systolic Blood Pressure (SBP)",
            &["SBP", "BP", "blood pressure"],
            Cardiometabolic,
            "Essential hypertension",
            "Stroke / MACE / CV mortality",
            dec!(0.89),
            Validated,
            vec![],
            "One of the most rigorously validated FDA surrogate endpoints for traditional approval across diverse antihypertensive classes.",
        ),
        entry(
            "body_weight_obesity",
            "Percent Body Weight Reduction",
            &["body weight", "weight loss"],
            Cardiometabolic,
            "Chronic weight management / obesity",
            "MACE / cardiometabolic morbidity",
            dec!(0.74),
            Validated,
            vec![],
            "Accepted FDA traditional approval endpoint for chronic weight management; SELECT confirmed MACE reduction with GLP-1RA weight loss.",
        ),
        // --- Immunology / Inflammation (5) ---
        entry(
            "acr50_ra",
            "ACR50 / ACR20 Clinical Composite",
            &["ACR50", "ACR20", "ACR70"],
            Immunology,
            "Rheumatoid arthritis & psoriatic arthritis",
            "Long-term structural joint preservation / physical function",
            dec!(0.79),
            Validated,
            vec![],
            "Standard registrational primary endpoint in RA/PsA; validated against radiographic progression and HAQ-DI functional outcomes.",
        ),
        entry(
            "pasi90_psoriasis",
            "PASI 90 / PASI 75 Skin Clearance",
            &["PASI90", "PASI 90", "PASI75"],
            Immunology,
            "Moderate-to-severe plaque psoriasis",
            "Sustained disease remission & quality of life (DLQI)",
            dec!(0.85),
            Validated,
            vec![],
            "Direct, reproducible clinical-severity measure accepted by FDA/EMA for traditional approval in plaque psoriasis.",
        ),
        entry(
            "easi75_ad",
            "EASI-75 (Eczema Area and Severity Index)",
            &["EASI-75", "EASI75"],
            Immunology,
            "Moderate-to-severe atopic dermatitis",
            "Sustained itch/lesion control & QoL",
            dec!(0.82),
            Validated,
            vec![],
            "Established registrational endpoint paired with IGA 0/1 in atopic dermatitis trials.",
        ),
        entry(
            "fev1_asthma_copd",
            "Trough FEV1 (Forced Expiratory Volume in 1s)",
            &["FEV1", "trough FEV1"],
            Immunology,
            "Asthma and COPD",
            "Severe exacerbations / dyspnea",
            dec!(0.62),
            Validated,
            vec![],
            "Validated for bronchodilators and lung-function claims, though exacerbation reduction requires dedicated event-driven trials for anti-inflammatory biologics.",
        ),
        entry(
            "endoscopic_remission_ibd",
            "Endoscopic Remission / Mucosal Healing",
            &["endoscopic remission", "mucosal healing", "SES-CD"],
            Immunology,
            "Ulcerative colitis and Crohn's disease",
            "Colectomy-free survival / steroid-free clinical remission",
            dec!(0.72),
            Validated,
            vec![],
            "Co-primary registrational standard with symptomatic remission; strongly predicts durable steroid-free remission and reduced hospitalization.",
        ),
        // --- Rare Disease / Neuromuscular / Renal (5) ---
        entry(
            "fvc_ipf_neuromuscular",
            "Forced Vital Capacity (FVC) Decline",
            &["FVC", "ppFVC"],
            RareDisease,
            "Idiopathic pulmonary fibrosis (IPF) & neuromuscular diseases",
            "Respiratory failure / mortality",
            dec!(0.76),
            Validated,
            vec![],
            "Accepted FDA traditional approval endpoint in IPF (nintedanib, pirfenidone) and key respiratory functional endpoint in Pompe/DMD.",
        ),
        entry(
            "six_mwd_pah_rare",
            "6-Minute Walk Distance (6MWD)",
            &["6MWD", "6MWT"],
            RareDisease,
            "Pulmonary arterial hypertension (PAH) & rare neuromuscular/LSD",
            "Time to clinical worsening / mortality",
            dec!(0.54),
            Validated,
            vec![miss(
                "Multiple PAH vasodilator trials (meta-analysis)",
                "Short-term 6MWD improvements of 20-40m",
                "Modest trial-level correlation with long-term clinical worsening events",
                Some(2012),
            )],
            "FDA-accepted functional endpoint in PAH and rare myopathies, though short-term 6MWD gains only moderately predict long-term morbidity/mortality.",
        ),
        entry(
            "upcr_ckd_igan",
            "Urine Protein-to-Creatinine Ratio (uPCR) Reduction",
            &["uPCR", "proteinuria", "UPCR"],
            RareDisease,
            "IgA nephropathy (IgAN), FSGS, and proteinuric CKD",
            "eGFR slope / ESKD",
            dec!(0.71),
            ReasonablyLikely,
            vec![],
            "FDA accepts 9-month proteinuria (uPCR) reduction for Accelerated Approval in IgAN based on strong trial-level meta-analyses linking proteinuria to eGFR slope.",
        ),
        entry(
            "dystrophin_dmd",
            "Micro-Dystrophin / Dystrophin Expression (Western Blot)",
            &["dystrophin", "micro-dystrophin"],
            RareDisease,
            "Duchenne muscular dystrophy (DMD)",
            "NSAA / time to rise / ambulation",
            dec!(0.24),
            ReasonablyLikely,
            vec![miss(
                "Elevidys (EMBARK Phase 3) & exon-skipping PMOs",
                "Confirmed micro-dystrophin / dystrophin expression on muscle biopsy",
                "EMBARK missed primary NSAA endpoint at Week 52 despite secondary motor signals",
                Some(2023),
            )],
            "FDA granted Accelerated Approval on dystrophin expression as reasonably likely to predict benefit, but confirmatory functional trial concordance has been contentious.",
        ),
        entry(
            "gb3_fabry",
            "Renal Peritubular Capillary Gb3 Inclusions",
            &["Gb3", "GL-3", "lyso-Gb3"],
            RareDisease,
            "Fabry disease",
            "Renal/cardiac/cerebrovascular events",
            dec!(0.61),
            ReasonablyLikely,
            vec![],
            "Histologic clearance of microvascular Gb3 inclusions supported Accelerated Approval in Fabry disease (agalsidase beta, migalastat).",
        ),
        // --- Liver / MASH (3) ---
        entry(
            "mash_fibrosis_biopsy",
            "MASH Resolution / >=1-Stage Fibrosis Improvement (Histology)",
            &["MASH fibrosis", "NASH biopsy", "fibrosis improvement"],
            LiverMash,
            "Non-cirrhotic MASH with F2-F3 fibrosis",
            "Progression to cirrhosis / liver-related mortality",
            dec!(0.66),
            ReasonablyLikely,
            vec![miss(
                "Obeticholic acid (REGENERATE) & selonsertib / simtuzumab",
                "Met fibrosis surrogate or preclinical antifibrotic PD",
                "OCA received FDA CRL on benefit-risk; others failed biopsy/outcomes",
                Some(2023),
            )],
            "FDA Subpart H Accelerated Approval endpoint (used by resmetirom); requires confirmatory outcomes trial showing reduced cirrhosis/decompensation.",
        ),
        entry(
            "mri_pdff_mash",
            "MRI-PDFF Liver Fat Reduction (>=30% Relative)",
            &["MRI-PDFF", "PDFF", "liver fat"],
            LiverMash,
            "MASH / MASLD Phase 2 proof-of-concept",
            "Histologic MASH resolution / fibrosis improvement",
            dec!(0.39),
            Exploratory,
            vec![miss(
                "ACC / DGAT2 / FXR programs with strong liver fat reduction",
                ">=30-50% relative MRI-PDFF liver fat reduction in Phase 2a",
                "Failed to translate into >=1-stage histologic fibrosis improvement in Phase 2b/3",
                Some(2022),
            )],
            "Sensitive Phase 2a PD marker for antisteatotic mechanisms, but insufficient alone to predict fibrosis regression.",
        ),
        entry(
            "elf_pro_c3_mash",
            "ELF Score / PRO-C3 Non-Invasive Fibrosis Biomarkers",
            &["ELF", "PRO-C3", "NIT fibrosis"],
            LiverMash,
            "MASH F2-F4 fibrosis",
            "Cirrhosis progression / liver-related events",
            dec!(0.44),
            Exploratory,
            vec![],
            "Prognostic for liver-related events in observational cohorts, but pharmacodynamic changes are not yet FDA-accepted as registrational surrogates.",
        ),
    ]
}

/// Look up a surrogate entry by canonical ID, biomarker name, or alias (case-insensitive).
pub fn lookup_surrogate(query: &str) -> Option<SurrogateCalibrationEntry> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }

    let registry = seeded_surrogate_registry();

    // Exact match on id, biomarker_name, or alias first.
    if let Some(found) = registry.iter().find(|e| {
        e.id.to_ascii_lowercase() == needle
            || e.biomarker_name.to_ascii_lowercase() == needle
            || e.aliases.iter().any(|a| a.to_ascii_lowercase() == needle)
    }) {
        return Some(found.clone());
    }

    // Fallback substring match on biomarker_name or aliases.
    registry.into_iter().find(|e| {
        e.biomarker_name.to_ascii_lowercase().contains(&needle)
            || e.aliases
                .iter()
                .any(|a| a.to_ascii_lowercase().contains(&needle))
    })
}

/// Filter the seeded registry by therapeutic area.
pub fn surrogates_by_therapeutic_area(
    area: SurrogateTherapeuticArea,
) -> Vec<SurrogateCalibrationEntry> {
    seeded_surrogate_registry()
        .into_iter()
        .filter(|e| e.therapeutic_area == area)
        .collect()
}

// ---------------------------------------------------------------------------
// 2. 4-Link Translational Chain Auditor
// ---------------------------------------------------------------------------

fn clamp_score(v: Decimal) -> Decimal {
    v.max(Decimal::ZERO).min(dec!(100)).round_dp(2)
}

fn status_from_score(score: Decimal, verified: bool) -> LinkStatus {
    if !verified {
        return LinkStatus::Unverified;
    }
    if score >= dec!(75) {
        LinkStatus::Strong
    } else if score >= dec!(50) {
        LinkStatus::Moderate
    } else if score >= dec!(25) {
        LinkStatus::Weak
    } else {
        LinkStatus::Broken
    }
}

fn eval_link1_exposure(
    input: &Link1ExposureInput,
    alerts: &mut Vec<TranslationalAlert>,
) -> TranslationalLinkAssessment {
    let mut gaps = Vec::new();
    let has_pk = input.cmin_u_over_ic90.is_some() || input.cmin_u_over_ic50.is_some();

    if !has_pk {
        gaps.push("Missing unbound exposure ratio (Cmin,u / IC90 or Cmin,u / IC50)".into());
        if !input.measured_in_humans {
            gaps.push("No human PK exposure data available".into());
        }
        return TranslationalLinkAssessment {
            link: TranslationalLink::FreeDrugExposure,
            score: dec!(15.00),
            status: LinkStatus::Unverified,
            evidence_summary: "Unbound target-site exposure not yet quantified.".into(),
            gaps,
        };
    }

    let mut score = if let Some(r90) = input.cmin_u_over_ic90 {
        if r90 >= dec!(3.0) {
            dec!(95)
        } else if r90 >= dec!(1.0) {
            dec!(82)
        } else if r90 >= dec!(0.5) {
            dec!(55)
        } else if r90 >= dec!(0.2) {
            dec!(30)
        } else {
            gaps.push(format!(
                "Sub-therapeutic unbound trough exposure (Cmin,u / IC90 = {r90}x < 0.2x)"
            ));
            dec!(10)
        }
    } else if let Some(r50) = input.cmin_u_over_ic50 {
        if r50 >= dec!(5.0) {
            dec!(88)
        } else if r50 >= dec!(3.0) {
            dec!(75)
        } else if r50 >= dec!(1.0) {
            dec!(50)
        } else {
            gaps.push(format!(
                "Unbound trough below cellular IC50 (Cmin,u / IC50 = {r50}x)"
            ));
            dec!(15)
        }
    } else {
        dec!(15)
    };

    if input.requires_cns_penetration {
        match input.tissue_kp_uu {
            Some(kpuu) if kpuu >= dec!(0.30) => {}
            Some(kpuu) if kpuu >= dec!(0.10) => {
                score -= dec!(15);
                gaps.push(format!(
                    "Borderline CNS brain-to-plasma Kp,uu ({kpuu}; target >= 0.30)"
                ));
            }
            Some(kpuu) => {
                score -= dec!(35);
                gaps.push(format!(
                    "Poor CNS penetration (Kp,uu = {kpuu} < 0.10) limits brain free drug exposure"
                ));
                alerts.push(TranslationalAlert {
                    kind: TranslationalAlertKind::CnsExposureMismatch,
                    severity: AlertSeverity::High,
                    title: "CNS Exposure Mismatch (Low Kp,uu)".into(),
                    detail: format!(
                        "Program requires CNS penetration but unbound brain-to-plasma Kp,uu is {kpuu} (< 0.10)."
                    ),
                });
            }
            None => {
                score -= dec!(20);
                gaps.push("CNS program lacks measured brain/CSF Kp,uu partition data".into());
            }
        }
    }

    if !input.measured_in_humans {
        score -= dec!(15);
        gaps.push("Exposure relies on preclinical scaling rather than human PK".into());
    }

    let score = clamp_score(score);
    let summary = if let Some(r90) = input.cmin_u_over_ic90 {
        format!(
            "Cmin,u / IC90 = {r90}x (human_pk={}).",
            input.measured_in_humans
        )
    } else if let Some(r50) = input.cmin_u_over_ic50 {
        format!(
            "Cmin,u / IC50 = {r50}x (human_pk={}).",
            input.measured_in_humans
        )
    } else {
        "Unbound exposure unverified.".into()
    };

    TranslationalLinkAssessment {
        link: TranslationalLink::FreeDrugExposure,
        score,
        status: status_from_score(score, true),
        evidence_summary: summary,
        gaps,
    }
}

fn eval_link2_target_engagement(
    input: &Link2TargetEngagementInput,
    alerts: &mut Vec<TranslationalAlert>,
) -> TranslationalLinkAssessment {
    let mut gaps = Vec::new();
    let Some(ro) = input.receptor_occupancy_pct else {
        gaps.push("No quantitative receptor occupancy / target engagement assay reported".into());
        return TranslationalLinkAssessment {
            link: TranslationalLink::TargetEngagement,
            score: dec!(15.00),
            status: LinkStatus::Unverified,
            evidence_summary: "Disease-tissue target engagement not yet demonstrated.".into(),
            gaps,
        };
    };

    let threshold = input
        .target_threshold_pct
        .filter(|t| *t > Decimal::ZERO)
        .unwrap_or(dec!(80));

    let ratio = ro / threshold;
    let mut score = if ratio >= dec!(1.0) {
        dec!(92)
    } else if ratio >= dec!(0.80) {
        dec!(72)
    } else if ratio >= dec!(0.50) {
        dec!(48)
    } else {
        gaps.push(format!(
            "Target engagement ({ro}%) falls well short of required threshold ({threshold}%)"
        ));
        dec!(18)
    };

    if !input.direct_disease_tissue_assay {
        score -= dec!(22);
        gaps.push(
            "Target engagement measured in peripheral blood/PBMC rather than disease tissue".into(),
        );
        alerts.push(TranslationalAlert {
            kind: TranslationalAlertKind::PeripheralOnlyTargetEngagement,
            severity: AlertSeverity::Moderate,
            title: "Peripheral-Only Target Engagement".into(),
            detail: format!(
                "Observed RO ({ro}%) was measured in peripheral compartment rather than directly in disease tissue."
            ),
        });
    }

    if !input.measured_in_humans {
        score -= dec!(15);
        gaps.push("Target engagement not yet confirmed in human subjects".into());
    }

    let score = clamp_score(score);
    TranslationalLinkAssessment {
        link: TranslationalLink::TargetEngagement,
        score,
        status: status_from_score(score, true),
        evidence_summary: format!(
            "RO = {ro}% vs {threshold}% threshold (direct_tissue={}, human={}).",
            input.direct_disease_tissue_assay, input.measured_in_humans
        ),
        gaps,
    }
}

fn eval_link3_pd_biomarker(input: &Link3PdBiomarkerInput) -> TranslationalLinkAssessment {
    let mut gaps = Vec::new();
    let Some(mod_pct) = input.observed_modulation_pct else {
        gaps.push("No quantitative PD biomarker modulation reported".into());
        return TranslationalLinkAssessment {
            link: TranslationalLink::PdBiomarkerModulation,
            score: dec!(15.00),
            status: LinkStatus::Unverified,
            evidence_summary: "Downstream PD biomarker modulation unverified.".into(),
            gaps,
        };
    };

    let threshold = input
        .meaningful_threshold_pct
        .filter(|t| *t > Decimal::ZERO)
        .unwrap_or(dec!(50));

    let ratio = mod_pct / threshold;
    let mut score = if ratio >= dec!(1.0) {
        dec!(75)
    } else if ratio >= dec!(0.70) {
        dec!(55)
    } else if ratio >= dec!(0.40) {
        dec!(35)
    } else {
        gaps.push(format!(
            "Observed PD modulation ({mod_pct}%) is below biologically meaningful threshold ({threshold}%)"
        ));
        dec!(15)
    };

    if input.dose_response_confirmed {
        score += dec!(10);
    } else {
        gaps.push("Dose-response relationship on PD biomarker not confirmed".into());
    }

    if input.placebo_adjusted_stat_sig {
        score += dec!(10);
    } else {
        gaps.push("PD modulation lacks placebo-adjusted statistical significance".into());
    }

    if input.assay_reproducible {
        score += dec!(5);
    } else {
        score -= dec!(10);
        gaps.push(
            "PD biomarker assay analytical reproducibility/validation not established".into(),
        );
    }

    let score = clamp_score(score);
    let marker = if input.biomarker_name.trim().is_empty() {
        "PD biomarker"
    } else {
        input.biomarker_name.trim()
    };

    TranslationalLinkAssessment {
        link: TranslationalLink::PdBiomarkerModulation,
        score,
        status: status_from_score(score, true),
        evidence_summary: format!(
            "{marker} modulated by {mod_pct}% (threshold {threshold}%, dose_response={}, pbo_sig={}).",
            input.dose_response_confirmed, input.placebo_adjusted_stat_sig
        ),
        gaps,
    }
}

fn eval_link4_surrogacy(
    input: &Link4SurrogacyInput,
    alerts: &mut Vec<TranslationalAlert>,
) -> (TranslationalLinkAssessment, Option<String>) {
    let mut gaps = Vec::new();
    let matched = input
        .surrogate_id_or_name
        .as_deref()
        .and_then(lookup_surrogate);

    let resolved_id = matched.as_ref().map(|e| e.id.clone());

    let r_squared = input
        .r_squared_override
        .or_else(|| matched.as_ref().map(|e| e.r_squared_to_clinical));

    let precedent = input
        .fda_precedent_override
        .or_else(|| matched.as_ref().map(|e| e.fda_precedent_strength));

    // Merge registry historical class misses with caller-supplied misses.
    let mut all_misses: Vec<HistoricalClassMiss> = matched
        .as_ref()
        .map(|e| e.historical_class_misses.clone())
        .unwrap_or_default();
    all_misses.extend(input.prior_class_biomarker_hits_with_clinical_miss.clone());

    let has_failed_precedent = precedent == Some(FdaPrecedentStrength::FailedHistorical);

    if !all_misses.is_empty() || has_failed_precedent {
        let severity = if has_failed_precedent || all_misses.len() >= 2 {
            AlertSeverity::Critical
        } else {
            AlertSeverity::High
        };
        let examples: Vec<String> = all_misses
            .iter()
            .take(3)
            .map(|m| {
                format!(
                    "{} ({} -> {})",
                    m.drug_or_class, m.biomarker_outcome, m.clinical_outcome
                )
            })
            .collect();
        let detail = if examples.is_empty() {
            "Surrogate carries FailedHistorical FDA precedent: prior class agents hit this biomarker without clinical benefit.".into()
        } else {
            format!(
                "Historical class concordance shows prior drugs hit this biomarker without clinical benefit: {}.",
                examples.join("; ")
            )
        };
        alerts.push(TranslationalAlert {
            kind: TranslationalAlertKind::PriorBiomarkerHitClinicalMiss,
            severity,
            title: "Prior Biomarker Hit / Clinical Miss".into(),
            detail,
        });
    }

    let (Some(r2), Some(prec)) = (r_squared, precedent) else {
        gaps.push(
            "Biomarker not matched in surrogate registry and lacks explicit R^2 / FDA precedent"
                .into(),
        );
        return (
            TranslationalLinkAssessment {
                link: TranslationalLink::BiomarkerToClinicalSurrogacy,
                score: dec!(20.00),
                status: LinkStatus::Unverified,
                evidence_summary: "Biomarker-to-clinical surrogacy uncalibrated.".into(),
                gaps,
            },
            resolved_id,
        );
    };

    let clamped_r2 = r2.max(Decimal::ZERO).min(Decimal::ONE);
    // Base score: 60% from trial-level R^2, 40% from FDA regulatory precedent.
    let r2_component = clamped_r2 * dec!(60);
    let precedent_component = match prec {
        FdaPrecedentStrength::Validated => dec!(40),
        FdaPrecedentStrength::ReasonablyLikely => dec!(28),
        FdaPrecedentStrength::Exploratory => dec!(14),
        FdaPrecedentStrength::FailedHistorical => dec!(0),
    };

    let mut score = r2_component + precedent_component;

    if input.genetic_causal_validation {
        score += dec!(6);
    }

    if !all_misses.is_empty() {
        let penalty = if all_misses.len() >= 2 {
            dec!(22)
        } else {
            dec!(12)
        };
        score -= penalty;
        gaps.push(format!(
            "{} documented prior class biomarker hit(s) failed to translate into clinical benefit",
            all_misses.len()
        ));
    }

    if prec == FdaPrecedentStrength::FailedHistorical {
        score = score.min(dec!(18));
        gaps.push("Surrogate has FailedHistorical FDA/clinical precedent".into());
    }

    if clamped_r2 < dec!(0.40) {
        gaps.push(format!(
            "Weak trial-level biomarker-to-clinical correlation (R^2 = {clamped_r2})"
        ));
        alerts.push(TranslationalAlert {
            kind: TranslationalAlertKind::WeakSurrogateCorrelation,
            severity: AlertSeverity::High,
            title: "Weak Surrogate-to-Clinical Correlation".into(),
            detail: format!(
                "Trial-level R^2 ({clamped_r2}) is below 0.40; biomarker modulation has high risk of failing to translate into clinical outcome."
            ),
        });
    }

    let score = clamp_score(score);
    let label = matched
        .as_ref()
        .map(|e| e.biomarker_name.as_str())
        .or(input.surrogate_id_or_name.as_deref())
        .unwrap_or("Custom biomarker");

    (
        TranslationalLinkAssessment {
            link: TranslationalLink::BiomarkerToClinicalSurrogacy,
            score,
            status: status_from_score(score, true),
            evidence_summary: format!(
                "{label}: R^2 = {clamped_r2}, FDA precedent = {}, historical misses = {}.",
                prec.label(),
                all_misses.len()
            ),
            gaps,
        },
        resolved_id,
    )
}

/// Evaluate the 4-Link Translational Chain for a drug program.
///
/// Computes per-link scores and statuses, identifies the `weakest_link`
/// bottleneck, derives an overall bottleneck-anchored confidence score, and
/// emits deterministic risk alerts including `Prior Biomarker Hit / Clinical Miss`.
pub fn evaluate_translational_chain(input: &TranslationalChainInput) -> TranslationalChainAudit {
    let mut alerts = Vec::new();

    let l1 = eval_link1_exposure(&input.link1_exposure, &mut alerts);
    let l2 = eval_link2_target_engagement(&input.link2_target_engagement, &mut alerts);
    let l3 = eval_link3_pd_biomarker(&input.link3_pd_biomarker);
    let (l4, resolved_surrogate_id) = eval_link4_surrogacy(&input.link4_surrogacy, &mut alerts);

    if !input.link1_exposure.measured_in_humans && !input.link2_target_engagement.measured_in_humans
    {
        alerts.push(TranslationalAlert {
            kind: TranslationalAlertKind::UnverifiedHumanTranslation,
            severity: AlertSeverity::Moderate,
            title: "Preclinical-Only PK & Target Engagement".into(),
            detail: "Neither unbound exposure nor target engagement has been measured in humans."
                .into(),
        });
    }

    let links = vec![l1, l2, l3, l4];

    // Identify weakest link (strict minimum score; ties keep earliest link in chain order).
    let mut weakest = &links[0];
    for assessment in &links[1..] {
        if assessment.score < weakest.score {
            weakest = assessment;
        }
    }
    let weakest_link = weakest.link;
    let weakest_link_score = weakest.score;

    let mean_score = (links[0].score + links[1].score + links[2].score + links[3].score) / dec!(4);
    // Bottleneck-anchored confidence: a translational chain is only as strong as its
    // weakest link, so cap overall confidence at weakest_link_score + 15.
    let blended = (weakest_link_score * dec!(0.55)) + (mean_score * dec!(0.45));
    let overall_confidence_score = clamp_score(blended.min(weakest_link_score + dec!(15)));

    let has_critical_alert = alerts.iter().any(|a| a.severity == AlertSeverity::Critical);
    let overall_tier = if overall_confidence_score >= dec!(75) && !has_critical_alert {
        TranslationalConfidenceTier::High
    } else if overall_confidence_score >= dec!(55) && !has_critical_alert {
        TranslationalConfidenceTier::Moderate
    } else if overall_confidence_score >= dec!(35) {
        TranslationalConfidenceTier::Low
    } else {
        TranslationalConfidenceTier::CriticalRisk
    };

    TranslationalChainAudit {
        program_name: input.program_name.clone(),
        links,
        weakest_link,
        weakest_link_score,
        overall_confidence_score,
        overall_tier,
        resolved_surrogate_id,
        alerts,
    }
}

// ---------------------------------------------------------------------------
// 3. Structured Preclinical Study Trap Rubric
// ---------------------------------------------------------------------------

/// Audit a preclinical efficacy study against common translational traps.
///
/// Scores 6 deterministic rubric domains summing to 100 points:
/// 1. Dosing Regimen (20 pts) — prophylactic vs therapeutic dosing
/// 2. Exposure Multiple (20 pts) — mouse-vs-human AUC multiple (>10x critical flag)
/// 3. Animal Model Validity (20 pts) — humanized/PDX/syngeneic vs subcutaneous xenograft
/// 4. Species Target Homology & Cross-Reactivity (15 pts)
/// 5. Experimental Rigor (15 pts) — blinding, randomization, sample size, power
/// 6. Vehicle & Formulation Integrity (10 pts)
pub fn audit_preclinical_study(input: &PreclinicalStudyInput) -> PreclinicalTrapAudit {
    let mut domain_scores = Vec::with_capacity(6);
    let mut red_flags = Vec::new();

    // Domain 1: Dosing Timing (max 20)
    let (dosing_score, dosing_assessment) = match input.dosing_regimen {
        PreclinicalDosingRegimen::TherapeuticEstablishedDisease => (
            dec!(20),
            "Therapeutic dosing after established disease".into(),
        ),
        PreclinicalDosingRegimen::EarlyIntervention => (
            dec!(12),
            "Early-intervention dosing; confirm activity in established disease".into(),
        ),
        PreclinicalDosingRegimen::Prophylactic => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::ProphylacticDosing,
                severity: AlertSeverity::Critical,
                title: "Prophylactic Dosing Trap".into(),
                detail: "Drug was dosed prior to or concurrent with disease induction rather than in established disease, heavily inflating preclinical efficacy.".into(),
            });
            (
                dec!(2),
                "Prophylactic dosing before disease establishment".into(),
            )
        }
        PreclinicalDosingRegimen::Unknown => (
            dec!(8),
            "Dosing timing relative to disease onset not reported".into(),
        ),
    };
    domain_scores.push(PreclinicalDomainScore {
        domain_key: "dosing_regimen".into(),
        label: "Dosing Timing (Therapeutic vs Prophylactic)".into(),
        score: dosing_score,
        max_score: dec!(20),
        assessment: dosing_assessment,
    });

    // Domain 2: Mouse-vs-Human AUC Exposure Multiple (max 20)
    let (auc_score, auc_assessment) = match input.mouse_to_human_auc_multiple {
        Some(mult) if mult <= dec!(2.0) => (
            dec!(20),
            format!("Clinically achievable exposure ({mult}x human AUC)"),
        ),
        Some(mult) if mult <= dec!(5.0) => (
            dec!(15),
            format!("Moderately elevated preclinical exposure ({mult}x human AUC)"),
        ),
        Some(mult) if mult <= dec!(10.0) => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::ExcessiveExposureMultiple,
                severity: AlertSeverity::Moderate,
                title: "Elevated Preclinical Exposure Multiple (>5x)".into(),
                detail: format!(
                    "Preclinical efficacy required {mult}x projected human AUC; verify human therapeutic window."
                ),
            });
            (
                dec!(9),
                format!("Elevated preclinical exposure ({mult}x human AUC)"),
            )
        }
        Some(mult) => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::ExcessiveExposureMultiple,
                severity: AlertSeverity::Critical,
                title: "Supraphysiologic Exposure Multiple (>10x Human AUC)".into(),
                detail: format!(
                    "Preclinical efficacy required {mult}x projected human clinical AUC (>10x threshold), indicating severe translational exposure risk."
                ),
            });
            (
                dec!(2),
                format!("Supraphysiologic exposure ({mult}x human AUC > 10x limit)"),
            )
        }
        None => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::ExcessiveExposureMultiple,
                severity: AlertSeverity::Moderate,
                title: "Unreported Mouse-to-Human AUC Multiple".into(),
                detail:
                    "Preclinical exposure was not benchmarked against projected human clinical AUC."
                        .into(),
            });
            (dec!(8), "Mouse-to-human AUC multiple not reported".into())
        }
    };
    domain_scores.push(PreclinicalDomainScore {
        domain_key: "exposure_multiple".into(),
        label: "Mouse-vs-Human AUC Exposure Multiple".into(),
        score: auc_score,
        max_score: dec!(20),
        assessment: auc_assessment,
    });

    // Domain 3: Animal Model Validity (max 20)
    let (model_score, model_assessment) = match input.animal_model {
        PreclinicalAnimalModel::HumanizedTransgenic => (
            dec!(20),
            "Humanized / transgenic target model with high translational relevance".into(),
        ),
        PreclinicalAnimalModel::Pdx => (
            dec!(18),
            "Patient-derived xenograft (PDX) preserves human tumor heterogeneity".into(),
        ),
        PreclinicalAnimalModel::Syngeneic => (
            dec!(18),
            "Syngeneic immunocompetent model preserves host immune microenvironment".into(),
        ),
        PreclinicalAnimalModel::Orthotopic => (
            dec!(16),
            "Orthotopic model reflects native tissue microenvironment".into(),
        ),
        PreclinicalAnimalModel::SubcutaneousXenograft => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::WeakAnimalModel,
                severity: AlertSeverity::High,
                title: "Subcutaneous Cell-Line Xenograft Limitation".into(),
                detail: "Immunodeficient subcutaneous cell-line xenografts poorly recapitulate human stroma, immunity, and clinical response rates.".into(),
            });
            (
                dec!(8),
                "Subcutaneous cell-line xenograft has low clinical predictive validity".into(),
            )
        }
        PreclinicalAnimalModel::ChemicalInduced => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::WeakAnimalModel,
                severity: AlertSeverity::High,
                title: "Chemical-Induced Acute Model Limitation".into(),
                detail: "Acute chemical-induced models (e.g., bleomycin, DSS, CCl4) often fail to mirror chronic human pathophysiology.".into(),
            });
            (
                dec!(6),
                "Chemical-induced acute model poorly reflects chronic human disease".into(),
            )
        }
        PreclinicalAnimalModel::InVitroOnly => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::WeakAnimalModel,
                severity: AlertSeverity::Critical,
                title: "In-Vitro-Only Evidence (No In Vivo Model)".into(),
                detail: "Efficacy claim lacks in vivo validation in an animal disease model."
                    .into(),
            });
            (dec!(0), "No in vivo animal efficacy model".into())
        }
        PreclinicalAnimalModel::Unknown => (dec!(8), "Animal model class not specified".into()),
    };
    domain_scores.push(PreclinicalDomainScore {
        domain_key: "animal_model".into(),
        label: "Animal Model Validity".into(),
        score: model_score,
        max_score: dec!(20),
        assessment: model_assessment,
    });

    // Domain 4: Species Target Homology & Cross-Reactivity (max 15)
    let mut homology_score = match input.species_target_homology_pct {
        Some(pct) if pct >= dec!(90) => dec!(10),
        Some(pct) if pct >= dec!(80) => dec!(7),
        Some(pct) => {
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::SpeciesHomologyMismatch,
                severity: AlertSeverity::High,
                title: "Low Species Target Homology (<80%)".into(),
                detail: format!(
                    "Animal-to-human target homology is {pct}% (<80%), risking binding affinity or pathway divergence."
                ),
            });
            dec!(2)
        }
        None => dec!(5),
    };

    match input.cross_reactivity_confirmed {
        Some(true) => homology_score += dec!(5),
        Some(false) => {
            homology_score = homology_score.min(dec!(2));
            red_flags.push(PreclinicalRedFlag {
                kind: PreclinicalTrapKind::SpeciesHomologyMismatch,
                severity: AlertSeverity::Critical,
                title: "Absent Species Target Cross-Reactivity".into(),
                detail: "Drug is confirmed NOT to cross-react with the host species target; on-target safety and host-compartment pharmacology cannot be assessed in this model.".into(),
            });
        }
        None => {
            homology_score += dec!(2);
        }
    }
    let homology_score = homology_score.min(dec!(15));
    let homology_assessment = format!(
        "Homology: {}, cross-reactivity confirmed: {}.",
        input
            .species_target_homology_pct
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "unknown".into()),
        input
            .cross_reactivity_confirmed
            .map(|b| b.to_string())
            .unwrap_or_else(|| "unknown".into())
    );
    domain_scores.push(PreclinicalDomainScore {
        domain_key: "species_homology".into(),
        label: "Species Target Homology & Cross-Reactivity".into(),
        score: homology_score,
        max_score: dec!(15),
        assessment: homology_assessment,
    });

    // Domain 5: Experimental Rigor — Blinding, Randomization, Sample Size, Power (max 15)
    let mut rigor_score = Decimal::ZERO;
    let mut rigor_issues = Vec::new();

    match input.blinded {
        Some(true) => rigor_score += dec!(4),
        Some(false) => rigor_issues.push("unblinded outcome assessment".to_string()),
        None => {
            rigor_score += dec!(1);
            rigor_issues.push("blinding not reported".to_string());
        }
    }

    match input.randomized {
        Some(true) => rigor_score += dec!(4),
        Some(false) => rigor_issues.push("not randomized".to_string()),
        None => {
            rigor_score += dec!(1);
            rigor_issues.push("randomization not reported".to_string());
        }
    }

    match input.sample_size_per_arm {
        Some(n) if n >= 10 => rigor_score += dec!(5),
        Some(n) if n >= 6 => {
            rigor_score += dec!(3);
            rigor_issues.push(format!("modest sample size (n={n}/arm; target >=10)"));
        }
        Some(n) => {
            rigor_issues.push(format!("severely underpowered sample size (n={n}/arm < 6)"));
        }
        None => {
            rigor_score += dec!(1);
            rigor_issues.push("sample size per arm not reported".to_string());
        }
    }

    if input.power_calculation_reported == Some(true) {
        rigor_score += dec!(2);
    }

    if input.blinded == Some(false)
        || input.randomized == Some(false)
        || input.sample_size_per_arm.is_some_and(|n| n < 6)
    {
        red_flags.push(PreclinicalRedFlag {
            kind: PreclinicalTrapKind::ExperimentalRigorDeficit,
            severity: AlertSeverity::High,
            title: "Preclinical Experimental Rigor Deficit".into(),
            detail: format!("Study design deficiencies: {}.", rigor_issues.join("; ")),
        });
    } else if !rigor_issues.is_empty() {
        red_flags.push(PreclinicalRedFlag {
            kind: PreclinicalTrapKind::ExperimentalRigorDeficit,
            severity: AlertSeverity::Moderate,
            title: "Incomplete Preclinical Rigor Reporting".into(),
            detail: format!("Potential rigor gaps: {}.", rigor_issues.join("; ")),
        });
    }

    let rigor_assessment = if rigor_issues.is_empty() {
        "Blinded, randomized, adequately powered study design".into()
    } else {
        format!("Issues: {}", rigor_issues.join("; "))
    };
    domain_scores.push(PreclinicalDomainScore {
        domain_key: "experimental_rigor".into(),
        label: "Experimental Rigor (Blinding, Randomization, Sample Size)".into(),
        score: rigor_score,
        max_score: dec!(15),
        assessment: rigor_assessment,
    });

    // Domain 6: Vehicle / Formulation Integrity (max 10)
    let (vehicle_score, vehicle_assessment) = if input.vehicle_or_formulation_artifact {
        let note = if input.vehicle_notes.trim().is_empty() {
            "Efficacy potentially confounded by vehicle toxicity, non-translatable solvent, or formulation artifact.".to_string()
        } else {
            input.vehicle_notes.trim().to_string()
        };
        red_flags.push(PreclinicalRedFlag {
            kind: PreclinicalTrapKind::VehicleFormulationArtifact,
            severity: AlertSeverity::High,
            title: "Vehicle / Formulation Artifact".into(),
            detail: note.clone(),
        });
        (dec!(0), note)
    } else {
        (
            dec!(10),
            "No vehicle or formulation artifact identified".into(),
        )
    };
    domain_scores.push(PreclinicalDomainScore {
        domain_key: "vehicle_formulation".into(),
        label: "Vehicle & Formulation Integrity".into(),
        score: vehicle_score,
        max_score: dec!(10),
        assessment: vehicle_assessment,
    });

    let rubric_score = clamp_score(domain_scores.iter().map(|d| d.score).sum());
    let critical_count = red_flags
        .iter()
        .filter(|f| f.severity == AlertSeverity::Critical)
        .count();

    let translatability_tier = if critical_count >= 2 || rubric_score < dec!(40) {
        PreclinicalTranslatabilityTier::HighTrapRisk
    } else if critical_count == 1 || rubric_score < dec!(60) {
        PreclinicalTranslatabilityTier::Low
    } else if rubric_score < dec!(80) {
        PreclinicalTranslatabilityTier::Moderate
    } else {
        PreclinicalTranslatabilityTier::High
    };

    PreclinicalTrapAudit {
        study_label: input.study_label.clone(),
        rubric_score,
        translatability_tier,
        domain_scores,
        red_flags,
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn seeded_registry_has_at_least_25_unique_entries_across_all_areas() {
        let registry = seeded_surrogate_registry();
        assert!(
            registry.len() >= 25,
            "expected >= 25 seeded surrogates, got {}",
            registry.len()
        );

        let mut ids = HashSet::new();
        let mut areas = HashSet::new();
        for item in &registry {
            assert!(ids.insert(item.id.clone()), "duplicate id: {}", item.id);
            assert!(
                item.r_squared_to_clinical >= Decimal::ZERO
                    && item.r_squared_to_clinical <= Decimal::ONE,
                "invalid R^2 for {}: {}",
                item.id,
                item.r_squared_to_clinical
            );
            assert!(!item.rationale.trim().is_empty());
            areas.insert(item.therapeutic_area);
        }

        for area in SurrogateTherapeuticArea::ALL {
            assert!(
                areas.contains(&area),
                "missing seeded surrogates for area {area}"
            );
        }
    }

    #[test]
    fn lookup_surrogate_resolves_by_id_alias_and_case_insensitive_name() {
        let mrd = lookup_surrogate("MRD").expect("MRD alias");
        assert_eq!(mrd.id, "mrd_hematology");
        assert_eq!(
            mrd.fda_precedent_strength,
            FdaPrecedentStrength::ReasonablyLikely
        );

        let ldl = lookup_surrogate("ldl-c").expect("LDL-C alias");
        assert_eq!(ldl.id, "ldl_c_ascvd");
        assert_eq!(ldl.fda_precedent_strength, FdaPrecedentStrength::Validated);

        let hdl = lookup_surrogate("hdl_c_cetp").expect("HDL-C id");
        assert_eq!(
            hdl.fda_precedent_strength,
            FdaPrecedentStrength::FailedHistorical
        );
        assert!(!hdl.historical_class_misses.is_empty());

        assert!(lookup_surrogate("   ").is_none());
        assert!(lookup_surrogate("nonexistent_biomarker_xyz").is_none());
    }

    #[test]
    fn surrogates_by_therapeutic_area_filters_cleanly() {
        let onc = surrogates_by_therapeutic_area(SurrogateTherapeuticArea::Oncology);
        assert!(onc.len() >= 5);
        assert!(
            onc.iter()
                .all(|e| e.therapeutic_area == SurrogateTherapeuticArea::Oncology)
        );
    }

    #[test]
    fn strong_four_link_chain_scores_high_with_no_critical_alerts() {
        let input = TranslationalChainInput {
            program_name: "PCSK9-Next".into(),
            link1_exposure: Link1ExposureInput {
                cmin_u_over_ic90: Some(dec!(3.5)),
                measured_in_humans: true,
                ..Default::default()
            },
            link2_target_engagement: Link2TargetEngagementInput {
                receptor_occupancy_pct: Some(dec!(92)),
                target_threshold_pct: Some(dec!(80)),
                direct_disease_tissue_assay: true,
                measured_in_humans: true,
                ..Default::default()
            },
            link3_pd_biomarker: Link3PdBiomarkerInput {
                biomarker_name: "LDL-C".into(),
                observed_modulation_pct: Some(dec!(62)),
                meaningful_threshold_pct: Some(dec!(50)),
                dose_response_confirmed: true,
                placebo_adjusted_stat_sig: true,
                assay_reproducible: true,
                ..Default::default()
            },
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some("LDL-C".into()),
                genetic_causal_validation: true,
                ..Default::default()
            },
        };

        let audit = evaluate_translational_chain(&input);
        assert_eq!(audit.links.len(), 4);
        assert_eq!(audit.resolved_surrogate_id.as_deref(), Some("ldl_c_ascvd"));
        assert_eq!(audit.overall_tier, TranslationalConfidenceTier::High);
        assert!(audit.overall_confidence_score >= dec!(85));
        assert!(audit.alerts.is_empty());
        assert!(audit.links.iter().all(|l| l.status == LinkStatus::Strong));
    }

    #[test]
    fn weakest_link_bottleneck_drags_down_overall_confidence() {
        // Links 1, 2, and 3 are strong, but Link 4 is HDL-C (FailedHistorical).
        let input = TranslationalChainInput {
            program_name: "CETP-Fail".into(),
            link1_exposure: Link1ExposureInput {
                cmin_u_over_ic90: Some(dec!(4.0)),
                measured_in_humans: true,
                ..Default::default()
            },
            link2_target_engagement: Link2TargetEngagementInput {
                receptor_occupancy_pct: Some(dec!(95)),
                direct_disease_tissue_assay: true,
                measured_in_humans: true,
                ..Default::default()
            },
            link3_pd_biomarker: Link3PdBiomarkerInput {
                biomarker_name: "HDL-C".into(),
                observed_modulation_pct: Some(dec!(90)),
                meaningful_threshold_pct: Some(dec!(30)),
                dose_response_confirmed: true,
                placebo_adjusted_stat_sig: true,
                assay_reproducible: true,
                ..Default::default()
            },
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some("HDL-C".into()),
                ..Default::default()
            },
        };

        let audit = evaluate_translational_chain(&input);
        assert_eq!(
            audit.weakest_link,
            TranslationalLink::BiomarkerToClinicalSurrogacy
        );
        assert!(audit.weakest_link_score <= dec!(18));
        // Overall confidence must be bottleneck-capped near weakest link.
        assert!(audit.overall_confidence_score <= audit.weakest_link_score + dec!(15));
        assert_eq!(
            audit.overall_tier,
            TranslationalConfidenceTier::CriticalRisk
        );

        let alert = audit
            .alerts
            .iter()
            .find(|a| a.kind == TranslationalAlertKind::PriorBiomarkerHitClinicalMiss)
            .expect("must emit Prior Biomarker Hit / Clinical Miss alert");
        assert_eq!(alert.title, "Prior Biomarker Hit / Clinical Miss");
        assert_eq!(alert.severity, AlertSeverity::Critical);
    }

    #[test]
    fn custom_historical_class_miss_triggers_prior_biomarker_hit_alert() {
        let input = TranslationalChainInput {
            program_name: "Novel-CNS".into(),
            link1_exposure: Link1ExposureInput {
                cmin_u_over_ic90: Some(dec!(1.5)),
                requires_cns_penetration: true,
                tissue_kp_uu: Some(dec!(0.05)),
                measured_in_humans: true,
                ..Default::default()
            },
            link2_target_engagement: Link2TargetEngagementInput {
                receptor_occupancy_pct: Some(dec!(85)),
                direct_disease_tissue_assay: false,
                measured_in_humans: true,
                ..Default::default()
            },
            link3_pd_biomarker: Link3PdBiomarkerInput {
                biomarker_name: "CSF TargetX".into(),
                observed_modulation_pct: Some(dec!(70)),
                dose_response_confirmed: true,
                placebo_adjusted_stat_sig: true,
                assay_reproducible: true,
                ..Default::default()
            },
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some("CSF TargetX".into()),
                r_squared_override: Some(dec!(0.30)),
                fda_precedent_override: Some(FdaPrecedentStrength::Exploratory),
                prior_class_biomarker_hits_with_clinical_miss: vec![HistoricalClassMiss {
                    drug_or_class: "Competitor-1".into(),
                    biomarker_outcome: "75% CSF TargetX reduction".into(),
                    clinical_outcome: "Missed Phase 2b primary cognitive endpoint".into(),
                    year: Some(2024),
                }],
                ..Default::default()
            },
        };

        let audit = evaluate_translational_chain(&input);
        assert!(
            audit
                .alerts
                .iter()
                .any(|a| a.kind == TranslationalAlertKind::PriorBiomarkerHitClinicalMiss)
        );
        assert!(
            audit
                .alerts
                .iter()
                .any(|a| a.kind == TranslationalAlertKind::CnsExposureMismatch)
        );
        assert!(
            audit
                .alerts
                .iter()
                .any(|a| a.kind == TranslationalAlertKind::PeripheralOnlyTargetEngagement)
        );
        assert!(
            audit
                .alerts
                .iter()
                .any(|a| a.kind == TranslationalAlertKind::WeakSurrogateCorrelation)
        );
    }

    #[test]
    fn preclinical_rigorous_study_scores_high_with_no_red_flags() {
        let input = PreclinicalStudyInput {
            study_label: "PDX-Established-01".into(),
            dosing_regimen: PreclinicalDosingRegimen::TherapeuticEstablishedDisease,
            mouse_to_human_auc_multiple: Some(dec!(1.8)),
            animal_model: PreclinicalAnimalModel::Pdx,
            species_target_homology_pct: Some(dec!(95)),
            cross_reactivity_confirmed: Some(true),
            blinded: Some(true),
            randomized: Some(true),
            sample_size_per_arm: Some(12),
            power_calculation_reported: Some(true),
            vehicle_or_formulation_artifact: false,
            vehicle_notes: String::new(),
        };

        let audit = audit_preclinical_study(&input);
        assert_eq!(audit.domain_scores.len(), 6);
        assert_eq!(audit.rubric_score, dec!(98));
        assert_eq!(
            audit.translatability_tier,
            PreclinicalTranslatabilityTier::High
        );
        assert!(audit.red_flags.is_empty());
    }

    #[test]
    fn preclinical_trap_rubric_flags_all_six_major_traps() {
        let input = PreclinicalStudyInput {
            study_label: "Classic-Trap-Study".into(),
            dosing_regimen: PreclinicalDosingRegimen::Prophylactic,
            mouse_to_human_auc_multiple: Some(dec!(14.5)),
            animal_model: PreclinicalAnimalModel::SubcutaneousXenograft,
            species_target_homology_pct: Some(dec!(68)),
            cross_reactivity_confirmed: Some(false),
            blinded: Some(false),
            randomized: Some(false),
            sample_size_per_arm: Some(4),
            power_calculation_reported: Some(false),
            vehicle_or_formulation_artifact: true,
            vehicle_notes: "High-DMSO IP vehicle caused weight loss in control arm".into(),
        };

        let audit = audit_preclinical_study(&input);
        assert_eq!(
            audit.translatability_tier,
            PreclinicalTranslatabilityTier::HighTrapRisk
        );
        assert!(audit.rubric_score < dec!(20));

        let kinds: HashSet<PreclinicalTrapKind> = audit.red_flags.iter().map(|f| f.kind).collect();
        assert!(kinds.contains(&PreclinicalTrapKind::ProphylacticDosing));
        assert!(kinds.contains(&PreclinicalTrapKind::ExcessiveExposureMultiple));
        assert!(kinds.contains(&PreclinicalTrapKind::WeakAnimalModel));
        assert!(kinds.contains(&PreclinicalTrapKind::SpeciesHomologyMismatch));
        assert!(kinds.contains(&PreclinicalTrapKind::ExperimentalRigorDeficit));
        assert!(kinds.contains(&PreclinicalTrapKind::VehicleFormulationArtifact));
    }

    #[test]
    fn preclinical_auc_multiple_threshold_distinguishes_5x_and_10x() {
        let base = PreclinicalStudyInput {
            study_label: "AUC-Check".into(),
            dosing_regimen: PreclinicalDosingRegimen::TherapeuticEstablishedDisease,
            animal_model: PreclinicalAnimalModel::Syngeneic,
            species_target_homology_pct: Some(dec!(92)),
            cross_reactivity_confirmed: Some(true),
            blinded: Some(true),
            randomized: Some(true),
            sample_size_per_arm: Some(10),
            power_calculation_reported: Some(true),
            ..Default::default()
        };

        let mut at_8x = base.clone();
        at_8x.mouse_to_human_auc_multiple = Some(dec!(8.0));
        let audit_8x = audit_preclinical_study(&at_8x);
        let flag_8x = audit_8x
            .red_flags
            .iter()
            .find(|f| f.kind == PreclinicalTrapKind::ExcessiveExposureMultiple)
            .expect("8x should emit moderate flag");
        assert_eq!(flag_8x.severity, AlertSeverity::Moderate);

        let mut at_12x = base;
        at_12x.mouse_to_human_auc_multiple = Some(dec!(12.0));
        let audit_12x = audit_preclinical_study(&at_12x);
        let flag_12x = audit_12x
            .red_flags
            .iter()
            .find(|f| f.kind == PreclinicalTrapKind::ExcessiveExposureMultiple)
            .expect("12x should emit critical flag");
        assert_eq!(flag_12x.severity, AlertSeverity::Critical);
        assert_eq!(
            audit_12x.translatability_tier,
            PreclinicalTranslatabilityTier::Low
        );
    }

    #[test]
    fn unverified_chain_marks_all_links_unverified_and_emits_preclinical_only_alert() {
        let input = TranslationalChainInput {
            program_name: "Early-Preclinical".into(),
            ..Default::default()
        };
        let audit = evaluate_translational_chain(&input);
        assert!(
            audit
                .links
                .iter()
                .all(|l| l.status == LinkStatus::Unverified)
        );
        assert_eq!(audit.weakest_link, TranslationalLink::FreeDrugExposure);
        assert_eq!(
            audit.overall_tier,
            TranslationalConfidenceTier::CriticalRisk
        );
        assert!(
            audit
                .alerts
                .iter()
                .any(|a| a.kind == TranslationalAlertKind::UnverifiedHumanTranslation)
        );
    }

    #[test]
    fn link1_exposure_bottleneck_identifies_free_drug_exposure_as_weakest_link() {
        let input = TranslationalChainInput {
            program_name: "Low-Exposure-Kinase".into(),
            link1_exposure: Link1ExposureInput {
                cmin_u_over_ic90: Some(dec!(0.10)),
                measured_in_humans: true,
                ..Default::default()
            },
            link2_target_engagement: Link2TargetEngagementInput {
                receptor_occupancy_pct: Some(dec!(85)),
                direct_disease_tissue_assay: true,
                measured_in_humans: true,
                ..Default::default()
            },
            link3_pd_biomarker: Link3PdBiomarkerInput {
                biomarker_name: "HbA1c".into(),
                observed_modulation_pct: Some(dec!(65)),
                dose_response_confirmed: true,
                placebo_adjusted_stat_sig: true,
                assay_reproducible: true,
                ..Default::default()
            },
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some("PASI90".into()),
                ..Default::default()
            },
        };

        let audit = evaluate_translational_chain(&input);
        assert_eq!(audit.weakest_link, TranslationalLink::FreeDrugExposure);
        assert_eq!(audit.weakest_link_score, dec!(10));
        assert_eq!(audit.links[0].status, LinkStatus::Broken);
        assert!(audit.overall_confidence_score <= dec!(25));
    }

    #[test]
    fn amyloid_pet_registry_entry_fires_historical_concordance_alert() {
        let input = TranslationalChainInput {
            program_name: "Abeta-mAb".into(),
            link1_exposure: Link1ExposureInput {
                cmin_u_over_ic90: Some(dec!(1.5)),
                requires_cns_penetration: true,
                tissue_kp_uu: Some(dec!(0.35)),
                measured_in_humans: true,
                ..Default::default()
            },
            link2_target_engagement: Link2TargetEngagementInput {
                receptor_occupancy_pct: Some(dec!(85)),
                direct_disease_tissue_assay: true,
                measured_in_humans: true,
                ..Default::default()
            },
            link3_pd_biomarker: Link3PdBiomarkerInput {
                biomarker_name: "Amyloid PET".into(),
                observed_modulation_pct: Some(dec!(75)),
                dose_response_confirmed: true,
                placebo_adjusted_stat_sig: true,
                assay_reproducible: true,
                ..Default::default()
            },
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some("amyloid PET".into()),
                ..Default::default()
            },
        };

        let audit = evaluate_translational_chain(&input);
        assert_eq!(
            audit.resolved_surrogate_id.as_deref(),
            Some("amyloid_pet_ad")
        );
        let alert = audit
            .alerts
            .iter()
            .find(|a| a.kind == TranslationalAlertKind::PriorBiomarkerHitClinicalMiss)
            .expect("amyloid PET should fire Prior Biomarker Hit / Clinical Miss");
        assert_eq!(alert.title, "Prior Biomarker Hit / Clinical Miss");
        assert_eq!(alert.severity, AlertSeverity::Critical);
    }

    #[test]
    fn json_serde_roundtrip_preserves_decimal_precision() {
        let chain_audit = evaluate_translational_chain(&TranslationalChainInput {
            program_name: "Serde-Check".into(),
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some("MRD".into()),
                ..Default::default()
            },
            ..Default::default()
        });
        let json = serde_json::to_string(&chain_audit).expect("serialize chain audit");
        let parsed: TranslationalChainAudit =
            serde_json::from_str(&json).expect("deserialize chain audit");
        assert_eq!(parsed, chain_audit);

        let trap_audit = audit_preclinical_study(&PreclinicalStudyInput {
            study_label: "Serde-Trap".into(),
            dosing_regimen: PreclinicalDosingRegimen::Prophylactic,
            mouse_to_human_auc_multiple: Some(dec!(11.25)),
            ..Default::default()
        });
        let trap_json = serde_json::to_string(&trap_audit).expect("serialize trap audit");
        let trap_parsed: PreclinicalTrapAudit =
            serde_json::from_str(&trap_json).expect("deserialize trap audit");
        assert_eq!(trap_parsed, trap_audit);
    }
}
