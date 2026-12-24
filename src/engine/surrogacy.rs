//! Biomarker Surrogacy Registry, 4-Link Translational Chain Auditor, and Preclinical Study Trap Rubric.

use rust_decimal::{Decimal, dec};

use crate::domain::surrogacy::{
    AlertSeverity,
    FdaPrecedentStrength::{self, *},
    HistoricalClassMiss, Link1ExposureInput, Link2TargetEngagementInput, Link3PdBiomarkerInput,
    Link4SurrogacyInput,
    LinkStatus::{self, *},
    PreclinicalAnimalModel as PAM, PreclinicalDomainScore, PreclinicalDosingRegimen as PDR,
    PreclinicalRedFlag, PreclinicalStudyInput, PreclinicalTranslatabilityTier as PTT,
    PreclinicalTrapAudit, PreclinicalTrapKind as PTK, SurrogateCalibrationEntry,
    SurrogateTherapeuticArea::{self, *},
    TranslationalAlert, TranslationalAlertKind as TAK, TranslationalChainAudit,
    TranslationalChainInput, TranslationalConfidenceTier as TCT, TranslationalLink as TL,
    TranslationalLinkAssessment,
};
use crate::engine::math::{clamp_score, pick};

fn miss(d: &str, b: &str, c: &str, year: Option<u16>) -> HistoricalClassMiss {
    HistoricalClassMiss {
        drug_or_class: d.into(),
        biomarker_outcome: b.into(),
        clinical_outcome: c.into(),
        year,
    }
}

#[allow(clippy::too_many_arguments)]
fn entry(
    id: &str,
    name: &str,
    aliases: &[&str],
    area: SurrogateTherapeuticArea,
    ctx: &str,
    ep: &str,
    r2: Decimal,
    fda: FdaPrecedentStrength,
    misses: Vec<HistoricalClassMiss>,
    rat: &str,
) -> SurrogateCalibrationEntry {
    SurrogateCalibrationEntry {
        id: id.into(),
        biomarker_name: name.into(),
        aliases: aliases.iter().map(|a| (*a).into()).collect(),
        therapeutic_area: area,
        indication_context: ctx.into(),
        clinical_endpoint: ep.into(),
        r_squared_to_clinical: r2,
        fda_precedent_strength: fda,
        historical_class_misses: misses,
        rationale: rat.into(),
    }
}

macro_rules! surrogates {
    ($(($id:expr, $name:expr, $aliases:expr, $area:expr, $ctx:expr, $ep:expr, $r2:expr, $str:expr, [$(($d:expr, $b:expr, $c:expr, $y:expr)),*], $rat:expr));* $(;)?) => {
        vec![$(entry($id, $name, $aliases, $area, $ctx, $ep, $r2, $str, vec![$(miss($d, $b, $c, $y)),*], $rat)),*]
    };
}

