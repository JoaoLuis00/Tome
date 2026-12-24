use super::{Store, d, mk_cat, mk_prog, mk_trial, sample_asset};
use crate::domain::alerts::AlertKind;
use crate::domain::catalyst_rubric::{CatalystKillSwitchRubric, RubricRevision};
use crate::domain::clinical_evidence::ReadoutArmResult;
use crate::domain::protocol_forensics::ProtocolCrossExamResult;
use crate::domain::research::{
    CatalystType, DatePrecision, DrugModality, FilingCategory, SecFiling, TrialProtocolDetails,
};
use crate::domain::safety_forensics::{
    ArmSafetySlice, CuratedControlBenchmark, TrialSafetyProfile,
};
use crate::domain::target_biology::{
    BiologicalTarget, GeneticDirectionality, TargetBiologyProfile,
};
use crate::engine::protocol_forensics::cross_examine_protocols;
use crate::ids::{BiologicalTargetId, CatalystRubricId, ControlBenchmarkId, RubricRevisionId};
use chrono::Utc;
use rust_decimal::dec;

#[test]
fn phase_8a_v15_migration_persists_sec_items_and_catalyst_rubrics() {
    let store = Store::open_in_memory().unwrap();
    let vktx = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&vktx).unwrap();
    assert!(
        store
            .list_alert_policies()
            .unwrap()
            .iter()
            .any(|p| p.alert_kind == AlertKind::OperationalConvergence)
    );

    store
        .upsert_sec_filings_batch(&[SecFiling {
            asset_id: vktx.id(),
            accession_number: "0001607678-26-000777".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: d(2026, 5, 10),
            report_date: None,
            primary_document: Some("f8k.htm".into()),
            description: Some("8-K".into()),
            sec_url: "https://www.sec.gov/example".into(),
            source: "sec_edgar".into(),
            items: vec!["5.02".into(), "1.02".into()],
        }])
        .unwrap();
    assert_eq!(
        store.list_sec_filings(vktx.id(), None, None).unwrap()[0].items,
        vec!["5.02", "1.02"]
    );

    let now = Utc::now();
    let mut cat = mk_cat(
        vktx.id(),
        None,
        None,
        "Phase 3 topline",
        d(2026, 9, 1),
        "2026-09-01",
    );
    cat.catalyst_type = CatalystType::Phase3Readout;
    cat.date_precision = DatePrecision::Exact;
    store.create_catalyst(&cat).unwrap();

    let rubric = CatalystKillSwitchRubric {
        id: CatalystRubricId::new(),
        catalyst_id: cat.id,
        asset_id: vktx.id(),
        program_id: None,
        trial_id: None,
        min_delta_pp: Some(dec!(12.5)),
        max_hr: Some(dec!(0.75)),
        max_p_value: Some(dec!(0.05)),
        require_itt: true,
        max_sae_rate_pct: Some(dec!(10)),
        max_ae_discontinuation_pct: Some(dec!(12)),
        max_dropout_imbalance_pp: Some(dec!(8)),
        action_on_hit: "Add".into(),
        action_on_mixed: "Hold".into(),
        action_on_kill: "Exit".into(),
        locked_manual_pos_pct: Some(dec!(45)),
        locked_evidence_pos_pct: Some(dec!(42.5)),
        notes: "Pre-registered".into(),
        locked_at: now,
        created_at: now,
        updated_at: now,
    };
    store.insert_catalyst_rubric(&rubric).unwrap();
    let fetched = store
        .get_catalyst_rubric_by_catalyst(cat.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        (fetched.max_hr, fetched.locked_evidence_pos_pct),
        (Some(dec!(0.75)), Some(dec!(42.5)))
    );

    store
        .insert_rubric_revision(&RubricRevision {
            id: RubricRevisionId::new(),
            rubric_id: rubric.id,
            catalyst_id: cat.id,
            changed_at: now,
            summary: "max_hr: 0.75 -> 0.85 (softened)".into(),
            softened_threshold: true,
            days_before_catalyst: Some(14),
            post_readout: false,
            diff_json: "[]".into(),
        })
        .unwrap();
    let revs = store.list_rubric_revisions(rubric.id).unwrap();
    assert!((revs.len(), revs[0].softened_threshold) == (1, true));
}

