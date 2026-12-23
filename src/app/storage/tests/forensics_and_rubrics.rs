use super::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use chrono::{NaiveDate, Utc};
use rust_decimal::dec;

#[test]
fn phase_8a_v15_migration_persists_sec_items_and_catalyst_rubrics() {
    use crate::domain::alerts::AlertKind;
    use crate::domain::catalyst_rubric::{CatalystKillSwitchRubric, RubricRevision};
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision, FilingCategory,
        SecFiling,
    };
    use crate::ids::{CatalystId, CatalystRubricId, RubricRevisionId};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "NASDAQ",
        "Viking",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    // v15 seeds operational_convergence alert policy
    let policies = store.list_alert_policies().unwrap();
    assert!(
        policies
            .iter()
            .any(|p| p.alert_kind == AlertKind::OperationalConvergence)
    );

    // sec_filings.items_json round-trip
    let f = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000777".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(),
        report_date: None,
        primary_document: Some("f8k.htm".into()),
        description: Some("8-K".into()),
        sec_url: "https://www.sec.gov/example".into(),
        source: "sec_edgar".into(),
        items: vec!["5.02".into(), "1.02".into()],
    };
    store.upsert_sec_filings_batch(&[f]).unwrap();
    let loaded = store.list_sec_filings(vktx.id(), None, None).unwrap();
    assert_eq!(loaded[0].items, vec!["5.02", "1.02"]);

    // catalyst_rubrics + append-only catalyst_rubric_revisions
    let now = Utc::now();
    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: None,
        trial_id: None,
        title: "Phase 3 topline".into(),
        catalyst_type: CatalystType::Phase3Readout,
        date_precision: DatePrecision::Exact,
        target_date: NaiveDate::from_ymd_opt(2026, 9, 1).unwrap(),
        date_label: "2026-09-01".into(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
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
        .expect("rubric exists");
    assert_eq!(fetched.max_hr, Some(dec!(0.75)));
    assert_eq!(fetched.locked_evidence_pos_pct, Some(dec!(42.5)));

    let rev = RubricRevision {
        id: RubricRevisionId::new(),
        rubric_id: rubric.id,
        catalyst_id: cat.id,
        changed_at: now,
        summary: "max_hr: 0.75 -> 0.85 (softened)".into(),
        softened_threshold: true,
        days_before_catalyst: Some(14),
        post_readout: false,
        diff_json: "[]".into(),
    };
    store.insert_rubric_revision(&rev).unwrap();
    let revs = store.list_rubric_revisions(rubric.id).unwrap();
    assert_eq!(revs.len(), 1);
    assert!(revs[0].softened_threshold);
}

#[test]
fn phase_8b_v16_migration_idempotency_and_protocol_safety_storage() {
    use crate::domain::clinical_evidence::ReadoutArmResult;
    use crate::domain::protocol_forensics::ProtocolCrossExamResult;
    use crate::domain::research::{
        ClinicalTrial, DrugModality, DrugProgram, ProgramStage, TrialProtocolDetails,
    };
    use crate::domain::safety_forensics::{
        ArmSafetySlice, CuratedControlBenchmark, TrialSafetyProfile,
    };
    use crate::domain::target_biology::{
        BiologicalTarget, GeneticDirectionality, TargetBiologyProfile,
    };
    use crate::engine::protocol_forensics::cross_examine_protocols;
    use crate::ids::{BiologicalTargetId, ClinicalTrialId, ControlBenchmarkId, DrugProgramId};

    let store = Store::open_in_memory().unwrap();
    // Re-running migrate on a v16 DB must be cleanly idempotent
    super::migrations::migrate(&store.conn).unwrap();
    let version: i64 = store
        .conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .unwrap();
    assert!(version >= 16);

    let now = Utc::now();
    let asset = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset).unwrap();

    // Directionality round-trip on BiologicalTarget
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
    let loaded_target = store.get_biological_target(target.id).unwrap().unwrap();
    assert_eq!(
        loaded_target.directionality_verified,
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

    // Program + two trials -> protocol_comparisons + trial_safety_profiles + curated_control_benchmarks
    let prog = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: asset.id(),
        name: "VK-2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: "GLP-1/GIP agonist".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: None,
        probability_of_success: None,
        ownership_pct: None,
        peak_sales_multiple: None,
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog).unwrap();

    let mk_trial = |nct: &str, phase: &str, n: i64| ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: asset.id(),
        program_id: Some(prog.id),
        nct_id: nct.into(),
        brief_title: format!("Trial {nct}"),
        phase: phase.into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK-2735".into()],
        enrollment: Some(n),
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: Some(TrialProtocolDetails::default()),
        endpoint_hardness_override: None,
        source: "manual".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    let t_early = mk_trial("NCT06000001", "Phase 2", 45);
    let t_piv = mk_trial("NCT06000002", "Phase 3", 400);
    store.create_clinical_trial(&t_early).unwrap();
    store.create_clinical_trial(&t_piv).unwrap();

    let cmp = cross_examine_protocols(&t_early, &t_piv, now);
    let cmp_id = store.insert_protocol_comparison(&cmp).unwrap();
    let cmps: Vec<ProtocolCrossExamResult> =
        store.list_protocol_comparisons_for_trial(t_piv.id).unwrap();
    assert_eq!(cmps.len(), 1);
    assert_eq!(cmps[0].id, Some(cmp_id));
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
    let loaded_safety = store.get_trial_safety_profile(t_early.id).unwrap().unwrap();
    assert_eq!(loaded_safety.arms[0].sae_rate_pct, Some(dec!(3.3)));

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
    assert_eq!(benches.len(), 1);
    assert_eq!(benches[0].control_rate_or_mean, dec!(-3.1));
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

    // Backwards-compat JSON deserialization for pre-Phase-8B cached payloads lacking new fields
    let legacy_profile_json = r#"{
        "ensembl_id": "ENSG00000133703",
        "approved_symbol": "KRAS",
        "approved_name": "KRAS",
        "fetched_at": "2026-01-01T00:00:00Z"
    }"#;
    let legacy_prof: TargetBiologyProfile = serde_json::from_str(legacy_profile_json).unwrap();
    assert!(legacy_prof.subcellular_locations.is_empty());
    assert!(legacy_prof.genetic_constraint.is_none());
    assert!(legacy_prof.depmap_essentiality.is_empty());
    assert!(legacy_prof.interactions.is_empty());
    assert!(legacy_prof.known_drugs.is_empty());

    let legacy_target_json = format!(
        r#"{{
            "id": "{}",
            "hgnc_symbol": "KRAS",
            "name": "KRAS",
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z"
        }}"#,
        BiologicalTargetId::new()
    );
    let legacy_target: BiologicalTarget = serde_json::from_str(&legacy_target_json).unwrap();
    assert!(legacy_target.directionality_verified.is_none());

    let legacy_proto: TrialProtocolDetails =
        serde_json::from_str(r#"{"sponsor": "Acme Bio", "has_results": false}"#).unwrap();
    assert!(legacy_proto.has_dmc.is_none());
    assert!(legacy_proto.us_eu_site_share_pct.is_none());
    assert!(legacy_proto.intervention_descriptions.is_empty());

    let legacy_arm: ReadoutArmResult =
        serde_json::from_str(r#"{"arm_name": "Active", "response_rate_pct": "42.5"}"#).unwrap();
    assert!(legacy_arm.ae_dropout_n.is_none());
    assert!(legacy_arm.baseline_age_mean.is_none());
}