pub fn seeded_surrogate_registry() -> Vec<SurrogateCalibrationEntry> {
    surrogates! {
        ("mrd_hematology", "Minimal Residual Disease (MRD) Negativity", &["MRD", "MRD-CR", "uMRD"], Oncology, "Multiple myeloma, AML, ALL, CLL", "PFS / EFS / OS", dec!(0.78), ReasonablyLikely, [], "FDA ODAC (2024) unanimously backed MRD-CR as an Accelerated Approval endpoint in multiple myeloma based on meta-analytic trial-level association with PFS/OS.");
        ("pcr_early_breast", "Pathologic Complete Response (pCR)", &["pCR", "tpCR"], Oncology, "Neoadjuvant high-risk early breast cancer (HER2+, TNBC)", "EFS / OS", dec!(0.42), ReasonablyLikely, [("NeoALTTO (lapatinib + trastuzumab)", "Doubled pCR rate vs trastuzumab alone", "Failed to significantly improve EFS/OS in confirmatory ALTTO trial", Some(2014))], "Strong patient-level prognostic marker, but modest trial-level R^2 (CTNeoBC); FDA accepts pCR for Accelerated Approval only with mandatory EFS/OS confirmation.");
        ("orr_solid_tumors", "Objective Response Rate (ORR / RECIST)", &["ORR", "RECIST ORR", "cORR"], Oncology, "Refractory solid tumors (single-arm / randomized Phase 2)", "OS / PFS", dec!(0.38), ReasonablyLikely, [("PI3K inhibitors in indolent NHL / multiple solid-tumor ORR withdrawals", "High single-arm ORR (>40-60%)", "Confirmatory randomized trials showed neutral or detrimental OS", Some(2022))], "Frequent Accelerated Approval endpoint when paired with durability (DoR), but weak trial-level correlation with OS across many solid tumors.");
        ("psa50_mcrpc", "PSA50 Response (>=50% PSA Decline)", &["PSA50", "PSA90", "PSA response"], Oncology, "Metastatic castration-resistant prostate cancer (mCRPC)", "rPFS / OS", dec!(0.28), Exploratory, [("Prostate cancer vaccines & non-AR agents (e.g., cabozantinib COMET-1)", "Discordant PSA declines or bone-scan shifts", "Failed to improve OS in Phase 3", Some(2014))], "Useful early PD/activity signal for AR-axis therapies, but not accepted by FDA as a standalone registrational surrogate for OS.");
        ("ctdna_clearance", "Circulating Tumor DNA (ctDNA) Molecular Clearance", &["ctDNA", "ctDNA clearance", "MRD solid"], Oncology, "Adjuvant & metastatic solid tumors (CRC, NSCLC, bladder)", "DFS / OS", dec!(0.52), Exploratory, [], "Strong prognostic marker for recurrence and emerging enrichment biomarker, but lacks sufficient multi-trial R^2 for FDA registrational surrogacy.");
        ("lugano_cr_lymphoma", "Complete Metabolic Response (Lugano PET-CR)", &["PET-CR", "Lugano CR", "CMR"], Oncology, "Aggressive and indolent non-Hodgkin lymphoma / Hodgkin lymphoma", "PFS / OS", dec!(0.64), ReasonablyLikely, [], "End-of-induction PET-CR correlates meaningfully with durable remission and supports Accelerated Approval in relapsed/refractory lymphomas.");
        ("amyloid_pet_ad", "Amyloid-Beta PET Plaque Clearance (Centiloids)", &["amyloid PET", "Abeta PET", "Centiloid"], CnsNeurology, "Early Alzheimer's disease", "CDR-SB / cognitive decline", dec!(0.34), ReasonablyLikely, [("BACE inhibitors (verubecestat, atabecestat) & gantenerumab", "Substantial CSF Abeta lowering or partial amyloid plaque reduction", "Failed cognitive primary endpoints (some BACE inhibitors worsened cognition)", Some(2018)), ("Bapineuzumab / solanezumab", "Target engagement and modest amyloid biomarker shifts", "Failed Phase 3 cognitive endpoints", Some(2012))], "FDA granted Accelerated Approval (aducanumab, lecanemab) on deep plaque clearance (<20-25 Centiloids), but historical partial-clearance misses show strict threshold dependence.");
        ("p_tau217_ad", "Plasma p-tau217 Reduction", &["p-tau217", "ptau217", "plasma p-tau"], CnsNeurology, "Alzheimer's disease", "CDR-SB / iADRS", dec!(0.46), Exploratory, [], "High diagnostic accuracy for amyloid/tau pathology and responsive to anti-amyloid antibodies, but not yet validated as a standalone registrational surrogate.");
        ("nfl_neurodegeneration", "Neurofilament Light Chain (NfL) Reduction", &["NfL", "pNfL", "CSF NfL"], CnsNeurology, "SOD1-ALS and neurodegenerative disorders", "ALSFRS-R / survival / disability progression", dec!(0.58), ReasonablyLikely, [], "FDA accepted plasma NfL reduction as reasonably likely to predict clinical benefit for tofersen in SOD1-ALS; broader sporadic neurodegeneration surrogacy remains indication-specific.");
        ("mri_gd_lesions_ms", "Brain MRI Gd+ T1 / New T2 Lesions", &["MRI Gd+", "Gd+ lesions", "T2 lesions"], CnsNeurology, "Relapsing-remitting multiple sclerosis (RRMS)", "Annualized relapse rate (ARR)", dec!(0.81), Validated, [], "Well-established meta-analytic trial-level correlation with relapse rate in RRMS; does not strongly predict non-relapsing progressive disability (SPMS/PPMS).");
        ("csf_mhtt_hd", "CSF Mutant Huntingtin (mHTT) Lowering", &["mHTT", "CSF mHTT"], CnsNeurology, "Huntington's disease", "cUHDRS / TFC", dec!(0.15), FailedHistorical, [("Tominersen (GENERATION HD1)", "Dose-dependent 40-60% reduction in CSF mHTT", "Failed Phase 3 clinical endpoints; high-dose arm performed worse than placebo", Some(2021))], "Non-allele-selective ASO achieved robust CSF mHTT lowering yet worsened clinical outcomes, demonstrating major translational disconnect.");
        ("hba1c_t2d", "Glycated Hemoglobin (HbA1c)", &["HbA1c", "A1c"], Cardiometabolic, "Type 2 and Type 1 diabetes mellitus", "Microvascular complications", dec!(0.88), Validated, [("Rosiglitazone / muraglitazar", "Robust HbA1c reduction", "Elevated cardiovascular risk prompted FDA CVOT guidance", Some(2007))], "Gold-standard validated surrogate for glycemic control and microvascular risk; macrovascular CV safety still requires dedicated CVOT evaluation.");
        ("ldl_c_ascvd", "LDL Cholesterol (LDL-C) Lowering", &["LDL-C", "LDL"], Cardiometabolic, "Hypercholesterolemia / ASCVD", "MACE (CV death, MI, stroke)", dec!(0.86), Validated, [], "Extensive CTT meta-analyses and Mendelian randomization confirm ~22% MACE reduction per 1 mmol/L LDL-C lowering across statins, ezetimibe, and PCSK9i.");
        ("lpa_cvd", "Lipoprotein(a) [Lp(a)] Lowering", &["Lp(a)", "Lpa", "lipoprotein(a)"], Cardiometabolic, "Elevated Lp(a) atherosclerotic cardiovascular disease", "MACE", dec!(0.48), Exploratory, [], "Strong human genetic causality via LPA locus, but awaiting definitive Phase 3 CVOT confirmation (HORIZON / OCEAN(a)) to establish trial-level R^2.");
        ("hdl_c_cetp", "HDL Cholesterol (HDL-C) Elevation", &["HDL-C", "HDL"], Cardiometabolic, "ASCVD (CETP inhibitors / niacin)", "MACE", dec!(0.08), FailedHistorical, [("Torcetrapib (ILLUMINATE)", "Raised HDL-C by ~72%", "Increased all-cause mortality and MACE; trial terminated early", Some(2006)), ("Dalcetrapib / evacetrapib / niacin (AIM-HIGH, HPS2-THRIVE)", "Raised HDL-C by 30-130%", "No reduction in MACE in large Phase 3 outcomes trials", Some(2016))], "Classic cautionary example of a strong observational epidemiologic correlate that failed Mendelian randomization and multiple Phase 3 RCTs.");
        ("sbp_hypertension", "Systolic Blood Pressure (SBP)", &["SBP", "BP", "blood pressure"], Cardiometabolic, "Essential hypertension", "Stroke / MACE / CV mortality", dec!(0.89), Validated, [], "One of the most rigorously validated FDA surrogate endpoints for traditional approval across diverse antihypertensive classes.");
        ("body_weight_obesity", "Percent Body Weight Reduction", &["body weight", "weight loss"], Cardiometabolic, "Chronic weight management / obesity", "MACE / cardiometabolic morbidity", dec!(0.74), Validated, [], "Accepted FDA traditional approval endpoint for chronic weight management; SELECT confirmed MACE reduction with GLP-1RA weight loss.");
        ("acr50_ra", "ACR50 / ACR20 Clinical Composite", &["ACR50", "ACR20", "ACR70"], Immunology, "Rheumatoid arthritis & psoriatic arthritis", "Long-term structural joint preservation / physical function", dec!(0.79), Validated, [], "Standard registrational primary endpoint in RA/PsA; validated against radiographic progression and HAQ-DI functional outcomes.");
        ("pasi90_psoriasis", "PASI 90 / PASI 75 Skin Clearance", &["PASI90", "PASI 90", "PASI75"], Immunology, "Moderate-to-severe plaque psoriasis", "Sustained disease remission & quality of life (DLQI)", dec!(0.85), Validated, [], "Direct, reproducible clinical-severity measure accepted by FDA/EMA for traditional approval in plaque psoriasis.");
        ("easi75_ad", "EASI-75 (Eczema Area and Severity Index)", &["EASI-75", "EASI75"], Immunology, "Moderate-to-severe atopic dermatitis", "Sustained itch/lesion control & QoL", dec!(0.82), Validated, [], "Established registrational endpoint paired with IGA 0/1 in atopic dermatitis trials.");
        ("fev1_asthma_copd", "Trough FEV1 (Forced Expiratory Volume in 1s)", &["FEV1", "trough FEV1"], Immunology, "Asthma and COPD", "Severe exacerbations / dyspnea", dec!(0.62), Validated, [], "Validated for bronchodilators and lung-function claims, though exacerbation reduction requires dedicated event-driven trials for anti-inflammatory biologics.");
        ("endoscopic_remission_ibd", "Endoscopic Remission / Mucosal Healing", &["endoscopic remission", "mucosal healing", "SES-CD"], Immunology, "Ulcerative colitis and Crohn's disease", "Colectomy-free survival / steroid-free clinical remission", dec!(0.72), Validated, [], "Co-primary registrational standard with symptomatic remission; strongly predicts durable steroid-free remission and reduced hospitalization.");
        ("fvc_ipf_neuromuscular", "Forced Vital Capacity (FVC) Decline", &["FVC", "ppFVC"], RareDisease, "Idiopathic pulmonary fibrosis (IPF) & neuromuscular diseases", "Respiratory failure / mortality", dec!(0.76), Validated, [], "Accepted FDA traditional approval endpoint in IPF (nintedanib, pirfenidone) and key respiratory functional endpoint in Pompe/DMD.");
        ("six_mwd_pah_rare", "6-Minute Walk Distance (6MWD)", &["6MWD", "6MWT"], RareDisease, "Pulmonary arterial hypertension (PAH) & rare neuromuscular/LSD", "Time to clinical worsening / mortality", dec!(0.54), Validated, [("Multiple PAH vasodilator trials (meta-analysis)", "Short-term 6MWD improvements of 20-40m", "Modest trial-level correlation with long-term clinical worsening events", Some(2012))], "FDA-accepted functional endpoint in PAH and rare myopathies, though short-term 6MWD gains only moderately predict long-term morbidity/mortality.");
        ("upcr_ckd_igan", "Urine Protein-to-Creatinine Ratio (uPCR) Reduction", &["uPCR", "proteinuria", "UPCR"], RareDisease, "IgA nephropathy (IgAN), FSGS, and proteinuric CKD", "eGFR slope / ESKD", dec!(0.71), ReasonablyLikely, [], "FDA accepts 9-month proteinuria (uPCR) reduction for Accelerated Approval in IgAN based on strong trial-level meta-analyses linking proteinuria to eGFR slope.");
        ("dystrophin_dmd", "Micro-Dystrophin / Dystrophin Expression (Western Blot)", &["dystrophin", "micro-dystrophin"], RareDisease, "Duchenne muscular dystrophy (DMD)", "NSAA / time to rise / ambulation", dec!(0.24), ReasonablyLikely, [("Elevidys (EMBARK Phase 3) & exon-skipping PMOs", "Confirmed micro-dystrophin / dystrophin expression on muscle biopsy", "EMBARK missed primary NSAA endpoint at Week 52 despite secondary motor signals", Some(2023))], "FDA granted Accelerated Approval on dystrophin expression as reasonably likely to predict benefit, but confirmatory functional trial concordance has been contentious.");
        ("gb3_fabry", "Renal Peritubular Capillary Gb3 Inclusions", &["Gb3", "GL-3", "lyso-Gb3"], RareDisease, "Fabry disease", "Renal/cardiac/cerebrovascular events", dec!(0.61), ReasonablyLikely, [], "Histologic clearance of microvascular Gb3 inclusions supported Accelerated Approval in Fabry disease (agalsidase beta, migalastat).");
        ("mash_fibrosis_biopsy", "MASH Resolution / >=1-Stage Fibrosis Improvement (Histology)", &["MASH fibrosis", "NASH biopsy", "fibrosis improvement"], LiverMash, "Non-cirrhotic MASH with F2-F3 fibrosis", "Progression to cirrhosis / liver-related mortality", dec!(0.66), ReasonablyLikely, [("Obeticholic acid (REGENERATE) & selonsertib / simtuzumab", "Met fibrosis surrogate or preclinical antifibrotic PD", "OCA received FDA CRL on benefit-risk; others failed biopsy/outcomes", Some(2023))], "FDA Subpart H Accelerated Approval endpoint (used by resmetirom); requires confirmatory outcomes trial showing reduced cirrhosis/decompensation.");
        ("mri_pdff_mash", "MRI-PDFF Liver Fat Reduction (>=30% Relative)", &["MRI-PDFF", "PDFF", "liver fat"], LiverMash, "MASH / MASLD Phase 2 proof-of-concept", "Histologic MASH resolution / fibrosis improvement", dec!(0.39), Exploratory, [("ACC / DGAT2 / FXR programs with strong liver fat reduction", ">=30-50% relative MRI-PDFF liver fat reduction in Phase 2a", "Failed to translate into >=1-stage histologic fibrosis improvement in Phase 2b/3", Some(2022))], "Sensitive Phase 2a PD marker for antisteatotic mechanisms, but insufficient alone to predict fibrosis regression.");
        ("elf_pro_c3_mash", "ELF Score / PRO-C3 Non-Invasive Fibrosis Biomarkers", &["ELF", "PRO-C3", "NIT fibrosis"], LiverMash, "MASH F2-F4 fibrosis", "Cirrhosis progression / liver-related events", dec!(0.44), Exploratory, [], "Prognostic for liver-related events in observational cohorts, but pharmacodynamic changes are not yet FDA-accepted as registrational surrogates.");
    }
}

