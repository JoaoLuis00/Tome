use super::{Store, sample_asset, store};
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use chrono::{NaiveDate, Utc};
use rust_decimal::dec;

#[test]
fn research_foundation_storage_round_trip() {
    use crate::domain::research::{
        AnalystAction, AnalystRating, AssetThesis, Conviction, NoteCategory, ResearchNote,
        ThesisStance,
    };
    use crate::ids::{AnalystRatingId, ResearchNoteId};
    use crate::market_data::AssetFundamentals;

    let store = store();
    let vktx = sample_asset("VKTX", "NASDAQ");
    let mrna = sample_asset("MRNA", "NASDAQ");
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&mrna).unwrap();

    // Multiple watchlists
    let bio = store.create_watchlist("Biotech Core").unwrap();
    store.add_watchlist_member(bio.id, vktx.id()).unwrap();
    store.add_watchlist_member(bio.id, mrna.id()).unwrap();
    assert_eq!(store.list_watchlist_members(bio.id).unwrap().len(), 2);
    assert!(store.rename_watchlist(bio.id, "Biotech Focus").unwrap());
    assert_eq!(
        store.get_watchlist(bio.id).unwrap().unwrap().name,
        "Biotech Focus"
    );

    // Living thesis upsert
    let thesis = AssetThesis {
        asset_id: vktx.id(),
        stance: ThesisStance::Bullish,
        conviction: Conviction::High,
        fair_value: Some(dec!(85.50)),
        body_md: "## Overview\nDual GLP-1/GIP agonist.".into(),
        updated_at: Utc::now(),
    };
    store.upsert_thesis(&thesis).unwrap();
    let loaded_thesis = store.get_thesis(vktx.id()).unwrap().unwrap();
    assert_eq!(loaded_thesis.stance, ThesisStance::Bullish);
    assert_eq!(loaded_thesis.fair_value, Some(dec!(85.50)));

    // Dated research journal with category filter
    let now = Utc::now();
    let n1 = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(),
        category: NoteCategory::TrialData,
        title: "Phase 2 VENTURE readout".into(),
        body_md: "Strong weight loss efficacy.".into(),
        filing_accession: None,
        program_id: None,
        catalyst_id: None,
        created_at: now,
        updated_at: now,
    };
    let n2 = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        category: NoteCategory::Filing,
        title: "10-K review".into(),
        body_md: "Cash runway > 24m.".into(),
        filing_accession: Some("0001234-26-000001".into()),
        program_id: None,
        catalyst_id: None,
        created_at: now,
        updated_at: now,
    };
    store.upsert_research_note(&n1).unwrap();
    store.upsert_research_note(&n2).unwrap();
    let all_notes = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!(all_notes.len(), 2);
    assert_eq!(all_notes[0].id, n2.id); // newer note_date first
    let trial_notes = store
        .list_research_notes(vktx.id(), Some(NoteCategory::TrialData))
        .unwrap();
    assert_eq!(trial_notes.len(), 1);
    assert_eq!(trial_notes[0].id, n1.id);

    // Analyst ratings: manual row + external provider upsert safety
    let manual = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id: vktx.id(),
        firm: "Leerink Partners".into(),
        rating: "Outperform".into(),
        action: AnalystAction::Reiterated,
        price_target: Some(dec!(95)),
        prior_price_target: Some(dec!(90)),
        rating_date: NaiveDate::from_ymd_opt(2026, 3, 2).unwrap(),
        source: "manual".into(),
        external_id: None,
        notes: Some("Raised PT after competitor update".into()),
        created_at: now,
    };
    let vendor_v1 = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id: vktx.id(),
        firm: "Jefferies".into(),
        rating: "Buy".into(),
        action: AnalystAction::Maintained,
        price_target: Some(dec!(100)),
        prior_price_target: None,
        rating_date: NaiveDate::from_ymd_opt(2026, 3, 3).unwrap(),
        source: "fmp".into(),
        external_id: Some("ext-42".into()),
        notes: None,
        created_at: now,
    };
    let mut vendor_v2 = vendor_v1.clone();
    vendor_v2.id = AnalystRatingId::new();
    vendor_v2.price_target = Some(dec!(110));

    store.upsert_analyst_rating(&manual).unwrap();
    store.upsert_analyst_rating(&vendor_v1).unwrap();
    store.upsert_analyst_rating(&vendor_v2).unwrap();

    let ratings = store.list_analyst_ratings(vktx.id()).unwrap();
    assert_eq!(ratings.len(), 2);
    assert_eq!(ratings[0].firm, "Jefferies");
    assert_eq!(ratings[0].price_target, Some(dec!(110)));
    assert_eq!(ratings[1].firm, "Leerink Partners");

    // Settings
    store
        .set_setting("sec_user_agent", "TomeResearch me@example.com")
        .unwrap();
    assert_eq!(
        store.get_setting("sec_user_agent").unwrap().as_deref(),
        Some("TomeResearch me@example.com")
    );

    // Legacy fundamentals_cache JSON without analyst consensus fields deserializes cleanly
    let legacy_json = r#"{
        "symbol": "VKTX",
        "market_cap": 5000000000,
        "trailing_pe": null,
        "forward_pe": null,
        "trailing_eps": null,
        "dividend_yield_pct": null,
        "beta": "1.15",
        "price_to_book": null,
        "price_to_sales": null,
        "profit_margin_pct": null,
        "revenue_growth_pct": null,
        "average_volume": 1200000,
        "sector": "Healthcare",
        "industry": "Biotechnology",
        "as_of": "2026-01-01T00:00:00Z"
    }"#;
    let parsed: AssetFundamentals = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(parsed.symbol, "VKTX");
    assert_eq!(parsed.target_mean, None);
    assert_eq!(parsed.analyst_count, None);
}

