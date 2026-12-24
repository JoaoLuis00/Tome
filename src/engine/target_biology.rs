use std::collections::BTreeSet;

use rust_decimal::{Decimal, dec};

use crate::domain::research::DrugProgram;
use crate::domain::target_biology::{
    BiologicalTarget, GeneticValidationTier as GVT, ModalityTractabilitySummary,
    PreclinicalRigorChecklist, PreclinicalRigorGrade as PRG, PreclinicalRigorSummary,
    TargetBiologyProfile, TargetBiologySummary,
};
use crate::engine::math::{has_pipe, pick};

const CRITICAL_ORGANS: &[(&str, &str)] = &[
    ("Heart", "heart|myocard|cardiac"),
    (
        "Brain / CNS",
        "brain|cerebral|frontal cortex|prefrontal cortex|cingulate cortex|temporal cortex|parietal cortex|occipital cortex|motor cortex|hippocampus|cerebellum",
    ),
    ("Liver", "liver|hepat"),
    ("Kidney", "kidney|renal"),
    ("Bone Marrow", "bone marrow|hematopoiet"),
    ("Lung", "lung|pulmon"),
];
const STOP: &str = "|the|and|for|with|from|non|cell|cells|cancer|carcinoma|tumor|tumour|neoplasm|disease|disorder|syndrome|acute|chronic|advanced|metastatic|locally|relapsed|refractory|solid|stage|type|line|adult|pediatric|primary|secondary|";

fn is_stop(w: &str) -> bool {
    STOP.contains(&format!("|{w}|"))
}

/// Format a `[0, 1]` genetic validation score without rounding upward across tier thresholds.
#[must_use]
pub fn format_genetic_score(score: Decimal) -> String {
    let cl = score.clamp(Decimal::ZERO, Decimal::ONE);
    let fl = cl.round_dp_with_strategy(2, rust_decimal::RoundingStrategy::ToZero);
    pick(
        cl > Decimal::ZERO && fl.is_zero(),
        "<0.01".into(),
        format!("{fl:.2}"),
    )
}