pub fn lookup_surrogate(query: &str) -> Option<SurrogateCalibrationEntry> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let reg = seeded_surrogate_registry();
    reg.iter()
        .find(|e| {
            e.id.eq_ignore_ascii_case(&needle)
                || e.biomarker_name.eq_ignore_ascii_case(&needle)
                || e.aliases.iter().any(|a| a.eq_ignore_ascii_case(&needle))
        })
        .cloned()
        .or_else(|| {
            reg.into_iter().find(|e| {
                e.biomarker_name.to_ascii_lowercase().contains(&needle)
                    || e.aliases
                        .iter()
                        .any(|a| a.to_ascii_lowercase().contains(&needle))
            })
        })
}

pub fn surrogates_by_therapeutic_area(
    area: SurrogateTherapeuticArea,
) -> Vec<SurrogateCalibrationEntry> {
    seeded_surrogate_registry()
        .into_iter()
        .filter(|e| e.therapeutic_area == area)
        .collect()
}

fn status_from_score(s: Decimal, ok: bool) -> LinkStatus {
    if !ok {
        Unverified
    } else if s >= dec!(75) {
        Strong
    } else if s >= dec!(50) {
        Moderate
    } else {
        pick(s >= dec!(25), Weak, Broken)
    }
}

fn mk_link(
    link: TL,
    score: Decimal,
    ok: bool,
    summary: String,
    gaps: Vec<String>,
) -> TranslationalLinkAssessment {
    TranslationalLinkAssessment {
        link,
        score,
        status: status_from_score(score, ok),
        evidence_summary: summary,
        gaps,
    }
}

fn push_al(
    alts: &mut Vec<TranslationalAlert>,
    kind: TAK,
    severity: AlertSeverity,
    title: &str,
    detail: String,
) {
    alts.push(TranslationalAlert {
        kind,
        severity,
        title: title.into(),
        detail,
    });
}