#[test]
fn migration_v7_external_ids_filings_and_biotech_financials_merge() {
    use crate::domain::research::{
        AssetExternalId, BiotechFinancials, FilingCategory, PROVIDER_SEC_CIK, SecFiling,
    };
    use crate::research_data::XbrlFinancialsSnapshot;

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    // External ID upsert & lookup
    let now = Utc::now();
    let ext = AssetExternalId {
        asset_id: vktx.id(),
        provider: PROVIDER_SEC_CIK.into(),
        external_id: "0001607678".into(),
        metadata_json: Some(r#"{"entity_name":"Viking Therapeutics, Inc."}"#.into()),
        synced_at: now,
    };
    store.upsert_asset_external_id(&ext).unwrap();
    assert_eq!(
        store
            .get_asset_external_id(vktx.id(), PROVIDER_SEC_CIK)
            .unwrap()
            .unwrap()
            .external_id,
        "0001607678"
    );

    // Filings batch upsert counts newly inserted rows and deduplicates re-syncs
    let f1 = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000010".into(),
        form_type: "10-Q".into(),
        category: FilingCategory::Financial,
        filing_date: NaiveDate::from_ymd_opt(2026, 4, 28).unwrap(),
        report_date: NaiveDate::from_ymd_opt(2026, 3, 31),
        primary_document: Some("vktx-20260331.htm".into()),
        description: Some("Form 10-Q".into()),
        sec_url:
            "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/vktx-20260331.htm"
                .into(),
        source: "sec_edgar".into(),
        items: Vec::new(),
    };
    let f2 = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000015".into(),
        form_type: "S-3ASR".into(),
        category: FilingCategory::Dilution,
        filing_date: NaiveDate::from_ymd_opt(2026, 5, 2).unwrap(),
        report_date: None,
        primary_document: Some("s3asr.htm".into()),
        description: Some("Automatic shelf registration".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000015/s3asr.htm"
            .into(),
        source: "sec_edgar".into(),
        items: Vec::new(),
    };

    assert_eq!(
        store
            .upsert_sec_filings_batch(&[f1.clone(), f2.clone()])
            .unwrap(),
        2
    );
    assert_eq!(store.upsert_sec_filings_batch(&[f1, f2]).unwrap(), 0);

    let all = store.list_sec_filings(vktx.id(), None, None).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].form_type, "S-3ASR");
    let dilution = store
        .list_sec_filings(vktx.id(), Some(FilingCategory::Dilution), None)
        .unwrap();
    assert_eq!(dilution.len(), 1);
    assert_eq!(
        store.count_sec_filings_by_asset().unwrap().get(&vktx.id()),
        Some(&2)
    );

    // Save manual pro-forma override first, then merge XBRL — overrides MUST survive!
    let mut manual = BiotechFinancials::empty(vktx.id(), "USD");
    manual.override_cash = Some(dec!(950_000_000));
    manual.stated_runway_note = Some("Guides into 2029".into());
    manual.shelf_atm_notes = Some("$500M S-3ASR shelf".into());
    manual.override_updated_at = Some(now);
    store.upsert_biotech_financials(&manual).unwrap();

    let snap = XbrlFinancialsSnapshot {
        cik: "0001607678".into(),
        entity_name: Some("Viking Therapeutics, Inc.".into()),
        reporting_currency: "USD".into(),
        cash_and_equivalents: Some(dec!(200_000_000)),
        marketable_securities: Some(dec!(600_000_000)),
        total_debt: Some(dec!(40_000_000)),
        quarterly_operating_burn: Some(dec!(45_000_000)),
        rd_expense_ttm: Some(dec!(140_000_000)),
        shares_outstanding: Some(dec!(112_000_000)),
        shares_1y_ago: Some(dec!(100_000_000)),
        shares_3y_ago: Some(dec!(75_000_000)),
        period_end_date: NaiveDate::from_ymd_opt(2026, 3, 31),
    };
    let merged = store.merge_xbrl_financials(vktx.id(), &snap, now).unwrap();
    assert_eq!(merged.cash_and_equivalents, Some(dec!(200_000_000)));
    assert_eq!(merged.marketable_securities, Some(dec!(600_000_000)));
    assert_eq!(merged.quarterly_operating_burn, Some(dec!(45_000_000)));
    // Overrides preserved intact:
    assert_eq!(merged.override_cash, Some(dec!(950_000_000)));
    assert_eq!(
        merged.stated_runway_note.as_deref(),
        Some("Guides into 2029")
    );
    assert_eq!(
        merged.shelf_atm_notes.as_deref(),
        Some("$500M S-3ASR shelf")
    );

    // ON DELETE CASCADE cleans up all 6B rows when asset is deleted
    store.delete_asset(vktx.id()).unwrap();
    assert!(
        store
            .get_asset_external_id(vktx.id(), PROVIDER_SEC_CIK)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .list_sec_filings(vktx.id(), None, None)
            .unwrap()
            .is_empty()
    );
    assert!(store.get_biotech_financials(vktx.id()).unwrap().is_none());
}