/// Summarize an Open Targets [`TargetBiologyProfile`].
pub fn summarize_target_biology(
    profile: &TargetBiologyProfile,
    ind_hint: Option<&str>,
) -> TargetBiologySummary {
    let htoks: Vec<String> = ind_hint
        .map(|s| {
            let all: Vec<String> = s
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| w.len() >= 3)
                .map(str::to_string)
                .collect();
            let sp: Vec<String> = all.iter().filter(|w| !is_stop(w)).cloned().collect();
            pick(sp.is_empty(), all, sp)
        })
        .unwrap_or_default();

    let (mut mb, mut gb) = (None::<(usize, Decimal, String)>, None::<(Decimal, String)>);
    for a in &profile.associated_diseases {
        let Some(raw) = [a.genetic_association, a.somatic_mutation]
            .into_iter()
            .flatten()
            .max()
        else {
            continue;
        };
        let gs = raw.clamp(Decimal::ZERO, Decimal::ONE).round_dp(4);
        if gs <= Decimal::ZERO {
            continue;
        }
        if gb.as_ref().is_none_or(|(b, _)| gs > *b) {
            gb = Some((gs, a.disease_name.clone()));
        }
        if !htoks.is_empty() {
            let dt: Vec<_> = a
                .disease_name
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect();
            let mc = htoks
                .iter()
                .filter(|t| {
                    dt.iter().any(|d| {
                        d == *t
                            || (t.len() >= 4
                                && (d.starts_with(t.as_str()) || t.starts_with(d.as_str())))
                    })
                })
                .count();
            if mc > 0 && mb.as_ref().is_none_or(|(bc, bs, _)| (mc, gs) > (*bc, *bs)) {
                mb = Some((mc, gs, a.disease_name.clone()));
            }
        }
    }

    let (gvs, md) = mb
        .map(|(_, s, d)| (s, d))
        .or(gb)
        .map_or((None, None), |(s, d)| (Some(s), Some(d)));
    let gvt = match gvs {
        Some(s) if s >= dec!(0.50) => GVT::Strong,
        Some(s) if s >= dec!(0.20) => GVT::Moderate,
        Some(s) if s > Decimal::ZERO => GVT::Weak,
        _ => GVT::None,
    };

    let mut ts = Vec::new();
    for (c, lbl) in [
        ("SM", "Small Molecule"),
        ("AB", "Antibody"),
        ("PR", "PROTAC / Degrader"),
        ("OC", "Other Clinical"),
    ] {
        if profile
            .tractability
            .iter()
            .any(|b| b.modality.eq_ignore_ascii_case(c))
        {
            let pos: Vec<_> = profile
                .tractability
                .iter()
                .filter(|b| b.modality.eq_ignore_ascii_case(c) && b.value)
                .map(|b| b.label.clone())
                .collect();
            let hi = "approved drug|advanced clinical|phase 1 clinical|structure with ligand|high-quality ligand|high-quality pocket|druggable family|uniport loc high conf|uniprot loc high conf|go cc high conf|literature"
                .split('|').find_map(|n| pos.iter().find(|p| p.to_ascii_lowercase().contains(n)).cloned()).or_else(|| pos.first().cloned());
            ts.push(ModalityTractabilitySummary {
                modality: c.into(),
                modality_label: lbl.into(),
                is_tractable: !pos.is_empty(),
                highest_evidence: hi,
                positive_buckets: pos,
            });
        }
    }

    let mut organs = BTreeSet::new();
    for l in &profile.safety_liabilities {
        for txt in std::iter::once(l.event.as_str()).chain(l.tissues.iter().map(String::as_str)) {
            organs.extend(match_organs(txt).into_iter().map(str::to_string));
        }
    }
    for e in &profile.baseline_expressions {
        if e.datasource.eq_ignore_ascii_case("gtex")
            && (e.unit.trim().is_empty() || e.unit.trim().eq_ignore_ascii_case("tpm"))
            && e.median.is_some_and(|m| m >= dec!(25))
        {
            organs.extend(match_organs(&e.tissue_name).into_iter().map(str::to_string));
        }
    }

    let mut flags = Vec::new();
    match (gvt, gvs) {
        (GVT::Strong, Some(s)) => flags.push(format!(
            "Strong human genetic validation ({})",
            format_genetic_score(s)
        )),
        (GVT::Moderate, Some(s)) => flags.push(format!(
            "Moderate human genetic evidence ({})",
            format_genetic_score(s)
        )),
        _ => flags.push("Limited human genetic validation in Open Targets".into()),
    }
    for tr in &ts {
        if let Some(ref b) = tr.highest_evidence
            && has_pipe(&b.to_ascii_lowercase(), "approved|clinical")
        {
            flags.push(format!("{}: {b}", tr.modality_label));
        }
    }
    if !profile.safety_liabilities.is_empty() {
        let n = profile.safety_liabilities.len();
        flags.push(format!(
            "{n} target safety liabilit{} flagged",
            pick(n == 1, "y", "ies")
        ));
    }
    TargetBiologySummary {
        genetic_validation_score: gvs,
        genetic_validation_tier: gvt,
        matched_disease: md,
        associated_disease_count: profile.associated_diseases.len(),
        tractability_summary: ts,
        safety_liability_count: profile.safety_liabilities.len(),
        critical_organ_risks: organs.into_iter().collect(),
        flags,
    }
}

fn word_start(hay: &str, needle: &str) -> bool {
    let (bs, mut off) = (hay.as_bytes(), 0);
    while let Some(pos) = hay[off..].find(needle) {
        let abs = off + pos;
        if abs == 0 || !bs[abs - 1].is_ascii_alphanumeric() {
            return true;
        }
        off = abs + 1;
    }
    false
}

fn match_organs(text: &str) -> Vec<&'static str> {
    let lo = text.to_ascii_lowercase();
    CRITICAL_ORGANS
        .iter()
        .filter(|(_, pats)| pats.split('|').any(|p| word_start(&lo, p)))
        .map(|(lbl, _)| *lbl)
        .collect()
}

