use super::{Store, d, sample_asset, store};
use crate::domain::research::{
    AnalystAction, AnalystRating, AssetExternalId, AssetThesis, BiotechFinancials, Conviction,
    FilingCategory, NoteCategory, PROVIDER_SEC_CIK, ResearchNote, SecFiling, SecFilingDocument,
    ThesisStance,
};
use crate::ids::{AnalystRatingId, ResearchNoteId};
use crate::market_data::AssetFundamentals;
use crate::research_data::XbrlFinancialsSnapshot;
use chrono::Utc;
use rust_decimal::dec;

#[test]
fn research_foundation_storage_round_trip() {
    let store = store();
    let (vktx, mrna) = (
        sample_asset("VKTX", "NASDAQ"),
        sample_asset("MRNA", "NASDAQ"),
    );
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&mrna).unwrap();

    let bio = store.create_watchlist("Biotech Core").unwrap();
    store.add_watchlist_member(bio.id, vktx.id()).unwrap();
    store.add_watchlist_member(bio.id, mrna.id()).unwrap();
    assert_eq!(store.list_watchlist_members(bio.id).unwrap().len(), 2);
    assert!(store.rename_watchlist(bio.id, "Biotech Focus").unwrap());
    assert_eq!(
        store.get_watchlist(bio.id).unwrap().unwrap().name,
        "Biotech Focus"
    );

    store
        .upsert_thesis(&AssetThesis {
            asset_id: vktx.id(),
            stance: ThesisStance::Bullish,
            conviction: Conviction::High,
            fair_value: Some(dec!(85.50)),
            body_md: "## Overview\nDual GLP-1/GIP agonist.".into(),
            updated_at: Utc::now(),
        })
        .unwrap();
    let thesis = store.get_thesis(vktx.id()).unwrap().unwrap();
    assert_eq!(
        (thesis.stance, thesis.fair_value),
        (ThesisStance::Bullish, Some(dec!(85.50)))
    );

    let now = Utc::now();
    let n1 = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: d(2026, 2, 10),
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
        note_date: d(2026, 3, 1),
        category: NoteCategory::Filing,
        title: "10-K review".into(),
        body_md: "Cash runway > 24m.".into(),
        filing_accession: Some("0001234-26-000001".into()),
        ..n1.clone()
    };
    store.upsert_research_note(&n1).unwrap();
    store.upsert_research_note(&n2).unwrap();
    let all = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!((all.len(), all[0].id), (2, n2.id));
    let trial_notes = store
        .list_research_notes(vktx.id(), Some(NoteCategory::TrialData))
        .unwrap();
    assert_eq!((trial_notes.len(), trial_notes[0].id), (1, n1.id));

    let manual = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id: vktx.id(),
        firm: "Leerink Partners".into(),
        rating: "Outperform".into(),
        action: AnalystAction::Reiterated,
        price_target: Some(dec!(95)),
        prior_price_target: Some(dec!(90)),
        rating_date: d(2026, 3, 2),
        source: "manual".into(),
        external_id: None,
        notes: Some("Raised PT".into()),
        created_at: now,
    };
    let v1 = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id: vktx.id(),
        firm: "Jefferies".into(),
        rating: "Buy".into(),
        action: AnalystAction::Maintained,
        price_target: Some(dec!(100)),
        prior_price_target: None,
        rating_date: d(2026, 3, 3),
        source: "fmp".into(),
        external_id: Some("ext-42".into()),
        notes: None,
        created_at: now,
    };
    let mut v2 = v1.clone();
    v2.id = AnalystRatingId::new();
    v2.price_target = Some(dec!(110));
    for r in [&manual, &v1, &v2] {
        store.upsert_analyst_rating(r).unwrap();
    }

    let ratings = store.list_analyst_ratings(vktx.id()).unwrap();
    assert_eq!(
        (
            ratings.len(),
            ratings[0].firm.as_str(),
            ratings[0].price_target,
            ratings[1].firm.as_str()
        ),
        (2, "Jefferies", Some(dec!(110)), "Leerink Partners")
    );

    store
        .set_setting("sec_user_agent", "TomeResearch me@example.com")
        .unwrap();
    assert_eq!(
        store.get_setting("sec_user_agent").unwrap().as_deref(),
        Some("TomeResearch me@example.com")
    );

    let legacy: AssetFundamentals = serde_json::from_str(r#"{"symbol":"VKTX","market_cap":5000000000,"trailing_pe":null,"forward_pe":null,"trailing_eps":null,"dividend_yield_pct":null,"beta":"1.15","price_to_book":null,"price_to_sales":null,"profit_margin_pct":null,"revenue_growth_pct":null,"average_volume":1200000,"sector":"Healthcare","industry":"Biotechnology","as_of":"2026-01-01T00:00:00Z"}"#).unwrap();
    assert_eq!(
        (
            legacy.symbol.as_str(),
            legacy.target_mean,
            legacy.analyst_count
        ),
        ("VKTX", None, None)
    );
}

