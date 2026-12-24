use std::collections::BTreeSet;

use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::moa_radar::{CrowdingSource::*, MoaArchetype::*, TargetRadarPoint};
use crate::domain::research::ClinicalTrialSearchHit;
use crate::domain::target_biology::{BiologicalTarget, TargetBiologyProfile};
use crate::engine::math::{has_pipe, pick};
use crate::engine::target_biology::summarize_target_biology;

const Z: Decimal = Decimal::ZERO;

#[derive(Debug, Clone)]
pub struct MoaRadarInput<'a> {
    pub target: &'a BiologicalTarget,
    pub indication_hints: &'a [String],
    pub therapeutic_area: TherapeuticArea,
    pub live_ctgov_trials: Option<&'a [ClinicalTrialSearchHit]>,
    pub tracked_program_count: usize,
    pub linked_tickers: Vec<String>,
}

/// Count active `INDUSTRY`-sponsored programs from CT.gov v2 hits, deduplicated by `(sponsor, intervention)`.
#[must_use]
pub fn deduplicate_industry_ctgov_programs(trials: &[ClinicalTrialSearchHit]) -> usize {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for hit in trials {
        let st = hit.overall_status.trim().to_ascii_uppercase();
        if !st.is_empty()
            && !matches!(
                st.as_str(),
                "RECRUITING"
                    | "ACTIVE_NOT_RECRUITING"
                    | "NOT_YET_RECRUITING"
                    | "ENROLLING_BY_INVITATION"
            )
        {
            continue;
        }
        let is_ind = match hit
            .protocol
            .as_ref()
            .and_then(|p| p.sponsor_class.as_deref())
        {
            Some(c) => c.trim().eq_ignore_ascii_case("INDUSTRY"),
            None => {
                let s = hit.sponsor.to_ascii_lowercase();
                !s.is_empty()
                    && !has_pipe(
                        &s,
                        "university|hospital|institute|college|center|centre|clinic|national cancer|national institute|ministry|academy|foundation|medical school|veterans affairs",
                    )
            }
        };
        let sp = norm_key(&hit.sponsor);
        if !is_ind || sp.is_empty() {
            continue;
        }
        let iv = hit
            .interventions
            .iter()
            .map(|i| norm_key(i))
            .find(|k| {
                !k.is_empty()
                    && !matches!(
                        k.as_str(),
                        "placebo"
                            | "standard of care"
                            | "soc"
                            | "saline"
                            | "vehicle"
                            | "best supportive care"
                    )
            })
            .unwrap_or_else(|| norm_key(&hit.brief_title));
        seen.insert((sp, iv));
    }
    seen.len()
}

/// Count distinct active clinical-stage drugs from Open Targets `known_drugs`.
#[must_use]
pub fn count_open_targets_active_drugs(profile: &TargetBiologyProfile) -> usize {
    profile
        .known_drugs
        .iter()
        .filter(|d| {
            d.phase.unwrap_or(0) != 0
                && !d.status.as_deref().is_some_and(|s| {
                    matches!(
                        s.trim().to_ascii_uppercase().as_str(),
                        "TERMINATED" | "WITHDRAWN" | "SUSPENDED"
                    )
                })
        })
        .map(|d| {
            pick(
                !d.drug_id.trim().is_empty(),
                d.drug_id.trim().to_ascii_uppercase(),
                norm_key(&d.drug_name),
            )
        })
        .filter(|k| !k.is_empty())
        .collect::<BTreeSet<_>>()
        .len()
}