/// Score a 7-criterion [`PreclinicalRigorChecklist`] into a 0–100 score, A–F grade, and red flags.
pub fn score_preclinical_rigor(
    cl: &PreclinicalRigorChecklist,
    is_preprint: bool,
) -> Option<PreclinicalRigorSummary> {
    if !cl.has_any_assessment() {
        return None;
    }
    let pr = cl.peer_reviewed.or(is_preprint.then_some(false));
    let items: [(Option<bool>, Decimal, &str); 7] = [
        (
            cl.independent_replication,
            dec!(20),
            "Not independently replicated by an external lab",
        ),
        (cl.randomized, dec!(15), "Preclinical arms not randomized"),
        (
            cl.blinded_assessment,
            dec!(15),
            "Outcome assessment not blinded",
        ),
        (
            cl.sample_size_justified,
            dec!(15),
            "Sample size / statistical power not justified",
        ),
        (
            cl.human_primary_cells_or_pdx,
            dec!(15),
            "Relies only on immortalized cell lines / non-human models",
        ),
        (
            cl.dose_response_and_pk_pd,
            dec!(10),
            "Missing dose-response or PK/PD target engagement bridge",
        ),
        (pr, dec!(10), "Preprint or not yet peer-reviewed"),
    ];
    let (mut ew, mut pw, mut ec, mut pc, mut rf) =
        (Decimal::ZERO, Decimal::ZERO, 0u8, 0u8, Vec::new());
    for (val, w, msg) in items {
        if let Some(ok) = val {
            ec += 1;
            ew += w;
            if ok {
                pc += 1;
                pw += w;
            } else {
                rf.push(msg.into());
            }
        }
    }
    if ew.is_zero() {
        return None;
    }
    let sc = ((pw * dec!(100)) / ew).round_dp(1);
    let gr = if sc >= dec!(85) {
        PRG::A
    } else if sc >= dec!(70) {
        PRG::B
    } else if sc >= dec!(55) {
        PRG::C
    } else if sc >= dec!(40) {
        PRG::D
    } else {
        PRG::F
    };
    Some(PreclinicalRigorSummary {
        score: sc,
        grade: gr,
        evaluated_count: ec,
        passed_count: pc,
        total_criteria: 7,
        red_flags: rf,
    })
}