#[test]
fn migration_v7_external_ids_filings_and_biotech_financials_merge() {
    let store = Store::open_in_memory().unwrap();
    let vktx = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&vktx).unwrap();
    let now = Utc::now();

    store
        .upsert_asset_external_id(&AssetExternalId {
            asset_id: vktx.id(),
            provider: PROVIDER_SEC_CIK.into(),
            external_id: "0001607678".into(),
            metadata_json: Some(r#"{"entity_name":"Viking Therapeutics, Inc."}"#.into()),
            synced_at: now,
        })
        .unwrap();
    assert_eq!(
        store
            .get_asset_external_id(vktx.id(), PROVIDER_SEC_CIK)
            .unwrap()
            .unwrap()
            .external_id,
        "0001607678"
    );

    let f1 = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000010".into(),
        form_type: "10-Q".into(),
        category: FilingCategory::Financial,
        filing_date: d(2026, 4, 28),
        report_date: Some(d(2026, 3, 31)),
        primary_document: Some("vktx-20260331.htm".into()),
        description: Some("Form 10-Q".into()),
        sec_url:
            "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/vktx-20260331.htm"
                .into(),
        source: "sec_edgar".into(),
        items: vec![],
    };
    let f2 = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000015".into(),
        form_type: "S-3ASR".into(),
        category: FilingCategory::Dilution,
        filing_date: d(2026, 5, 2),
        report_date: None,
        primary_document: Some("s3asr.htm".into()),
        description: Some("Automatic shelf registration".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000015/s3asr.htm"
            .into(),
        source: "sec_edgar".into(),
        items: vec![],
    };
    assert_eq!(
        store
            .upsert_sec_filings_batch(&[f1.clone(), f2.clone()])
            .unwrap(),
        2
    );
    assert_eq!(store.upsert_sec_filings_batch(&[f1, f2]).unwrap(), 0);

    let all = store.list_sec_filings(vktx.id(), None, None).unwrap();
    assert_eq!((all.len(), all[0].form_type.as_str()), (2, "S-3ASR"));
    assert_eq!(
        store
            .list_sec_filings(vktx.id(), Some(FilingCategory::Dilution), None)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store.count_sec_filings_by_asset().unwrap().get(&vktx.id()),
        Some(&2)
    );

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
        period_end_date: Some(d(2026, 3, 31)),
    };
    let merged = store.merge_xbrl_financials(vktx.id(), &snap, now).unwrap();
    assert_eq!(
        (
            merged.cash_and_equivalents,
            merged.marketable_securities,
            merged.quarterly_operating_burn
        ),
        (
            Some(dec!(200_000_000)),
            Some(dec!(600_000_000)),
            Some(dec!(45_000_000))
        )
    );
    assert_eq!(
        (
            merged.override_cash,
            merged.stated_runway_note.as_deref(),
            merged.shelf_atm_notes.as_deref()
        ),
        (
            Some(dec!(950_000_000)),
            Some("Guides into 2029"),
            Some("$500M S-3ASR shelf")
        )
    );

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
    let store = store();
    let asset = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&asset).unwrap();

    let acc = "0001564590-26-009999";
    assert_eq!(
        store
            .upsert_sec_filings_batch(&[SecFiling {
                asset_id: asset.id(),
                accession_number: acc.into(),
                form_type: "8-K".into(),
                category: FilingCategory::Material,
                filing_date: d(2026, 12, 10),
                report_date: None,
                primary_document: Some("vktx-8k.htm".into()),
                description: Some("Current Report".into()),
                sec_url:
                    "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/vktx-8k.htm"
                        .into(),
                source: "sec_edgar".into(),
                items: vec!["7.01".into(), "8.01".into()],
            }])
            .unwrap(),
        1
    );

    let now = Utc::now();
    let docs = vec![
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: acc.into(),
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
            accession_number: acc.into(),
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
    assert_eq!(store.upsert_sec_filing_documents_batch(&docs).unwrap(), 0);

    let metas = store.list_sec_filing_document_metas(asset.id()).unwrap();
    assert_eq!(
        (
            metas.len(),
            metas[0].filing_date,
            metas[0].form_type.as_deref()
        ),
        (2, Some(d(2026, 12, 10)), Some("8-K"))
    );
    let for_acc = store
        .list_sec_filing_documents_for_accession(asset.id(), acc)
        .unwrap();
    assert_eq!(
        (
            for_acc.len(),
            for_acc[0].doc_role.as_str(),
            for_acc[1].doc_role.as_str()
        ),
        (2, "ex99_1", "primary")
    );
    assert!(
        store
            .cached_sec_document_accessions(asset.id())
            .unwrap()
            .contains(acc)
    );
    assert_eq!(
        store
            .list_sec_filing_documents_for_asset(asset.id(), Some(10))
            .unwrap()
            .len(),
        2
    );
    assert_eq!(store.delete_sec_filings_for_asset(asset.id()).unwrap(), 1);
    assert!(
        store
            .list_sec_filing_document_metas(asset.id())
            .unwrap()
            .is_empty()
    );
}