/// Pure deterministic scorer producing a [`TargetRadarPoint`] for one biological target.
#[must_use]
pub fn score_moa_white_space(inp: MoaRadarInput<'_>) -> TargetRadarPoint {
    let (target, prof, mut rat) = (
        inp.target,
        inp.target.open_targets_profile.as_ref(),
        Vec::new(),
    );
    let (top_gen, top_dis, tract) = if let Some(p) = prof {
        let mut best = summarize_target_biology(p, None);
        for hint in inp.indication_hints {
            let cand = summarize_target_biology(p, Some(hint));
            if cand.genetic_validation_score > best.genetic_validation_score
                || (best.matched_disease.is_none() && cand.matched_disease.is_some())
            {
                best = cand;
            }
        }
        (
            best.genetic_validation_score,
            best.matched_disease,
            best.tractability_summary
                .iter()
                .filter(|m| m.is_tractable)
                .map(|m| m.modality.clone())
                .collect(),
        )
    } else {
        (None, None, Vec::new())
    };

    let gen_pts = match top_gen {
        Some(g) => {
            if let Some(d) = top_dis.as_deref() {
                rat.push(format!("Human genetics {:.2} in {d}", g.round_dp(2)));
            }
            (g.clamp(Z, Decimal::ONE) * dec!(65)).round_dp(1)
        }
        None => {
            rat.push("No Open Targets human genetic association synced yet".into());
            Z
        }
    };

    let depmap_min = prof.and_then(|p| {
        p.depmap_essentiality
            .iter()
            .filter_map(|d| d.gene_effect)
            .min()
    });
    let depmap_gated = inp.therapeutic_area != TherapeuticArea::Oncology;
    let dep_pts = if !depmap_gated
        && let Some(e) = depmap_min
        && e <= dec!(-0.30)
    {
        let pts = ((-e).min(Decimal::ONE) * dec!(20)).round_dp(1);
        rat.push(format!(
            "Oncology DepMap dependency min gene effect {:.2} (+{pts} pts)",
            e.round_dp(2)
        ));
        pts
    } else {
        Z
    };

    let dv = target.directionality_verified;
    let (dir_warn, dir_pts) = if let Some(d) = dv.filter(|d| d.is_verified()) {
        rat.push(format!("Directionality verified: {}", d.label()));
        (None, dec!(15))
    } else {
        rat.push("Directionality unverified — confirm GoF/LoF alignment before sizing up".into());
        (Some("Directionality unverified — confirm GoF/LoF alignment before relying on genetic score".into()), Z)
    };

    let loeuf = prof
        .and_then(|p| p.genetic_constraint.as_ref())
        .and_then(|g| g.loeuf);
    let hap_flag = loeuf.is_some_and(|l| l < dec!(0.35));
    if let Some(l) = loeuf.filter(|_| hap_flag) {
        rat.push(format!("Informational: gnomAD LOEUF {:.2} (<0.35 haploinsufficiency-sensitive; verify therapeutic window)", l.round_dp(2)));
    }

    let causal = (gen_pts + dep_pts + dir_pts)
        .clamp(Z, dec!(100))
        .round_dp(1);
    let (ind_act, crowd_src) = if let Some(tr) = inp.live_ctgov_trials {
        (deduplicate_industry_ctgov_programs(tr), CtgovIndustryLive)
    } else if let Some(p) = prof.filter(|p| !p.known_drugs.is_empty()) {
        (count_open_targets_active_drugs(p), OpenTargetsFallback)
    } else {
        (inp.tracked_program_count, LocalTracked)
    };

    const CROWD: [i64; 18] = [
        0, 12, 24, 35, 44, 52, 59, 65, 70, 74, 78, 82, 85, 90, 90, 95, 95, 95,
    ];
    let crowd = Decimal::from(CROWD.get(ind_act).copied().unwrap_or(100)).round_dp(1);
    rat.push(format!(
        "Crowding {crowd}/100 from {ind_act} active program(s) ({})",
        crowd_src.as_str()
    ));

    let locs = prof
        .map(|p| p.subcellular_locations.clone())
        .unwrap_or_default();
    let (mod_sc, unlock_mods, unote) = detect_unlock(prof, &locs, &tract);
    if let Some(n) = unote {
        rat.push(n);
    }

    let ulift = pick(
        mod_sc >= dec!(55),
        ((mod_sc - dec!(50)) * dec!(0.20)).min(dec!(10)),
        Z,
    );
    let ws = ((causal * (dec!(100) - crowd).max(Z)) / dec!(100) + ulift)
        .clamp(Z, dec!(100))
        .round_dp(1);
    let arch = if causal >= dec!(55) && crowd < dec!(40) {
        ValidatedWhiteSpace
    } else if mod_sc >= dec!(65) && causal >= dec!(35) && crowd < dec!(70) {
        ModalityUnlockInflection
    } else if causal >= dec!(50) && crowd < dec!(72) {
        BestInClassFastFollower
    } else if crowd < dec!(40) && causal >= dec!(35) {
        ValidatedWhiteSpace
    } else {
        CrowdedMeToo
    };

    let mut lts = inp.linked_tickers;
    lts.sort();
    lts.dedup();
    TargetRadarPoint {
        target_id: target.id,
        hgnc_symbol: target.hgnc_symbol.clone(),
        name: target.name.clone(),
        pathway: target.pathway.clone(),
        directionality_verified: dv,
        directionality_warning: dir_warn,
        causal_biology_score: causal,
        crowding_score: crowd,
        white_space_score: ws,
        modality_unlock_score: mod_sc,
        archetype: arch,
        industry_active_programs: ind_act,
        crowding_source: crowd_src,
        top_disease_name: top_dis,
        top_genetics_score: top_gen,
        depmap_min_effect: depmap_min,
        depmap_gated_out: depmap_gated,
        gnomad_loeuf: loeuf,
        haploinsufficiency_flag: hap_flag,
        subcellular_locations: locs,
        tractable_modalities: tract,
        unlock_modalities: unlock_mods,
        tracked_program_count: inp.tracked_program_count,
        linked_tickers: lts,
        rationale: rat,
    }
}