#[test]
fn sec_filing_documents_round_trip_and_cleanup() {
    use crate::domain::research::{FilingCategory, SecFiling, SecFilingDocument};

    let store = store();
    let asset = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&asset).unwrap();

    let filing = SecFiling {
        asset_id: asset.id(),
        accession_number: "0001564590-26-009999".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        report_date: None,
        primary_document: Some("vktx-8k.htm".into()),
        description: Some("Current Report".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/vktx-8k.htm"
            .into(),
        source: "sec_edgar".into(),
        items: vec!["7.01".into(), "8.01".into()],
    };
    assert_eq!(store.upsert_sec_filings_batch(&[filing]).unwrap(), 1);

    let now = Utc::now();
    let docs = vec![
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: "0001564590-26-009999".into(),
            doc_role: "primary".into(),
            doc_type: "8-K".into(),
            filename: "vktx-8k.htm".into(),
            description: Some("8-K Body".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/vktx-8k.htm"
                    .into(),
            plain_text: "Item 7.01 Regulation FD Disclosure".into(),
            char_count: 34,
            excerpt: "Item 7.01 Regulation FD Disclosure".into(),
            fetched_at: now,
        },
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: "0001564590-26-009999".into(),
            doc_role: "ex99_1".into(),
            doc_type: "EX-99.1".into(),
            filename: "ex99-1.htm".into(),
            description: Some("Press Release".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/ex99-1.htm"
                    .into(),
            plain_text: "VKTX Phase 2b topline results p < 0.0001".into(),
            char_count: 40,
            excerpt: "VKTX Phase 2b topline results".into(),
            fetched_at: now,
        },
    ];

    assert_eq!(store.upsert_sec_filing_documents_batch(&docs).unwrap(), 2);
    // Upserting same roles updates in place with 0 new inserts
    assert_eq!(store.upsert_sec_filing_documents_batch(&docs).unwrap(), 0);

    let metas = store.list_sec_filing_document_metas(asset.id()).unwrap();
    assert_eq!(metas.len(), 2);
    assert_eq!(
        metas[0].filing_date,
        Some(NaiveDate::from_ymd_opt(2026, 12, 10).unwrap())
    );
    assert_eq!(metas[0].form_type.as_deref(), Some("8-K"));

    let for_acc = store
        .list_sec_filing_documents_for_accession(asset.id(), "0001564590-26-009999")
        .unwrap();
    assert_eq!(for_acc.len(), 2);
    // Ordered ex99_1 before primary
    assert_eq!(for_acc[0].doc_role, "ex99_1");
    assert_eq!(for_acc[1].doc_role, "primary");

    let cached_acc = store.cached_sec_document_accessions(asset.id()).unwrap();
    assert!(cached_acc.contains("0001564590-26-009999"));

    let for_asset = store
        .list_sec_filing_documents_for_asset(asset.id(), Some(10))
        .unwrap();
    assert_eq!(for_asset.len(), 2);

    assert_eq!(store.delete_sec_filings_for_asset(asset.id()).unwrap(), 1);
    assert!(
        store
            .list_sec_filing_document_metas(asset.id())
            .unwrap()
            .is_empty()
    );
}