fn eval_link1(
    inp: &Link1ExposureInput,
    alts: &mut Vec<TranslationalAlert>,
) -> TranslationalLinkAssessment {
    let mut gaps = Vec::new();
    let hp = inp.measured_in_humans;
    if inp.cmin_u_over_ic90.is_none() && inp.cmin_u_over_ic50.is_none() {
        gaps.push("Missing unbound exposure ratio (Cmin,u / IC90 or Cmin,u / IC50)".into());
        if !hp {
            gaps.push("No human PK exposure data available".into());
        }
        return mk_link(
            TL::FreeDrugExposure,
            dec!(15.00),
            false,
            "Unbound target-site exposure not yet quantified.".into(),
            gaps,
        );
    }
    let mut sc = if let Some(r9) = inp.cmin_u_over_ic90 {
        if r9 >= dec!(3.0) {
            dec!(95)
        } else if r9 >= dec!(1.0) {
            dec!(82)
        } else if r9 >= dec!(0.5) {
            dec!(55)
        } else if r9 >= dec!(0.2) {
            dec!(30)
        } else {
            gaps.push(format!(
                "Sub-therapeutic unbound trough exposure (Cmin,u / IC90 = {r9}x < 0.2x)"
            ));
            dec!(10)
        }
    } else if let Some(r5) = inp.cmin_u_over_ic50 {
        if r5 >= dec!(5.0) {
            dec!(88)
        } else if r5 >= dec!(3.0) {
            dec!(75)
        } else if r5 >= dec!(1.0) {
            dec!(50)
        } else {
            gaps.push(format!(
                "Unbound trough below cellular IC50 (Cmin,u / IC50 = {r5}x)"
            ));
            dec!(15)
        }
    } else {
        dec!(15)
    };

    if inp.requires_cns_penetration {
        match inp.tissue_kp_uu {
            Some(k) if k >= dec!(0.30) => {}
            Some(k) if k >= dec!(0.10) => {
                sc -= dec!(15);
                gaps.push(format!(
                    "Borderline CNS brain-to-plasma Kp,uu ({k}; target >= 0.30)"
                ));
            }
            Some(k) => {
                sc -= dec!(35);
                gaps.push(format!(
                    "Poor CNS penetration (Kp,uu = {k} < 0.10) limits brain free drug exposure"
                ));
                push_al(
                    alts,
                    TAK::CnsExposureMismatch,
                    AlertSeverity::High,
                    "CNS Exposure Mismatch (Low Kp,uu)",
                    format!(
                        "Program requires CNS penetration but unbound brain-to-plasma Kp,uu is {k} (< 0.10)."
                    ),
                );
            }
            None => {
                sc -= dec!(20);
                gaps.push("CNS program lacks measured brain/CSF Kp,uu partition data".into());
            }
        }
    }
    if !hp {
        sc -= dec!(15);
        gaps.push("Exposure relies on preclinical scaling rather than human PK".into());
    }
    let summary = inp
        .cmin_u_over_ic90
        .map(|r| format!("Cmin,u / IC90 = {r}x (human_pk={hp})."))
        .or_else(|| {
            inp.cmin_u_over_ic50
                .map(|r| format!("Cmin,u / IC50 = {r}x (human_pk={hp})."))
        })
        .unwrap_or_else(|| "Unbound exposure unverified.".into());
    mk_link(TL::FreeDrugExposure, clamp_score(sc), true, summary, gaps)
}

fn eval_link2(
    inp: &Link2TargetEngagementInput,
    alts: &mut Vec<TranslationalAlert>,
) -> TranslationalLinkAssessment {
    let mut gaps = Vec::new();
    let Some(ro) = inp.receptor_occupancy_pct else {
        gaps.push("No quantitative receptor occupancy / target engagement assay reported".into());
        return mk_link(
            TL::TargetEngagement,
            dec!(15.00),
            false,
            "Disease-tissue target engagement not yet demonstrated.".into(),
            gaps,
        );
    };
    let thr = inp
        .target_threshold_pct
        .filter(|&t| t > Decimal::ZERO)
        .unwrap_or(dec!(80));
    let ratio = ro / thr;
    let mut sc = if ratio >= dec!(1.0) {
        dec!(92)
    } else if ratio >= dec!(0.80) {
        dec!(72)
    } else if ratio >= dec!(0.50) {
        dec!(48)
    } else {
        gaps.push(format!(
            "Target engagement ({ro}%) falls well short of required threshold ({thr}%)"
        ));
        dec!(18)
    };
    let (dir, hum) = (inp.direct_disease_tissue_assay, inp.measured_in_humans);
    if !dir {
        sc -= dec!(22);
        gaps.push(
            "Target engagement measured in peripheral blood/PBMC rather than disease tissue".into(),
        );
        push_al(
            alts,
            TAK::PeripheralOnlyTargetEngagement,
            AlertSeverity::Moderate,
            "Peripheral-Only Target Engagement",
            format!(
                "Observed RO ({ro}%) was measured in peripheral compartment rather than directly in disease tissue."
            ),
        );
    }
    if !hum {
        sc -= dec!(15);
        gaps.push("Target engagement not yet confirmed in human subjects".into());
    }
    mk_link(
        TL::TargetEngagement,
        clamp_score(sc),
        true,
        format!("RO = {ro}% vs {thr}% threshold (direct_tissue={dir}, human={hum})."),
        gaps,
    )
}

fn eval_link3(inp: &Link3PdBiomarkerInput) -> TranslationalLinkAssessment {
    let mut gaps = Vec::new();
    let Some(m) = inp.observed_modulation_pct else {
        gaps.push("No quantitative PD biomarker modulation reported".into());
        return mk_link(
            TL::PdBiomarkerModulation,
            dec!(15.00),
            false,
            "Downstream PD biomarker modulation unverified.".into(),
            gaps,
        );
    };
    let thr = inp
        .meaningful_threshold_pct
        .filter(|&t| t > Decimal::ZERO)
        .unwrap_or(dec!(50));
    let ratio = m / thr;
    let mut sc = if ratio >= dec!(1.0) {
        dec!(75)
    } else if ratio >= dec!(0.70) {
        dec!(55)
    } else if ratio >= dec!(0.40) {
        dec!(35)
    } else {
        gaps.push(format!(
            "Observed PD modulation ({m}%) is below biologically meaningful threshold ({thr}%)"
        ));
        dec!(15)
    };
    let (dr, pbo) = (inp.dose_response_confirmed, inp.placebo_adjusted_stat_sig);
    if dr {
        sc += dec!(10);
    } else {
        gaps.push("Dose-response relationship on PD biomarker not confirmed".into());
    }
    if pbo {
        sc += dec!(10);
    } else {
        gaps.push("PD modulation lacks placebo-adjusted statistical significance".into());
    }
    if inp.assay_reproducible {
        sc += dec!(5);
    } else {
        sc -= dec!(10);
        gaps.push(
            "PD biomarker assay analytical reproducibility/validation not established".into(),
        );
    }
    let mk_n = pick(
        inp.biomarker_name.trim().is_empty(),
        "PD biomarker",
        inp.biomarker_name.trim(),
    );
    mk_link(
        TL::PdBiomarkerModulation,
        clamp_score(sc),
        true,
        format!("{mk_n} modulated by {m}% (threshold {thr}%, dose_response={dr}, pbo_sig={pbo})."),
        gaps,
    )
}