fn detect_unlock(
    prof: Option<&TargetBiologyProfile>,
    locs: &[String],
    tract: &[String],
) -> (Decimal, Vec<String>, Option<String>) {
    let Some(p) = prof else {
        return (Z, Vec::new(), None);
    };
    let joined = locs
        .iter()
        .map(|l| l.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("|");
    let has_m = |m: &str| tract.iter().any(|t| t.eq_ignore_ascii_case(m));
    let has_sm_c = p.tractability.iter().any(|b| {
        b.modality.eq_ignore_ascii_case("SM")
            && b.value
            && b.label.to_ascii_lowercase().contains("clinical")
    });
    let (has_sm, has_ab, has_pr) = (has_m("SM"), has_m("AB"), has_m("PR"));

    let (sc, mods, note): (Decimal, Vec<String>, Option<&str>) = if has_pipe(
        &joined,
        "nucleus|nucleoplasm|cytosol|cytoplasm|intracellular|mitochondr|endoplasmic",
    ) && !has_sm_c
    {
        (
            if has_pr {
                dec!(85)
            } else if !has_sm {
                dec!(78)
            } else {
                dec!(68)
            },
            vec!["Degrader / PROTAC".into(), "ASO / RNAi".into()],
            Some(
                "Modality unlock: intracellular/nuclear target without clinical SM precedent — Degrader/PROTAC or RNAi/ASO unlock",
            ),
        )
    } else if has_pipe(&joined, "membrane|cell surface") {
        if has_ab {
            (
                pick(!has_sm_c, dec!(72), dec!(55)),
                vec!["ADC".into(), "Bispecific".into(), "Radioligand".into()],
                Some(
                    "Cell-surface compartment enables ADC, bispecific, or radioligand differentiation",
                ),
            )
        } else {
            (
                dec!(60),
                vec!["Antibody".into(), "Bispecific".into()],
                Some("Membrane localization supports next-gen biologic / bispecific engagement"),
            )
        }
    } else if has_pipe(&joined, "secreted|extracellular|vesicle") {
        (
            pick(!has_ab, dec!(62), dec!(45)),
            vec!["Blocking Antibody".into(), "ASO / RNAi".into()],
            Some("Secreted target suitable for neutralizing mAb or upstream hepatic knockdown"),
        )
    } else if has_pr && !has_sm_c {
        (
            dec!(70),
            vec!["Degrader / PROTAC".into()],
            Some("PROTAC tractability without clinical SM precedent indicates modality unlock"),
        )
    } else {
        (dec!(20), Vec::new(), None)
    };
    (
        sc.clamp(Z, dec!(100)).round_dp(1),
        mods,
        note.map(str::to_string),
    )
}

fn norm_key(raw: &str) -> String {
    raw.to_ascii_lowercase()
        .chars()
        .map(|c| pick(c.is_ascii_alphanumeric(), c, ' '))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::clinical_evidence::TherapeuticArea::*;
    use crate::domain::research::TrialProtocolDetails;
    use crate::domain::target_biology::{
        DepMapLineageDependency,
        GeneticDirectionality::{self, *},
        TargetDiseaseAssociation, TargetGeneticConstraint, TargetKnownDrugRef,
        TargetTractabilityBucket,
    };
    use crate::engine::test_fixtures::{target_profile, trial_hit};
    use crate::ids::BiologicalTargetId;

    fn tgt(dir: Option<GeneticDirectionality>, p: TargetBiologyProfile) -> BiologicalTarget {
        let now = Utc::now();
        BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: p.approved_symbol.clone(),
            name: p.approved_name.clone(),
            ensembl_id: Some(p.ensembl_id.clone()),
            uniprot_id: None,
            biotype: Some("protein_coding".into()),
            pathway: Some("MAPK".into()),
            biology_summary: String::new(),
            directionality_verified: dir,
            open_targets_profile: Some(p),
            synced_at: Some(now),
            created_at: now,
            updated_at: now,
        }
    }

    fn base_prof(sym: &str) -> TargetBiologyProfile {
        TargetBiologyProfile {
            ensembl_id: "ENSG00000133703".into(),
            biotype: Some("protein_coding".into()),
            associated_diseases: vec![TargetDiseaseAssociation {
                disease_id: "EFO_0001".into(),
                disease_name: "Non-small cell lung carcinoma".into(),
                overall_score: dec!(0.88),
                genetic_association: Some(dec!(0.85)),
                somatic_mutation: Some(dec!(0.90)),
                known_drug: None,
                animal_model: None,
                literature: None,
                affected_pathway: None,
            }],
            tractability: vec![
                TargetTractabilityBucket {
                    modality: "PR".into(),
                    label: "Literature".into(),
                    value: true,
                },
                TargetTractabilityBucket {
                    modality: "SM".into(),
                    label: "Clinical Precedence".into(),
                    value: false,
                },
            ],
            subcellular_locations: vec!["Nucleus".into(), "Cytosol".into()],
            genetic_constraint: Some(TargetGeneticConstraint {
                pli: Some(dec!(0.99)),
                loeuf: Some(dec!(0.22)),
                oe_lof: Some(dec!(0.12)),
            }),
            depmap_essentiality: vec![DepMapLineageDependency {
                lineage: "Lung".into(),
                gene_effect: Some(dec!(-0.85)),
                dependent_cell_lines: Some(42),
                total_cell_lines: Some(110),
            }],
            ..target_profile(sym)
        }
    }

    fn sc<'a>(
        t: &'a BiologicalTarget,
        ta: TherapeuticArea,
        hints: &'a [String],
        lts: Vec<String>,
    ) -> TargetRadarPoint {
        score_moa_white_space(MoaRadarInput {
            target: t,
            indication_hints: hints,
            therapeutic_area: ta,
            live_ctgov_trials: None,
            tracked_program_count: 1,
            linked_tickers: lts,
        })
    }

    #[test]
    fn depmap_is_strictly_gated_to_oncology_and_loeuf_is_informational_only() {
        let (t, h) = (
            tgt(Some(GainOfFunctionInhibit), base_prof("WRN")),
            ["lung cancer".into()],
        );
        let (onc, imm) = (
            sc(&t, Oncology, &h, vec!["VRTX".into()]),
            sc(&t, Immunology, &h, vec!["VRTX".into()]),
        );
        assert!(
            !onc.depmap_gated_out
                && imm.depmap_gated_out
                && onc.causal_biology_score > imm.causal_biology_score
                && onc.haploinsufficiency_flag
        );
        assert!(
            (
                onc.gnomad_loeuf,
                onc.causal_biology_score,
                imm.causal_biology_score
            ) == (Some(dec!(0.22)), dec!(90.5), dec!(73.5))
        );
    }

    #[test]
    fn unverified_directionality_raises_warning_and_withholds_confidence_bonus() {
        let p = base_prof("TYK2");
        let (tu, tv) = (tgt(None, p.clone()), tgt(Some(LossOfFunctionProtect), p));
        let (u, v) = (
            sc(&tu, Immunology, &[], vec![]),
            sc(&tv, Immunology, &[], vec![]),
        );
        assert!(
            u.directionality_warning.is_some()
                && v.directionality_warning.is_none()
                && v.causal_biology_score - u.causal_biology_score == dec!(15.0)
        );
    }

    #[test]
    fn deduplicates_ctgov_industry_trials_and_ignores_academic_or_terminated() {
        let mk = |nct: &str, sp: &str, cls: &str, st: &str, dr: &str| ClinicalTrialSearchHit {
            brief_title: format!("Study of {dr}"),
            sponsor: sp.into(),
            conditions: vec!["NSCLC".into()],
            interventions: vec![dr.into()],
            enrollment: Some(120),
            protocol: Some(TrialProtocolDetails {
                sponsor_class: Some(cls.into()),
                ..Default::default()
            }),
            ..trial_hit(nct, "Phase 2", st)
        };
        assert_eq!(
            deduplicate_industry_ctgov_programs(&[
                mk(
                    "NCT00000001",
                    "BioCo Inc.",
                    "INDUSTRY",
                    "RECRUITING",
                    "BC-101"
                ),
                mk(
                    "NCT00000002",
                    "BioCo Inc.",
                    "INDUSTRY",
                    "ACTIVE_NOT_RECRUITING",
                    "BC-101"
                ),
                mk(
                    "NCT00000003",
                    "Rival Pharma",
                    "INDUSTRY",
                    "RECRUITING",
                    "RP-200"
                ),
                mk(
                    "NCT00000004",
                    "Stanford University",
                    "OTHER",
                    "RECRUITING",
                    "BC-101"
                ),
                mk(
                    "NCT00000005",
                    "Failed Bio",
                    "INDUSTRY",
                    "TERMINATED",
                    "FB-99"
                ),
            ]),
            2
        );
    }

    #[test]
    fn intracellular_target_without_sm_clinical_triggers_modality_unlock() {
        let mut prof = base_prof("STAT6");
        prof.known_drugs = (0..6)
            .map(|i| TargetKnownDrugRef {
                drug_id: format!("CHEMBL{i}"),
                drug_name: format!("Comp-{i}"),
                drug_type: Some("Small molecule".into()),
                phase: Some(2),
                status: Some("Recruiting".into()),
                disease_name: Some("Asthma".into()),
                mechanism_of_action: None,
            })
            .collect();
        let pt = sc(
            &tgt(Some(LossOfFunctionProtect), prof),
            Immunology,
            &[],
            vec![],
        );
        assert!(
            (
                pt.crowding_source,
                pt.industry_active_programs,
                pt.archetype
            ) == (OpenTargetsFallback, 6, ModalityUnlockInflection)
        );
        assert!(
            pt.modality_unlock_score >= dec!(75)
                && pt.unlock_modalities.iter().any(|m| m.contains("Degrader"))
        );
    }
}