#[test]
fn phase_8b_v16_migration_idempotency_and_protocol_safety_storage() {
    let store = Store::open_in_memory().unwrap();
    super::migrations::migrate(&store.conn).unwrap();
    let version: i64 = store
        .conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .unwrap();
    assert!(version >= 16);

    let (now, asset) = (Utc::now(), sample_asset("VKTX", "NASDAQ"));
    store.upsert_asset(&asset).unwrap();

    let target = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "GLP1R".into(),
        name: "GLP-1 Receptor".into(),
        ensembl_id: Some("ENSG00000112164".into()),
        uniprot_id: None,
        biotype: None,
        pathway: Some("Incretin".into()),
        biology_summary: String::new(),
        directionality_verified: Some(GeneticDirectionality::LossOfFunctionProtect),
        open_targets_profile: None,
        synced_at: None,
        created_at: now,
        updated_at: now,
    };
    store.create_biological_target(&target).unwrap();
    assert_eq!(
        store
            .get_biological_target(target.id)
            .unwrap()
            .unwrap()
            .directionality_verified,
        Some(GeneticDirectionality::LossOfFunctionProtect)
    );
    assert!(
        store
            .update_biological_target_directionality(
                target.id,
                Some(GeneticDirectionality::GainOfFunctionInhibit),
                now
            )
            .unwrap()
    );
    assert_eq!(
        store
            .get_biological_target(target.id)
            .unwrap()
            .unwrap()
            .directionality_verified,
        Some(GeneticDirectionality::GainOfFunctionInhibit)
    );

    let prog = mk_prog(
        asset.id(),
        "VK-2735",
        DrugModality::Peptide,
        "GLP-1/GIP agonist",
        "Obesity",
    );
    store.create_drug_program(&prog).unwrap();

    let mk_t = |nct: &str, phase: &str, n: i64| {
        let mut t = mk_trial(asset.id(), Some(prog.id), nct, &format!("Trial {nct}"));
        t.phase = phase.into();
        t.conditions = vec!["Obesity".into()];
        t.interventions = vec!["VK-2735".into()];
        t.enrollment = Some(n);
        t.protocol = Some(TrialProtocolDetails::default());
        t
    };
    let (t_early, t_piv) = (
        mk_t("NCT06000001", "Phase 2", 45),
        mk_t("NCT06000002", "Phase 3", 400),
    );
    store.create_clinical_trial(&t_early).unwrap();
    store.create_clinical_trial(&t_piv).unwrap();

    let cmp = cross_examine_protocols(&t_early, &t_piv, now);
    let cmp_id = store.insert_protocol_comparison(&cmp).unwrap();
    let cmps: Vec<ProtocolCrossExamResult> =
        store.list_protocol_comparisons_for_trial(t_piv.id).unwrap();
    assert_eq!((cmps.len(), cmps[0].id), (1, Some(cmp_id)));
    assert!(store.delete_protocol_comparison(cmp_id).unwrap());

    let safety = TrialSafetyProfile {
        trial_id: t_early.id,
        nct_id: t_early.nct_id.clone(),
        arms: vec![ArmSafetySlice {
            arm_name: "VK-2735 15 mg".into(),
            started_n: Some(60),
            sae_rate_pct: Some(dec!(3.3)),
            ..Default::default()
        }],
        sae_terms: vec!["Nausea".into()],
        source: "ctgov_results".into(),
        fetched_at: now,
    };
    store.upsert_trial_safety_profile(&safety).unwrap();
    assert_eq!(
        store
            .get_trial_safety_profile(t_early.id)
            .unwrap()
            .unwrap()
            .arms[0]
            .sae_rate_pct,
        Some(dec!(3.3))
    );

    let bench = CuratedControlBenchmark {
        id: ControlBenchmarkId::new(),
        program_id: prog.id,
        label: "SURMOUNT Placebo".into(),
        source_citation: "NEJM 2022".into(),
        endpoint_name: "Body Weight Change %".into(),
        timepoint_weeks: Some(dec!(72)),
        line_of_therapy: "1L".into(),
        control_rate_or_mean: dec!(-3.1),
        control_sd: Some(dec!(4.5)),
        control_n: 643,
        is_binary_rate: false,
        higher_is_better: false,
        created_at: now,
    };
    store.insert_curated_control_benchmark(&bench).unwrap();
    let benches = store.list_curated_control_benchmarks(prog.id).unwrap();
    assert_eq!(
        (benches.len(), benches[0].control_rate_or_mean),
        (1, dec!(-3.1))
    );
    assert!(
        store
            .delete_curated_control_benchmark(prog.id, bench.id)
            .unwrap()
    );
    assert!(
        store
            .list_curated_control_benchmarks(prog.id)
            .unwrap()
            .is_empty()
    );

    let legacy_prof: TargetBiologyProfile = serde_json::from_str(r#"{"ensembl_id":"ENSG00000133703","approved_symbol":"KRAS","approved_name":"KRAS","fetched_at":"2026-01-01T00:00:00Z"}"#).unwrap();
    assert!(
        legacy_prof.subcellular_locations.is_empty()
            && legacy_prof.genetic_constraint.is_none()
            && legacy_prof.depmap_essentiality.is_empty()
            && legacy_prof.interactions.is_empty()
            && legacy_prof.known_drugs.is_empty()
    );

    let legacy_target: BiologicalTarget = serde_json::from_str(&format!(r#"{{"id":"{}","hgnc_symbol":"KRAS","name":"KRAS","created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}}"#, BiologicalTargetId::new())).unwrap();
    assert!(legacy_target.directionality_verified.is_none());

    let legacy_proto: TrialProtocolDetails =
        serde_json::from_str(r#"{"sponsor":"Acme Bio","has_results":false}"#).unwrap();
    assert!(
        legacy_proto.has_dmc.is_none()
            && legacy_proto.us_eu_site_share_pct.is_none()
            && legacy_proto.intervention_descriptions.is_empty()
    );

    let legacy_arm: ReadoutArmResult =
        serde_json::from_str(r#"{"arm_name":"Active","response_rate_pct":"42.5"}"#).unwrap();
    assert!(legacy_arm.ae_dropout_n.is_none() && legacy_arm.baseline_age_mean.is_none());
}