fn eval_link4(
    inp: &Link4SurrogacyInput,
    alts: &mut Vec<TranslationalAlert>,
) -> (TranslationalLinkAssessment, Option<String>) {
    let mut gaps = Vec::new();
    let matched = inp
        .surrogate_id_or_name
        .as_deref()
        .and_then(lookup_surrogate);
    let res_id = matched.as_ref().map(|e| e.id.clone());
    let r2 = inp
        .r_squared_override
        .or_else(|| matched.as_ref().map(|e| e.r_squared_to_clinical));
    let prec = inp
        .fda_precedent_override
        .or_else(|| matched.as_ref().map(|e| e.fda_precedent_strength));
    let mut misses = matched
        .as_ref()
        .map(|e| e.historical_class_misses.clone())
        .unwrap_or_default();
    misses.extend(inp.prior_class_biomarker_hits_with_clinical_miss.clone());
    let failed = prec == Some(FailedHistorical);

    if !misses.is_empty() || failed {
        let sv = pick(
            failed || misses.len() >= 2,
            AlertSeverity::Critical,
            AlertSeverity::High,
        );
        let ex: Vec<_> = misses
            .iter()
            .take(3)
            .map(|m| {
                let (d, b, c) = (&m.drug_or_class, &m.biomarker_outcome, &m.clinical_outcome);
                format!("{d} ({b} -> {c})")
            })
            .collect();
        let det = if ex.is_empty() {
            "Surrogate carries FailedHistorical FDA precedent: prior class agents hit this biomarker without clinical benefit.".into()
        } else {
            let exs = ex.join("; ");
            format!(
                "Historical class concordance shows prior drugs hit this biomarker without clinical benefit: {exs}."
            )
        };
        push_al(
            alts,
            TAK::PriorBiomarkerHitClinicalMiss,
            sv,
            "Prior Biomarker Hit / Clinical Miss",
            det,
        );
    }

    let (Some(r2), Some(prec)) = (r2, prec) else {
        gaps.push(
            "Biomarker not matched in surrogate registry and lacks explicit R^2 / FDA precedent"
                .into(),
        );
        return (
            mk_link(
                TL::BiomarkerToClinicalSurrogacy,
                dec!(20.00),
                false,
                "Biomarker-to-clinical surrogacy uncalibrated.".into(),
                gaps,
            ),
            res_id,
        );
    };
    let r2c = r2.clamp(Decimal::ZERO, Decimal::ONE);
    let mut sc = r2c * dec!(60)
        + match prec {
            Validated => dec!(40),
            ReasonablyLikely => dec!(28),
            Exploratory => dec!(14),
            FailedHistorical => dec!(0),
        }
        + pick(inp.genetic_causal_validation, dec!(6), Decimal::ZERO);
    let mc = misses.len();
    if mc > 0 {
        sc -= pick(mc >= 2, dec!(22), dec!(12));
        gaps.push(format!(
            "{mc} documented prior class biomarker hit(s) failed to translate into clinical benefit"
        ));
    }
    if failed {
        sc = sc.min(dec!(18));
        gaps.push("Surrogate has FailedHistorical FDA/clinical precedent".into());
    }
    if r2c < dec!(0.40) {
        gaps.push(format!(
            "Weak trial-level biomarker-to-clinical correlation (R^2 = {r2c})"
        ));
        push_al(
            alts,
            TAK::WeakSurrogateCorrelation,
            AlertSeverity::High,
            "Weak Surrogate-to-Clinical Correlation",
            format!(
                "Trial-level R^2 ({r2c}) is below 0.40; biomarker modulation has high risk of failing to translate into clinical outcome."
            ),
        );
    }
    let (lbl, pl) = (
        matched
            .as_ref()
            .map(|e| e.biomarker_name.as_str())
            .or(inp.surrogate_id_or_name.as_deref())
            .unwrap_or("Custom biomarker"),
        prec.label(),
    );
    (
        mk_link(
            TL::BiomarkerToClinicalSurrogacy,
            clamp_score(sc),
            true,
            format!("{lbl}: R^2 = {r2c}, FDA precedent = {pl}, historical misses = {mc}."),
            gaps,
        ),
        res_id,
    )
}

pub fn evaluate_translational_chain(input: &TranslationalChainInput) -> TranslationalChainAudit {
    let mut alerts = Vec::new();
    let (l1, l2, l3, (l4, resolved_surrogate_id)) = (
        eval_link1(&input.link1_exposure, &mut alerts),
        eval_link2(&input.link2_target_engagement, &mut alerts),
        eval_link3(&input.link3_pd_biomarker),
        eval_link4(&input.link4_surrogacy, &mut alerts),
    );
    if !input.link1_exposure.measured_in_humans && !input.link2_target_engagement.measured_in_humans
    {
        push_al(
            &mut alerts,
            TAK::UnverifiedHumanTranslation,
            AlertSeverity::Moderate,
            "Preclinical-Only PK & Target Engagement",
            "Neither unbound exposure nor target engagement has been measured in humans.".into(),
        );
    }
    let links = vec![l1, l2, l3, l4];
    let wk = links.iter().min_by_key(|a| a.score).unwrap();
    let (wlink, wscore) = (wk.link, wk.score);
    let mean = links.iter().map(|l| l.score).sum::<Decimal>() / dec!(4);
    let ov = clamp_score(((wscore * dec!(0.55)) + (mean * dec!(0.45))).min(wscore + dec!(15)));
    let hc = alerts.iter().any(|a| a.severity == AlertSeverity::Critical);
    let tier = if ov >= dec!(75) && !hc {
        TCT::High
    } else if ov >= dec!(55) && !hc {
        TCT::Moderate
    } else {
        pick(ov >= dec!(35), TCT::Low, TCT::CriticalRisk)
    };
    TranslationalChainAudit {
        program_name: input.program_name.clone(),
        links,
        weakest_link: wlink,
        weakest_link_score: wscore,
        overall_confidence_score: ov,
        overall_tier: tier,
        resolved_surrogate_id,
        alerts,
    }
}