fn clean_ph(raw: &str) -> String {
    raw.chars()
        .map(|c| pick(c == '"' || c == '\\' || c.is_control(), ' ', c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Build deduplicated `(query_tag, europe_pmc_query)` tuples for syncing literature.
pub fn build_literature_search_queries(
    program: Option<&DrugProgram>,
    targets: &[BiologicalTarget],
    nct_ids: &[String],
) -> Vec<(String, String)> {
    let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
    let mut push = |tag: String, q: String| {
        if seen.insert(q.to_ascii_lowercase()) {
            out.push((tag, q));
        }
    };
    if let Some(p) = program {
        let nm = clean_ph(&p.name);
        if nm.len() >= 3 {
            push(format!("drug:{nm}"), format!("\"{nm}\""));
        }
    }
    for nct in nct_ids {
        let t = nct.trim().to_ascii_uppercase();
        if t.len() == 11 && t.starts_with("NCT") && t[3..].bytes().all(|b| b.is_ascii_digit()) {
            push(format!("nct:{t}"), format!("\"{t}\""));
        }
    }
    for t in targets {
        let sym = clean_ph(&t.hgnc_symbol);
        if sym.len() < 2 {
            continue;
        }
        let q = if let Some(ind) = program
            .map(|p| clean_ph(&p.indication))
            .filter(|s| s.len() >= 3)
        {
            let ws: Vec<_> = ind.split_whitespace().collect();
            if ws.len() <= 3 && ind.len() <= 32 {
                format!("\"{sym}\" AND \"{ind}\"")
            } else {
                let kws: Vec<_> = ws
                    .into_iter()
                    .map(|w| {
                        w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                            .to_string()
                    })
                    .filter(|w| w.len() >= 3 && !is_stop(&w.to_ascii_lowercase()))
                    .take(3)
                    .collect();
                match kws.len() {
                    0 => format!("\"{sym}\" AND (therapeutic OR inhibitor OR clinical OR target)"),
                    1 => format!("\"{sym}\" AND \"{}\"", kws[0]),
                    _ => format!(
                        "\"{sym}\" AND ({})",
                        kws.iter()
                            .map(|k| format!("\"{k}\""))
                            .collect::<Vec<_>>()
                            .join(" OR ")
                    ),
                }
            }
        } else {
            format!("\"{sym}\" AND (therapeutic OR inhibitor OR clinical OR target)")
        };
        push(format!("target:{sym}"), q);
    }
    out
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::research::ProgramStage;
    use crate::domain::target_biology::{
        TargetBaselineExpression, TargetDiseaseAssociation, TargetSafetyEffect,
        TargetSafetyLiability, TargetTractabilityBucket,
    };
    use crate::engine::test_fixtures::{program, target_profile};
    use crate::ids::{AssetId, BiologicalTargetId};

    fn dis(
        id_nm: (&str, &str),
        ov: Decimal,
        gs: (Option<Decimal>, Option<Decimal>),
        dl: (Option<Decimal>, Option<Decimal>),
    ) -> TargetDiseaseAssociation {
        TargetDiseaseAssociation {
            disease_id: id_nm.0.into(),
            disease_name: id_nm.1.into(),
            overall_score: ov,
            genetic_association: gs.0,
            somatic_mutation: gs.1,
            known_drug: dl.0,
            animal_model: None,
            literature: dl.1,
            affected_pathway: None,
        }
    }
    fn exp(id: &str, nm: &str, u: &str, med: Decimal) -> TargetBaselineExpression {
        TargetBaselineExpression {
            tissue_id: Some(id.into()),
            tissue_name: nm.into(),
            datatype: "bulk rna-seq".into(),
            datasource: "gtex".into(),
            unit: u.into(),
            median: Some(med),
            max: Some(dec!(55.0)),
            specificity_score: None,
        }
    }
    fn sample_prof() -> TargetBiologyProfile {
        let tb = |m: &str, l: &str, v| TargetTractabilityBucket {
            modality: m.into(),
            label: l.into(),
            value: v,
        };
        TargetBiologyProfile {
            ensembl_id: "ENSG00000133703".into(),
            approved_name: "KRAS proto-oncogene, GTPase".into(),
            biotype: Some("protein_coding".into()),
            uniprot_id: Some("P01116".into()),
            function_descriptions: vec!["Ras GTPase".into()],
            associated_diseases: vec![
                dis(
                    ("EFO_0003060", "non-small cell lung carcinoma"),
                    dec!(0.85),
                    (Some(dec!(0.35)), Some(dec!(0.88))),
                    (Some(dec!(0.90)), Some(dec!(0.75))),
                ),
                dis(
                    ("EFO_0002618", "pancreatic carcinoma"),
                    dec!(0.91),
                    (Some(dec!(0.40)), Some(dec!(0.95))),
                    (None, None),
                ),
            ],
            tractability: vec![
                tb("SM", "Approved Drug", true),
                tb("SM", "Structure with Ligand", true),
                tb("AB", "Approved Drug", false),
            ],
            baseline_expressions: vec![exp("UBERON_0002107", "liver", "TPM", dec!(32.5))],
            safety_liabilities: vec![TargetSafetyLiability {
                event: "cardiac arrhythmia".into(),
                event_id: Some("EFO_0004269".into()),
                datasource: Some("Force et al.".into()),
                literature: Some("123456".into()),
                url: None,
                effects: vec![TargetSafetyEffect {
                    direction: Some("Inhibition".into()),
                    dosing: Some("Chronic".into()),
                }],
                tissues: vec!["heart".into()],
            }],
            ..target_profile("KRAS")
        }
    }

    #[test]
    fn summarizes_target_biology_with_indication_hint() {
        let s = summarize_target_biology(&sample_prof(), Some("NSCLC lung cancer"));
        assert!(
            (
                s.genetic_validation_tier,
                s.genetic_validation_score,
                s.matched_disease.as_deref(),
                s.safety_liability_count,
                s.tractability_summary.len()
            ) == (
                GVT::Strong,
                Some(dec!(0.8800)),
                Some("non-small cell lung carcinoma"),
                1,
                2
            )
        );
        assert!(
            s.critical_organ_risks.contains(&"Heart".into())
                && s.critical_organ_risks.contains(&"Liver".into())
        );
        assert!(
            s.tractability_summary[0].is_tractable
                && s.tractability_summary[0].highest_evidence.as_deref() == Some("Approved Drug")
        );
    }

    #[test]
    fn scores_preclinical_rigor_and_flags_weaknesses() {
        assert!(score_preclinical_rigor(&PreclinicalRigorChecklist::default(), false).is_none());
        let strong = PreclinicalRigorChecklist {
            sample_size_justified: Some(true),
            randomized: Some(true),
            blinded_assessment: Some(true),
            independent_replication: Some(true),
            human_primary_cells_or_pdx: Some(true),
            dose_response_and_pk_pd: Some(true),
            peer_reviewed: Some(true),
            notes: String::new(),
        };
        let res = score_preclinical_rigor(&strong, false).unwrap();
        let wr = score_preclinical_rigor(
            &PreclinicalRigorChecklist {
                independent_replication: Some(false),
                blinded_assessment: Some(false),
                randomized: Some(true),
                ..Default::default()
            },
            true,
        )
        .unwrap();
        assert!(
            (res.score, res.grade, res.red_flags.is_empty()) == (dec!(100.0), PRG::A, true)
                && (wr.score, wr.grade, wr.red_flags.len()) == (dec!(25.0), PRG::F, 3)
        );
    }

    #[test]
    fn critical_organ_and_indication_matching_avoid_false_positives() {
        let mut p = sample_prof();
        p.safety_liabilities.clear();
        p.baseline_expressions = vec![
            exp("UBERON_0002369", "adrenal gland", "TPM", dec!(80.0)),
            exp("UBERON_0001225", "kidney - cortex", "TPM", dec!(40.0)),
            TargetBaselineExpression {
                datatype: "proteomics".into(),
                ..exp("UBERON_0002107", "liver", "PPB", dec!(500.0))
            },
        ];
        p.associated_diseases = vec![
            dis(
                ("EFO_0000305", "breast carcinoma"),
                dec!(0.60),
                (Some(dec!(0.4960)), None),
                (None, None),
            ),
            dis(
                ("EFO_0003060", "non-small cell lung cancer"),
                dec!(0.95),
                (Some(dec!(0.95)), None),
                (None, None),
            ),
        ];
        let s = summarize_target_biology(&p, Some("Breast cancer"));
        assert!(
            (s.matched_disease.as_deref(), s.genetic_validation_tier)
                == (Some("breast carcinoma"), GVT::Moderate)
        );
        assert!(
            s.flags.iter().any(|f| f.contains("(0.49)"))
                && s.critical_organ_risks == vec!["Kidney".to_string()]
        );
    }

    #[test]
    fn literature_queries_sanitize_lucene_and_validate_nct() {
        let now = Utc::now();
        let p = DrugProgram {
            indication: "2L+ locally advanced or metastatic NSCLC\\lung".into(),
            ownership_pct: None,
            ..program(AssetId::new(), "  \"\"\" ", ProgramStage::Phase2)
        };
        let t = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "KRAS\"\\".into(),
            name: "KRAS".into(),
            ensembl_id: None,
            uniprot_id: None,
            biotype: None,
            pathway: None,
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        };
        let qs = build_literature_search_queries(
            Some(&p),
            &[t],
            &["NCT\" OR *".into(), "NCT05551234".into()],
        );
        let tq = &qs
            .iter()
            .find(|(tag, _)| tag.starts_with("target:"))
            .unwrap()
            .1;
        assert!(
            !qs.iter().any(|(tag, _)| tag.starts_with("drug:"))
                && qs.iter().filter(|(tag, _)| tag.starts_with("nct:")).count() == 1
                && !tq.contains('\\')
                && tq.contains("\"KRAS\"")
                && tq.contains("NSCLC")
        );
    }
}
