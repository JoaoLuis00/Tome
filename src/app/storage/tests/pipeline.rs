use super::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use chrono::{NaiveDate, Utc};
use rust_decimal::dec;

#[test]
fn pipeline_trials_and_catalysts_crud_and_foreign_key_semantics() {
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, DatePrecision,
        DrugModality, DrugProgram, ProgramStage,
    };
    use crate::ids::{CatalystId, ClinicalTrialId, DrugProgramId};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let now = Utc::now();

    let prog = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: "GLP-1/GIP".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(5_000_000_000)),
        probability_of_success: Some(dec!(45)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.0)),
        source: "manual".into(),
        external_id: None,
        notes: "SubQ + Oral".into(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog).unwrap();
    assert_eq!(store.list_drug_programs(vktx.id()).unwrap().len(), 1);
    assert_eq!(
        store
            .list_all_drug_programs_grouped()
            .unwrap()
            .get(&vktx.id())
            .unwrap()
            .len(),
        1
    );

    let trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 2".into(),
        phase: "Phase 2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(176),
        primary_completion_date: NaiveDate::from_ymd_opt(2026, 6, 30),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: NaiveDate::from_ymd_opt(2026, 12, 31),
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: Some("NCT06068946".into()),
        last_synced_at: Some(now),
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&trial).unwrap();
    assert_eq!(
        store
            .count_clinical_trials_by_asset()
            .unwrap()
            .get(&vktx.id()),
        Some(&1)
    );

    // Duplicate (asset_id, nct_id) violates UNIQUE constraint
    let mut dup_trial = trial.clone();
    dup_trial.id = ClinicalTrialId::new();
    assert!(store.create_clinical_trial(&dup_trial).is_err());

    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        trial_id: Some(trial.id),
        title: "VENTURE Oral Phase 2 Topline".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Quarter,
        target_date: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
        date_label: "Q3 2026".into(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: "Primary endpoint weight loss at 13 weeks".into(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&cat).unwrap();
    let (next_map, overdue_map) = store
        .list_next_upcoming_catalysts_by_asset(NaiveDate::from_ymd_opt(2026, 6, 1).unwrap())
        .unwrap();
    assert_eq!(next_map.get(&vktx.id()).unwrap().id, cat.id);
    assert_eq!(overdue_map.get(&vktx.id()).copied().unwrap_or(0), 0);

    // Past overdue catalyst does not shadow a future upcoming catalyst, and counts as overdue.
    let overdue_cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        trial_id: Some(trial.id),
        title: "Past Q1 Readout".into(),
        catalyst_type: CatalystType::Phase1Readout,
        date_precision: DatePrecision::Exact,
        target_date: NaiveDate::from_ymd_opt(2026, 3, 15).unwrap(),
        date_label: "2026-03-15".into(),
        impact: CatalystImpact::High,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&overdue_cat).unwrap();
    let (next_map2, overdue_map2) = store
        .list_next_upcoming_catalysts_by_asset(NaiveDate::from_ymd_opt(2026, 6, 1).unwrap())
        .unwrap();
    assert_eq!(next_map2.get(&vktx.id()).unwrap().id, cat.id);
    assert_eq!(overdue_map2.get(&vktx.id()).copied(), Some(1));
    assert!(store.delete_catalyst(overdue_cat.id).unwrap());

    // Deleting a DrugProgram sets program_id = NULL on trials and catalysts without deleting them!
    assert!(store.delete_drug_program(prog.id).unwrap());
    let reloaded_trial = store.get_clinical_trial(trial.id).unwrap().unwrap();
    assert_eq!(reloaded_trial.program_id, None);
    let reloaded_cat = store.get_catalyst(cat.id).unwrap().unwrap();
    assert_eq!(reloaded_cat.program_id, None);
    assert_eq!(reloaded_cat.trial_id, Some(trial.id));

    // Deleting a ClinicalTrial sets trial_id = NULL on catalysts without deleting them!
    assert!(store.delete_clinical_trial(trial.id).unwrap());
    let reloaded_cat2 = store.get_catalyst(cat.id).unwrap().unwrap();
    assert_eq!(reloaded_cat2.trial_id, None);

    // Deleting the Asset cascades and removes remaining catalysts.
    store.delete_asset(vktx.id()).unwrap();
    assert!(store.list_asset_catalysts(vktx.id()).unwrap().is_empty());
}

