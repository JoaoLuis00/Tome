use super::{Store, d, mk_cat, mk_prog, mk_trial, sample_asset};
use crate::domain::research::{
    CatalystImpact, CatalystType, DatePrecision, DrugModality, NoteCategory, ResearchNote,
};
use crate::ids::{ClinicalTrialId, ResearchNoteId};
use crate::market_data::{AssetFundamentals, QuoteSummary};
use chrono::Utc;
use rust_decimal::dec;

#[test]
fn pipeline_trials_and_catalysts_crud_and_foreign_key_semantics() {
    let store = Store::open_in_memory().unwrap();
    let vktx = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&vktx).unwrap();
    let now = Utc::now();

    let mut prog = mk_prog(
        vktx.id(),
        "VK2735",
        DrugModality::Peptide,
        "GLP-1/GIP",
        "Obesity",
    );
    prog.peak_sales_usd = Some(dec!(5_000_000_000));
    prog.probability_of_success = Some(dec!(45));
    prog.ownership_pct = Some(dec!(100));
    prog.peak_sales_multiple = Some(dec!(3.0));
    prog.notes = "SubQ + Oral".into();
    store.create_drug_program(&prog).unwrap();
    assert_eq!(
        (
            store.list_drug_programs(vktx.id()).unwrap().len(),
            store.list_all_drug_programs_grouped().unwrap()[&vktx.id()].len()
        ),
        (1, 1)
    );

    let mut trial = mk_trial(vktx.id(), Some(prog.id), "NCT06068946", "VENTURE Phase 2");
    trial.conditions = vec!["Obesity".into()];
    trial.interventions = vec!["VK2735".into()];
    trial.enrollment = Some(176);
    trial.primary_completion_date = Some(d(2026, 6, 30));
    trial.primary_completion_precision = Some(DatePrecision::Month);
    trial.completion_date = Some(d(2026, 12, 31));
    trial.source = "clinicaltrials_gov".into();
    trial.external_id = Some("NCT06068946".into());
    trial.last_synced_at = Some(now);
    store.create_clinical_trial(&trial).unwrap();
    assert_eq!(
        store
            .count_clinical_trials_by_asset()
            .unwrap()
            .get(&vktx.id()),
        Some(&1)
    );

    let mut dup = trial.clone();
    dup.id = ClinicalTrialId::new();
    assert!(store.create_clinical_trial(&dup).is_err());

    let cat = mk_cat(
        vktx.id(),
        Some(prog.id),
        Some(trial.id),
        "VENTURE Oral Phase 2 Topline",
        d(2026, 9, 30),
        "Q3 2026",
    );
    store.create_catalyst(&cat).unwrap();
    let (next_map, overdue_map) = store
        .list_next_upcoming_catalysts_by_asset(d(2026, 6, 1))
        .unwrap();
    assert_eq!(
        (
            next_map[&vktx.id()].id,
            overdue_map.get(&vktx.id()).copied().unwrap_or(0)
        ),
        (cat.id, 0)
    );

    let mut overdue = mk_cat(
        vktx.id(),
        Some(prog.id),
        Some(trial.id),
        "Past Q1 Readout",
        d(2026, 3, 15),
        "2026-03-15",
    );
    overdue.catalyst_type = CatalystType::Phase1Readout;
    overdue.date_precision = DatePrecision::Exact;
    overdue.impact = CatalystImpact::High;
    store.create_catalyst(&overdue).unwrap();
    let (next2, over2) = store
        .list_next_upcoming_catalysts_by_asset(d(2026, 6, 1))
        .unwrap();
    assert_eq!(
        (next2[&vktx.id()].id, over2.get(&vktx.id()).copied()),
        (cat.id, Some(1))
    );
    assert!(store.delete_catalyst(overdue.id).unwrap());

    assert!(store.delete_drug_program(prog.id).unwrap());
    assert_eq!(
        store
            .get_clinical_trial(trial.id)
            .unwrap()
            .unwrap()
            .program_id,
        None
    );
    let rc1 = store.get_catalyst(cat.id).unwrap().unwrap();
    assert_eq!((rc1.program_id, rc1.trial_id), (None, Some(trial.id)));

    assert!(store.delete_clinical_trial(trial.id).unwrap());
    assert_eq!(store.get_catalyst(cat.id).unwrap().unwrap().trial_id, None);

    store.delete_asset(vktx.id()).unwrap();
    assert!(store.list_asset_catalysts(vktx.id()).unwrap().is_empty());
}