pub fn audit_preclinical_study(inp: &PreclinicalStudyInput) -> PreclinicalTrapAudit {
    let mut domains = Vec::with_capacity(6);
    let mut red_flags = Vec::new();
    let mut dom = |k: &str, l: &str, s, m, a: String| {
        domains.push(PreclinicalDomainScore {
            domain_key: k.into(),
            label: l.into(),
            score: s,
            max_score: m,
            assessment: a,
        })
    };
    let mut flg = |k, s, t: &str, d: String| {
        red_flags.push(PreclinicalRedFlag {
            kind: k,
            severity: s,
            title: t.into(),
            detail: d,
        })
    };

    let (ds, da) = match inp.dosing_regimen {
        PDR::TherapeuticEstablishedDisease => {
            (dec!(20), "Therapeutic dosing after established disease")
        }
        PDR::EarlyIntervention => (
            dec!(12),
            "Early-intervention dosing; confirm activity in established disease",
        ),
        PDR::Prophylactic => {
            flg(PTK::ProphylacticDosing, AlertSeverity::Critical, "Prophylactic Dosing Trap", "Drug was dosed prior to or concurrent with disease induction rather than in established disease, heavily inflating preclinical efficacy.".into());
            (dec!(2), "Prophylactic dosing before disease establishment")
        }
        PDR::Unknown => (
            dec!(8),
            "Dosing timing relative to disease onset not reported",
        ),
    };
    dom(
        "dosing_regimen",
        "Dosing Timing (Therapeutic vs Prophylactic)",
        ds,
        dec!(20),
        da.into(),
    );

    let (as_, aa) = match inp.mouse_to_human_auc_multiple {
        Some(m) if m <= dec!(2.0) => (
            dec!(20),
            format!("Clinically achievable exposure ({m}x human AUC)"),
        ),
        Some(m) if m <= dec!(5.0) => (
            dec!(15),
            format!("Moderately elevated preclinical exposure ({m}x human AUC)"),
        ),
        Some(m) if m <= dec!(10.0) => {
            flg(
                PTK::ExcessiveExposureMultiple,
                AlertSeverity::Moderate,
                "Elevated Preclinical Exposure Multiple (>5x)",
                format!(
                    "Preclinical efficacy required {m}x projected human AUC; verify human therapeutic window."
                ),
            );
            (
                dec!(9),
                format!("Elevated preclinical exposure ({m}x human AUC)"),
            )
        }
        Some(m) => {
            flg(
                PTK::ExcessiveExposureMultiple,
                AlertSeverity::Critical,
                "Supraphysiologic Exposure Multiple (>10x Human AUC)",
                format!(
                    "Preclinical efficacy required {m}x projected human clinical AUC (>10x threshold), indicating severe translational exposure risk."
                ),
            );
            (
                dec!(2),
                format!("Supraphysiologic exposure ({m}x human AUC > 10x limit)"),
            )
        }
        None => {
            flg(
                PTK::ExcessiveExposureMultiple,
                AlertSeverity::Moderate,
                "Unreported Mouse-to-Human AUC Multiple",
                "Preclinical exposure was not benchmarked against projected human clinical AUC."
                    .into(),
            );
            (dec!(8), "Mouse-to-human AUC multiple not reported".into())
        }
    };
    dom(
        "exposure_multiple",
        "Mouse-vs-Human AUC Exposure Multiple",
        as_,
        dec!(20),
        aa,
    );

    let (ms, ma) = match inp.animal_model {
        PAM::HumanizedTransgenic => (
            dec!(20),
            "Humanized / transgenic target model with high translational relevance",
        ),
        PAM::Pdx => (
            dec!(18),
            "Patient-derived xenograft (PDX) preserves human tumor heterogeneity",
        ),
        PAM::Syngeneic => (
            dec!(18),
            "Syngeneic immunocompetent model preserves host immune microenvironment",
        ),
        PAM::Orthotopic => (
            dec!(16),
            "Orthotopic model reflects native tissue microenvironment",
        ),
        PAM::SubcutaneousXenograft => {
            flg(PTK::WeakAnimalModel, AlertSeverity::High, "Subcutaneous Cell-Line Xenograft Limitation", "Immunodeficient subcutaneous cell-line xenografts poorly recapitulate human stroma, immunity, and clinical response rates.".into());
            (
                dec!(8),
                "Subcutaneous cell-line xenograft has low clinical predictive validity",
            )
        }
        PAM::ChemicalInduced => {
            flg(PTK::WeakAnimalModel, AlertSeverity::High, "Chemical-Induced Acute Model Limitation", "Acute chemical-induced models (e.g., bleomycin, DSS, CCl4) often fail to mirror chronic human pathophysiology.".into());
            (
                dec!(6),
                "Chemical-induced acute model poorly reflects chronic human disease",
            )
        }
        PAM::InVitroOnly => {
            flg(
                PTK::WeakAnimalModel,
                AlertSeverity::Critical,
                "In-Vitro-Only Evidence (No In Vivo Model)",
                "Efficacy claim lacks in vivo validation in an animal disease model.".into(),
            );
            (dec!(0), "No in vivo animal efficacy model")
        }
        PAM::Unknown => (dec!(8), "Animal model class not specified"),
    };
    dom(
        "animal_model",
        "Animal Model Validity",
        ms,
        dec!(20),
        ma.into(),
    );

    let mut hs = match inp.species_target_homology_pct {
        Some(p) if p >= dec!(90) => dec!(10),
        Some(p) if p >= dec!(80) => dec!(7),
        Some(p) => {
            flg(
                PTK::SpeciesHomologyMismatch,
                AlertSeverity::High,
                "Low Species Target Homology (<80%)",
                format!(
                    "Animal-to-human target homology is {p}% (<80%), risking binding affinity or pathway divergence."
                ),
            );
            dec!(2)
        }
        None => dec!(5),
    };
    match inp.cross_reactivity_confirmed {
        Some(true) => hs += dec!(5),
        Some(false) => {
            hs = hs.min(dec!(2));
            flg(PTK::SpeciesHomologyMismatch, AlertSeverity::Critical, "Absent Species Target Cross-Reactivity", "Drug is confirmed NOT to cross-react with the host species target; on-target safety and host-compartment pharmacology cannot be assessed in this model.".into());
        }
        None => hs += dec!(2),
    }
    let hom_s = inp
        .species_target_homology_pct
        .map_or_else(|| "unknown".into(), |p| format!("{p}%"));
    let cr_s = inp
        .cross_reactivity_confirmed
        .map_or_else(|| "unknown".into(), |b| b.to_string());
    dom(
        "species_homology",
        "Species Target Homology & Cross-Reactivity",
        hs.min(dec!(15)),
        dec!(15),
        format!("Homology: {hom_s}, cross-reactivity confirmed: {cr_s}."),
    );

    let (mut rs, mut iss) = (Decimal::ZERO, Vec::new());
    match inp.blinded {
        Some(true) => rs += dec!(4),
        Some(false) => iss.push("unblinded outcome assessment".into()),
        None => {
            rs += dec!(1);
            iss.push("blinding not reported".into());
        }
    }
    match inp.randomized {
        Some(true) => rs += dec!(4),
        Some(false) => iss.push("not randomized".into()),
        None => {
            rs += dec!(1);
            iss.push("randomization not reported".into());
        }
    }
    match inp.sample_size_per_arm {
        Some(n) if n >= 10 => rs += dec!(5),
        Some(n) if n >= 6 => {
            rs += dec!(3);
            iss.push(format!("modest sample size (n={n}/arm; target >=10)"));
        }
        Some(n) => iss.push(format!("severely underpowered sample size (n={n}/arm < 6)")),
        None => {
            rs += dec!(1);
            iss.push("sample size per arm not reported".into());
        }
    }
    if inp.power_calculation_reported == Some(true) {
        rs += dec!(2);
    }
    let rig_h = inp.blinded == Some(false)
        || inp.randomized == Some(false)
        || inp.sample_size_per_arm.is_some_and(|n| n < 6);
    if rig_h || !iss.is_empty() {
        let is_s = iss.join("; ");
        let (sv, ti, d) = pick(
            rig_h,
            (
                AlertSeverity::High,
                "Preclinical Experimental Rigor Deficit",
                format!("Study design deficiencies: {is_s}."),
            ),
            (
                AlertSeverity::Moderate,
                "Incomplete Preclinical Rigor Reporting",
                format!("Potential rigor gaps: {is_s}."),
            ),
        );
        flg(PTK::ExperimentalRigorDeficit, sv, ti, d);
    }
    let rig_a = if iss.is_empty() {
        "Blinded, randomized, adequately powered study design".into()
    } else {
        format!("Issues: {}", iss.join("; "))
    };
    dom(
        "experimental_rigor",
        "Experimental Rigor (Blinding, Randomization, Sample Size)",
        rs,
        dec!(15),
        rig_a,
    );

    let (vs, va) = if inp.vehicle_or_formulation_artifact {
        let n: String = pick(inp.vehicle_notes.trim().is_empty(), "Efficacy potentially confounded by vehicle toxicity, non-translatable solvent, or formulation artifact.", inp.vehicle_notes.trim()).into();
        flg(
            PTK::VehicleFormulationArtifact,
            AlertSeverity::High,
            "Vehicle / Formulation Artifact",
            n.clone(),
        );
        (dec!(0), n)
    } else {
        (
            dec!(10),
            "No vehicle or formulation artifact identified".into(),
        )
    };
    dom(
        "vehicle_formulation",
        "Vehicle & Formulation Integrity",
        vs,
        dec!(10),
        va,
    );

    let sc = clamp_score(domains.iter().map(|d| d.score).sum());
    let cr = red_flags
        .iter()
        .filter(|f| f.severity == AlertSeverity::Critical)
        .count();
    let tier = if cr >= 2 || sc < dec!(40) {
        PTT::HighTrapRisk
    } else if cr == 1 || sc < dec!(60) {
        PTT::Low
    } else {
        pick(sc < dec!(80), PTT::Moderate, PTT::High)
    };
    PreclinicalTrapAudit {
        study_label: inp.study_label.clone(),
        rubric_score: sc,
        translatability_tier: tier,
        domain_scores: domains,
        red_flags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn seeded_registry_has_at_least_25_unique_entries_across_all_areas() {
        let reg = seeded_surrogate_registry();
        assert!(reg.len() >= 25);
        let (mut ids, mut areas) = (HashSet::new(), HashSet::new());
        for it in &reg {
            assert!(
                ids.insert(&it.id)
                    && (Decimal::ZERO..=Decimal::ONE).contains(&it.r_squared_to_clinical)
                    && !it.rationale.trim().is_empty()
            );
            areas.insert(it.therapeutic_area);
        }
        for area in SurrogateTherapeuticArea::ALL {
            assert!(areas.contains(&area));
        }
    }

    #[test]
    fn lookup_surrogate_resolves_by_id_alias_and_case_insensitive_name() {
        let (mrd, ldl, hdl) = (
            lookup_surrogate("MRD").unwrap(),
            lookup_surrogate("ldl-c").unwrap(),
            lookup_surrogate("hdl_c_cetp").unwrap(),
        );
        assert!(
            mrd.id == "mrd_hematology"
                && mrd.fda_precedent_strength == ReasonablyLikely
                && ldl.id == "ldl_c_ascvd"
                && ldl.fda_precedent_strength == Validated
        );
        assert!(
            hdl.fda_precedent_strength == FailedHistorical
                && !hdl.historical_class_misses.is_empty()
        );
        assert!(
            lookup_surrogate("   ").is_none()
                && lookup_surrogate("nonexistent_biomarker_xyz").is_none()
        );
    }

    #[test]
    fn surrogates_by_therapeutic_area_filters_cleanly() {
        let onc = surrogates_by_therapeutic_area(Oncology);
        assert!(onc.len() >= 5 && onc.iter().all(|e| e.therapeutic_area == Oncology));
    }

    fn strong_chain(
        name: &str,
        cmin: Decimal,
        marker: &str,
        surr: &str,
    ) -> TranslationalChainInput {
        TranslationalChainInput {
            program_name: name.into(),
            link1_exposure: Link1ExposureInput {
                cmin_u_over_ic90: Some(cmin),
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
                biomarker_name: marker.into(),
                observed_modulation_pct: Some(dec!(65)),
                dose_response_confirmed: true,
                placebo_adjusted_stat_sig: true,
                assay_reproducible: true,
                ..Default::default()
            },
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some(surr.into()),
                ..Default::default()
            },
        }
    }

    #[test]
    fn strong_four_link_chain_scores_high_with_no_critical_alerts() {
        let mut inp = strong_chain("PCSK9-Next", dec!(3.5), "LDL-C", "LDL-C");
        (
            inp.link2_target_engagement.receptor_occupancy_pct,
            inp.link2_target_engagement.target_threshold_pct,
        ) = (Some(dec!(92)), Some(dec!(80)));
        (
            inp.link3_pd_biomarker.observed_modulation_pct,
            inp.link3_pd_biomarker.meaningful_threshold_pct,
        ) = (Some(dec!(62)), Some(dec!(50)));
        inp.link4_surrogacy.genetic_causal_validation = true;
        let a = evaluate_translational_chain(&inp);
        assert!(
            a.links.len() == 4
                && a.resolved_surrogate_id.as_deref() == Some("ldl_c_ascvd")
                && a.overall_tier == TCT::High
        );
        assert!(
            a.overall_confidence_score >= dec!(85)
                && a.alerts.is_empty()
                && a.links.iter().all(|l| l.status == Strong)
        );
    }

    #[test]
    fn weakest_link_bottleneck_drags_down_overall_confidence() {
        let mut inp = strong_chain("CETP-Fail", dec!(4.0), "HDL-C", "HDL-C");
        inp.link2_target_engagement.receptor_occupancy_pct = Some(dec!(95));
        (
            inp.link3_pd_biomarker.observed_modulation_pct,
            inp.link3_pd_biomarker.meaningful_threshold_pct,
        ) = (Some(dec!(90)), Some(dec!(30)));
        let a = evaluate_translational_chain(&inp);
        assert!(
            a.weakest_link == TL::BiomarkerToClinicalSurrogacy
                && a.overall_tier == TCT::CriticalRisk
                && a.weakest_link_score <= dec!(18)
                && a.overall_confidence_score <= a.weakest_link_score + dec!(15)
        );
        let al = a
            .alerts
            .iter()
            .find(|x| x.kind == TAK::PriorBiomarkerHitClinicalMiss)
            .unwrap();
        assert!(
            al.title == "Prior Biomarker Hit / Clinical Miss"
                && al.severity == AlertSeverity::Critical
        );
    }

    #[test]
    fn custom_historical_class_miss_triggers_prior_biomarker_hit_alert() {
        let mut inp = strong_chain("Novel-CNS", dec!(1.5), "CSF TargetX", "CSF TargetX");
        (
            inp.link1_exposure.requires_cns_penetration,
            inp.link1_exposure.tissue_kp_uu,
        ) = (true, Some(dec!(0.05)));
        inp.link2_target_engagement.direct_disease_tissue_assay = false;
        inp.link3_pd_biomarker.observed_modulation_pct = Some(dec!(70));
        (
            inp.link4_surrogacy.r_squared_override,
            inp.link4_surrogacy.fda_precedent_override,
        ) = (Some(dec!(0.30)), Some(Exploratory));
        inp.link4_surrogacy
            .prior_class_biomarker_hits_with_clinical_miss = vec![miss(
            "Competitor-1",
            "75% CSF TargetX reduction",
            "Missed Phase 2b primary cognitive endpoint",
            Some(2024),
        )];
        let a = evaluate_translational_chain(&inp);
        for k in [
            TAK::PriorBiomarkerHitClinicalMiss,
            TAK::CnsExposureMismatch,
            TAK::PeripheralOnlyTargetEngagement,
            TAK::WeakSurrogateCorrelation,
        ] {
            assert!(a.alerts.iter().any(|x| x.kind == k));
        }
    }

    #[test]
    fn preclinical_rigorous_study_scores_high_with_no_red_flags() {
        let a = audit_preclinical_study(&PreclinicalStudyInput {
            study_label: "PDX-Established-01".into(),
            dosing_regimen: PDR::TherapeuticEstablishedDisease,
            mouse_to_human_auc_multiple: Some(dec!(1.8)),
            animal_model: PAM::Pdx,
            species_target_homology_pct: Some(dec!(95)),
            cross_reactivity_confirmed: Some(true),
            blinded: Some(true),
            randomized: Some(true),
            sample_size_per_arm: Some(12),
            power_calculation_reported: Some(true),
            ..Default::default()
        });
        assert!(
            a.domain_scores.len() == 6
                && a.rubric_score == dec!(98)
                && a.translatability_tier == PTT::High
                && a.red_flags.is_empty()
        );
    }

    #[test]
    fn preclinical_trap_rubric_flags_all_six_major_traps() {
        let a = audit_preclinical_study(&PreclinicalStudyInput {
            study_label: "Classic-Trap-Study".into(),
            dosing_regimen: PDR::Prophylactic,
            mouse_to_human_auc_multiple: Some(dec!(14.5)),
            animal_model: PAM::SubcutaneousXenograft,
            species_target_homology_pct: Some(dec!(68)),
            cross_reactivity_confirmed: Some(false),
            blinded: Some(false),
            randomized: Some(false),
            sample_size_per_arm: Some(4),
            power_calculation_reported: Some(false),
            vehicle_or_formulation_artifact: true,
            vehicle_notes: "High-DMSO IP vehicle caused weight loss in control arm".into(),
        });
        assert!(a.translatability_tier == PTT::HighTrapRisk && a.rubric_score < dec!(20));
        let kinds: HashSet<_> = a.red_flags.iter().map(|f| f.kind).collect();
        for k in [
            PTK::ProphylacticDosing,
            PTK::ExcessiveExposureMultiple,
            PTK::WeakAnimalModel,
            PTK::SpeciesHomologyMismatch,
            PTK::ExperimentalRigorDeficit,
            PTK::VehicleFormulationArtifact,
        ] {
            assert!(kinds.contains(&k));
        }
    }

    #[test]
    fn preclinical_auc_multiple_threshold_distinguishes_5x_and_10x() {
        let base = PreclinicalStudyInput {
            study_label: "AUC-Check".into(),
            dosing_regimen: PDR::TherapeuticEstablishedDisease,
            animal_model: PAM::Syngeneic,
            species_target_homology_pct: Some(dec!(92)),
            cross_reactivity_confirmed: Some(true),
            blinded: Some(true),
            randomized: Some(true),
            sample_size_per_arm: Some(10),
            power_calculation_reported: Some(true),
            ..Default::default()
        };
        let a8 = audit_preclinical_study(&PreclinicalStudyInput {
            mouse_to_human_auc_multiple: Some(dec!(8.0)),
            ..base.clone()
        });
        assert_eq!(
            a8.red_flags
                .iter()
                .find(|f| f.kind == PTK::ExcessiveExposureMultiple)
                .unwrap()
                .severity,
            AlertSeverity::Moderate
        );
        let a12 = audit_preclinical_study(&PreclinicalStudyInput {
            mouse_to_human_auc_multiple: Some(dec!(12.0)),
            ..base
        });
        assert!(
            a12.red_flags
                .iter()
                .find(|f| f.kind == PTK::ExcessiveExposureMultiple)
                .unwrap()
                .severity
                == AlertSeverity::Critical
                && a12.translatability_tier == PTT::Low
        );
    }

    #[test]
    fn unverified_chain_marks_all_links_unverified_and_emits_preclinical_only_alert() {
        let a = evaluate_translational_chain(&TranslationalChainInput {
            program_name: "Early-Preclinical".into(),
            ..Default::default()
        });
        assert!(
            a.links.iter().all(|l| l.status == Unverified)
                && a.weakest_link == TL::FreeDrugExposure
                && a.overall_tier == TCT::CriticalRisk
        );
        assert!(
            a.alerts
                .iter()
                .any(|x| x.kind == TAK::UnverifiedHumanTranslation)
        );
    }

    #[test]
    fn link1_exposure_bottleneck_identifies_free_drug_exposure_as_weakest_link() {
        let a = evaluate_translational_chain(&strong_chain(
            "Low-Exposure-Kinase",
            dec!(0.10),
            "HbA1c",
            "PASI90",
        ));
        assert!(
            a.weakest_link == TL::FreeDrugExposure
                && a.weakest_link_score == dec!(10)
                && a.links[0].status == Broken
                && a.overall_confidence_score <= dec!(25)
        );
    }

    #[test]
    fn amyloid_pet_registry_entry_fires_historical_concordance_alert() {
        let mut inp = strong_chain("Abeta-mAb", dec!(1.5), "Amyloid PET", "amyloid PET");
        (
            inp.link1_exposure.requires_cns_penetration,
            inp.link1_exposure.tissue_kp_uu,
            inp.link3_pd_biomarker.observed_modulation_pct,
        ) = (true, Some(dec!(0.35)), Some(dec!(75)));
        let a = evaluate_translational_chain(&inp);
        let al = a
            .alerts
            .iter()
            .find(|x| x.kind == TAK::PriorBiomarkerHitClinicalMiss)
            .unwrap();
        assert!(
            a.resolved_surrogate_id.as_deref() == Some("amyloid_pet_ad")
                && al.title == "Prior Biomarker Hit / Clinical Miss"
                && al.severity == AlertSeverity::Critical
        );
    }

    #[test]
    fn json_serde_roundtrip_preserves_decimal_precision() {
        let ca = evaluate_translational_chain(&TranslationalChainInput {
            program_name: "Serde-Check".into(),
            link4_surrogacy: Link4SurrogacyInput {
                surrogate_id_or_name: Some("MRD".into()),
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(
            serde_json::from_str::<TranslationalChainAudit>(&serde_json::to_string(&ca).unwrap())
                .unwrap(),
            ca
        );
        let ta = audit_preclinical_study(&PreclinicalStudyInput {
            study_label: "Serde-Trap".into(),
            dosing_regimen: PDR::Prophylactic,
            mouse_to_human_auc_multiple: Some(dec!(11.25)),
            ..Default::default()
        });
        assert_eq!(
            serde_json::from_str::<PreclinicalTrapAudit>(&serde_json::to_string(&ta).unwrap())
                .unwrap(),
            ta
        );
    }
}