#[test]
fn store_enforces_same_asset_links_and_sync_batch_preserves_user_fields() {
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, DatePrecision,
        DrugModality, DrugProgram, ProgramStage,
    };
    use crate::ids::{CatalystId, ClinicalTrialId, DrugProgramId};

    let store = Store::open_in_memory().unwrap();
    let asset_a = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let asset_b = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk",
        "NYSE",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset_a).unwrap();
    store.upsert_asset(&asset_b).unwrap();

    let now = Utc::now();
    let prog_a = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: asset_a.id(),
        name: "VK2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: String::new(),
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
    store.create_drug_program(&prog_a).unwrap();

    // Trial on asset_b cannot link to asset_a's program
    let bad_trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: asset_b.id(),
        program_id: Some(prog_a.id),
        nct_id: "NCT06068946".into(),
        brief_title: "Cross-asset trial".into(),
        phase: "Phase 2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec![],
        interventions: vec![],
        enrollment: None,
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(store.create_clinical_trial(&bad_trial).is_err());

    // Valid trial on asset_a: user updates program_id and notes while a stale sync batch runs
    let mut trial_a = bad_trial.clone();
    trial_a.id = ClinicalTrialId::new();
    trial_a.asset_id = asset_a.id();
    trial_a.program_id = Some(prog_a.id);
    trial_a.notes = "User note".into();
    store.create_clinical_trial(&trial_a).unwrap();

    let mut stale_sync = trial_a.clone();
    stale_sync.program_id = None;
    stale_sync.notes = "Stale note".into();
    stale_sync.overall_status = "COMPLETED".into();

    let updated_ids = store.update_clinical_trials_batch(&[stale_sync]).unwrap();
    assert!(updated_ids.contains(&trial_a.id));

    let reloaded = store.get_clinical_trial(trial_a.id).unwrap().unwrap();
    assert_eq!(reloaded.overall_status, "COMPLETED");
    assert_eq!(reloaded.program_id, Some(prog_a.id));
    assert_eq!(reloaded.notes, "User note");

    // Cross-asset catalyst link rejected at Store layer too
    let bad_cat = Catalyst {
        id: CatalystId::new(),
        asset_id: asset_b.id(),
        program_id: Some(prog_a.id),
        trial_id: None,
        title: "Invalid link".into(),
        catalyst_type: CatalystType::Other,
        date_precision: DatePrecision::Year,
        target_date: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        date_label: "2026".into(),
        impact: CatalystImpact::Medium,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(store.create_catalyst(&bad_cat).is_err());
}

#[test]
fn deleting_program_or_catalyst_clears_note_links_and_bulk_cache_lookup_works() {
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision, DrugModality,
        DrugProgram, NoteCategory, ProgramStage, ResearchNote,
    };
    use crate::ids::{CatalystId, DrugProgramId, ResearchNoteId};
    use crate::market_data::{AssetFundamentals, QuoteSummary};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let nvo = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk",
        "NYSE",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&nvo).unwrap();

    let now = Utc::now();
    let prog = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: "GLP-1/GIP".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(5_000_000_000)),
        probability_of_success: Some(dec!(40)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.0)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog).unwrap();

    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        trial_id: None,
        title: "Phase 2b readout".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Quarter,
        target_date: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
        date_label: "Q3 2026".into(),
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

    let note = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
        category: NoteCategory::TrialData,
        title: "Linked note".into(),
        body_md: "Should survive program/catalyst deletion".into(),
        filing_accession: None,
        program_id: Some(prog.id.to_string()),
        catalyst_id: Some(cat.id.to_string()),
        created_at: now,
        updated_at: now,
    };
    store.upsert_research_note(&note).unwrap();

    // Deleting program clears program_id without wiping note or catalyst_id
    assert!(store.delete_drug_program(prog.id).unwrap());
    let after_prog = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!(after_prog.len(), 1);
    assert_eq!(after_prog[0].program_id, None);
    assert_eq!(
        after_prog[0].catalyst_id.as_deref(),
        Some(cat.id.to_string().as_str())
    );

    // Deleting catalyst clears catalyst_id without wiping note
    assert!(store.delete_catalyst(cat.id).unwrap());
    let after_cat = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!(after_cat.len(), 1);
    assert_eq!(after_cat[0].catalyst_id, None);

    // Bulk quote & fundamentals lookup matches stored entries (case-insensitive)
    store
        .upsert_cached_quote("VKTX", &QuoteSummary::from_price("VKTX", dec!(52.50), now))
        .unwrap();
    store
        .upsert_cached_quote("NVO", &QuoteSummary::from_price("NVO", dec!(120.00), now))
        .unwrap();
    store
        .upsert_cached_fundamentals(
            "VKTX",
            &AssetFundamentals {
                symbol: "VKTX".into(),
                as_of: now,
                market_cap: Some(5_500_000_000),
                ..AssetFundamentals::empty("VKTX", now)
            },
        )
        .unwrap();

    let syms = vec!["vktx".to_string(), "NVO".to_string(), "MISSING".to_string()];
    let quotes = store.list_cached_quotes_by_symbols(&syms).unwrap();
    assert_eq!(quotes.len(), 2);
    assert_eq!(quotes["VKTX"].price, dec!(52.50));
    assert_eq!(quotes["NVO"].price, dec!(120.00));

    let funds = store.list_cached_fundamentals_by_symbols(&syms).unwrap();
    assert_eq!(funds.len(), 1);
    assert_eq!(funds["VKTX"].market_cap, Some(5_500_000_000));
}