#[test]
fn store_enforces_same_asset_links_and_sync_batch_preserves_user_fields() {
    let store = Store::open_in_memory().unwrap();
    let (asset_a, asset_b) = (sample_asset("VKTX", "NASDAQ"), sample_asset("NVO", "NYSE"));
    store.upsert_asset(&asset_a).unwrap();
    store.upsert_asset(&asset_b).unwrap();

    let prog_a = mk_prog(asset_a.id(), "VK2735", DrugModality::Peptide, "", "Obesity");
    store.create_drug_program(&prog_a).unwrap();

    let bad_trial = mk_trial(
        asset_b.id(),
        Some(prog_a.id),
        "NCT06068946",
        "Cross-asset trial",
    );
    assert!(store.create_clinical_trial(&bad_trial).is_err());

    let mut trial_a = mk_trial(
        asset_a.id(),
        Some(prog_a.id),
        "NCT06068946",
        "Cross-asset trial",
    );
    trial_a.notes = "User note".into();
    store.create_clinical_trial(&trial_a).unwrap();

    let mut stale = trial_a.clone();
    stale.program_id = None;
    stale.notes = "Stale note".into();
    stale.overall_status = "COMPLETED".into();
    assert!(
        store
            .update_clinical_trials_batch(&[stale])
            .unwrap()
            .contains(&trial_a.id)
    );

    let reloaded = store.get_clinical_trial(trial_a.id).unwrap().unwrap();
    assert_eq!(
        (
            reloaded.overall_status.as_str(),
            reloaded.program_id,
            reloaded.notes.as_str()
        ),
        ("COMPLETED", Some(prog_a.id), "User note")
    );

    let bad_cat = mk_cat(
        asset_b.id(),
        Some(prog_a.id),
        None,
        "Invalid link",
        d(2026, 12, 31),
        "2026",
    );
    assert!(store.create_catalyst(&bad_cat).is_err());
}

#[test]
fn deleting_program_or_catalyst_clears_note_links_and_bulk_cache_lookup_works() {
    let store = Store::open_in_memory().unwrap();
    let (vktx, nvo) = (sample_asset("VKTX", "NASDAQ"), sample_asset("NVO", "NYSE"));
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&nvo).unwrap();
    let now = Utc::now();

    let mut prog = mk_prog(
        vktx.id(),
        "VK2735",
        DrugModality::Peptide,
        "GLP-1/GIP",
        "Obesity",
    );
    prog.peak_sales_usd = Some(dec!(5_000_000_000));
    prog.probability_of_success = Some(dec!(40));
    store.create_drug_program(&prog).unwrap();

    let cat = mk_cat(
        vktx.id(),
        Some(prog.id),
        None,
        "Phase 2b readout",
        d(2026, 9, 30),
        "Q3 2026",
    );
    store.create_catalyst(&cat).unwrap();

    let note = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: d(2026, 6, 1),
        category: NoteCategory::TrialData,
        title: "Linked note".into(),
        body_md: "Should survive".into(),
        filing_accession: None,
        program_id: Some(prog.id.to_string()),
        catalyst_id: Some(cat.id.to_string()),
        created_at: now,
        updated_at: now,
    };
    store.upsert_research_note(&note).unwrap();

    assert!(store.delete_drug_program(prog.id).unwrap());
    let after_prog = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!(
        (
            after_prog.len(),
            &after_prog[0].program_id,
            after_prog[0].catalyst_id.as_deref()
        ),
        (1, &None, Some(cat.id.to_string().as_str()))
    );

    assert!(store.delete_catalyst(cat.id).unwrap());
    let after_cat = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!((after_cat.len(), &after_cat[0].catalyst_id), (1, &None));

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

    let syms = vec!["vktx".into(), "NVO".into(), "MISSING".into()];
    let quotes = store.list_cached_quotes_by_symbols(&syms).unwrap();
    assert_eq!(
        (quotes.len(), quotes["VKTX"].price, quotes["NVO"].price),
        (2, dec!(52.50), dec!(120.00))
    );
    let funds = store.list_cached_fundamentals_by_symbols(&syms).unwrap();
    assert_eq!(
        (funds.len(), funds["VKTX"].market_cap),
        (1, Some(5_500_000_000))
    );
}
